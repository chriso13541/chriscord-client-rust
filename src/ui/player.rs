//! Videos and sound in chat: the player you see (the Go client's). What
//! plays them is in ../player. One plays at a time.

use super::theme::line;
use super::*;
use crate::player::{self, Info, Play, Want};

/// What's known of a file that can be played.
pub enum Look { Asked, /** Its address here, what's in it, and a picture of it. */ Got(String, Info, Option<Image>), Failed(String) }
/// The one that's playing or was last: where it's got to, and what it last showed.
struct Now { key: String, play: Option<Play>, at: f64, pic: Option<Image>, /** It played to the end. */ ended: bool, /** A spot skipped to while paused, and waited for a picture of. */ peek: Option<f64> }

#[derive(Default)]
pub struct Player {
    looks: HashMap<String, (Look, Instant)>, asking: Vec<(String, String, (usize, usize))>, busy: usize,
    now: Option<Now>,
    pub full: bool,
    /** The keys are its (it was clicked last). */ keys: bool,
    /** The seek bar's being dragged: to here. */ drag: Option<f64>,
    moved: Option<Instant>, last_mouse: (f64, f64), clicked: Option<(String, Instant)>,
    /** How far in the controls are, and when that was last worked out. */ ctl: f64, ctl_at: Option<Instant>,
    /** The last skip by key, for saying so. */ skip: Option<(f64, Instant)>,
    hush: bool,
    /** Drawn this time; and where, what of it shows, and what was behind it, to draw only it again. */ seen: bool, pub spot: Option<(Rect, Rect, Vec<u32>)>,
    /** There's a new picture, and nothing else is different. */ fresh: bool,
}

const W: f64 = 480.0;
const H: f64 = 270.0;
const IDLE: Duration = Duration::from_millis(2500);
/// Videos are often mastered loud: at 100% they're half as loud as they come.
const VIDEO_GAIN: f64 = 0.5;

pub fn kind(f: &Att) -> Option<&'static str> {
    if f.missing || f.size <= 0 { return None; }
    let icon = super::attach::file_icon(&f.name);
    if f.mime.starts_with("video/") || icon == "video_file" { Some("video") } else if f.mime.starts_with("audio/") || icon == "audio_file" { Some("audio") } else { None }
}
fn clock(t: f64) -> String { let t = t.max(0.0) as i64; let (h, m, s) = (t / 3600, t / 60 % 60, t % 60); if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") } }
/// The biggest `w`×`h` that fits in `a`, in the middle of it.
fn within(a: Rect, w: f64, h: f64) -> Rect { let k = (a.w / w).min(a.h / h); r(a.x + (a.w - w * k) / 2.0, a.y + (a.h - h * k) / 2.0, w * k, h * k) }

impl App {
    fn media_volume(&self) -> i64 { let v = self.prefs.get("media_volume"); if v.is_null() { 100 } else { v.int().clamp(0, 100) } }
    fn loudness(&self, video: bool) -> f64 { if self.x.play.hush { 0.0 } else { self.media_volume() as f64 / 100.0 * if video { VIDEO_GAIN } else { 1.0 } } }
    fn is_playing(&self, key: &str) -> bool { self.x.play.now.as_ref().is_some_and(|n| n.key == key && n.play.is_some()) }

    // ── Finding out what's in a file ─────────────────────────────────────────

    /// Has a file looked into, if it's not been.
    fn media_look(&mut self, key: &str, f: &Att) {
        if self.x.play.looks.contains_key(key) || self.g.clip().w <= 0.0 { return; }
        self.x.play.looks.insert(key.into(), (Look::Asked, Instant::now()));
        self.send(Cmd::Media { key: key.into(), meta: f.clone() });
    }
    /// Where it can be read.
    pub fn media_at(&mut self, key: String, url: Option<String>) {
        let Some(url) = url else { self.x.play.looks.insert(key, (Look::Failed("it isn't on this server".into()), Instant::now())); return };
        let k = self.scale();
        self.x.play.asking.push((key, url, ((W * k) as usize, (H * k) as usize)));
        self.media_next();
    }
    /// Two at a time.
    fn media_next(&mut self) {
        while self.x.play.busy < 2 {
            let Some((key, url, size)) = self.x.play.asking.pop() else { return }; // (newest first: it's what's on screen)
            self.x.play.busy += 1;
            let post = self.post.clone();
            std::thread::spawn(move || {
                // Half a second in: a first picture is often black.
                let l = match player::ffmpeg() { None => Look::Failed(String::new()), Some(_) => match player::look(&url, 0.5, size) { Ok((i, p)) => Look::Got(url, i, p.map(|(px, w, h)| Image::new(px, w, h))), Err(e) => Look::Failed(e) } };
                post(Note::Looked(key, None, l));
            });
        }
    }
    pub fn looked(&mut self, key: String, at: Option<f64>, l: Look) {
        if let Some(at) = at { // a moment skipped to while paused
            if let Some(n) = &mut self.x.play.now { if n.key == key && n.peek == Some(at) { n.peek = None; if let Look::Got(_, _, Some(i)) = l { n.pic = Some(i); } } }
            return;
        }
        self.x.play.busy -= 1;
        self.media_measure(&key);
        self.x.play.looks.insert(key, (l, Instant::now()));
        self.media_next();
    }

    /// A file that turns out not to play takes less room.
    fn media_measure(&mut self, key: &str) { if let Some((id, _)) = key.rsplit_once('#') { for c in self.chans.values_mut() { c.heights.remove(id); } } }

    // ── Playing ──────────────────────────────────────────────────────────────

    /// How big a picture to ask for: what it's shown at, but no bigger than it is.
    fn media_size(&self, i: &Info, pic: Option<(f64, f64)>) -> (usize, usize) {
        if i.w == 0 { return (0, 0); }
        // (A phone's video can be lying on its side; its picture isn't.)
        let (mut w, mut h) = (i.w as f64, i.h as f64);
        if pic.is_some_and(|p| (p.0 > p.1) != (w > h) && p.0 != p.1) { std::mem::swap(&mut w, &mut h); }
        if let Some(p) = pic { h = w * p.1 / p.0; } // (pixels that aren't square)
        let a = if self.x.play.full { (self.g.w, self.g.h) } else { (W, H) };
        let k = (a.0 * self.scale() / w).min(a.1 * self.scale() / h).min(1.0).min(1920.0 / w);
        (((w * k / 2.0).round() as usize * 2).max(2), ((h * k / 2.0).round() as usize * 2).max(2))
    }
    fn media_start(&mut self, key: &str, from: f64) {
        let Some((Look::Got(url, info, pic), _)) = self.x.play.looks.get(key) else { return };
        let (url, info, shape) = (url.clone(), info.clone(), pic.as_ref().map(|p| (p.w, p.h)));
        let same = self.x.play.now.take_if(|n| n.key == key);
        let from = if info.secs > 0.0 && from >= info.secs - 0.05 { 0.0 } else { from };
        let (size, loud) = (self.media_size(&info, shape), self.loudness(info.w > 0));
        let post = self.post.clone();
        // (The last one's stopped before this one's begun.)
        self.x.play.now = None;
        let last = same.and_then(|n| n.pic);
        let play = Play::start(Want { url: &url, info: &info, from, size, fps: if self.x.play.full { 60.0 } else { 30.0 }, loud, device: &self.prefs.get("audio").s("speaker") }, move || post(Note::Playing));
        self.x.play.now = Some(Now { key: key.into(), play: Some(play), at: from, pic: last, ended: false, peek: None });
        self.x.play.moved = Some(Instant::now());
        self.dirty = true;
    }
    fn media_pause(&mut self) { if let Some(n) = &mut self.x.play.now { if let Some(mut p) = n.play.take() { n.at = p.at(); } self.dirty = true; } }
    pub fn media_stop(&mut self) { if self.x.play.full { self.media_full(false); } self.x.play.now = None; }
    /// Leaving a server: nothing of its files is kept.
    pub fn media_clear(&mut self) { self.media_stop(); self.x.play.looks.clear(); self.x.play.asking.clear(); player::serve::forget(); }
    fn media_toggle(&mut self, key: &str) {
        if self.is_playing(key) { return self.media_pause(); }
        let at = self.x.play.now.as_ref().filter(|n| n.key == key && !n.ended).map_or(0.0, |n| n.at);
        self.media_start(key, at);
    }
    fn media_seek(&mut self, key: &str, to: f64) {
        let Some((Look::Got(url, info, _), _)) = self.x.play.looks.get(key) else { return };
        let to = to.clamp(0.0, (info.secs - 0.1).max(0.0));
        if self.is_playing(key) { return self.media_start(key, to); }
        let (url, video) = (url.clone(), info.w > 0);
        if self.x.play.now.as_ref().is_none_or(|n| n.key != key) { self.x.play.now = Some(Now { key: key.into(), play: None, at: to, pic: None, ended: false, peek: None }); }
        let k = self.scale();
        let most = if self.x.play.full { ((self.g.w * k) as usize, (self.g.h * k) as usize) } else { ((W * k) as usize, (H * k) as usize) };
        let n = self.x.play.now.as_mut().unwrap();
        (n.at, n.ended) = (to, false);
        if video { n.peek = Some(to); let (post, key) = (self.post.clone(), key.to_string()); std::thread::spawn(move || { if let Ok((i, p)) = player::look(&url, to, most) { post(Note::Looked(key, Some(to), Look::Got(url, i, p.map(|(px, w, h)| Image::new(px, w, h))))); } }); }
        self.dirty = true;
    }
    fn media_full(&mut self, on: bool) {
        if on == self.x.play.full { return; }
        self.x.play.full = on;
        self.win.fullscreen(on);
        self.x.play.moved = Some(Instant::now());
        self.dirty = true;
    }
    /// Its pictures were asked for at another size than they're shown at now
    /// (fullscreen, or out of it): from here on, at the right one.
    fn media_resized(&mut self) {
        let Some(n) = &self.x.play.now else { return };
        let (Some(p), Some((Look::Got(_, i, pic), _))) = (&n.play, self.x.play.looks.get(&n.key)) else { return };
        let want = self.media_size(i, pic.as_ref().map(|p| (p.w, p.h)));
        if want.0.abs_diff(p.size.0) > 8 { let key = n.key.clone(); let at = self.x.play.now.as_mut().unwrap().play.as_mut().unwrap().at(); self.media_start(&key, at); }
    }

    /// Each time round: what's due, what's over.
    pub fn media_tick(&mut self) {
        let resized = self.x.play.now.as_ref().is_some_and(|n| n.play.is_some()) && self.x.play.moved.is_none_or(|t| t.elapsed() > Duration::from_millis(250));
        if resized { self.media_resized(); }
        let Some(n) = &mut self.x.play.now else { return };
        let Some(p) = &mut n.play else { return };
        if let Some(f) = p.picture() { let (w, h) = p.size; n.pic = Some(Image::new(f.px, w, h)); self.x.play.fresh = true; }
        let was = n.at;
        n.at = p.at();
        if was as i64 != n.at as i64 { self.x.play.fresh = true; }
        if let Some(r) = p.over() {
            let (key, secs) = (n.key.clone(), n.at);
            (n.play, n.ended, n.at) = (None, true, 0.0);
            self.dirty = true;
            match r {
                Err(e) if secs < 0.5 => { self.media_measure(&key); self.x.play.looks.insert(key, (Look::Failed(e), Instant::now())); self.media_stop(); }
                Err(e) => self.toast(format!("It stopped playing: {e}")),
                // (Its real length, if it didn't say.)
                Ok(()) => if let Some((Look::Got(_, i, _), _)) = self.x.play.looks.get_mut(&key) { if i.secs <= 0.0 { i.secs = secs; } },
            }
        }
    }
    /// How long until there's something to do (ms).
    pub fn media_wake(&mut self) -> Option<i32> {
        let p = self.x.play.now.as_mut()?.play.as_mut()?;
        Some(match p.due() { Some(s) => (s * 1000.0).ceil() as i32, None if p.waiting() => 100, None => 60 })
    }
    /// After everything's drawn: a video that isn't on screen any more stops
    /// where it is; sound goes on while its channel's open.
    pub fn media_seen(&mut self) {
        let seen = std::mem::take(&mut self.x.play.seen);
        self.x.play.fresh = false;
        let Some(n) = &self.x.play.now else { return };
        if seen || n.play.is_none() { return; }
        let video = matches!(self.x.play.looks.get(&n.key), Some((Look::Got(_, i, _), _)) if i.w > 0);
        if video || self.screen != Screen::Chat || n.key.rsplit_once('#').is_none_or(|k| self.msg(k.0).is_none()) { self.media_pause(); }
    }

    /// Draws only the player again, when only its picture's new. False: it
    /// takes the whole window.
    pub fn media_redraw(&mut self) -> bool {
        if !std::mem::take(&mut self.x.play.fresh) { return true; }
        if self.x.play.full { return false; }
        if self.menu.is_some() || self.dialog.is_some() || self.set.is_some() || !self.toasts.is_empty() || self.x.motion.on || self.gliding() || self.dropping { return false; }
        let Some((a, clip, under)) = self.x.play.spot.take() else { return true }; // (nowhere to be seen)
        let Some(n) = &self.x.play.now else { return true };
        let key = n.key.clone();
        let Some((f, video)) = key.rsplit_once('#').and_then(|(id, i)| self.msg(id)?.atts.get(i.parse::<usize>().ok()?).cloned()).and_then(|f| { let k = kind(&f)?; Some((f, k == "video")) }) else { return false };
        // Something over it (a tip): all of it, then.
        if self.hits.iter().rev().find(|h| h.at.has(self.mouse)).is_some_and(|h| !h.tip.is_empty()) { return false; }
        let hits = self.hits.len();
        self.g.push(clip);
        self.g.put(a, &under);
        if video { self.video(&key, &f, a); } else { self.audio(&key, &f, a); }
        self.g.pop();
        self.hits.truncate(hits);
        self.x.play.spot = Some((a, clip, under));
        self.win.present(&self.g.px.borrow());
        true
    }

    // ── What it looks like ───────────────────────────────────────────────────

    /// A video or sound in a message; gives its height. None: it's shown as
    /// a file instead.
    pub fn media(&mut self, key: &str, f: &Att, x: f64, y: f64, w: f64, on: bool) -> Option<f64> {
        let kind = kind(f)?;
        let failed = match self.x.play.looks.get(key) { Some((Look::Failed(e), _)) => Some(e.clone()), _ => None };
        if let Some(e) = failed { return (!e.is_empty()).then(|| self.unplayable(key, f, kind, &e, r(x, y, W.min(w), 64.0), on)); }
        // It says video, but there's only sound in it.
        let video = match self.x.play.looks.get(key) { Some((Look::Got(_, i, _), _)) => i.w > 0, _ => kind == "video" };
        let a = if video { let w = W.min(w); r(x, y, w, (w * H / W).round()) } else { r(x, y, 420f64.min(w), 78.0) };
        if on {
            if f.spoiler && !self.x.shown.contains(&self.spoiler_key(&f.url)) { self.cover(&f.url, a, 8.0); return Some(a.h); }
            self.media_look(key, f);
            let mine = self.x.play.now.as_ref().is_some_and(|n| n.key == key);
            let clip = self.g.clip().meet(&a);
            if mine && clip.w > 0.0 && clip.h > 0.0 { self.x.play.spot = Some((a, clip, self.g.grab(a))); self.x.play.seen = true; }
            if video { self.video(key, f, a); } else { self.audio(key, f, a); }
        }
        Some(a.h)
    }
    fn unplayable(&mut self, key: &str, f: &Att, kind: &str, e: &str, a: Rect, on: bool) -> f64 {
        if !on { return a.h; }
        self.g.round(a, 8.0, bg2());
        self.g.border(a, 8.0, 1.0, line());
        self.g.icon(if kind == "video" { "video_file" } else { "audio_file" }, a.x + 14.0, a.y + 16.0, 32.0, muted());
        self.g.text(&f.name, a.x + 58.0, a.y + 14.0, st(14.4, 700).max(a.w - 190.0), strong());
        self.g.text(&format!("Can’t play it: {e}"), a.x + 58.0, a.y + 34.0, st(12.5, 400).max(a.w - 190.0), muted());
        let (id, i) = key.rsplit_once('#').unwrap_or_default();
        self.button("Download", r(a.right() - 112.0, a.y + 17.0, 98.0, 30.0), 13.1, accent(), WHITE, Act::Save(id.into(), i.parse().unwrap_or(0)));
        a.h
    }
    /// (where it is, its length, whether it's playing, whether it's waiting)
    fn media_state(&self, key: &str) -> (f64, f64, bool, bool) {
        let p = &self.x.play;
        let (secs, asked) = match p.looks.get(key) { Some((Look::Got(_, i, _), _)) => (i.secs, false), _ => (0.0, true) };
        let n = p.now.as_ref().filter(|n| n.key == key);
        let at = p.drag.filter(|_| n.is_some()).unwrap_or(n.map_or(0.0, |n| n.at));
        (if secs > 0.0 { at.min(secs) } else { at }, secs, n.is_some_and(|n| n.play.is_some()), asked || n.is_some_and(|n| n.play.as_ref().is_some_and(|p| p.waiting())))
    }
    fn tool_at(&mut self, icon: &'static str, b: Rect, c: Col, act: Act, tip: &'static str) {
        if self.hot(b) { self.g.round(b, 4.0, fade(WHITE, 0.12 * (c & 255) as f64 / 255.0)); }
        self.g.icon(icon, b.x + 3.0, b.y + 3.0, 20.0, c);
        self.hit(b, act, Cursor::Hand, tip);
    }
    /// Play, the time, the bar to skip by, how loud, and what's after that.
    fn media_bar(&mut self, key: &str, a: Rect, c: Col, k: f64, video: bool) {
        let (at, secs, playing, _) = self.media_state(key);
        let y = a.mid().1;
        self.tool_at(if playing { "pause" } else { "play_arrow" }, r(a.x, y - 13.0, 26.0, 26.0), c, Act::Do("mp-toggle", key.into()), if playing { "Pause" } else { "Play" });
        let t = format!("{} / {}", clock(at), clock(secs));
        let l = self.g.layout(&t, st(12.0, 400), &[]);
        let tw = l.w.max(if secs >= 3600.0 { 104.0 } else { 78.0 });
        self.g.draw(&l, a.x + 34.0 + (tw - l.w) / 2.0, y - l.h / 2.0, fade(c, 0.85));
        // From the right.
        let mut right = a.right();
        let full = self.x.play.full;
        if video {
            right -= 26.0; self.tool_at(if full { "fullscreen_exit" } else { "fullscreen" }, r(right, y - 13.0, 26.0, 26.0), c, Act::Do("mp-full", key.into()), if full { "Exit fullscreen" } else { "Fullscreen" });
            let (id, i) = key.rsplit_once('#').unwrap_or_default();
            right -= 30.0; self.tool_at("download", r(right, y - 13.0, 26.0, 26.0), c, Act::Save(id.into(), i.parse().unwrap_or(0)), "Download");
        }
        // The volume opens out while it's pointed at.
        let v = self.media_volume();
        let open = matches!(self.sliding, Some(("mp-loud", _))) || self.hot(r(right - 30.0, y - 13.0, 30.0, 26.0)) || self.x.play.ctl > 0.0 && self.slides.get("mp-loud").is_some_and(|s| s.0.y > y - 20.0 && s.0.y < y + 20.0 && self.hot(s.0.grow(8.0)));
        if open {
            right -= 84.0;
            let t = r(right + 4.0, y - 9.0, 76.0, 18.0);
            self.track(t, if self.x.play.hush { 0.0 } else { v as f64 / 100.0 });
            self.hit(t.grow(4.0), Act::Slide("mp-loud", key.into()), Cursor::Hand, "");
            self.slides.insert("mp-loud", (t, 0.0, 100.0));
        } else if self.slides.get("mp-loud").is_some_and(|s| s.0.y > y - 20.0 && s.0.y < y + 20.0) { self.slides.remove("mp-loud"); }
        let off = self.x.play.hush || v == 0;
        right -= 30.0; self.tool_at(if off { "volume_off" } else { "volume_up" }, r(right, y - 13.0, 26.0, 26.0), c, Act::Do("mp-hush", key.into()), if off { "Unmute" } else { "Mute" });
        let s = r(a.x + 42.0 + tw, y - 8.0, right - 8.0 - (a.x + 42.0 + tw), 16.0);
        if s.w < 20.0 { return; }
        let f = if secs > 0.0 { (at / secs).clamp(0.0, 1.0) } else { 0.0 };
        self.g.round(r(s.x, y - 2.0, s.w, 4.0), 2.0, fade(WHITE, if video { 0.28 } else { 0.15 } * k));
        self.g.round(r(s.x, y - 2.0, s.w * f, 4.0), 2.0, fade(accent(), k));
        let hot = self.hot(s) || matches!(&self.sliding, Some(("mp-seek", w)) if w == key);
        if hot { self.g.circle(s.x + s.w * f, y, 6.0, fade(WHITE, k)); }
        if secs > 0.0 { if hot { self.slides.insert("mp-seek", (s, 0.0, secs)); } self.hit(s, Act::Slide("mp-seek", key.into()), Cursor::Hand, ""); }
    }
    fn audio(&mut self, key: &str, f: &Att, a: Rect) {
        self.g.round(a, 8.0, bg2());
        self.g.border(a, 8.0, 1.0, line());
        self.g.icon("audio_file", a.x + 10.0, a.y + 7.0, 30.0, accent());
        self.g.textc(&f.name, a.x + 50.0, a.y + 22.0, st(14.4, 600).max(a.w - 96.0), accent());
        let (id, i) = key.rsplit_once('#').unwrap_or_default();
        self.tool_at("download", r(a.right() - 37.0, a.y + 9.0, 26.0, 26.0), ink(), Act::Save(id.into(), i.parse().unwrap_or(0)), "Download");
        self.media_bar(key, r(a.x + 12.0, a.y + 43.0, a.w - 24.0, 26.0), ink(), 1.0, false);
    }
    fn video(&mut self, key: &str, f: &Att, a: Rect) {
        let full = self.x.play.full;
        let (_, _, playing, waiting) = self.media_state(key);
        let mine = self.x.play.now.as_ref().is_some_and(|n| n.key == key);
        let q = if full { 0.0 } else { 8.0 };
        if full { self.g.rect(a, 0x000000ff); } else { self.g.push_round(a, q); self.g.rect(a, 0x000000ff); }
        // Its own last picture, or the one from when it was looked into.
        let pic = self.x.play.now.as_mut().filter(|n| n.key == key).and_then(|n| n.pic.take());
        let look = self.x.play.looks.remove(key);
        let shown = pic.as_ref().or(match &look { Some((Look::Got(_, _, p), _)) => p.as_ref(), _ => None });
        if let Some(i) = shown { let b = within(a, i.w, i.h); if (b.w * self.scale() - i.w).abs() < 3.0 { self.g.image(i, r(b.x, b.y, i.w / self.scale(), i.h / self.scale()), 0.0, 1.0); } else { self.g.quick(i, b, 0.0, 1.0); } }
        if let Some(l) = look { self.x.play.looks.insert(key.into(), l); }
        if let Some(n) = self.x.play.now.as_mut().filter(|n| n.key == key) { n.pic = pic; }
        self.hit(a, Act::Do("mp-toggle", format!("{key}\0")), if full && self.x.play.ctl == 0.0 { Cursor::Hidden } else { Cursor::Hand }, "");
        // The controls are there until the mouse has been still a while.
        let over = self.hot(a);
        let still = self.x.play.moved.is_none_or(|t| t.elapsed() >= IDLE);
        let on_bar = self.hot(r(a.x, a.bottom() - 36.0, a.w, 36.0));
        let want = !playing || matches!(self.sliding, Some(("mp-seek" | "mp-loud", _))) || over && (on_bar && !full || !still);
        let k = if !mine { 1.0 } else {
            let dt = self.x.play.ctl_at.replace(Instant::now()).map_or(1.0, |t| t.elapsed().as_secs_f64() / 0.18);
            let to = want as i64 as f64;
            let c = if self.smooth() { self.x.play.ctl + (to - self.x.play.ctl).clamp(-dt, dt) } else { to };
            if c != to { self.x.motion.on = true; }
            self.x.play.ctl = c;
            if want && playing && !still { let left = IDLE.saturating_sub(self.x.play.moved.unwrap().elapsed()); self.tick_in(left.as_millis() as u64 + 5); }
            c
        };
        if k > 0.0 {
            let (pad, high) = if full { (18.0, 64.0) } else { (12.0, 46.0) };
            self.g.shade(r(a.x, a.y, a.w, high), 0.0, fade(0x000000ff, 0.75 * k), 0, true);
            self.g.icon("video_file", a.x + pad, a.y + pad - 3.0, 18.0, fade(WHITE, 0.85 * k));
            self.g.textc(&f.name, a.x + pad + 26.0, a.y + pad + 6.0, st(if full { 16.0 } else { 13.6 }, 600).max(a.w - 2.0 * pad - 30.0), fade(WHITE, k));
            self.g.shade(r(a.x, a.bottom() - high - 8.0, a.w, high + 8.0), 0.0, 0, fade(0x000000ff, 0.75 * k), true);
            self.media_bar(key, r(a.x + 10.0, a.bottom() - 34.0, a.w - 20.0, 26.0), fade(WHITE, k), k, true);
        }
        let (cx, cy) = a.mid();
        if waiting && (playing || !mine && self.x.play.looks.get(key).is_none_or(|l| matches!(l.0, Look::Asked))) {
            // Nothing to show yet: going round.
            let t = (std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis()) % 100_000) as f64 / 1000.0;
            self.g.circle(cx, cy, 26.0, 0x00000066);
            self.g.arc(cx, cy, 13.0, 3.0, t * 5.0, t * 5.0 + 4.2, WHITE);
            self.tick_in(33);
        } else if !playing {
            let b = r(cx - 28.0, cy - 28.0, 56.0, 56.0);
            let hot = self.hot(b);
            self.g.circle(cx, cy, 28.0, if hot { accent() } else { 0x00000099 });
            self.g.icon("play_arrow", cx - 16.0, cy - 16.0, 32.0, WHITE);
            self.hit(b, Act::Do("mp-toggle", key.into()), Cursor::Hand, "");
        }
        if let Some((by, at)) = self.x.play.skip.filter(|_| mine) {
            let t = at.elapsed().as_secs_f64() / 0.65;
            if t < 1.0 {
                let l = self.g.layout(&if by < 0.0 { format!("« {}s", -by) } else { format!("{by}s »") }, st(15.2, 800), &[]);
                let w = l.w + 32.0;
                let b = r(if by < 0.0 { a.x + a.w * 0.1 } else { a.right() - a.w * 0.1 - w }, cy - 20.0, w, 40.0);
                let k = (1.0 - t) * 1.6;
                self.g.round(b, 20.0, fade(0x00000099, k.min(1.0)));
                self.g.draw(&l, b.x + 16.0, b.mid().1 - l.h / 2.0, fade(WHITE, k.min(1.0)));
                self.tick_in(16);
            } else { self.x.play.skip = None; }
        }
        if !full { self.g.pop(); }
    }
    /// The whole window, when it's fullscreen. False: it isn't.
    pub fn media_over(&mut self, a: Rect) -> bool {
        if !self.x.play.full { return false; }
        let key = self.x.play.now.as_ref().map(|n| n.key.clone()).unwrap_or_default();
        let f = key.rsplit_once('#').and_then(|(id, i)| self.msg(id)?.atts.get(i.parse::<usize>().ok()?).cloned());
        let Some(f) = f else { self.media_full(false); return false }; // (deleted meanwhile)
        self.x.play.seen = true;
        self.video(&key, &f, a);
        true
    }

    // ── Using it ─────────────────────────────────────────────────────────────

    pub fn media_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "mp-toggle" => {
                // On the picture itself (marked): twice quickly is fullscreen.
                let key = arg.trim_end_matches('\0').to_string();
                let twice = arg.ends_with('\0') && self.x.play.clicked.take().is_some_and(|c| c.0 == key && c.1.elapsed() < Duration::from_millis(400));
                self.media_toggle(&key);
                if twice { let on = !self.x.play.full; self.media_full(on); } else { self.x.play.clicked = Some((key, Instant::now())); }
            }
            "mp-full" => { if self.x.play.now.as_ref().is_none_or(|n| n.key != arg) { self.media_start(arg, 0.0); } let on = !self.x.play.full && self.x.play.now.is_some(); self.media_full(on); }
            "mp-hush" => { if self.media_volume() == 0 { self.prefs.set("media_volume", 100i64); self.x.play.hush = false; } else { self.x.play.hush = !self.x.play.hush; } self.media_loud(); }
            _ => return false,
        }
        self.x.play.keys = true;
        self.focus(None);
        self.x.play.moved = Some(Instant::now());
        true
    }
    fn media_loud(&mut self) {
        let video = self.x.play.now.as_ref().and_then(|n| self.x.play.looks.get(&n.key)).is_some_and(|l| matches!(&l.0, Look::Got(_, i, _) if i.w > 0));
        let v = self.loudness(video);
        if let Some(p) = self.x.play.now.as_mut().and_then(|n| n.play.as_mut()) { p.loud(v); }
    }
    pub fn media_slid(&mut self, what: &str, arg: &str, v: f64) {
        if what == "mp-loud" { self.x.play.hush = false; self.prefs.set("media_volume", v.round() as i64); return self.media_loud(); }
        if self.x.play.now.as_ref().is_none_or(|n| n.key != arg) { self.media_pause(); self.x.play.now = Some(Now { key: arg.into(), play: None, at: 0.0, pic: None, ended: false, peek: None }); }
        self.x.play.drag = Some(v);
    }
    pub fn media_slide_done(&mut self, what: &str) {
        if what == "mp-loud" { return self.save_prefs(); }
        self.x.play.keys = true;
        self.focus(None);
        if let (Some(t), Some(k)) = (self.x.play.drag.take(), self.x.play.now.as_ref().map(|n| n.key.clone())) { self.media_seek(&k, t); }
    }
    pub fn media_moved(&mut self) {
        if self.mouse == self.x.play.last_mouse { return; }
        self.x.play.last_mouse = self.mouse;
        if self.x.play.now.as_ref().is_some_and(|n| n.play.is_some()) { self.x.play.moved = Some(Instant::now()); if self.x.play.ctl < 1.0 { self.dirty = true; } }
    }
    /// A click anywhere else takes the keys from it.
    pub fn media_clicked(&mut self, a: &Act) { if !matches!(a, Act::Do("mp-toggle" | "mp-full" | "mp-hush", _) | Act::Slide("mp-seek" | "mp-loud", _)) { self.x.play.keys = false; } }
    /// Its keys: ← → 5 s (with Shift 1), J L 10 s, Space or K, M, F.
    pub fn media_key(&mut self, k: Option<K>, text: &str, m: Mods) -> bool {
        if !(self.x.play.full || self.x.play.keys && self.focus.is_none() && self.dialog.is_none() && self.set.is_none() && self.menu.is_none()) { return false; }
        let Some(key) = self.x.play.now.as_ref().map(|n| n.key.clone()) else { return false };
        let by = match (k, text) {
            (Some(K::Esc), _) if self.x.play.full => { self.media_full(false); return true; }
            (Some(K::Left), _) => if m.shift { -1.0 } else { -5.0 }, (Some(K::Right), _) => if m.shift { 1.0 } else { 5.0 },
            (_, "j" | "J") => -10.0, (_, "l" | "L") => 10.0,
            (_, " " | "k" | "K") => { self.media_toggle(&key); self.x.play.moved = Some(Instant::now()); return true; }
            (_, "m" | "M") => return self.media_do("mp-hush", &key),
            (_, "f" | "F") if matches!(self.x.play.looks.get(&key), Some((Look::Got(_, i, _), _)) if i.w > 0) => return self.media_do("mp-full", &key),
            _ => return self.x.play.full && !m.ctrl,
        };
        let at = self.media_state(&key).0;
        self.x.play.skip = Some((by, Instant::now()));
        self.x.play.moved = Some(Instant::now());
        self.media_seek(&key, at + by);
        true
    }
}

#[cfg(test)]
#[test]
fn times() { assert_eq!([clock(0.4), clock(65.0), clock(3671.9)], ["0:00", "1:05", "1:01:11"]); }
