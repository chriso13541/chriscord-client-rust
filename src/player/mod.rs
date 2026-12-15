//! Playing the videos and sound people send, in the app. The FFmpeg on this
//! computer does the decoding: one for whatever's playing, which reads the
//! file from here as it needs it (serve.rs) and gives back finished pictures
//! (at the size they're shown) and sound.
//!
//! The sound is the clock: each picture's shown when what's heard gets to
//! it. With no sound, or once it's over, it's the time of day. Pausing stops
//! FFmpeg altogether and only remembers where it was; skipping starts another.

pub mod serve;
mod tool;

use crate::call::codec::FRAME;
use crate::call::sound::{Stream, Use};
use crate::util::{quiet, Res};
use std::collections::VecDeque;
use std::io::Read;
use std::net::TcpListener;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
pub use tool::ffmpeg;

/// What's in a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info { pub secs: f64, /** The picture's size and how many a second; 0: there's none. */ pub w: usize, pub h: usize, pub fps: f64, pub sound: bool }

/// A picture: its pixels (as gfx::Image has them), and when it's shown.
pub struct Frame { pub px: Vec<u32>, pub at: f64 }

/// From what FFmpeg says about a file.
fn read_info(t: &str) -> Option<Info> {
    let mut i = Info::default();
    let mut any = false;
    for l in t.lines().map(str::trim).take_while(|l| !l.starts_with("Output #0")) {
        if let Some(d) = l.strip_prefix("Duration: ") { i.secs = d.split(',').next().unwrap_or("").split(':').filter_map(|x| x.parse::<f64>().ok()).fold(0.0, |a, x| a * 60.0 + x); }
        if let (Some((_, v)), true, false) = (l.split_once(": Video: "), i.w == 0, l.contains("attached pic")) {
            let Some((w, h)) = size_in(v) else { continue };
            let fps = v.split(", ").find_map(|f| f.trim().strip_suffix(" fps").or(f.trim().strip_suffix(" tbr"))?.parse::<f64>().ok()).unwrap_or(30.0);
            (i.w, i.h, i.fps, any) = (w, h, fps, true);
        }
        if l.contains(": Audio: ") && !l.contains("Audio: none") { (i.sound, any) = (true, true); }
    }
    any.then_some(i)
}
/// "…, yuv420p(tv), 1280x720 [SAR 1:1 …" → its size.
fn size_in(v: &str) -> Option<(usize, usize)> { v.split([',', ' ']).find_map(|x| { let (w, h) = x.split_once('x')?; Some((w.parse().ok()?, h.parse().ok()?)) }).filter(|s: &(usize, usize)| s.0 > 0 && s.1 > 0) }

fn start(args: &[String], err: bool) -> Res<Child> {
    let f = ffmpeg().ok_or("FFmpeg isn't installed")?;
    quiet(&mut Command::new(f)).env_remove("http_proxy").env_remove("HTTP_PROXY").args(["-hide_banner", "-nostdin"]).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(if err { Stdio::piped() } else { Stdio::null() }).spawn().map_err(|e| format!("FFmpeg didn't start: {e}"))
}
/// A file to read. Only as one of these: something that's really a playlist
/// could have FFmpeg fetch from anywhere, or read files here.
fn source(url: &str) -> Vec<String> {
    strs(&["-protocol_whitelist", "http,tcp", "-format_whitelist", "mov,matroska,webm,avi,mpegts,mpeg,flv,asf,ogg,wav,w64,aiff,mp3,aac,flac,ac3,eac3,dts,m4v,h264,hevc,ivf,obu,amr,caf", "-i", url])
}
fn strs(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
/// Bytes to pixels, made whole (opaque).
fn pixels(b: &[u8]) -> Vec<u32> { b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], 255])).collect() }
/// FFmpeg's own last word on what went wrong.
fn why(e: &str) -> String {
    let l = e.lines().map(str::trim).filter(|l| !l.is_empty()).next_back().unwrap_or("");
    if e.contains("Decoder not found") || e.contains("Decoder (codec") || e.contains("unknown codec") { "this FFmpeg can’t read its format".into() } else if e.contains("Invalid data found") { "it’s damaged, or isn’t a video".into() } else if e.contains("Server returned") || e.contains("HTTP error") || e.contains("Input/output error") { "it couldn’t be fetched".into() } else if l.is_empty() { "FFmpeg stopped".into() } else { l.rsplit(": ").next().unwrap_or(l).chars().take(120).collect() }
}

/// What a file holds, and one picture from `at` seconds in, no bigger than
/// `most`. Takes a moment.
pub fn look(url: &str, at: f64, most: (usize, usize)) -> Res<(Info, Option<(Vec<u32>, usize, usize)>)> {
    let go = |at: f64| -> Res<(Vec<u8>, String)> {
        let mut a = if at > 0.0 { strs(&["-ss", &format!("{at:.3}")]) } else { vec![] };
        a.extend(source(url));
        a.extend(strs(&["-map", "0:v:0", "-an", "-sn", "-frames:v", "1", "-vf", &format!("scale={}:{}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bilinear", most.0, most.1), "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"]));
        let mut k = start(&a, true)?;
        let mut e = k.stderr.take().unwrap();
        let t = std::thread::spawn(move || { let mut s = vec![]; let _ = e.by_ref().take(1 << 18).read_to_end(&mut s); String::from_utf8_lossy(&s).into_owned() });
        let mut b = vec![];
        let _ = k.stdout.take().unwrap().take(64 << 20).read_to_end(&mut b);
        let _ = k.wait();
        Ok((b, t.join().unwrap_or_default()))
    };
    let (mut b, mut t) = go(at)?;
    let i = read_info(&t).ok_or_else(|| why(&t))?;
    if i.w == 0 { return Ok((i, None)); }
    if b.is_empty() && at > 0.0 { (b, t) = go(0.0)?; } // shorter than that
    let size = t.split_once("Output #0").and_then(|o| o.1.lines().find_map(|l| size_in(l.split_once(": Video: ")?.1)));
    let pic = size.filter(|s| b.len() >= s.0 * s.1 * 4).map(|(w, h)| (pixels(&b[..w * h * 4]), w, h));
    if pic.is_none() && at == 0.0 { return Err(why(&t)); }
    Ok((i, pic))
}

/// Sound on its way to the speakers.
#[derive(Default)]
struct Heard { q: Mutex<Queue>, room: Condvar, /** From 0 to 1, as a float's bits. */ loud: AtomicU32 }
#[derive(Default)]
struct Queue { q: VecDeque<[i16; FRAME * 2]>, /** No more's coming. */ over: bool, /** How much has been handed over (s), and when the last of it was. */ played: f64, at: Option<Instant>, /** The pictures are ready too. */ go: bool, gone: bool, /** They've gone on without it, to here: any from before is too late. */ least: f64 }

/// How long sound takes to be heard once it's handed over, about.
const LATE: f64 = 0.05;
const STEP: f64 = FRAME as f64 / 48000.0;

struct Inner { kid: Mutex<Option<Child>>, stop: AtomicBool, sound: Option<Heard>, err: Mutex<String>, done: AtomicBool, /** Pictures that have come and not been taken. */ ahead: AtomicUsize }

/// Something playing, from `from` seconds on. Dropping it stops it.
pub struct Play { inner: Arc<Inner>, pics: Option<Receiver<Frame>>, next: Option<Frame>, from: f64, pub size: (usize, usize), /** The clock without sound: when it was at what. */ wall: Option<(Instant, f64)>, last: f64, most: usize, _out: Option<Stream> }

/// How to start one: what, from where, the pictures' size and how many a second at most, how loud, which speakers.
pub struct Want<'a> { pub url: &'a str, pub info: &'a Info, pub from: f64, pub size: (usize, usize), pub fps: f64, pub loud: f64, pub device: &'a str }

impl Play {
    pub fn start(w: Want, wake: impl Fn() + Send + 'static) -> Play {
        let pictures = w.info.w > 0;
        let inner = Arc::new(Inner { kid: Mutex::new(None), stop: AtomicBool::new(false), sound: w.info.sound.then(Heard::default), err: Mutex::default(), done: AtomicBool::new(false), ahead: AtomicUsize::new(0) });
        let (w_, h_) = w.size;
        // About a second and a half of them, but never much memory.
        let most = (48_000_000 / (w_ * h_ * 4).max(1)).clamp(4, 45);
        let (tx, rx) = sync_channel(most);
        let fps = rate(w.info.fps, w.fps);
        let mut args = strs(&["-loglevel", "error"]);
        if w.from > 0.0 { args.extend(strs(&["-ss", &format!("{:.3}", w.from)])); }
        args.extend(source(w.url));
        if pictures { args.extend(strs(&["-map", "0:v:0", "-an", "-sn", "-dn", "-vf", &format!("fps={}/{}:start_time=0,scale={w_}:{h_}:flags=bilinear", fps.0, fps.1), "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])); }
        let i = inner.clone();
        let (from, each) = (w.from, fps.1 as f64 / fps.0 as f64);
        let _ = std::thread::Builder::new().name("player".into()).spawn(move || {
            let r = (|| -> Res<()> {
                // Sound comes over a connection of its own: FFmpeg's second way out.
                let ears = if i.sound.is_some() { Some(TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?) } else { None };
                if let Some(l) = &ears { args.extend(strs(&["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "2", "-ar", "48000", "-af", "aresample=async=1:first_pts=0", "-c:a", "pcm_s16le", "-f", "s16le", &format!("tcp://{}", l.local_addr().map_err(|e| e.to_string())?)])); }
                let mut k = start(&args, true)?;
                let (pipe, mut e) = (k.stdout.take().unwrap(), k.stderr.take().unwrap());
                *i.kid.lock().unwrap() = Some(k);
                if i.stop.load(Relaxed) { i.kill(); return Ok(()); }
                let said = std::thread::spawn(move || { let mut s = vec![]; let _ = e.by_ref().take(1 << 16).read_to_end(&mut s); let _ = std::io::copy(&mut e, &mut std::io::sink()); String::from_utf8_lossy(&s).into_owned() });
                let hear = ears.map(|l| { let i = i.clone(); std::thread::spawn(move || listen(&i, l)) });
                let mut n = 0u64;
                if pictures { watch(pipe, w_ * h_ * 4, |px| { n += 1; i.ahead.fetch_add(1, Relaxed); let ok = tx.send(Frame { px, at: from + (n - 1) as f64 * each }).is_ok(); if n == 1 { i.ready(); wake(); } ok }); } else { i.ready(); }
                drop(tx);
                i.ready();
                let heard = hear.is_some_and(|h| h.join().unwrap_or(false));
                let e = said.join().unwrap_or_default();
                if n == 0 && !heard && !i.stop.load(Relaxed) { return Err(if e.trim().is_empty() { String::new() } else { why(&e) }); }
                Ok(())
            })();
            if let Err(e) = r { *i.err.lock().unwrap() = e; }
            i.ready();
            if let Some(h) = &i.sound { h.q.lock().unwrap().over = true; }
            i.done.store(true, Relaxed);
            if let Some(mut k) = i.kid.lock().unwrap().take() { let _ = k.wait(); }
            wake();
        });
        let out = inner.sound.is_some().then(|| { let i = inner.clone(); Stream::open(w.device, Use::Play(Box::new(move || i.sound.as_ref().unwrap().next()))) });
        let mut p = Play { inner, pics: pictures.then_some(rx), next: None, from: w.from, size: w.size, wall: None, last: w.from, most, _out: out };
        p.loud(w.loud);
        p
    }
    pub fn loud(&mut self, v: f64) { if let Some(h) = &self.inner.sound { h.loud.store((v as f32).to_bits(), Relaxed); } }

    /// Where it's got to, in seconds.
    pub fn at(&mut self) -> f64 {
        let mut t = None;
        // All the pictures there's room for are here and there's no sound to
        // go with them: it's ended early, or there's a hole in it. (FFmpeg
        // can't say so while it's waiting for us to take a picture.)
        let full = self.inner.ahead.load(Relaxed) >= self.most;
        if let Some(h) = &self.inner.sound {
            let mut q = h.q.lock().unwrap();
            let without = q.q.is_empty() && q.go && (full && q.at.is_none_or(|t| t.elapsed() > Duration::from_millis(200)) || self.wall.is_some());
            if without { q.least = self.last - self.from; }
            if !(q.over && q.q.is_empty()) && !without {
                // Between one piece of sound and the next, time goes on; but
                // not without any.
                t = Some(q.at.map_or(self.from, |at| self.from + (q.played - LATE).max(0.0) + if q.q.is_empty() { 0.0 } else { at.elapsed().as_secs_f64().min(0.06) }));
            }
        }
        let t = match t {
            Some(t) => { self.wall = None; t }
            // No sound (any more): the time since there was, or the first picture.
            None => { if self.next.is_none() && self.pics.is_some() { self.fill(); } let last = self.last; if self.wall.is_none() && self.pics.is_some() && self.next.is_none() && !self.inner.done.load(Relaxed) { last } else { let (s, a) = *self.wall.get_or_insert((Instant::now(), last)); a + s.elapsed().as_secs_f64() } }
        };
        self.last = self.last.max(t);
        self.last
    }
    fn fill(&mut self) {
        if self.next.is_none() { if let Some(r) = &self.pics { match r.try_recv() { Ok(f) => { self.inner.ahead.fetch_sub(1, Relaxed); self.next = Some(f); } Err(TryRecvError::Disconnected) => self.pics = None, Err(TryRecvError::Empty) => {} } } }
    }
    /// The newest picture that's due, if there's one to show.
    pub fn picture(&mut self) -> Option<Frame> {
        let now = self.at();
        let mut best = None;
        loop {
            self.fill();
            match &self.next { Some(f) if f.at <= now + 0.004 => best = self.next.take(), _ => return best }
        }
    }
    /// When the next picture's due (s from now); None if nothing's waiting.
    pub fn due(&mut self) -> Option<f64> { self.fill(); let t = self.next.as_ref()?.at; Some((t - self.at()).max(0.0)) }
    /// Nothing's come yet, or it's had to wait for more.
    pub fn waiting(&self) -> bool {
        let sound = self.inner.sound.as_ref().map(|h| { let q = h.q.lock().unwrap(); (q.q.is_empty() && !q.over, q.over && q.q.is_empty()) });
        !self.inner.done.load(Relaxed) && match sound { Some((dry, false)) => dry && self.wall.is_none(), _ => self.pics.is_some() && self.next.is_none() }
    }
    /// It's over: why, if it never began.
    pub fn over(&mut self) -> Option<Result<(), String>> {
        if !self.inner.done.load(Relaxed) { return None; }
        self.fill();
        if self.next.is_some() || self.pics.is_some() { return None; }
        if self.inner.sound.as_ref().is_some_and(|h| !h.q.lock().unwrap().q.is_empty()) { return None; }
        let e = self.inner.err.lock().unwrap().clone();
        Some(if e.is_empty() { Ok(()) } else { Err(e) })
    }
}
impl Drop for Play {
    fn drop(&mut self) {
        self.inner.kill();
        if let Some(h) = &self.inner.sound { h.q.lock().unwrap().gone = true; h.room.notify_all(); }
        // (Closing the speakers can take a moment; nobody has to wait for it.)
        if let Some(s) = self._out.take() { std::thread::spawn(move || drop(s)); }
    }
}

impl Inner {
    fn kill(&self) { self.stop.store(true, Relaxed); if let Some(k) = &mut *self.kid.lock().unwrap() { let _ = k.kill(); } }
    /// There's a picture to go with the sound, so it can begin.
    fn ready(&self) { if let Some(h) = &self.sound { h.q.lock().unwrap().go = true; } }
}
impl Heard {
    /// 20 ms of it for the speakers; silence if there's none.
    fn next(&self) -> [i16; FRAME * 2] {
        let mut q = self.q.lock().unwrap();
        while q.played + STEP < q.least && q.q.pop_front().is_some() { q.played += STEP; }
        let Some(mut f) = (if q.go { q.q.pop_front() } else { None }) else { return [0; FRAME * 2] };
        q.played += STEP;
        q.at = Some(Instant::now());
        drop(q);
        self.room.notify_all();
        let v = f32::from_bits(self.loud.load(Relaxed));
        if v != 1.0 { for s in &mut f { *s = (*s as f32 * v) as i16; } }
        f
    }
}

/// Takes the sound in as it comes, three seconds ahead at most; whether
/// there was any.
fn listen(i: &Inner, l: TcpListener) -> bool {
    let h = i.sound.as_ref().unwrap();
    let _ = l.set_nonblocking(true);
    let gone = || i.stop.load(Relaxed) || i.kid.lock().unwrap().as_mut().is_none_or(|k| !matches!(k.try_wait(), Ok(None)));
    let mut c = loop {
        match l.accept() { Ok((c, _)) => break c, Err(_) if gone() => { h.q.lock().unwrap().over = true; return false; } Err(_) => std::thread::sleep(Duration::from_millis(3)) }
    };
    let _ = c.set_nonblocking(false);
    let (mut b, mut any) = ([0u8; FRAME * 4], false);
    loop {
        // (The last piece may be a short one.)
        let mut n = 0;
        while n < b.len() { match c.read(&mut b[n..]) { Ok(0) | Err(_) => break, Ok(k) => n += k } }
        if n > 0 {
            b[n..].fill(0);
            let mut q = h.q.lock().unwrap();
            if q.q.len() >= 150 { q.go = true; } // (no picture yet, and there won't be till this is heard)
            while q.q.len() >= 150 && !q.gone { q = h.room.wait_timeout(q, Duration::from_millis(500)).unwrap().0; }
            if q.gone { return true; }
            q.q.push_back(std::array::from_fn(|i| i16::from_le_bytes([b[2 * i], b[2 * i + 1]])));
            any = true;
        }
        if n < b.len() { h.q.lock().unwrap().over = true; return any; }
    }
}
fn watch(mut p: ChildStdout, size: usize, mut got: impl FnMut(Vec<u32>) -> bool) {
    let mut b = vec![0u8; size];
    while p.read_exact(&mut b).is_ok() { if !got(pixels(&b)) { return; } }
}

/// How many pictures a second to ask for, as a fraction: what the file has,
/// exactly, if that's no more than `most`.
fn rate(fps: f64, most: f64) -> (u32, u32) {
    let f = if fps > 0.5 { fps } else { 30.0 };
    // 23.98, 29.97 and 59.94 are really 1000/1001 of a round number.
    let whole = (f * 1.001).round();
    let film = (f - whole / 1.001).abs() < 0.006 && (f - f.round()).abs() > 0.015;
    if f <= most + 0.01 { if film { (whole as u32 * 1000, 1001) } else { ((f * 100.0).round() as u32, 100) } }
    // Too many: every other one, or however few it takes.
    else { let n = (f / most - 0.01).ceil() as u32; let (a, b) = rate(f, f); (a, b * n) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_ffmpeg_says() {
        let t = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'http://x':\n  Duration: 00:01:02.50, start: 0.000000, bitrate: 1205 kb/s\n  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1280x720 [SAR 1:1 DAR 16:9], 1200 kb/s, 29.97 fps, 29.97 tbr, 30k tbn (default)\n  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp\nOutput #0, rawvideo, to 'pipe:1':\n  Stream #0:0(und): Video: rawvideo (BGRA / 0x41524742), bgra(pc, gbr/bt709/bt709, progressive), 480x270 [SAR 1:1 DAR 16:9], q=2-31, 124291 kb/s, 29.97 fps";
        assert_eq!(read_info(t), Some(Info { secs: 62.5, w: 1280, h: 720, fps: 29.97, sound: true }));
        let t = "Input #0, mp3, from 'x':\n  Duration: 00:03:00.00, start: 0.02\n  Stream #0:0: Audio: mp3, 44100 Hz, stereo\n  Stream #0:1: Video: mjpeg (Baseline), yuvj420p, 600x600, 90k tbr (attached pic)";
        assert_eq!(read_info(t), Some(Info { secs: 180.0, sound: true, ..Default::default() }));
        assert_eq!(read_info("x: Invalid data found when processing input"), None);
    }
    #[test]
    fn pictures_a_second() {
        assert_eq!([rate(23.98, 30.0), rate(29.97, 30.0), rate(25.0, 30.0), rate(30.0, 30.0), rate(0.0, 30.0)], [(24000, 1001), (30000, 1001), (2500, 100), (3000, 100), (3000, 100)]);
        assert_eq!([rate(60.0, 30.0), rate(59.94, 30.0), rate(144.0, 60.0), rate(50.0, 30.0)], [(6000, 200), (60000, 2002), (14400, 300), (5000, 200)]);
    }
}
