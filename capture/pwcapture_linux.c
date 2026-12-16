// Reading a screen or window from PipeWire (see pwcapture_linux.go).
//
// libpipewire is opened with dlopen, not linked: the app still starts on a
// system without PipeWire (an older X11 desktop), where Wayland sharing is
// never needed anyway. Only its headers are needed to build
// (libpipewire-0.3-dev / pipewire-devel); the SPA helpers used here are
// all inline in those headers.
//
// The stream is asked for plain memory buffers in a 32-bit RGB format —
// no DMA-BUF, which would need the graphics card to read back — and the
// newest picture is copied out as it arrives (on PipeWire's own thread).
// pwcap_frame then scales that copy to the size being sent, when the
// sending side asks for a frame.

#include "pwcapture_linux.h"
#include "nv12.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <pipewire/pipewire.h>
#include <spa/param/video/format-utils.h>
#include <spa/param/props.h>
#include <spa/buffer/meta.h>
#include <spa/debug/types.h>

// ── libpipewire, opened at run time ─────────────────────────────────────

#define PWFN(name) __typeof__(name) *name;
static struct {
	PWFN(pw_init)
	PWFN(pw_thread_loop_new)
	PWFN(pw_thread_loop_get_loop)
	PWFN(pw_thread_loop_start)
	PWFN(pw_thread_loop_stop)
	PWFN(pw_thread_loop_lock)
	PWFN(pw_thread_loop_unlock)
	PWFN(pw_thread_loop_destroy)
	PWFN(pw_context_new)
	PWFN(pw_context_destroy)
	PWFN(pw_context_connect_fd)
	PWFN(pw_core_disconnect)
	PWFN(pw_properties_new)
	PWFN(pw_stream_new)
	PWFN(pw_stream_add_listener)
	PWFN(pw_stream_connect)
	PWFN(pw_stream_disconnect)
	PWFN(pw_stream_dequeue_buffer)
	PWFN(pw_stream_queue_buffer)
	PWFN(pw_stream_update_params)
	PWFN(pw_stream_destroy)
} pw;
#undef PWFN

static pthread_mutex_t load_mu = PTHREAD_MUTEX_INITIALIZER;
static int loaded; // 1 ok, -1 failed
static char load_err[256];

int pwcap_load(char *err, int errlen) {
	pthread_mutex_lock(&load_mu);
	if (!loaded) {
		void *lib = dlopen("libpipewire-0.3.so.0", RTLD_NOW | RTLD_LOCAL);
		if (!lib) {
			snprintf(load_err, sizeof load_err, "PipeWire isn't installed (%s)", dlerror());
			loaded = -1;
		} else {
			loaded = 1;
#define LOAD(name)                                                                      \
	if (loaded == 1 && !(pw.name = (__typeof__(pw.name))dlsym(lib, #name))) {         \
		snprintf(load_err, sizeof load_err, "this PipeWire has no %s", #name);       \
		loaded = -1;                                                                    \
	}
			LOAD(pw_init)
			LOAD(pw_thread_loop_new)
			LOAD(pw_thread_loop_get_loop)
			LOAD(pw_thread_loop_start)
			LOAD(pw_thread_loop_stop)
			LOAD(pw_thread_loop_lock)
			LOAD(pw_thread_loop_unlock)
			LOAD(pw_thread_loop_destroy)
			LOAD(pw_context_new)
			LOAD(pw_context_destroy)
			LOAD(pw_context_connect_fd)
			LOAD(pw_core_disconnect)
			LOAD(pw_properties_new)
			LOAD(pw_stream_new)
			LOAD(pw_stream_add_listener)
			LOAD(pw_stream_connect)
			LOAD(pw_stream_disconnect)
			LOAD(pw_stream_dequeue_buffer)
			LOAD(pw_stream_queue_buffer)
			LOAD(pw_stream_update_params)
			LOAD(pw_stream_destroy)
#undef LOAD
			if (loaded == 1)
				pw.pw_init(NULL, NULL);
		}
	}
	int ok = loaded == 1;
	if (!ok && err && errlen > 0)
		snprintf(err, errlen, "%s", load_err);
	pthread_mutex_unlock(&load_mu);
	return ok ? 0 : -1;
}

// ── One stream ──────────────────────────────────────────────────────────

#define MOST 64 // buffers (there are 8 at most)

// A picture in one of PipeWire's buffers.
struct pic {
	struct pw_buffer *b;
	const uint8_t *src;
	int stride, w, h, rgb;
};

struct pwcap {
	struct pw_thread_loop *loop;
	struct pw_context *ctx;
	struct pw_core *core;
	struct pw_stream *stream;
	struct spa_hook listener;
	struct spa_video_info_raw fmt;
	int have_fmt;

	// Pictures are read where PipeWire put them, not copied first. The newest
	// is held until pwcap_frame has been through it (busy) and then given back.
	// Only PipeWire's thread may do that, so it's woken for it (done).
	struct spa_source *done;
	struct nv12 sc; // pwcap_frame only (its callers take turns)

	pthread_mutex_t mu; // guards everything below
	pthread_cond_t idle;
	struct pic held, next; // next: one that came while held was being read
	struct pw_buffer *back[MOST];
	int nback;
	int busy;
	int fw, fh;
	int fresh; // not taken by pwcap_frame yet
	int got;   // at least one picture has come
	int ended;
};

// Gives back what's been read (PipeWire's thread).
static void on_done(void *data, uint64_t times) {
	struct pwcap *c = data;
	(void)times;
	struct pw_buffer *b[MOST];
	pthread_mutex_lock(&c->mu);
	int n = c->nback;
	memcpy(b, c->back, sizeof b[0] * (size_t)n);
	c->nback = 0;
	pthread_mutex_unlock(&c->mu);
	for (int i = 0; i < n; i++)
		pw.pw_stream_queue_buffer(c->stream, b[i]);
}

// A buffer's going (another size, or the end): it isn't touched after this.
static void on_remove_buffer(void *data, struct pw_buffer *b) {
	struct pwcap *c = data;
	pthread_mutex_lock(&c->mu);
	while (c->busy && c->held.b == b)
		pthread_cond_wait(&c->idle, &c->mu);
	if (c->next.b == b) {
		c->next.b = NULL;
		c->fresh = 0;
	}
	if (c->held.b == b) {
		c->held.b = NULL;
		c->fresh = 0;
	}
	int n = 0;
	for (int i = 0; i < c->nback; i++)
		if (c->back[i] != b)
			c->back[n++] = c->back[i];
	c->nback = n;
	pthread_mutex_unlock(&c->mu);
}

static void on_state_changed(void *data, enum pw_stream_state old, enum pw_stream_state state, const char *error) {
	struct pwcap *c = data;
	(void)old;
	if (state == PW_STREAM_STATE_ERROR || state == PW_STREAM_STATE_UNCONNECTED) {
		pthread_mutex_lock(&c->mu);
		c->ended = 1;
		pthread_mutex_unlock(&c->mu);
		if (error)
			fprintf(stderr, "pwcapture: stream ended: %s\n", error);
	}
}

static void on_param_changed(void *data, uint32_t id, const struct spa_pod *param) {
	struct pwcap *c = data;
	if (id != SPA_PARAM_Format || param == NULL)
		return;
	uint32_t mtype, msub;
	if (spa_format_parse(param, &mtype, &msub) < 0 || mtype != SPA_MEDIA_TYPE_video || msub != SPA_MEDIA_SUBTYPE_raw)
		return;
	struct spa_video_info_raw info;
	memset(&info, 0, sizeof info);
	if (spa_format_video_raw_parse(param, &info) < 0)
		return;
	c->fmt = info;
	c->have_fmt = 1;

	// Plain memory, and the header (to skip damaged pictures) and crop
	// (a window inside a bigger buffer) notes.
	uint8_t buf[1024];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(buf, sizeof buf);
	const struct spa_pod *params[3];
	params[0] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
		SPA_PARAM_BUFFERS_buffers, SPA_POD_CHOICE_RANGE_Int(4, 2, 8),
		SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int((1 << SPA_DATA_MemPtr) | (1 << SPA_DATA_MemFd)));
	params[1] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
		SPA_PARAM_META_type, SPA_POD_Id(SPA_META_Header),
		SPA_PARAM_META_size, SPA_POD_Int(sizeof(struct spa_meta_header)));
	params[2] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
		SPA_PARAM_META_type, SPA_POD_Id(SPA_META_VideoCrop),
		SPA_PARAM_META_size, SPA_POD_Int(sizeof(struct spa_meta_region)));
	pw.pw_stream_update_params(c->stream, params, 3);
}

static void on_process(void *data) {
	struct pwcap *c = data;
	struct pw_buffer *b = NULL, *next;
	// Only the newest picture matters: give back any older ones.
	while ((next = pw.pw_stream_dequeue_buffer(c->stream)) != NULL) {
		if (b)
			pw.pw_stream_queue_buffer(c->stream, b);
		b = next;
	}
	if (!b)
		return;
	struct spa_buffer *buf = b->buffer;
	struct spa_data *d = &buf->datas[0];
	struct spa_meta_header *hdr = spa_buffer_find_meta_data(buf, SPA_META_Header, sizeof(*hdr));
	if (!c->have_fmt || buf->n_datas < 1 || d->data == NULL || d->chunk == NULL || d->chunk->size == 0 ||
	    (hdr && (hdr->flags & SPA_META_HEADER_FLAG_CORRUPTED)))
		goto done;

	int bw = (int)c->fmt.size.width, bh = (int)c->fmt.size.height;
	int stride = d->chunk->stride > 0 ? d->chunk->stride : bw * 4;
	int x = 0, y = 0, w = bw, h = bh;
	struct spa_meta_region *crop = spa_buffer_find_meta_data(buf, SPA_META_VideoCrop, sizeof(*crop));
	if (crop && spa_meta_region_is_valid(crop)) {
		x = crop->region.position.x;
		y = crop->region.position.y;
		w = (int)crop->region.size.width;
		h = (int)crop->region.size.height;
		if (x < 0 || y < 0 || x + w > bw || y + h > bh) {
			x = y = 0;
			w = bw;
			h = bh;
		}
	}
	if (w <= 0 || h <= 0)
		goto done;
	const uint8_t *src = (const uint8_t *)d->data + (d->chunk->offset % (d->maxsize ? d->maxsize : 1));
	if ((size_t)stride * (size_t)(y + h) > d->maxsize)
		goto done; // shorter than its size says: skip it

	struct pic p = {b, src + (size_t)y * (size_t)stride + (size_t)x * 4, stride, w, h,
		c->fmt.format == SPA_VIDEO_FORMAT_RGBx || c->fmt.format == SPA_VIDEO_FORMAT_RGBA};
	// It takes the place of one nobody got to.
	pthread_mutex_lock(&c->mu);
	struct pic *to = c->busy ? &c->next : &c->held;
	b = to->b;
	*to = p;
	c->fw = w;
	c->fh = h;
	c->fresh = 1;
	c->got = 1;
	pthread_mutex_unlock(&c->mu);
done:
	if (b)
		pw.pw_stream_queue_buffer(c->stream, b);
}

static const struct pw_stream_events stream_events = {
	PW_VERSION_STREAM_EVENTS,
	.state_changed = on_state_changed,
	.param_changed = on_param_changed,
	.remove_buffer = on_remove_buffer,
	.process = on_process,
};

pwcap *pwcap_open(int fd, uint32_t node, int fps, char *err, int errlen) {
	if (pwcap_load(err, errlen) != 0) {
		close(fd);
		return NULL;
	}
	if (fps <= 0)
		fps = 30;
	struct pwcap *c = calloc(1, sizeof *c);
	if (!c) {
		close(fd);
		snprintf(err, errlen, "out of memory");
		return NULL;
	}
	pthread_mutex_init(&c->mu, NULL);
	pthread_cond_init(&c->idle, NULL);
	c->loop = pw.pw_thread_loop_new("chriscord-screen", NULL);
	if (!c->loop) {
		close(fd);
		snprintf(err, errlen, "couldn't start PipeWire's thread");
		free(c);
		return NULL;
	}
	c->ctx = pw.pw_context_new(pw.pw_thread_loop_get_loop(c->loop), NULL, 0);
	if (!c->ctx || pw.pw_thread_loop_start(c->loop) < 0) {
		close(fd);
		snprintf(err, errlen, "couldn't set up PipeWire");
		pwcap_close(c);
		return NULL;
	}
	pw.pw_thread_loop_lock(c->loop);
	c->core = pw.pw_context_connect_fd(c->ctx, fd, NULL, 0); // takes the fd
	if (!c->core) {
		pw.pw_thread_loop_unlock(c->loop);
		snprintf(err, errlen, "couldn't connect to PipeWire");
		pwcap_close(c);
		return NULL;
	}
	c->stream = pw.pw_stream_new(c->core, "Chriscord screen share",
		pw.pw_properties_new(PW_KEY_MEDIA_TYPE, "Video", PW_KEY_MEDIA_CATEGORY, "Capture", PW_KEY_MEDIA_ROLE, "Screen", NULL));
	if (!c->stream) {
		pw.pw_thread_loop_unlock(c->loop);
		snprintf(err, errlen, "couldn't make a PipeWire stream");
		pwcap_close(c);
		return NULL;
	}
	c->done = pw_loop_add_event(pw.pw_thread_loop_get_loop(c->loop), on_done, c);
	if (!c->done) {
		pw.pw_thread_loop_unlock(c->loop);
		snprintf(err, errlen, "out of memory");
		pwcap_close(c);
		return NULL;
	}
	pw.pw_stream_add_listener(c->stream, &c->listener, &stream_events, c);

	// The desktop copies each picture off the graphics card while whatever's
	// on screen waits, and without a limit it does so as often as the screen
	// refreshes: 165 times a second, for a share of 30. Half as many again as
	// are sent is enough for every one to be a new one, whatever the refresh
	// rate. The second offer, without the limit, is for a desktop that
	// doesn't know it.
	uint8_t buf[2048];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(buf, sizeof buf);
	const struct spa_pod *params[2];
	struct spa_fraction most = SPA_FRACTION((uint32_t)(fps + fps / 2), 1);
	for (int i = 0; i < 2; i++) {
		struct spa_pod_frame f;
		spa_pod_builder_push_object(&b, &f, SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat);
		spa_pod_builder_add(&b,
			SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
			SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw),
			SPA_FORMAT_VIDEO_format, SPA_POD_CHOICE_ENUM_Id(5, SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRx,
				SPA_VIDEO_FORMAT_BGRA, SPA_VIDEO_FORMAT_RGBx, SPA_VIDEO_FORMAT_RGBA),
			SPA_FORMAT_VIDEO_size, SPA_POD_CHOICE_RANGE_Rectangle(
				&SPA_RECTANGLE(1920, 1080), &SPA_RECTANGLE(1, 1), &SPA_RECTANGLE(16384, 16384)),
			SPA_FORMAT_VIDEO_framerate, SPA_POD_CHOICE_RANGE_Fraction(
				&SPA_FRACTION((uint32_t)fps, 1), &SPA_FRACTION(0, 1), &SPA_FRACTION(360, 1)), 0);
		if (i == 0)
			spa_pod_builder_add(&b, SPA_FORMAT_VIDEO_maxFramerate, SPA_POD_CHOICE_RANGE_Fraction(
				&most, &SPA_FRACTION(1, 1), &most), 0);
		params[i] = spa_pod_builder_pop(&b, &f);
	}
	int res = pw.pw_stream_connect(c->stream, PW_DIRECTION_INPUT, node,
		PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS, params, 2);
	pw.pw_thread_loop_unlock(c->loop);
	if (res < 0) {
		snprintf(err, errlen, "couldn't open the screen's PipeWire stream (%s)", strerror(-res));
		pwcap_close(c);
		return NULL;
	}
	return c;
}

void pwcap_size(pwcap *c, int *w, int *h) {
	pthread_mutex_lock(&c->mu);
	*w = c->got ? c->fw : 0;
	*h = c->got ? c->fh : 0;
	pthread_mutex_unlock(&c->mu);
}

int pwcap_frame(pwcap *c, uint8_t *dst, int w, int h) {
	pthread_mutex_lock(&c->mu);
	if (c->ended) {
		pthread_mutex_unlock(&c->mu);
		return PWCAP_ENDED;
	}
	if (!c->got) {
		pthread_mutex_unlock(&c->mu);
		return PWCAP_NONE;
	}
	if (!c->fresh) {
		pthread_mutex_unlock(&c->mu);
		return PWCAP_SAME;
	}
	c->fresh = 0;
	c->busy = 1;
	struct pic p = c->held;
	pthread_mutex_unlock(&c->mu);

	int r = nv12_from(&c->sc, p.src, p.stride, p.w, p.h, p.rgb, dst, w, h);

	pthread_mutex_lock(&c->mu);
	c->busy = 0;
	c->back[c->nback++] = p.b;
	c->held = c->next;
	c->next.b = NULL;
	pthread_cond_signal(&c->idle);
	pw_loop_signal_event(pw.pw_thread_loop_get_loop(c->loop), c->done);
	pthread_mutex_unlock(&c->mu);
	return r == 0 ? PWCAP_FRESH : PWCAP_SAME; // (out of memory: the last again)
}

void pwcap_close(pwcap *c) {
	if (!c)
		return;
	if (c->loop) {
		pw.pw_thread_loop_lock(c->loop);
		if (c->stream) {
			pw.pw_stream_disconnect(c->stream);
			pw.pw_stream_destroy(c->stream);
			c->stream = NULL;
		}
		if (c->done)
			pw_loop_destroy_source(pw.pw_thread_loop_get_loop(c->loop), c->done);
		if (c->core) {
			pw.pw_core_disconnect(c->core);
			c->core = NULL;
		}
		pw.pw_thread_loop_unlock(c->loop);
		pw.pw_thread_loop_stop(c->loop);
	}
	if (c->ctx)
		pw.pw_context_destroy(c->ctx);
	if (c->loop)
		pw.pw_thread_loop_destroy(c->loop);
	pthread_mutex_destroy(&c->mu);
	pthread_cond_destroy(&c->idle);
	nv12_free(&c->sc);
	free(c);
}
