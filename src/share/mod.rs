//! Sharing your screen, or one window (the Go client's screen.go and what's
//! round it). What's captured, and how, depends on the system: linux.rs (X11,
//! or the desktop's own dialog on Wayland: portal.rs) and windows.rs. This is
//! the rest: FFmpeg encoding it, the clock that its pictures and sound share,
//! a smaller second version for whoever asks for less, its sound, and picking
//! it up again if a game takes the screen away.

mod echo;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod sys;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(windows)]
#[path = "windows.rs"]
mod sys;
#[cfg(not(any(windows, target_os = "linux")))]
#[path = "other.rs"]
mod sys;

pub use echo::played;
use crate::call::camera::{ask, called, encoder, encoding, Flv};
use crate::call::video::{now_ms, Own};
use crate::log;
use crate::util::{quiet, Res};
use std::collections::VecDeque;
use std::io::{BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Something that can be shared.
#[derive(Clone, Default)]
pub struct Source { /** The system's own name for it. */ pub id: String, pub window: bool, pub name: String, /** The program, or the screen's connector. */ pub app: String, pub w: usize, pub h: usize, pub main: bool, pub note: String, /** What it looks like: pixels, width, height. */ pub look: Option<(Vec<u32>, usize, usize)> }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Want { pub id: String, pub name: String, pub window: bool, /** The most lines (0: as many as it has). */ pub height: usize, pub fps: u32, pub encoder: String, pub sound: bool, /** Carry on after the connection's dropped. */ pub resume: bool }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Info { pub w: usize, pub h: usize, pub fps: u32, pub how: String }
#[derive(Clone, Debug, PartialEq)]
pub enum State { On(Info), /** Over, and why. */ Off(String), /** Its sound's on, or can't be; or was turned off. */ Sound(Result<bool, String>), /** "focused", "background" or "minimized". */ Window(&'static str), Notice(String) }

/// What goes before the encoder: FFmpeg's own capture, or pictures from here.
pub struct Input { args: Vec<String>, w: usize, h: usize, feed: Option<Feed> }
/// Writes pictures for as long as it's told to; an error ends the share.
type Feed = Box<dyn FnOnce(&mut dyn Write, &dyn Fn() -> bool) -> Res<()> + Send>;
/// Ways to capture on Windows, best first. (Elsewhere there's one.)
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way { /** Nothing drawn round it. */ Plain, /** Windows' newer capture, with its yellow border. */ Border, /** Copied a picture at a time: slow, but works anywhere. */ Copy }

/// Why nothing can be shared here.
pub fn unavailable() -> Option<String> {
    if crate::player::ffmpeg().is_none() { return Some("Sharing your screen needs FFmpeg, and there's none that works on this computer".into()); }
    sys::unavailable()
}
pub fn list() -> Res<Vec<Source>> { sys::list() }
/// Whether windows can be picked one by one here, and what "share sound" shares.
pub fn windows() -> bool { sys::windows() }
pub fn sound_note(window: bool) -> &'static str { sys::sound_note(window) }

/// What FFmpeg says it has, by the list it's asked for ("-filters", "-formats").
fn has(list: &'static str, name: &str) -> bool {
    static KNOWN: LazyLock<Mutex<std::collections::HashMap<&'static str, Arc<String>>>> = LazyLock::new(Default::default);
    let all = KNOWN.lock().unwrap().entry(list).or_insert_with(|| Arc::new(ask(&[list], 15).map(|r| r.1).unwrap_or_default())).clone();
    all.lines().any(|l| l.split_whitespace().take(3).any(|w| w.split(',').any(|w| w == name)))
}

/// Text and fine detail need more than a camera does.
fn bits(w: usize, h: usize, fps: u32) -> u32 {
    let b = match w * h { 0..=921_600 => 2_500_000.0, 0..=2_073_600 => 4_500_000.0, 0..=3_686_400 => 7_000_000.0, _ => 10_000_000.0 };
    (b * (fps as f64 / 30.0).clamp(0.5, 1.7)).min(12_000_000.0) as u32
}
/// The size to send: never bigger than it is, and even, as H.264 needs.
pub fn fit(w: usize, h: usize, height: usize) -> (usize, usize) {
    let (w, h) = if w == 0 || h == 0 { (1920, 1080) } else { (w, h) };
    let (w, h) = if height > 0 && height < h { (w * height / h, height) } else { (w, h) };
    ((w & !1).max(2), (h & !1).max(2))
}
/// For pictures made here: FFmpeg goes by when each arrives, so one that
/// would be late can be left out without the rest coming out behind.
/// They're NV12, what every encoder works in: 190 MB a second at 1080p60
/// rather than 500, and nothing left for FFmpeg to convert.
fn raw(w: usize, h: usize, fps: u32) -> Vec<String> { ["-f", "rawvideo", "-color_range", "tv", "-colorspace", "bt470bg", "-pixel_format", "nv12", "-video_size", &format!("{w}x{h}"), "-framerate", &fps.to_string(), "-use_wallclock_as_timestamps", "1", "-i", "pipe:0"].map(String::from).into() }

/// When each picture made here is due. One that's missed its turn is
/// dropped: sending it late would only put the rest further behind.
struct Pace { from: Instant, each: Duration, n: u32 }
impl Pace {
    fn new(fps: u32) -> Pace { Pace { from: Instant::now(), each: Duration::from_secs(1) / fps.max(1), n: 0 } }
    /// Waits for the next; false: it's been stopped.
    fn next(&mut self, on: &dyn Fn() -> bool) -> bool {
        let late = self.from.elapsed().saturating_sub(self.each * self.n);
        self.n += (late.as_nanos() / self.each.as_nanos()) as u32;
        let due = self.from + self.each * self.n;
        self.n += 1;
        if self.n > 1 << 20 { (self.from, self.n) = (due + self.each, 0); }
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        on()
    }
}
/// Passes pictures made here on to the smaller version as well, and to your preview.
#[derive(Default)]
pub struct Tee { users: AtomicUsize, last: Mutex<(u64, Vec<u8>)>, /** Your own preview. */ look: std::sync::OnceLock<Arc<crate::call::video::Fresh>> }
impl Tee {
    fn offer(&self, f: &[u8], w: usize, h: usize) { if let Some(l) = self.look.get() { l.give(f, w, h); } if self.users.load(Relaxed) == 0 { return; } let mut l = self.last.lock().unwrap(); l.0 += 1; l.1.clear(); l.1.extend_from_slice(f); }
    /// Nothing's changed since the last.
    fn still(&self, f: &[u8], w: usize, h: usize) { if let Some(l) = self.look.get() { l.still(f, w, h); } }
    fn feed(self: Arc<Tee>, size: usize, fps: u32) -> Feed {
        Box::new(move |out, on| {
            self.users.fetch_add(1, Relaxed);
            let (mut f, mut no, mut pace) = (vec![0u8; size], 0, Pace::new(fps));
            while pace.next(on) {
                { let l = self.last.lock().unwrap(); if l.0 != no && l.1.len() == size { f.copy_from_slice(&l.1); no = l.0; } }
                if no != 0 && out.write_all(&f).is_err() { break; }
            }
            self.users.fetch_sub(1, Relaxed);
            Ok(())
        })
    }
}

// ── When each picture's from (avsync.go) ─────────────────────────────────────

/// From being captured to getting here: not something that can be measured.
const PIPELINE: f64 = 45.0;
/// FFmpeg's own times have the spacing right; this puts them on the app's
/// clock, which the sound's on too, and again if they wander.
#[derive(Default)]
struct Clock { from: Option<(u32, f64)> }
impl Clock {
    fn at(&mut self, ts: u32, now: f64) -> f64 {
        let est = now - PIPELINE;
        if let Some((t, c)) = self.from { let at = c + ts as f64 - t as f64; if (-50.0..400.0).contains(&(est - at)) { return at; } }
        self.from = Some((ts, est));
        est
    }
}
/// Everything since the last keyframe. A still screen may make no new
/// pictures, so someone who needs one is sent these again.
#[derive(Default)]
struct Since { all: Vec<Vec<u8>>, bytes: usize, at: Option<Instant> }
impl Since {
    fn add(&mut self, f: &[u8], key: bool) {
        if key { self.all.clear(); self.bytes = 0; } else if self.all.is_empty() { return; }
        if self.all.len() >= 600 || self.bytes + f.len() > 24 << 20 { self.all.clear(); return; }
        self.bytes += f.len();
        self.all.push(f.to_vec());
        self.at = Some(Instant::now());
    }
}

// ── Running FFmpeg ───────────────────────────────────────────────────────────

/// Captures, encodes and hands over each picture until it's stopped (Ok) or
/// it ends by itself (why).
fn flow(input: Input, enc: &'static str, fps: u32, stop: &Arc<AtomicBool>, kid: &Arc<Mutex<Option<Child>>>, got: &mut dyn FnMut(u32, bool, Vec<u8>)) -> Res<()> {
    let f = crate::player::ffmpeg().ok_or("there's no FFmpeg")?;
    let mut how = encoding(enc, bits(input.w, input.h, fps), fps, true);
    // NVENC takes the screen's own colours, and changes them on the card.
    // (What's made here has been changed already.)
    let take = if input.feed.is_some() { Some("nv12") } else if enc == "h264_nvenc" { Some("bgra") } else { None };
    if let (Some(t), Some(i)) = (take, how.iter().position(|a| a == "-pix_fmt")) { how[i + 1] = t.into(); }
    let mut c = Command::new(f);
    c.args(["-hide_banner", "-loglevel", "error"]);
    if input.feed.is_none() { c.arg("-nostdin"); }
    // A device set up for capturing would be given to NVENC too, and on a
    // laptop that's the Intel chip's, which it can't use.
    if enc == "h264_nvenc" && input.args.iter().any(|a| a == "-init_hw_device") { c.args(["-init_hw_device", "cuda=enc"]); }
    c.args(&input.args).arg("-an").args(how).args(["-f", "flv", "-flvflags", "no_duration_filesize", "-flush_packets", "1", "pipe:1"]);
    c.stdin(if input.feed.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    quiet(&mut c);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000 | 0x8000); } // (a step above the usual: it's live)
    let (out, mut err, to) = {
        let mut g = kid.lock().unwrap();
        if stop.load(Relaxed) { return Ok(()); }
        let mut k = c.spawn().map_err(|e| format!("FFmpeg didn't start: {e}"))?;
        sys::boost(&k);
        let p = (k.stdout.take().unwrap(), k.stderr.take().unwrap(), k.stdin.take());
        *g = Some(k);
        p
    };
    let err = std::thread::spawn(move || { let mut b = vec![]; let _ = err.by_ref().take(8192).read_to_end(&mut b); let _ = std::io::copy(&mut err, &mut std::io::sink()); String::from_utf8_lossy(&b).into_owned() });
    let over = Arc::new(AtomicBool::new(false));
    let feeding = input.feed.zip(to).map(|(f, mut to)| { let (s, o) = (stop.clone(), over.clone()); crate::call::video::roomy(&to); std::thread::Builder::new().name("share-feed".into()).spawn(move || f(&mut to, &|| !s.load(Relaxed) && !o.load(Relaxed))).expect("no thread") });
    let late = Arc::new(AtomicBool::new(false));
    let first = Arc::new(AtomicBool::new(false));
    { let (first, late, over, kid) = (first.clone(), late.clone(), over.clone(), Arc::downgrade(kid)); std::thread::spawn(move || { for _ in 0..100 { std::thread::sleep(Duration::from_millis(100)); if over.load(Relaxed) { return; } } if !first.load(Relaxed) { if let Some(k) = kid.upgrade() { if let Some(k) = k.lock().unwrap().as_mut() { late.store(true, Relaxed); let _ = k.kill(); } } } }); }
    let mut r = Flv::new(BufReader::with_capacity(1 << 18, out));
    while let Some((ts, key, au)) = r.next() {
        if stop.load(Relaxed) { break; }
        first.store(true, Relaxed);
        got(ts, key, au);
    }
    over.store(true, Relaxed);
    if let Some(mut k) = kid.lock().unwrap().take() { let _ = k.kill(); let _ = k.wait(); }
    let fed = feeding.map(|f| f.join().unwrap_or(Ok(())));
    if stop.load(Relaxed) { return Ok(()); }
    let e = err.join().unwrap_or_default();
    if late.load(Relaxed) { return Err("it didn't start within 10 seconds".into()); }
    if let Some(Err(e)) = fed { return Err(e); }
    log!("screen: FFmpeg ended: {}", e.trim());
    Err(why(&e))
}
/// The first line that says what went wrong: what follows is only fallout.
fn why(e: &str) -> String {
    let low = e.to_lowercase();
    let has = |v: &[&str]| v.iter().any(|s| low.contains(s));
    if low.contains("887a0026") || low.contains("output parameters changed") { return LOST.into(); }
    if has(&["can't find window", "invalid window", "badwindow", "baddrawable", "window is closed", "window was closed", "item was closed"]) { return "the window was closed".into(); }
    let dull = |l: &str| { let l = l.to_lowercase(); ["nothing was written", "terminating thread", "task finished", "before eof", "error sending frames"].iter().any(|d| l.contains(d)) };
    let all: Vec<&str> = e.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let l = all.iter().find(|l| !dull(l)).or(all.first()).copied().unwrap_or("it stopped without saying why");
    let l = if l.starts_with('[') { l.split_once("] ").map_or(l, |p| p.1) } else { l };
    l.chars().take(200).collect()
}
const CLOSED: &str = "the window was closed";
/// A game went full screen, the resolution changed, Windows asked for a
/// password: the screen's taken away for a moment, and can be had again.
const LOST: &str = "the screen changed";

// ── A share ──────────────────────────────────────────────────────────────────

type Send_ = Arc<dyn Fn(usize, f64, &[u8]) + Send + Sync>;
type Tell = Arc<dyn Fn(State) + Send + Sync>;
/// Which line of the call's connection each goes on (rtc.rs).
const SCREEN: usize = 1;
const SOUND: usize = 2;
const LOW: usize = 3;

struct Running { w: usize, h: usize, way: Way, fed: bool, no: u64 }
struct Inner {
    w: Want, stop: Arc<AtomicBool>, kid: Arc<Mutex<Option<Child>>>, low_kid: Arc<Mutex<Option<Child>>>,
    /** What's being captured, once it is. */ now: Mutex<Option<Running>>, /** The smaller version that's wanted: lines, and pictures a second. */ low: Mutex<(usize, u32)>, sound: AtomicBool,
    since: [Mutex<Since>; 2], tee: Arc<Tee>, send: Send_, tell: Tell,
}
/// One that's going; over when dropped.
pub struct Share(Arc<Inner>, Option<std::thread::JoinHandle<()>>);
impl Share {
    pub fn start(w: Want, own: Own, wake: Arc<dyn Fn() + Send + Sync>, send: Send_, tell: Tell) -> Share {
        log!("screen: sharing {} at {}, {} a second", w.id, if w.height == 0 { "full size".into() } else { format!("{}p", w.height) }, w.fps);
        let sound = AtomicBool::new(w.sound);
        let i = Arc::new(Inner { w, stop: Default::default(), kid: Default::default(), low_kid: Default::default(), now: Default::default(), low: Default::default(), sound, since: Default::default(), tee: Default::default(), send, tell });
        let _ = i.tee.look.set(Arc::new(own.fresh(wake)));
        let [_, sound] = [("share-low", low as fn(Arc<Inner>)), ("share-sound", sound_and_window)].map(|(name, f)| { let i = i.clone(); std::thread::Builder::new().name(name.into()).spawn(move || f(i)).ok() });
        let j = i.clone();
        let _ = std::thread::Builder::new().name("share".into()).spawn(move || main(j, own));
        Share(i, sound)
    }
    /// The server's asked for a smaller one, at most this (0: no longer).
    pub fn smaller(&self, h: usize, fps: u32) { *self.0.low.lock().unwrap() = if h == 0 || fps == 0 { (0, 0) } else { (h, fps) }; }
    pub fn sound(&self, on: bool) { self.0.sound.store(on, Relaxed); }
    /// Someone needs a picture to start from.
    pub fn key(&self, low: bool) {
        let s = self.0.since[low as usize].lock().unwrap();
        if s.all.is_empty() || s.at.is_none_or(|t| t.elapsed() < Duration::from_millis(700)) { return; } // (one's coming)
        let from = now_ms() - PIPELINE;
        for (i, f) in s.all.iter().enumerate() { (self.0.send)(if low { LOW } else { SCREEN }, from + i as f64, f); }
    }
}
impl Drop for Share {
    fn drop(&mut self) {
        self.0.stop.store(true, Relaxed);
        for k in [&self.0.kid, &self.0.low_kid] { if let Some(mut k) = k.lock().unwrap().take() { let _ = k.kill(); let _ = k.wait(); } }
        // (There's one recording of the computer's sound: it's let go of before another share wants it.)
        let t = Instant::now();
        while self.1.as_ref().is_some_and(|s| !s.is_finished()) && t.elapsed() < Duration::from_secs(1) { std::thread::sleep(Duration::from_millis(5)); }
    }
}
impl Inner {
    fn over(&self) -> bool { self.stop.load(Relaxed) }
    /// Waits, unless it's stopped meanwhile.
    fn rest(&self, ms: u64) -> bool { let t = Instant::now(); while t.elapsed() < Duration::from_millis(ms) { if self.over() { return false; } std::thread::sleep(Duration::from_millis(20)); } !self.over() }
}

fn main(i: Arc<Inner>, mut own: Own) {
    let (mut ever, mut again, mut lost, mut used) = (false, VecDeque::<Instant>::new(), None::<Instant>, None::<Way>);
    loop {
        let e = match begin(&i, &mut own, &mut ever, &mut lost, &mut used) { Ok(()) => return, Err(e) => e };
        *i.now.lock().unwrap() = None;
        if i.over() { return; }
        // Straight after a game takes over, trying again can fail for a while.
        again.retain(|t| t.elapsed() < Duration::from_secs(60));
        // (X can't read a window that's minimised, and can trip over one changing size.)
        let window = ever && i.w.window && e != CLOSED;
        if window && sys::window(&i.w) == Some("minimized") {
            log!("screen: the window's minimised: waiting for it");
            while sys::window(&i.w) == Some("minimized") { if !i.rest(250) { return; } }
            if sys::closed(&i.w) { i.stop.store(true, Relaxed); return (i.tell)(State::Off(CLOSED.into())); }
            lost = None;
            continue;
        }
        if ever && lost.is_none() && (window || e.contains(LOST)) { lost = Some(Instant::now()); }
        if lost.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) && again.len() < 25 {
            again.push_back(Instant::now());
            log!("screen: {e}: starting it again");
            if !i.rest(if again.len() < 3 { 500 } else { 1500 }) { return; }
            continue;
        }
        i.stop.store(true, Relaxed);
        return (i.tell)(State::Off(e));
    }
}
/// Which ways to try: all of them to begin with, then only the one that
/// worked. As a game takes the whole screen, Windows won't have it duplicated
/// for a moment; its newer capture starts then as if nothing's wrong, but
/// stands still for as long as the game's in front, and never says so.
fn to_try(used: Option<Way>, all: Vec<Way>) -> Vec<Way> { used.map_or(all, |w| vec![w]) }
/// Captures it the best way that works, until it ends.
fn begin(i: &Arc<Inner>, own: &mut Own, ever: &mut bool, lost: &mut Option<Instant>, used: &mut Option<Way>) -> Res<()> {
    let w = &i.w;
    let enc = encoder(&w.encoder)?;
    let mut bad: Vec<String> = vec![];
    for way in to_try(*used, sys::ways(w)) {
        let input = match sys::input(w, w.height, w.fps, way, &i.tee, &i.stop) { Ok(v) => v, Err(e) => { log!("screen: {way:?}: {e}"); bad.push(e); continue; } };
        if i.over() { return Ok(()); }
        let (sw, sh, fed) = (input.w, input.h, input.feed.is_some());
        log!("screen: {way:?}, {sw}×{sh}, {enc}");
        let (mut clock, mut going) = (Clock::default(), false);
        let (mut n, mut bytes, mut since) = (0, 0, Instant::now());
        let r = flow(input, enc, w.fps, &i.stop, &i.kid, &mut |ts, key, au| {
            if !going {
                going = true;
                *lost = None;
                *used = Some(way);
                static NO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                *i.now.lock().unwrap() = Some(Running { w: sw, h: sh, way, fed, no: NO.fetch_add(1, Relaxed) });
                if !*ever { (i.tell)(State::On(Info { w: sw, h: sh, fps: w.fps, how: called(enc).into() })); if let Some(t) = sys::notice(way, &bad) { (i.tell)(State::Notice(t)); } }
                *ever = true;
            }
            (i.send)(SCREEN, clock.at(ts, now_ms()), &au);
            i.since[0].lock().unwrap().add(&au, key);
            n += 1;
            bytes += au.len();
            if since.elapsed() >= Duration::from_secs(1) {
                let s = since.elapsed().as_secs_f64();
                own.say(format!("{sw}×{sh} · {}\nsent {:.0} fps (up to {}) · {:.0} kbps", called(enc), n as f64 / s, w.fps, bytes as f64 * 8.0 / 1000.0 / s));
                (n, bytes, since) = (0, 0, Instant::now());
            }
            own.give(key, au);
        });
        let Err(e) = r else { return Ok(()) };
        if w.window && sys::closed(w) { return Err(CLOSED.into()); }
        if going { return Err(e); }
        log!("screen: {way:?} didn't work: {e}");
        bad.push(e);
    }
    Err(bad.join("; "))
}

/// Keeps a smaller version going for as long as anyone wants one.
fn low(i: Arc<Inner>) {
    let mut at: ((usize, u32), u64) = ((0, 0), 0);
    let mut going: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)> = None;
    let end = |g: &mut Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>| if let Some((s, t)) = g.take() { s.store(true, Relaxed); if let Some(k) = i.low_kid.lock().unwrap().as_mut() { let _ = k.kill(); } let _ = t.join(); };
    let mut tried = Instant::now();
    while i.rest(120) {
        // Over by itself (the screen was taken away just as it began, say): again.
        if going.as_ref().is_some_and(|g| g.1.is_finished()) && tried.elapsed() > Duration::from_secs(2) { at = ((0, 0), 0); }
        let want = *i.low.lock().unwrap();
        let main = i.now.lock().unwrap().as_ref().map(|r| (r.w, r.h, r.way, r.fed, r.no));
        let is = (want, main.map_or(0, |m| m.4));
        if is == at { continue; }
        at = is;
        end(&mut going);
        *i.since[1].lock().unwrap() = Since::default();
        let (Some((mw, mh, way, fed, _)), true) = (main, want.0 > 0) else { continue };
        let fps = want.1.min(i.w.fps);
        let (w, h) = fit(mw, mh, want.0);
        if w >= mw && h >= mh && fps >= i.w.fps { continue; } // (it's no bigger than that as it is)
        tried = Instant::now();
        let stop = Arc::new(AtomicBool::new(false));
        let (s, j) = (stop.clone(), i.clone());
        going = Some((stop, std::thread::spawn(move || {
            let go = || -> Res<()> {
                let enc = encoder(&j.w.encoder)?;
                let input = if fed { Input { args: [raw(mw, mh, fps), vec!["-vf".into(), format!("scale={w}:{h}:flags=bilinear")]].concat(), w, h, feed: Some(j.tee.clone().feed(mw * mh * 3 / 2, fps)) } } else { sys::input(&j.w, want.0, fps, way, &Default::default(), &s)? };
                log!("screen: a smaller version too, {}×{} at {fps}", input.w, input.h);
                let mut clock = Clock::default();
                flow(input, enc, fps, &s, &j.low_kid, &mut |ts, key, au| { (j.send)(LOW, clock.at(ts, now_ms()), &au); j.since[1].lock().unwrap().add(&au, key); })
            };
            if let Err(e) = go() { if !j.over() { log!("screen: the smaller version: {e}"); } }
        })));
    }
    end(&mut going);
}

/// The sound that goes with it, and whether a shared window's in front.
fn sound_and_window(i: Arc<Inner>) {
    use crate::call::codec::{Encoder, FRAME};
    while i.now.lock().unwrap().is_none() { if !i.rest(20) { return; } }
    let (mut window, mut looked) = ("", None::<Instant>);
    let mut on: Option<(echo::Remover, Encoder, Option<f64>)> = None; // (and when its next frame's from)
    while !i.over() {
        if looked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            looked = Some(Instant::now());
            let s = sys::window(&i.w).unwrap_or("focused");
            if s != window { window = s; (i.tell)(State::Window(s)); }
        }
        let want = i.sound.load(Relaxed);
        if want != on.is_some() {
            if want {
                match sys::sound_start(&i.w).and_then(|_| Encoder::stereo().ok_or("there's no Opus encoder".into())) {
                    Ok(e) => { on = Some((echo::Remover::new(), e, None)); log!("screen: sharing sound"); (i.tell)(State::Sound(Ok(true))); }
                    Err(e) => { i.sound.store(false, Relaxed); log!("screen: no sound: {e}"); (i.tell)(State::Sound(Err(e))); }
                }
            } else { sys::sound_stop(); on = None; (i.tell)(State::Sound(Ok(false))); }
        }
        let Some((echo, enc, next)) = &mut on else { std::thread::sleep(Duration::from_millis(50)); continue };
        std::thread::sleep(Duration::from_millis(10));
        let mut f = [0f32; FRAME * 2];
        // Far behind: on to now.
        while sys::sound_ready() > FRAME * 10 { sys::sound_read(&mut f); echo.skip(FRAME); }
        if sys::sound_ready() == 0 { echo.catch_up(); }
        while sys::sound_ready() >= FRAME {
            if sys::sound_read(&mut f) < FRAME { break; }
            // It ended as long ago as what's waiting behind it lasts.
            let est = now_ms() - 10.0 - sys::sound_ready() as f64 / 48.0 - 20.0;
            let at = match *next { Some(n) if (est - n).abs() <= 60.0 => n, _ => est };
            *next = Some(at + 20.0);
            echo.clean(&mut f);
            let pcm: Vec<i16> = f.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
            if let Some(p) = enc.encode(&pcm) { (i.send)(SOUND, at, &p); }
        }
    }
    if on.is_some() { sys::sound_stop(); }
}

/// The picker's been opened: what's shared next is chosen afresh.
pub fn choosing() { sys::choosing(); }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_and_times() {
        assert_eq!([fit(1920, 1080, 0), fit(1920, 1080, 720), fit(1921, 1081, 0), fit(800, 600, 1080), fit(0, 0, 480)], [(1920, 1080), (1280, 720), (1920, 1080), (800, 600), (852, 480)]);
        assert_eq!((bits(1920, 1080, 30), bits(1920, 1080, 60), bits(3840, 2160, 60), bits(1280, 720, 5)), (4_500_000, 7_650_000, 12_000_000, 1_250_000));
        let mut c = Clock::default();
        assert_eq!(c.at(100, 1000.0), 955.0);
        assert_eq!(c.at(133, 1060.0), 988.0, "FFmpeg's spacing, not when it got here");
        assert_eq!(c.at(166, 9000.0), 8955.0, "too far off: from here again");
        let mut s = Since::default();
        s.add(b"x", false);
        assert!(s.all.is_empty());
        for (f, k) in [(b"a", true), (b"b", false), (b"c", true), (b"d", false)] { s.add(f, k); }
        assert_eq!(s.all, [b"c", b"d"]);
    }
    #[test]
    fn reasons() {
        assert_eq!(why("[vf#0] Task finished with error code: -5\n[Parsed_ddagrab_0 @ 0x1] AcquireNextFrame failed: 887a0026\n"), LOST);
        assert_eq!(why("[out#0/flv @ 0x1] Nothing was written into output file\n[x11grab @ 0x2] Cannot open display :5, error 1.\n"), "Cannot open display :5, error 1.");
        assert_eq!(why(""), "it stopped without saying why");
    }
    #[test]
    fn same_way_again() {
        let all = || vec![Way::Plain, Way::Border, Way::Copy];
        assert_eq!(to_try(None, all()), all());
        assert_eq!(to_try(Some(Way::Plain), all()), [Way::Plain], "never on to one that stands still in a game");
        assert_eq!(why("[Parsed_ddagrab_0 @ 0x1] Output parameters changed!\n"), LOST);
    }
    #[test]
    fn paces() {
        let mut p = Pace::new(50);
        let t = Instant::now();
        for _ in 0..5 { assert!(p.next(&|| true)); }
        assert!((75..140).contains(&t.elapsed().as_millis()), "{:?}", t.elapsed());
        std::thread::sleep(Duration::from_millis(100)); // five missed
        let t = Instant::now();
        for _ in 0..3 { p.next(&|| true); }
        assert!((30..95).contains(&t.elapsed().as_millis()), "{:?}", t.elapsed());
        assert!(!p.next(&|| false));
    }
}
