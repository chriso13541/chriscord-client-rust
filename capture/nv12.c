// A captured picture as an encoder wants it: the size it's sent at, and NV12
// rather than four bytes a pixel. That's what every encoder here works in, so
// it has to be done somewhere, and done here it's 3 MB for a 1080p picture
// that has to go through a pipe, not 8. Two rows at a time are scaled and then
// converted, while they're still in the processor's cache.
//
// The colours are BT.601, 16 to 235, as FFmpeg makes them from a picture that
// doesn't say.
#include "nv12.h"
#include <stdlib.h>
#include <string.h>

#if defined(__SSE2__) || defined(_M_X64)
#include <emmintrin.h>
#include <tmmintrin.h>
#define SSE 1
#if defined(_MSC_VER) && !defined(__clang__)
#include <intrin.h>
#define SSSE3
static int ssse3(void) { int r[4]; __cpuid(r, 1); return r[2] >> 9 & 1; }
#else
#define SSSE3 __attribute__((target("ssse3")))
static int ssse3(void) { return __builtin_cpu_supports("ssse3"); }
#endif
#endif

// Of 32768.
enum { RY = 8414, GY = 16519, BY = 3208, RU = -4865, GU = -9528, BU = 14392, RV = 14392, GV = -12061, BV = -2332 };
#define HALF (1 << 14)

void nv12_free(struct nv12 *s) {
	free(s->x0);
	free(s->y0);
	free(s->xw);
	free(s->yw);
	free(s->pick);
	free(s->mix);
	free(s->rows);
	free(s->tall);
	free(s->small[0]);
	free(s->small[1]);
	memset(s, 0, sizeof *s);
}

// Where each of n is among size, by their middles.
static void between(int size, int n, int *at, uint8_t *w) {
	for (int i = 0; i < n; i++) {
		long long v = ((2LL * i + 1) * size * 64 / n - 64) / 2;
		if (v < 0)
			v = 0;
		if (v > (size - 1) * 64LL)
			v = (size - 1) * 64LL;
		at[i] = (int)(v / 64);
		w[i] = (uint8_t)(v % 64);
		if (at[i] > size - 2 && size > 1) {
			at[i] = size - 2;
			w[i] = 64;
		}
	}
}

static int prepare(struct nv12 *s, int sw, int sh, int ow, int oh) {
	if (s->x0 && s->sw == sw && s->sh == sh && s->ow == ow && s->oh == oh)
		return 0;
	nv12_free(s);
	int half = 0, mw = sw, mh = sh;
	while ((mw >= ow * 2 && mh >= oh * 2) && half < 2) {
		mw /= 2;
		mh /= 2;
		half++;
	}
	size_t n = (size_t)ow;
	s->x0 = malloc(sizeof(int) * n);
	s->xw = malloc(n);
	s->y0 = malloc(sizeof(int) * (size_t)oh);
	s->yw = malloc((size_t)oh);
	s->pick = malloc(n * 8 + 16);
	s->mix = malloc(n * 8 + 16);
	s->rows = malloc(n * 8 + 64);
	s->tall = calloc(1, (size_t)mw * 4 + 64);
	s->small[0] = malloc((size_t)sw * 4 + 64);
	s->small[1] = malloc((size_t)sw * 4 + 64);
	if (!s->x0 || !s->xw || !s->y0 || !s->yw || !s->pick || !s->mix || !s->rows || !s->tall || !s->small[0] || !s->small[1]) {
		nv12_free(s);
		return -1;
	}
	between(mw, ow, s->x0, s->xw);
	between(mh, oh, s->y0, s->yw);
	for (int x = 0; x < ow; x++) {
		int from = (s->x0[x] - s->x0[x & ~1]) * 4;
		if (from > 8)
			from = 8; // (not at less than half: see scale_row)
		for (int c = 0; c < 4; c++) {
			s->pick[x * 8 + c * 2] = (uint8_t)(from + c);
			s->pick[x * 8 + c * 2 + 1] = (uint8_t)(from + 4 + c);
			s->mix[x * 8 + c * 2] = (uint8_t)(64 - s->xw[x]);
			s->mix[x * 8 + c * 2 + 1] = s->xw[x];
		}
	}
	s->sw = sw;
	s->sh = sh;
	s->ow = ow;
	s->oh = oh;
	s->half = half;
	s->mw = mw;
	s->mh = mh;
	return 0;
}

// o gets a row half as long, from two.
static void halve(const uint8_t *p, const uint8_t *q, int w, uint8_t *o) {
	int x = 0;
#ifdef SSE
	for (; x + 4 <= w; x += 4, p += 32, q += 32, o += 16) {
		__m128i a = _mm_avg_epu8(_mm_loadu_si128((const __m128i *)p), _mm_loadu_si128((const __m128i *)q));
		__m128i b = _mm_avg_epu8(_mm_loadu_si128((const __m128i *)(p + 16)), _mm_loadu_si128((const __m128i *)(q + 16)));
		__m128 f = _mm_castsi128_ps(a), g = _mm_castsi128_ps(b);
		_mm_storeu_si128((__m128i *)o, _mm_avg_epu8(_mm_castps_si128(_mm_shuffle_ps(f, g, 0x88)), _mm_castps_si128(_mm_shuffle_ps(f, g, 0xdd))));
	}
#endif
	for (; x < w; x++, p += 8, q += 8, o += 4)
		for (int c = 0; c < 4; c++)
			o[c] = (uint8_t)((((p[c] + q[c] + 1) >> 1) + ((p[c + 4] + q[c + 4] + 1) >> 1) + 1) >> 1);
}

// Row y of the picture halved as often as it is, into to (as long as the
// source's, for what's halved on the way).
static const uint8_t *halved(const struct nv12 *s, const uint8_t *src, size_t stride, int y, int half, uint8_t *to) {
	if (half == 0)
		return src + (size_t)y * stride;
	int w = s->sw >> half;
	const uint8_t *p = halved(s, src, stride, y * 2, half - 1, to);
	if (half == 1) {
		halve(p, p + stride, w, to);
		return to;
	}
	// (Twice or more: the second half of `to` has room for the other row.)
	uint8_t *also = to + (size_t)(w * 2) * 4 + 16;
	const uint8_t *q = halved(s, src, stride, y * 2 + 1, half - 1, also);
	halve(p, q, w, to);
	return to;
}

#ifdef SSE
SSSE3 static int tall_fast(const uint8_t *p, const uint8_t *q, int n, int w, uint8_t *o) {
	__m128i k = _mm_set1_epi16((short)(w << 8 | (64 - w))), r = _mm_set1_epi16(32);
	int x = 0;
	for (; x + 16 <= n; x += 16) {
		__m128i a = _mm_loadu_si128((const __m128i *)(p + x)), b = _mm_loadu_si128((const __m128i *)(q + x));
		__m128i lo = _mm_srli_epi16(_mm_add_epi16(_mm_maddubs_epi16(_mm_unpacklo_epi8(a, b), k), r), 6);
		__m128i hi = _mm_srli_epi16(_mm_add_epi16(_mm_maddubs_epi16(_mm_unpackhi_epi8(a, b), k), r), 6);
		_mm_storeu_si128((__m128i *)(o + x), _mm_packus_epi16(lo, hi));
	}
	return x;
}
SSSE3 static int wide_fast(const struct nv12 *s, const uint8_t *p, uint8_t *o) {
	__m128i r = _mm_set1_epi16(32);
	int x = 0;
#define TWO(x) _mm_srli_epi16(_mm_add_epi16(_mm_maddubs_epi16(_mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)(p + (size_t)s->x0[x] * 4)), _mm_loadu_si128((const __m128i *)(s->pick + (x) * 8))), _mm_loadu_si128((const __m128i *)(s->mix + (x) * 8))), r), 6)
	for (; x + 4 <= s->ow; x += 4)
		_mm_storeu_si128((__m128i *)(o + x * 4), _mm_packus_epi16(TWO(x), TWO(x + 2)));
	return x;
}
#endif

// Row y of the scaled picture: halved until it's less than twice the size,
// and then each pixel from the four round where it falls.
static void scale_row(struct nv12 *s, const uint8_t *src, size_t stride, int y, uint8_t *o) {
	const uint8_t *two[2];
	for (int i = 0; i < 2; i++) {
		int at = s->y0[y] + i;
		if (at > s->mh - 1)
			at = s->mh - 1;
		if (s->half == 0) {
			two[i] = src + (size_t)at * stride;
			continue;
		}
		// (The next row down is often between the same two, or one of them.)
		uint8_t *m = s->small[at & 1];
		if (s->have[at & 1] != at) {
			halved(s, src, stride, at, s->half, m);
			s->have[at & 1] = at;
		}
		two[i] = m;
	}
	int n = s->mw * 4, w = s->yw[y], x = 0;
#ifdef SSE
	int fast = ssse3();
	if (fast)
		x = tall_fast(two[0], two[1], n, w, s->tall);
#endif
	for (; x < n; x++)
		s->tall[x] = (uint8_t)((two[0][x] * (64 - w) + two[1][x] * w + 32) >> 6);
	if (s->mw == s->ow) {
		memcpy(o, s->tall, (size_t)n);
		return;
	}
	x = 0;
#ifdef SSE
	if (fast && s->mw <= s->ow * 2)
		x = wide_fast(s, s->tall, o);
#endif
	for (; x < s->ow; x++) {
		const uint8_t *p = s->tall + (size_t)s->x0[x] * 4;
		int v = s->xw[x];
		for (int c = 0; c < 4; c++)
			o[x * 4 + c] = (uint8_t)((p[c] * (64 - v) + p[c + 4] * v + 32) >> 6);
	}
}

static void bright(const uint8_t *p, int w, int rgb, uint8_t *y) {
	int c0 = rgb ? RY : BY, c2 = rgb ? BY : RY, x = 0;
#ifdef SSE
	// (The fourth byte's whatever it is: it counts for nothing.)
	__m128i z = _mm_setzero_si128(), k = _mm_set_epi16(0, (short)c2, GY, (short)c0, 0, (short)c2, GY, (short)c0);
	__m128i r = _mm_set1_epi32(HALF), up = _mm_set1_epi16(16);
	for (; x + 8 <= w; x += 8, p += 32) {
		__m128i a = _mm_loadu_si128((const __m128i *)p), b = _mm_loadu_si128((const __m128i *)(p + 16));
		__m128i v0 = _mm_madd_epi16(_mm_unpacklo_epi8(a, z), k), v1 = _mm_madd_epi16(_mm_unpackhi_epi8(a, z), k);
		__m128i v2 = _mm_madd_epi16(_mm_unpacklo_epi8(b, z), k), v3 = _mm_madd_epi16(_mm_unpackhi_epi8(b, z), k);
#define PAIRS(m, n) _mm_add_epi32(_mm_castps_si128(_mm_shuffle_ps(_mm_castsi128_ps(m), _mm_castsi128_ps(n), 0x88)), _mm_castps_si128(_mm_shuffle_ps(_mm_castsi128_ps(m), _mm_castsi128_ps(n), 0xdd)))
		__m128i s0 = _mm_srai_epi32(_mm_add_epi32(PAIRS(v0, v1), r), 15), s1 = _mm_srai_epi32(_mm_add_epi32(PAIRS(v2, v3), r), 15);
		__m128i s = _mm_add_epi16(_mm_packs_epi32(s0, s1), up);
		_mm_storel_epi64((__m128i *)(y + x), _mm_packus_epi16(s, s));
	}
#endif
	for (; x < w; x++, p += 4)
		y[x] = (uint8_t)(((c0 * p[0] + GY * p[1] + c2 * p[2] + HALF) >> 15) + 16);
}

static uint8_t byte(int v) { return (uint8_t)(v < 0 ? 0 : v > 255 ? 255 : v); }

// The colour of each two by two, from rows p and q.
static void colour(const uint8_t *p, const uint8_t *q, int w, int rgb, uint8_t *uv) {
	int u0 = rgb ? RU : BU, u2 = rgb ? BU : RU, v0 = rgb ? RV : BV, v2 = rgb ? BV : RV, x = 0;
#ifdef SSE
	__m128i z = _mm_setzero_si128(), r = _mm_set1_epi32(HALF), mid = _mm_set1_epi16(128), two = _mm_set1_epi16(2);
	__m128i ku = _mm_set_epi16(0, (short)u2, GU, (short)u0, 0, (short)u2, GU, (short)u0);
	__m128i kv = _mm_set_epi16(0, (short)v2, GV, (short)v0, 0, (short)v2, GV, (short)v0);
	for (; x + 8 <= w; x += 8, p += 32, q += 32) {
		__m128i f[2];
		for (int i = 0; i < 2; i++) {
			__m128i a = _mm_loadu_si128((const __m128i *)(p + i * 16)), b = _mm_loadu_si128((const __m128i *)(q + i * 16));
			__m128i lo = _mm_add_epi16(_mm_unpacklo_epi8(a, z), _mm_unpacklo_epi8(b, z));
			__m128i hi = _mm_add_epi16(_mm_unpackhi_epi8(a, z), _mm_unpackhi_epi8(b, z));
			__m128i s = _mm_add_epi16(_mm_unpacklo_epi64(lo, hi), _mm_unpackhi_epi64(lo, hi));
			f[i] = _mm_srli_epi16(_mm_add_epi16(s, two), 2);
		}
		__m128i u = _mm_srai_epi32(_mm_add_epi32(PAIRS(_mm_madd_epi16(f[0], ku), _mm_madd_epi16(f[1], ku)), r), 15);
		__m128i v = _mm_srai_epi32(_mm_add_epi32(PAIRS(_mm_madd_epi16(f[0], kv), _mm_madd_epi16(f[1], kv)), r), 15);
		u = _mm_packs_epi32(u, v);
		u = _mm_add_epi16(_mm_unpacklo_epi16(u, _mm_srli_si128(u, 8)), mid);
		_mm_storel_epi64((__m128i *)(uv + x), _mm_packus_epi16(u, u));
	}
#endif
	for (; x + 1 < w; x += 2, p += 8, q += 8) {
		int a = (p[0] + p[4] + q[0] + q[4] + 2) >> 2, g = (p[1] + p[5] + q[1] + q[5] + 2) >> 2, b = (p[2] + p[6] + q[2] + q[6] + 2) >> 2;
		uv[x] = byte(((u0 * a + GU * g + u2 * b + HALF) >> 15) + 128);
		uv[x + 1] = byte(((v0 * a + GV * g + v2 * b + HALF) >> 15) + 128);
	}
}

int nv12_from(struct nv12 *s, const uint8_t *src, int stride, int sw, int sh, int rgb,
	uint8_t *dst, int w, int h) {
	int ow = w, oh = (int)((long long)sh * w / sw);
	if (oh > h) {
		oh = h;
		ow = (int)((long long)sw * h / sh);
	}
	// (One odd row or column is cut off rather than shrunk to fit.)
	int whole = sw - w >= 0 && sw - w <= 1 && sh - h >= 0 && sh - h <= 1;
	if (whole) {
		ow = w;
		oh = h;
	}
	if (w - ow <= 2 && h - oh <= 2) { // (as near as even sizes get)
		ow = w;
		oh = h;
	}
	ow = ow < 2 ? 2 : ow & ~1;
	oh = oh < 2 ? 2 : oh & ~1;
	int ox = (w - ow) / 2 & ~1, oy = (h - oh) / 2 & ~1;
	uint8_t *uv = dst + (size_t)w * h;
	if (!whole && prepare(s, sw, sh, ow, oh) != 0)
		return -1;
	if (ow != w || oh != h) {
		memset(dst, 16, (size_t)w * h);
		memset(uv, 128, (size_t)w * h / 2);
	}
	s->have[0] = s->have[1] = -1;
	for (int y = 0; y < oh; y += 2) {
		const uint8_t *p = src + (size_t)y * stride, *q = p + stride;
		if (!whole) {
			scale_row(s, src, (size_t)stride, y, s->rows);
			scale_row(s, src, (size_t)stride, y + 1, s->rows + (size_t)ow * 4);
			p = s->rows;
			q = p + (size_t)ow * 4;
		}
		uint8_t *o = dst + (size_t)(oy + y) * w + ox;
		bright(p, ow, rgb, o);
		bright(q, ow, rgb, o + w);
		colour(p, q, ow, rgb, uv + (size_t)(oy + y) / 2 * w + ox);
	}
	return 0;
}
