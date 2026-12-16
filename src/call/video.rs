//! Other people's cameras and screens: whole frames from the connection
//! (rtc.rs), opened, decoded by FFmpeg (one for each), made the size they're
//! shown at, and handed to the window when they're due.
//!
//! A picture can only start from a keyframe, and after a lost frame the ones
//! that follow build on something that was never seen: then a keyframe's
//! asked for, and nothing's decoded until it comes.
//!
//! FFmpeg is given each frame in an IVF wrapper, which says how long it is:
//! it gives a picture back at once, rather than when the next frame starts.
//! On a still screen the next one may be a long time coming.

use super::crypt::{self, Crypt};
use super::frames::{Joiner, Packet};
use crate::log;
use crate::player::ffmpeg;
use crate::util::quiet;
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Someone's camera, or (true) their screen.
pub type Of = (String, bool);

/// A picture for the window: opaque, and exactly the size asked for.
pub struct Pic { pub px: Vec<u32>, pub w: usize, pub h: usize }
/// Where the window and the thread behind a picture meet.
#[derive(Default)]
pub struct Show {
    /** The space there is for it, in pixels (width << 32 | height); 0: it's not on screen, and isn't decoded. */ want: AtomicU64,
    pic: Mutex<Option<Pic>>,
    /** Not looked at closely: fewer pictures will do. */ easy: AtomicBool,
    /** Why there's nothing to see, if it won't come right by itself. */ pub bad: Mutex<String>,
    /** The size it's sent at, for saying so. */ pub size: Mutex<(usize, usize)>,
    /** It has the pictures from before they were sent (Fresh): nothing's to be decoded. */ fresh: AtomicUsize,
    /** Turned round, as in a mirror: you, to yourself. */ mirror: AtomicBool,
    /** How it's going, for the readout on its tile; and how many pictures have been shown since it was last looked at. */ pub stats: Mutex<String>, shown: AtomicUsize,
}
impl Show {
    /// Fewer pictures a second will do.
    pub fn easy(&self, on: bool) { self.easy.store(on, Relaxed); }
    pub fn room(&self, w: usize, h: usize) { self.want.store((w as u64) << 32 | h as u64, Relaxed); }
    pub fn take(&self) -> Option<Pic> { self.pic.lock().unwrap().take() }
}
static SHOWS: LazyLock<Mutex<HashMap<Of, Arc<Show>>>> = LazyLock::new(Default::default);
pub fn show(of: &Of) -> Arc<Show> { SHOWS.lock().unwrap().entry(of.clone()).or_default().clone() }
/// All there are (for `--cli`).
pub fn all() -> Vec<(Of, Arc<Show>)> { SHOWS.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect() }
/// Nobody's looking any more. It's only emptied if a stream's still behind it:
/// that keeps the one it has, and would never be seen in another.
pub fn forget(of: &Of) {
    let mut m = SHOWS.lock().unwrap();
    let Some(s) = m.get(of) else { return };
    s.room(0, 0);
    if Arc::strong_count(s) == 1 { m.remove(of); return; }
    *s.pic.lock().unwrap() = None;
    s.bad.lock().unwrap().clear();
    s.stats.lock().unwrap().clear();
}

// ── Keeping a screen's sound and picture together (avsync.go) ────────────────

/// Milliseconds since the app started.
pub fn now_ms() -> f64 { static T: LazyLock<Instant> = LazyLock::new(Instant::now); T.elapsed().as_secs_f64() * 1000.0 }
/// How long after it was captured each screen's picture is ready to be shown
/// (nearly always), by whose it is; and how long after its sound is heard.
/// Both count from the sharer's clock to ours, so they only mean something
/// next to each other.
static SEEN: LazyLock<RwLock<HashMap<String, (f64, Instant)>>> = LazyLock::new(Default::default);
static HEARD: LazyLock<RwLock<HashMap<String, (f64, Instant)>>> = LazyLock::new(Default::default);
fn recent(m: &RwLock<HashMap<String, (f64, Instant)>>, who: &str, most: u64) -> Option<f64> { m.read().unwrap().get(who).filter(|v| v.1.elapsed() < Duration::from_secs(most)).map(|v| v.0) }
pub fn picture_lag(who: &str) -> Option<f64> { recent(&SEEN, who, 10) }
#[cfg(test)]
pub fn set_picture_lag(who: &str, v: f64) { SEEN.write().unwrap().insert(who.into(), (v, Instant::now())); }
pub fn heard(who: &str, lag: f64) { HEARD.write().unwrap().insert(who.into(), (lag, Instant::now())); }

/// 32-bit stamps that wrap, as milliseconds that keep counting up.
#[derive(Default)]
pub struct Unwrap { last: Option<u32>, turns: i64 }
impl Unwrap {
    pub fn ms(&mut self, at: u64, rate: f64) -> f64 {
        let t = at as u32;
        if let Some(l) = self.last { if t < l && l - t > 1 << 31 { self.turns += 1; } else if t > l && t - l > 1 << 31 && self.turns > 0 { self.turns -= 1; } }
        self.last = Some(t);
        ((self.turns << 32) + t as i64) as f64 * 1000.0 / rate
    }
}

// ── One stream ───────────────────────────────────────────────────────────────

/// Everyone's, for as long as a connection lasts.
pub struct Streams { to: Mutex<HashMap<Of, (Sender<Packet>, Arc<AtomicUsize>)>>, crypt: Arc<Mutex<Crypt>>, /** Asks the sender for a keyframe. */ ask: Arc<dyn Fn(&Of) + Send + Sync>, /** There's a new picture. */ wake: Arc<dyn Fn() + Send + Sync> }
impl Streams {
    pub fn new(crypt: Arc<Mutex<Crypt>>, ask: Arc<dyn Fn(&Of) + Send + Sync>, wake: Arc<dyn Fn() + Send + Sync>) -> Streams { Streams { to: Default::default(), crypt, ask, wake } }
    pub fn push(&self, of: Of, f: Packet) {
        let mut to = self.to.lock().unwrap();
        let (tx, n) = to.entry(of.clone()).or_insert_with(|| {
            let ((tx, rx), n) = (channel(), Arc::new(AtomicUsize::new(0)));
            let (crypt, ask, wake, left) = (self.crypt.clone(), self.ask.clone(), self.wake.clone(), n.clone());
            log!("video: receiving {}'s {}", of.0, if of.1 { "screen" } else { "camera" });
            let _ = std::thread::Builder::new().name("video".into()).spawn(move || run(of, rx, left, crypt, ask, wake));
            (tx, n)
        });
        n.fetch_add(1, Relaxed);
        let _ = tx.send(f);
    }
}

/// Your own camera or screen, to see for yourself: decoded like anyone else's, and
/// only while it's on screen. On a thread of its own, so a slow one never
/// holds up what's sent.
pub struct Own { to: SyncSender<(bool, Vec<u8>)>, show: Arc<Show>, /** Some were dropped: nothing more till a keyframe. */ wait: bool }
impl Own {
    pub fn new(who: &str, screen: bool, wake: Arc<dyn Fn() + Send + Sync>) -> Own {
        let of: Of = (who.into(), screen);
        let show = show(&of);
        show.mirror.store(!screen, Relaxed);
        let (to, rx) = sync_channel::<(bool, Vec<u8>)>(64);
        let s = show.clone();
        let _ = std::thread::Builder::new().name("video".into()).spawn(move || {
            let (mut dec, mut like, mut tried) = (None::<Decoder>, None::<Like>, None::<Instant>);
            // What's come since the last keyframe: shown again, it starts from
            // that, rather than waiting a second or two for the next.
            let mut since = Vec::<Vec<u8>>::new();
            loop {
                let got = match rx.recv_timeout(Duration::from_millis(100)) { Ok(v) => Some(v), Err(RecvTimeoutError::Timeout) => None, Err(_) => return };
                let want = s.want.load(Relaxed) != 0 && s.fresh.load(Relaxed) == 0;
                if !want || dec.as_ref().is_some_and(|d| d.dead.load(Relaxed)) { dec = None; }
                if let Some((key, f)) = got {
                    if key {
                        since.clear();
                        let is = nals(&f).find(|n| n[0] & 31 == 7).and_then(Like::h264);
                        if is.is_some() && is != like { (like, dec, tried) = (is, None, None); *s.size.lock().unwrap() = is.map_or((0, 0), |l| (l.w, l.h)); }
                    } else if since.is_empty() { continue; }
                    since.push(f);
                    if since.len() > 600 { since.clear(); continue; } // (never that many)
                    if let Some(d) = &mut dec { if !d.give(since.last().unwrap(), None) { dec = None; } continue; }
                }
                let Some(l) = like.filter(|_| want && dec.is_none() && !since.is_empty() && tried.is_none_or(|t| t.elapsed() > Duration::from_secs(1))) else { if !want { tried = None; } continue };
                tried = Some(Instant::now());
                match Decoder::start(l, of.clone(), s.clone(), wake.clone()) {
                    Ok(mut d) => { s.bad.lock().unwrap().clear(); if since.iter().all(|f| d.give(f, None)) { dec = Some(d); } }
                    Err(e) => { log!("video: {e}"); *s.bad.lock().unwrap() = e; wake(); }
                }
            }
        });
        Own { to, show, wait: true }
    }
    pub fn give(&mut self, key: bool, f: Vec<u8>) { if self.wait && !key { return; } self.wait = self.to.try_send((key, f)).is_err(); }
    /// For showing the pictures themselves, rather than what's made of them.
    pub fn fresh(&self, wake: Arc<dyn Fn() + Send + Sync>) -> Fresh { Fresh { show: self.show.clone(), wake, last: Default::default(), at: Mutex::new(None), on: AtomicBool::new(false), owed: AtomicBool::new(false) } }
    pub fn say(&self, s: String) { *self.show.stats.lock().unwrap() = s; }
}

/// size it's sent at, without what the bitrate costs it, and no decoding.
/// size it's sent, but whatever the bitrate makes of it, and no decoding.
pub struct Fresh { show: Arc<Show>, wake: Arc<dyn Fn() + Send + Sync>, /** The newest picture (NV12) and its size; how many there have been. */ last: Mutex<Newest>, at: Mutex<Option<Instant>>, on: AtomicBool, /** The newest one was passed over. */ owed: AtomicBool }
#[derive(Default)]
struct Newest { f: Vec<u8>, w: usize, h: usize, n: u64 }
impl Fresh {
    /// A picture. It's only copied here: what's made of it is another
    /// thread's work, so capturing never waits for the window.
    pub fn give(self: &Arc<Fresh>, f: &[u8], w: usize, h: usize) {
        if !self.on.swap(true, Relaxed) {
            let me = Arc::downgrade(self);
            self.show.fresh.fetch_add(1, Relaxed);
            let _ = std::thread::Builder::new().name("share-look".into()).spawn(move || look(me));
        }
        self.owed.store(true, Relaxed);
        if self.show.want.load(Relaxed) == 0 { return; }
        {
            let mut at = self.at.lock().unwrap();
            // (A little early, or every other one of 30 a second would be just too soon.)
            if self.show.easy.load(Relaxed) && at.is_some_and(|t| t.elapsed() < EASY * 9 / 10) { return; }
            *at = Some(Instant::now());
        }
        self.owed.store(false, Relaxed);
        let mut l = self.last.lock().unwrap();
        l.f.clear();
        l.f.extend_from_slice(f);
        (l.w, l.h, l.n) = (w, h, l.n + 1);
    }
}
impl Fresh {
    /// There's nothing new, and this is how it still looks: shown if it wasn't.
    pub fn still(self: &Arc<Fresh>, f: &[u8], w: usize, h: usize) { if self.owed.load(Relaxed) && self.show.want.load(Relaxed) != 0 { self.give(f, w, h); } }
}
impl Drop for Fresh { fn drop(&mut self) { if self.on.load(Relaxed) { self.show.fresh.fetch_sub(1, Relaxed); } } }
fn look(me: std::sync::Weak<Fresh>) {
    let (mut done, mut made, mut f, mut tools) = (0, 0, vec![], Scaler::default());
    let mut size = (0, 0);
    while let Some(s) = me.upgrade() {
        let want = s.show.want.load(Relaxed);
        let new = { let mut l = s.last.lock().unwrap(); if l.n != done { std::mem::swap(&mut f, &mut l.f); (done, size) = (l.n, (l.w, l.h)); true } else { false } };
        if want != 0 && (new || made != want) && f.len() == size.0 * size.1 * 3 / 2 && !f.is_empty() {
            made = want;
            let p = tools.nv12(&f, size.0, size.1, (want >> 32) as usize, (want & 0xffff_ffff) as usize);
            *s.show.size.lock().unwrap() = size;
            s.show.shown.fetch_add(1, Relaxed);
            *s.show.pic.lock().unwrap() = Some(p);
            (s.wake)();
            continue;
        }
        drop(s);
        std::thread::sleep(Duration::from_millis(if want == 0 { 50 } else { 3 }));
    }
}

fn run(of: Of, rx: Receiver<Packet>, left: Arc<AtomicUsize>, crypt: Arc<Mutex<Crypt>>, ask: Arc<dyn Fn(&Of) + Send + Sync>, wake: Arc<dyn Fn() + Send + Sync>) {
    let show = show(&of);
    let (mut dec, mut like): (Option<Decoder>, Option<Like>) = (None, None);
    let what = if of.1 { "screen" } else { "camera" };
    // Waiting for a keyframe, and when one was last asked for.
    let (mut wait, mut asked) = (true, None::<Instant>);
    let (mut frames, mut stamps, mut began, mut seen) = (Joiner::default(), Unwrap::default(), None::<Instant>, false);
    let (mut came, mut bytes, mut lost, mut since) = (0, 0, 0, Instant::now());
    loop {
        let on = show.want.load(Relaxed) != 0;
        if !on { (dec, wait) = (None, true); } // (nothing's decoded that nobody sees)
        // A frame that never ended: its end was lost, and the screen's still.
        if frames.stuck(Instant::now()) > Duration::from_millis(500) { wait = true; }
        if on && wait && asked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) { asked = Some(Instant::now()); ask(&of); }
        let most = Duration::from_millis(250);
        let first = match rx.recv_timeout(frames.wait(Instant::now()).map_or(most, |w| w.min(most))) { Ok(p) => Some(p), Err(RecvTimeoutError::Timeout) => None, Err(RecvTimeoutError::Disconnected) => return };
        let now = Instant::now();
        if now - since >= Duration::from_secs(1) {
            let s = (now - since).as_secs_f64();
            let (w, h) = *show.size.lock().unwrap();
            *show.stats.lock().unwrap() = format!("{w}×{h} · {} · {:.0} kbps\nreceived {:.0} fps → shown {:.0}{}", if like.is_some_and(|l| l.vp8) { "VP8" } else { "H.264" }, bytes as f64 * 8.0 / 1000.0 / s, came as f64 / s, show.shown.swap(0, Relaxed) as f64 / s, if lost > 0 { format!("\n{lost} lost") } else { String::new() });
            (came, bytes, lost, since) = (0, 0, 0, now);
        }
        let mut vp8 = first.as_ref().map(|p| p.vp8);
        for p in first.into_iter().chain(std::iter::from_fn(|| rx.try_recv().ok())).take(400) { left.fetch_sub(1, Relaxed); vp8 = Some(p.vp8); frames.push(p, now); }
        let vp8 = vp8.unwrap_or(like.is_some_and(|l| l.vp8));
        while let Some((f, at, whole)) = frames.pop(now) {
            let cap = if of.1 { Some(stamps.ms(at, 90000.0)) } else { None };
            if !on { continue; }
            (came, bytes, lost) = (came + whole as usize, bytes + f.len(), lost + !whole as usize);
            let slow = left.load(Relaxed) > 3000; // (a couple of seconds' worth)
            if !whole || slow {
                if !wait { log!("video: {} {}'s {what}: waiting for a keyframe", if slow { "can't keep up with" } else { "lost part of" }, of.0); }
                if !wait || asked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) { asked = Some(Instant::now()); ask(&of); }
                wait = true;
            }
            let Some(f) = crypt.lock().unwrap().open(&of.0, if vp8 { crypt::VP8 } else { crypt::H264 }, &f) else { continue };
            let key = if vp8 { f.first().is_some_and(|b| b & 1 == 0) } else { nals(&f).any(|n| matches!(n[0] & 31, 5 | 7)) };
            if wait && !key { continue; }
            if key {
                // Another size (or kind): another decoder, as its pictures are
                // told apart by how long they are.
                let is = if vp8 { Like::vp8(&f) } else { nals(&f).find(|n| n[0] & 31 == 7).and_then(Like::h264) };
                if let Some(l) = is { if like != Some(l) { *show.size.lock().unwrap() = (l.w, l.h); like = is; dec = None; } }
                let Some(l) = like else { continue };
                if dec.as_ref().is_none_or(|d| d.dead.load(Relaxed)) {
                    if began.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) { wait = true; continue; }
                    began = Some(Instant::now());
                    match Decoder::start(l, of.clone(), show.clone(), wake.clone()) {
                        Ok(d) => { show.bad.lock().unwrap().clear(); dec = Some(d); }
                        Err(e) => { log!("video: {e}"); *show.bad.lock().unwrap() = e; wake(); }
                    }
                }
                wait = dec.is_none();
            }
            if let Some(d) = &mut dec { if !d.give(&f, cap) { (dec, wait) = (None, true); continue; } if !seen { seen = true; log!("video: {}'s {what} is {}×{}", of.0, like.unwrap().w, like.unwrap().h); } }
        }
    }
}

/// The pieces of an H.264 frame (what's after each 00 00 01).
fn nals(f: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let s = (at..f.len().saturating_sub(3)).find(|i| f[*i..*i + 3] == [0, 0, 1])? + 3;
        // (Where it ends doesn't matter for the first byte, nor for reading the header.)
        at = s;
        Some(&f[s..])
    })
}

/// A stream's size and colours.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Like { pub w: usize, pub h: usize, vp8: bool, /** 0–255 rather than 16–235; BT.709 rather than 601. */ full: bool, hd: bool }
impl Like {
    fn vp8(f: &[u8]) -> Option<Like> {
        let n = |i: usize| Some((u16::from_le_bytes([*f.get(i)?, *f.get(i + 1)?]) & 0x3fff) as usize);
        let (w, h) = (n(6)?, n(8)?);
        (f[3..6] == [0x9d, 1, 0x2a] && w > 0 && h > 0).then_some(Like { w, h, vp8: true, full: false, hd: false })
    }
    /// From a sequence parameter set.
    fn h264(n: &[u8]) -> Option<Like> {
        // (A 03 after two zeros is only there so it can't look like a start.)
        let mut b = vec![];
        for (i, x) in n.iter().enumerate().take(512) { if !(*x == 3 && i >= 2 && n[i - 2..i] == [0, 0]) { b.push(*x); } }
        let mut r = Bits { b: &b, at: 8 };
        let profile = r.n(8)?;
        r.n(16)?; // constraints, level
        r.ue()?;
        let mut chroma = 1;
        if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
            chroma = r.ue()?;
            if chroma == 3 { r.n(1)?; }
            r.ue()?; r.ue()?; r.n(1)?;
            if r.n(1)? == 1 { for i in 0..if chroma == 3 { 12 } else { 8 } { if r.n(1)? == 1 {
                let (mut last, mut next) = (8i64, 8i64);
                for _ in 0..if i < 6 { 16 } else { 64 } { if next != 0 { next = (last + r.se()? + 256) % 256; } if next != 0 { last = next; } }
            } } }
        }
        r.ue()?;
        match r.ue()? { 0 => { r.ue()?; } 1 => { r.n(1)?; r.se()?; r.se()?; for _ in 0..r.ue()?.min(255) { r.se()?; } } _ => {} }
        r.ue()?; r.n(1)?;
        let (w, h) = ((r.ue()? + 1) * 16, r.ue()? + 1);
        let frames = r.n(1)?;
        if frames == 0 { r.n(1)?; }
        r.n(1)?;
        let h = h * 16 * (2 - frames);
        let mut cut = [0u64; 4];
        if r.n(1)? == 1 { for c in &mut cut { *c = r.ue()?; } }
        let (cx, cy) = (if matches!(chroma, 1 | 2) { 2 } else { 1 }, (if chroma == 1 { 2 } else { 1 }) * (2 - frames));
        let (w, h) = (w.checked_sub((cut[0].checked_add(cut[1])?).checked_mul(cx)?)? as usize, h.checked_sub((cut[2].checked_add(cut[3])?).checked_mul(cy)?)? as usize);
        if w == 0 || h == 0 || w > 8192 || h > 8192 { return None; }
        // Its colours, if it says.
        let (mut full, mut matrix) = (false, 2);
        if r.n(1) == Some(1) { let _ = (|| {
            if r.n(1)? == 1 && r.n(8)? == 255 { r.n(32)?; }
            if r.n(1)? == 1 { r.n(1)?; }
            if r.n(1)? == 1 { r.n(3)?; full = r.n(1)? == 1; if r.n(1)? == 1 { r.n(16)?; matrix = r.n(8)?; } }
            Some(())
        })(); }
        Some(Like { w, h, vp8: false, full, hd: match matrix { 1 => true, 5 | 6 | 7 => false, _ => h >= 720 } })
    }
}
struct Bits<'a> { b: &'a [u8], at: usize }
impl Bits<'_> {
    fn n(&mut self, k: usize) -> Option<u64> { let mut v = 0; for _ in 0..k { v = v << 1 | (*self.b.get(self.at / 8)? >> (7 - self.at % 8) & 1) as u64; self.at += 1; } Some(v) }
    fn ue(&mut self) -> Option<u64> { let mut z = 0; while self.n(1)? == 0 { z += 1; if z > 32 { return None; } } Some((1 << z) - 1 + self.n(z)?) }
    fn se(&mut self) -> Option<i64> { let v = self.ue()? as i64; Some(if v % 2 == 1 { (v + 1) / 2 } else { -v / 2 }) }
}

// ── Decoding ─────────────────────────────────────────────────────────────────

/// Pictures that have come out and wait for their moment.
#[derive(Default)]
struct Waiting { q: VecDeque<(Vec<u8>, Option<f64>)>, gone: bool, /** Buffers to use again. */ old: Vec<Vec<u8>> }
struct Decoder { kid: Child, to: Option<ChildStdin>, caps: Arc<Mutex<VecDeque<Option<f64>>>>, n: u64, dead: Arc<AtomicBool>, wait: Arc<(Mutex<Waiting>, Condvar)> }

/// At most this many wait: more, and the oldest is shown early.
const WAITING: usize = 14;

/// Room for more of a picture at a time between FFmpeg and here: far fewer
/// turns each for the two of them (64 KB is usual, and a picture's 3 MB).
#[cfg(not(target_os = "linux"))]
pub fn roomy<T>(_: &T) {}
#[cfg(target_os = "linux")]
pub fn roomy(p: &impl std::os::fd::AsRawFd) {
    unsafe extern "C" { fn fcntl(fd: i32, cmd: i32, ...) -> i32; }
    const F_SETPIPE_SZ: i32 = 1031;
    unsafe { fcntl(p.as_raw_fd(), F_SETPIPE_SZ, 1 << 20); }
}

impl Decoder {
    fn start(l: Like, of: Of, show: Arc<Show>, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Decoder, String> {
        let f = ffmpeg().ok_or("Showing it needs FFmpeg, and there's none that works on this computer")?;
        // One thread on the way out as well: with more, the last picture's held back.
        let mut kid = quiet(&mut Command::new(f)).args(["-hide_banner", "-nostdin", "-loglevel", "error", "-probesize", "32", "-analyzeduration", "0", "-flags", "low_delay", "-threads", "1", "-f", "ivf", "-i", "pipe:0",
            "-an", "-fps_mode", "passthrough", "-pix_fmt", if l.full { "yuvj420p" } else { "yuv420p" }, "-strict", "unofficial", "-threads", "1", "-flush_packets", "1", "-f", "rawvideo", "pipe:1"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("FFmpeg didn't start: {e}"))?;
        let (mut to, mut from, mut err) = (kid.stdin.take().unwrap(), kid.stdout.take().unwrap(), kid.stderr.take().unwrap());
        roomy(&from);
        let mut h = Vec::with_capacity(32);
        h.extend(b"DKIF\0\0\x20\0");
        h.extend(if l.vp8 { b"VP80" } else { b"H264" });
        h.extend([(l.w as u16).to_le_bytes(), (l.h as u16).to_le_bytes()].concat());
        h.extend([1000u32, 1, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
        to.write_all(&h).map_err(|e| e.to_string())?;
        let d = Decoder { kid, to: Some(to), caps: Default::default(), n: 0, dead: Default::default(), wait: Default::default() };
        let (caps, dead, wait, who) = (d.caps.clone(), d.dead.clone(), d.wait.clone(), of.0.clone());
        let size = l.w * l.h + 2 * l.w.div_ceil(2) * l.h.div_ceil(2);
        std::thread::spawn(move || {
            let (mut lags, mut since) = (vec![], Instant::now());
            loop {
                let b = wait.0.lock().unwrap().old.pop();
                let mut b = b.unwrap_or_else(|| vec![0u8; size]);
                if from.read_exact(&mut b).is_err() { break; }
                let cap = caps.lock().unwrap().pop_front().flatten();
                if let Some(c) = cap {
                    lags.push(now_ms() - c);
                    // Most of them are ready by this long after; said once a second.
                    if since.elapsed() > Duration::from_secs(1) || !SEEN.read().unwrap().contains_key(&who) { lags.sort_by(f64::total_cmp); let v = lags[(lags.len() * 4 / 5).min(lags.len() - 1)]; SEEN.write().unwrap().insert(who.clone(), (v, Instant::now())); lags.clear(); since = Instant::now(); }
                }
                let (w, c) = &*wait;
                w.lock().unwrap().q.push_back((b, cap));
                c.notify_one();
            }
            dead.store(true, Relaxed);
        });
        std::thread::spawn(move || { let mut s = vec![]; let _ = err.by_ref().take(4096).read_to_end(&mut s); let _ = std::io::copy(&mut err, &mut std::io::sink()); let s = String::from_utf8_lossy(&s); if let Some(l) = s.lines().last() { log!("video: FFmpeg: {l}"); } });
        let wait = d.wait.clone();
        std::thread::spawn(move || present(l, of, show, wake, wait));
        Ok(d)
    }
    fn give(&mut self, f: &[u8], cap: Option<f64>) -> bool {
        self.caps.lock().unwrap().push_back(cap);
        // (A second apart, whatever it really is: closer than the rate FFmpeg
        // takes it to be, and it'd drop some for being at the same time.)
        self.n += 1000;
        let h = [&(f.len() as u32).to_le_bytes()[..], &self.n.to_le_bytes()].concat();
        let Some(to) = &mut self.to else { return false };
        to.write_all(&h).and_then(|_| to.write_all(f)).is_ok()
    }
}
impl Drop for Decoder {
    fn drop(&mut self) { self.to = None; let _ = self.kid.kill(); let _ = self.kid.wait(); self.wait.0.lock().unwrap().gone = true; self.wait.1.notify_all(); }
}

/// Between pictures of one that's not looked at closely: 30 a second.
const EASY: Duration = Duration::from_millis(33);

/// Shows each picture when it's due: a screen's when its sound gets there,
/// anything else at once.
fn present(l: Like, of: Of, show: Arc<Show>, wake: Arc<dyn Fn() + Send + Sync>, wait: Arc<(Mutex<Waiting>, Condvar)>) {
    let (mut last, mut made, mut tools, mut when) = (None::<Vec<u8>>, 0, Scaler::default(), None::<Instant>);
    let (w, c) = &*wait;
    let mut g = w.lock().unwrap();
    loop {
        if g.gone { return; }
        let lag = if of.1 { recent(&HEARD, &of.0, 1) } else { None };
        let due = |cap: &Option<f64>| match (cap, lag) { (Some(c), Some(l)) => c + l - now_ms(), _ => 0.0 };
        // The newest that's due; any before it have missed their moment.
        let mut best = None;
        while g.q.front().is_some_and(|f| due(&f.1) <= 1.0) || g.q.len() > WAITING { if let Some((b, _)) = std::mem::replace(&mut best, g.q.pop_front()) { g.old.push(b); } }
        let mut next = g.q.front().map_or(150.0, |f| due(&f.1).clamp(1.0, 150.0));
        let want = show.want.load(Relaxed);
        if let Some(b) = best { if let Some(o) = last.replace(b.0) { g.old.push(o); } made = 0; }
        let rest = when.filter(|_| show.easy.load(Relaxed)).map_or(0.0, |t| EASY.saturating_sub(t.elapsed()).as_secs_f64() * 1000.0);
        if rest > 0.0 { next = next.min(rest); } else if want != 0 && made != want { if let Some(b) = &last {
            (made, when) = (want, Some(Instant::now()));
            drop(g);
            let mut p = tools.make(b, l, (want >> 32) as usize, (want & 0xffff_ffff) as usize);
            if show.mirror.load(Relaxed) { for r in p.px.chunks_exact_mut(p.w) { r.reverse(); } }
            show.shown.fetch_add(1, Relaxed);
            *show.pic.lock().unwrap() = Some(p);
            wake();
            g = w.lock().unwrap();
            continue;
        } }
        g = c.wait_timeout(g, Duration::from_micros((next * 1000.0) as u64)).unwrap().0;
    }
}

/// Resizes each plane of a picture, then makes pixels of them.
#[derive(Default)]
struct Scaler { r: fast_image_resize::Resizer, p: [Vec<u8>; 3], uv: (Vec<u8>, Vec<u8>) }
impl Scaler {
    /// The biggest that fits in `mw`×`mh`.
    fn make(&mut self, b: &[u8], l: Like, mw: usize, mh: usize) -> Pic {
        let k = (mw as f64 / l.w as f64).min(mh as f64 / l.h as f64);
        let (w, h) = (((l.w as f64 * k).round() as usize).clamp(1, mw.max(1)), ((l.h as f64 * k).round() as usize).clamp(1, mh.max(1)));
        let (cw, ch) = (l.w.div_ceil(2), l.h.div_ceil(2));
        let (y, c) = b.split_at(l.w * l.h);
        let (u, v) = c.split_at(cw * ch);
        self.fit([y, u, v], l, w, h)
    }
    /// The same from one whose colours are in pairs, as they're captured.
    fn nv12(&mut self, f: &[u8], sw: usize, sh: usize, mw: usize, mh: usize) -> Pic {
        let k = (mw as f64 / sw as f64).min(mh as f64 / sh as f64);
        let (w, h) = (((sw as f64 * k).round() as usize).clamp(1, mw.max(1)), ((sh as f64 * k).round() as usize).clamp(1, mh.max(1)));
        let (y, c) = f.split_at(sw * sh);
        let (mut u, mut v) = std::mem::take(&mut self.uv);
        u.clear();
        v.clear();
        u.extend(c.chunks_exact(2).map(|p| p[0]));
        v.extend(c.chunks_exact(2).map(|p| p[1]));
        let p = self.fit([y, &u, &v], Like { w: sw, h: sh, vp8: false, full: false, hd: false }, w, h);
        self.uv = (u, v);
        p
    }
    fn fit(&mut self, [y, u, v]: [&[u8]; 3], l: Like, w: usize, h: usize) -> Pic {
        use fast_image_resize::{images::{Image, ImageRef}, FilterType, PixelType, ResizeAlg, ResizeOptions};
        let (cw, ch) = (l.w.div_ceil(2), l.h.div_ceil(2));
        let o = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
        for (i, (src, (sw, sh), (dw, dh))) in [(y, (l.w, l.h), (w, h)), (u, (cw, ch), (w.div_ceil(2), h.div_ceil(2))), (v, (cw, ch), (w.div_ceil(2), h.div_ceil(2)))].into_iter().enumerate() {
            let p = &mut self.p[i];
            p.resize(dw * dh, 0);
            if (sw, sh) == (dw, dh) { p.copy_from_slice(src); continue; }
            if let (Ok(s), Ok(mut d)) = (ImageRef::new(sw as u32, sh as u32, src, PixelType::U8), Image::from_slice_u8(dw as u32, dh as u32, p, PixelType::U8)) { let _ = self.r.resize(&s, &mut d, &o); }
        }
        Pic { px: pixels(&self.p, w, h, l.full, l.hd), w, h }
    }
}
fn pixels(p: &[Vec<u8>; 3], w: usize, h: usize, full: bool, hd: bool) -> Vec<u32> {
    // How much of each colour difference goes in each colour, in 1/8192.
    let (ky, y0, s) = if full { (1.0, 0, 1.0) } else { (255.0 / 219.0, 16, 255.0 / 224.0) };
    let (rv, gu, gv, bu) = if hd { (1.5748, 0.1873, 0.4681, 1.8556) } else { (1.402, 0.344136, 0.714136, 1.772) };
    let f = |v: f64| (v * 8192.0).round() as i32;
    let (ky, rv, gu, gv, bu) = (f(ky), f(rv * s), f(gu * s), f(gv * s), f(bu * s));
    let cw = w.div_ceil(2);
    let mut out = Vec::with_capacity(w * h);
    let (mut u, mut v) = (vec![0i32; w + 1], vec![0i32; w + 1]);
    for y in 0..h {
        if y % 2 == 0 {
            let at = y / 2 * cw;
            for (o, i) in [(&mut u, 1), (&mut v, 2)] { for (o, c) in o.chunks_exact_mut(2).zip(&p[i][at..at + cw]) { let c = *c as i32 - 128; o[0] = c; o[1] = c; } }
            if w % 2 == 1 { (u[w - 1], v[w - 1]) = (p[1][at + cw - 1] as i32 - 128, p[2][at + cw - 1] as i32 - 128); }
        }
        let row = &p[0][y * w..(y + 1) * w];
        out.extend(row.iter().zip(&u[..w]).zip(&v[..w]).map(|((y, u), v)| {
            let y = (*y as i32 - y0) * ky + 4096;
            let c = |v: i32| (v >> 13).clamp(0, 255) as u32;
            0xff000000 | c(y + v * rv) << 16 | c(y - u * gu - v * gv) << 8 | c(y + u * bu)
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    /// Hidden and shown again, it's still the one the stream fills.
    #[test]
    fn looked_at_again() {
        let of: Of = ("again".into(), true);
        let stream = show(&of);
        stream.room(10, 10);
        *stream.pic.lock().unwrap() = Some(Pic { px: vec![0], w: 1, h: 1 });
        forget(&of);
        assert!(stream.want.load(Relaxed) == 0 && show(&of).take().is_none());
        show(&of).room(20, 10);
        assert_eq!(stream.want.load(Relaxed), 20 << 32 | 10);
        drop(stream);
        forget(&of);
        assert!(!all().iter().any(|(o, _)| *o == of));
    }
    use super::*;
    #[test]
    fn sizes() {
        // x264's: 1920×1080, baseline; 642×362, high, full range and BT.709.
        let a = crate::util::unhex("6742c02ada01e0089f970110000003001000000788f1832a").unwrap();
        let b = crate::util::unhex("6764001eacd940a42fe224c05b808080a0000003002000000641e2c5b2c0").unwrap();
        assert_eq!(Like::h264(&b), Some(Like { w: 642, h: 362, vp8: false, full: true, hd: true }));
        assert_eq!(Like::h264(&a), Some(Like { w: 1920, h: 1080, vp8: false, full: false, hd: true }));
        assert!(Like::h264(&a[..6]).is_none() && Like::h264(&[0x67]).is_none());
        assert_eq!(Like::vp8(&[0x10, 0, 0, 0x9d, 1, 0x2a, 0x80, 2, 0xe0, 1]), Some(Like { w: 640, h: 480, vp8: true, full: false, hd: false }));
        assert!(Like::vp8(&[0; 5]).is_none());
        assert_eq!(nals(&[0, 0, 0, 1, 0x67, 9, 0, 0, 1, 0x65, 8, 8]).map(|n| n[0] & 31).collect::<Vec<_>>(), [7, 5]);
    }
    /// The picture itself comes out the same as one that's been through the decoder's form of it.
    #[test]
    fn fresh() {
        let (w, h) = (64, 36);
        let y: Vec<u8> = (0..w * h).map(|i| (16 + i % w * 3) as u8).collect();
        let (u, v) = (vec![90u8; w * h / 4], vec![200u8; w * h / 4]);
        let nv = [y.clone(), u.iter().zip(&v).flat_map(|(a, b)| [*a, *b]).collect()].concat();
        let l = Like { w, h, vp8: false, full: false, hd: false };
        for (mw, mh) in [(64, 36), (32, 40), (200, 100)] {
            let (a, b) = (Scaler::default().nv12(&nv, w, h, mw, mh), Scaler::default().make(&[y.clone(), u.clone(), v.clone()].concat(), l, mw, mh));
            assert!((a.w, a.h) == (b.w, b.h) && a.px == b.px && a.w <= mw && a.h <= mh);
        }
        let own = Own::new("fresh", true, Arc::new(|| {}));
        let s = show(&("fresh".into(), true));
        let f = Arc::new(own.fresh(Arc::new(|| {})));
        s.room(32, 18);
        f.give(&nv, w, h);
        let t = Instant::now();
        let p = loop { if let Some(p) = s.take() { break p; } assert!(t.elapsed() < Duration::from_secs(2)); std::thread::sleep(Duration::from_millis(2)); };
        assert_eq!((p.w, p.h, s.fresh.load(Relaxed)), (32, 18, 1));
        // Hidden, then shown again on a screen that hasn't changed.
        s.room(0, 0);
        f.give(&nv, w, h);
        s.room(16, 9);
        f.still(&nv, w, h);
        let t = Instant::now();
        while s.take().is_none_or(|p| p.w != 16) { assert!(t.elapsed() < Duration::from_secs(2)); std::thread::sleep(Duration::from_millis(2)); }
        drop(f);
        let t = Instant::now();
        while s.fresh.load(Relaxed) != 0 { assert!(t.elapsed() < Duration::from_secs(1)); std::thread::sleep(Duration::from_millis(2)); } // (back to the decoder)
    }
    #[test]
    fn colours() {
        let one = |y, u, v, full, hd| { let p = pixels(&[vec![y; 15], vec![u; 6], vec![v; 6]], 5, 3, full, hd); assert!(p.len() == 15 && p.iter().all(|x| *x == p[0])); p[0] & 0xffffff };
        assert_eq!([one(16, 128, 128, false, true), one(235, 128, 128, false, true), one(0, 128, 128, true, false), one(255, 128, 128, true, true)], [0, 0xffffff, 0, 0xffffff]);
        let near = |a: u32, b: u32| (0..3).all(|i| ((a >> (8 * i) & 255) as i32 - (b >> (8 * i) & 255) as i32).abs() <= 2);
        assert!(near(one(63, 102, 240, false, true), 0xff0000) && near(one(81, 90, 240, false, false), 0xff0000), "red, in 709 and 601");
    }
    #[test]
    fn stamps() {
        let mut u = Unwrap::default();
        assert_eq!(u.ms(90000, 90000.0), 1000.0);
        let a = Unwrap::default().ms(u32::MAX as u64, 90000.0);
        let mut u = Unwrap::default(); u.ms(u32::MAX as u64, 90000.0);
        assert!((u.ms(89, 90000.0) - a - 1.0).abs() < 1e-6 && (u.ms(u32::MAX as u64, 90000.0) - a).abs() < 1e-6);
    }
}
