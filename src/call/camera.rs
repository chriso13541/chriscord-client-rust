//! Your camera (the Go client's capture.go): FFmpeg opens it, encodes it,
//! and writes FLV, which says where each picture ends and when it's from.
//! Each goes out sealed, and to a decoder of its own for you to see: that
//! way what you see is what the others do.
//!
//! Only sizes the camera says it has are ever asked for. FFmpeg can't be
//! asked for a keyframe part-way, so there's one every two seconds.

use super::video::Own;
use crate::log;
use crate::player::ffmpeg;
use crate::util::{quiet, Res};
use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

const WINDOWS: bool = cfg!(windows);

/// A size it has, its best rate at it, and in what format.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Mode { pub w: usize, pub h: usize, pub fps: u32, pub format: String }
/// What's chosen in settings ("" and 0: whatever's best).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Want { pub id: String, pub size: (usize, usize), pub fps: u32, pub encoder: String, /** A moment for it to be let go of first: it's only just been closed. */ pub again: bool }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Info { pub w: usize, pub h: usize, pub fps: u32, pub how: String }
#[derive(Clone, Debug, PartialEq)]
pub enum State { On(Info), /** Why, if it wasn't asked to. */ Off(String) }

// ── Which there are, and what they can do ────────────────────────────────────

/// What FFmpeg says, however it ends; it's given this long.
pub fn ask(args: &[&str], secs: u64) -> Option<(bool, String)> {
    let mut k = quiet(&mut Command::new(ffmpeg()?)).args(["-hide_banner", "-nostdin"]).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let read = |mut r: Box<dyn Read + Send>| std::thread::spawn(move || { let mut b = vec![]; let _ = r.read_to_end(&mut b); b });
    let (o, e) = (read(Box::new(k.stdout.take()?)), read(Box::new(k.stderr.take()?)));
    let t = Instant::now();
    let done = loop {
        if let Ok(Some(s)) = k.try_wait() { break Some(s); }
        if t.elapsed() > Duration::from_secs(secs) { let _ = k.kill(); let _ = k.wait(); break None; }
        std::thread::sleep(Duration::from_millis(15));
    };
    let s = String::from_utf8_lossy(&[o.join().ok()?, e.join().ok()?].concat()).into_owned();
    Some(match done { Some(d) if !d.success() && s.trim().is_empty() => (false, format!("{d}")), Some(d) => (d.success(), s), None => (false, "it didn't finish in time".into()) })
}

/// Cameras, as (id, name).
pub fn list() -> Vec<(String, String)> {
    if WINDOWS { return ask(&["-list_devices", "true", "-f", "dshow", "-i", "dummy"], 15).map(|r| windows_list(&r.1)).unwrap_or_default(); }
    let mut v: Vec<(String, String)> = std::fs::read_dir("/sys/class/video4linux").into_iter().flatten().flatten().filter_map(|e| {
        let read = |n: &str| std::fs::read_to_string(e.path().join(n)).unwrap_or_default().trim().to_string();
        // (Its other nodes, for its details, have a higher index.)
        if !matches!(read("index").as_str(), "" | "0") { return None; }
        let id = format!("/dev/{}", e.file_name().to_string_lossy());
        Some((id.clone(), Some(read("name")).filter(|n| !n.is_empty()).unwrap_or(id)))
    }).collect();
    v.sort_by_key(|c| (c.0.len(), c.0.clone()));
    v
}
fn quoted(l: &str) -> Option<&str> { l.split_once('"')?.1.rsplit_once('"').map(|p| p.0) }
/// Each is followed by its "alternative name", which tells two of the same apart.
fn windows_list(s: &str) -> Vec<(String, String)> {
    let (mut v, mut new): (Vec<(String, String)>, bool) = (vec![], false);
    for l in s.lines() {
        let Some(n) = quoted(l) else { continue };
        if l.contains("Alternative name") { if new { v.last_mut().unwrap().0 = n.into(); new = false; } }
        else { new = l.trim_end().ends_with("(video)"); if new { v.push((n.into(), n.into())); } }
    }
    v
}

static MODES: LazyLock<Mutex<HashMap<String, Vec<Mode>>>> = LazyLock::new(Default::default);
/// The sizes one has, biggest first; remembered unless `again`.
pub fn modes(id: &str, again: bool) -> Res<Vec<Mode>> {
    if let (Some(m), false) = (MODES.lock().unwrap().get(id), again) { return Ok(m.clone()); }
    let from = format!("video={id}");
    let args = if WINDOWS { ["-list_options", "true", "-f", "dshow", "-i", &from] } else { ["-f", "v4l2", "-list_formats", "all", "-i", id] };
    let s = ask(&args, 15).ok_or("Cameras need FFmpeg, and there's none that works on this computer")?.1;
    let v = best(if WINDOWS { windows_modes(&s) } else { linux_modes(&s) });
    if v.is_empty() { return Err(if s.to_lowercase().contains("could not find") || s.contains("No such file") { "That camera isn't connected any more" } else { "The camera didn't say which sizes it has" }.into()); }
    MODES.lock().unwrap().insert(id.into(), v.clone());
    Ok(v)
}
fn size(s: &str) -> Option<(usize, usize)> { let (w, h) = s.split_once('x')?; Some((w.parse().ok().filter(|n| *n > 0)?, h.parse().ok().filter(|n| *n > 0)?)) }
/// "Compressed:       mjpeg :          Motion-JPEG : 1280x720 640x480": no
/// rates, so 30 is assumed, but for big uncompressed ones, which USB is too
/// slow for.
fn linux_modes(s: &str) -> Vec<Mode> {
    s.lines().filter(|l| l.contains("Raw") || l.contains("Compressed")).filter_map(|l| {
        let l = &l[l.find("Raw").or(l.find("Compressed"))?..];
        let p: Vec<&str> = l.split(':').collect();
        let (format, sizes) = (p.get(1)?.trim().to_string(), p.last()?);
        Some(sizes.split_whitespace().filter_map(size).map(|(w, h)| Mode { w, h, fps: if format != "mjpeg" && w * h >= 1280 * 720 { 10 } else { 30 }, format: format.clone() }).collect::<Vec<_>>())
    }).flatten().collect()
}
/// "pixel_format=yuyv422  min s=640x480 fps=5 max s=640x480 fps=30"
fn windows_modes(s: &str) -> Vec<Mode> {
    s.lines().filter_map(|l| {
        let format = ["vcodec=", "pixel_format="].iter().find_map(|k| l.split_once(k)).and_then(|p| p.1.split_whitespace().next())?;
        let most = l.split_once(" max ")?.1;
        let of = |k: &str| most.split_whitespace().find_map(|t| t.strip_prefix(k));
        let ((w, h), fps) = (size(of("s=")?)?, of("fps=")?.parse::<f64>().ok().filter(|f| *f >= 1.0)?);
        Some(Mode { w, h, fps: fps.round() as u32, format: format.into() })
    }).collect()
}
/// One for each size: the fastest, and not JPEG if something else is as fast.
fn best(all: Vec<Mode>) -> Vec<Mode> {
    let mut v: Vec<Mode> = vec![];
    for m in all {
        match v.iter_mut().find(|b| (b.w, b.h) == (m.w, m.h)) {
            Some(b) => if m.fps > b.fps || m.fps == b.fps && b.format == "mjpeg" && m.format != "mjpeg" { *b = m; },
            None => v.push(m),
        }
    }
    v.sort_by_key(|m| std::cmp::Reverse((m.w * m.h, m.w)));
    v
}
/// The size chosen if it has it, or 720p, or its biggest up to 1080p; and the
/// rate (30, unless another's chosen that it can do).
pub fn choose(modes: &[Mode], size: (usize, usize), fps: u32) -> Option<(Mode, u32)> {
    let is = |w, h| modes.iter().find(|m| (m.w, m.h) == (w, h));
    let m = is(size.0, size.1).or(is(1280, 720)).or(modes.iter().filter(|m| m.h <= 1080).max_by_key(|m| m.w * m.h)).or(modes.first())?;
    let want = if fps == 0 { 30 } else { fps };
    Some((m.clone(), if want <= m.fps { want } else { m.fps.min(30) }))
}
/// The rates worth offering for one.
pub fn rates(most: u32) -> Vec<u32> { let mut v: Vec<u32> = [5, 10, 15, 24, 25, 30, 48, 50, 60].into_iter().filter(|f| *f < most).collect(); v.push(most); v }

// ── What encodes it ──────────────────────────────────────────────────────────

/// Why an encoder can't be used ("" if it can): tried once, all at the same
/// time if more than one's asked about.
fn works(enc: &'static str) -> String {
    static KNOWN: LazyLock<Mutex<HashMap<&'static str, Arc<OnceLock<String>>>>> = LazyLock::new(Default::default);
    let k = KNOWN.lock().unwrap().entry(enc).or_default().clone();
    k.get_or_init(|| {
        if !WINDOWS && enc == "h264_nvenc" && cfg!(target_os = "linux") && !std::path::Path::new("/proc/driver/nvidia").exists() { return "no NVIDIA card found".into(); }
        if !WINDOWS && matches!(enc, "h264_mf" | "h264_qsv") { return "only on Windows".into(); }
        static ALL: LazyLock<String> = LazyLock::new(|| ask(&["-encoders"], 15).map(|r| r.1).unwrap_or_default());
        if !ALL.contains(&format!(" {enc} ")) { return "this FFmpeg wasn't built with it".into(); }
        let how = encoding(enc, 1_000_000, 30, false);
        let mut a = vec!["-loglevel", "error", "-filter_complex", "color=c=black:s=640x360:r=30:d=1[v]", "-map", "[v]"];
        a.extend(how.iter().map(String::as_str));
        a.extend(["-f", "null", "-"]);
        match ask(&a, 20) {
            Some((true, _)) => String::new(),
            Some((_, e)) => {
                let low = e.to_lowercase();
                if low.contains("required nvenc api version") { "its driver is older than this FFmpeg needs; updating it fixes that".into() }
                else if low.contains("no capable devices") { "no card that can is free".into() }
                else if low.contains("openencodesessionex failed") || low.contains("out of memory") { "too many programs are using it: close OBS or ShadowPlay and try again".into() }
                else if low.contains("0xc0000005") { "it crashed inside the graphics driver; updating that often fixes it".into() }
                else { e.trim().lines().next().unwrap_or("no reason given").chars().take(160).collect() }
            }
            None => "there's no FFmpeg".into(),
        }
    }).clone()
}
fn try_all() { std::thread::scope(|s| for e in ["h264_nvenc", "h264_qsv", "h264_mf", "libx264"] { s.spawn(move || works(e)); }); }
/// Intel's own where there's an Intel chip, or else Windows' (AMD, mostly).
fn hardware() -> Result<&'static str, String> { if works("h264_qsv").is_empty() { return Ok("h264_qsv"); } let m = works("h264_mf"); if m.is_empty() { Ok("h264_mf") } else { Err(m) } }
fn nvenc() -> Result<&'static str, String> { let w = works("h264_nvenc"); if w.is_empty() { Ok("h264_nvenc") } else { Err(w) } }
pub fn encoder(choice: &str) -> Res<&'static str> {
    match choice {
        "nvenc" => nvenc().map_err(|e| format!("NVIDIA NVENC can't be used: {e}")),
        "hardware" => hardware().map_err(|e| format!("Hardware H.264 can't be used: {e}")),
        "software" => Ok("libx264"),
        _ => { if WINDOWS { try_all(); } Ok(nvenc().or_else(|_| hardware()).unwrap_or("libx264")) }
    }
}
pub fn called(enc: &str) -> &'static str { match enc { "h264_nvenc" => "H.264 on your NVIDIA card", "h264_qsv" => "H.264 on Intel Quick Sync", "h264_mf" => "H.264 on your graphics card", _ => "H.264 on the CPU" } }
/// For settings: (id, name, why not).
pub fn encoders() -> Vec<(&'static str, String, String)> {
    try_all();
    let mut v = vec![("auto", format!("Auto — {}", called(encoder("auto").unwrap_or("libx264"))), String::new())];
    if WINDOWS { let h = hardware(); v.push(("hardware", format!("Hardware H.264{}", match h { Ok("h264_qsv") => " (Intel Quick Sync)", Ok(_) => " (Media Foundation)", _ => "" }), h.err().unwrap_or_default())); }
    v.push(("nvenc", "NVIDIA NVENC".into(), works("h264_nvenc")));
    v.push(("software", "Software H.264 (CPU)".into(), works("libx264")));
    v
}
/// Roughly what a call needs at that size and rate.
fn bits(w: usize, h: usize, fps: u32) -> u32 {
    let b = match w * h { 0..=76_800 => 300_000.0, 0..=307_200 => 800_000.0, 0..=921_600 => 1_800_000.0, 0..=2_073_600 => 3_500_000.0, _ => 8_000_000.0 };
    (b * (fps as f64 / 30.0).clamp(0.5, 2.0)) as u32
}
/// Live: nothing held back, an even rate, and a keyframe every two seconds by
/// the clock (a still screen makes too few pictures to count them). As the Go
/// client's, where each of these was needed by something.
pub fn encoding(enc: &str, rate: u32, fps: u32, screen: bool) -> Vec<String> {
    let (b, half, gop) = (rate.to_string(), (rate / 2).to_string(), (fps * 2).to_string());
    let flow = ["-b:v", &b, "-maxrate", &b, "-bufsize", &half];
    let mut v: Vec<&str> = vec!["-c:v", enc];
    match enc {
        "h264_nvenc" => { v.extend(["-preset", "p2", "-tune", "ull", "-zerolatency", "1", "-delay", "0", "-rc", "cbr"]); v.extend(flow); v.extend(["-profile:v", "baseline", "-forced-idr", "1", "-pix_fmt", "nv12"]); }
        "h264_qsv" => { v.extend(["-preset", "veryfast", "-look_ahead", "0", "-async_depth", "1", "-low_delay_brc", "1"]); v.extend(flow); v.extend(["-profile:v", "baseline", "-forced_idr", "1", "-pix_fmt", "nv12"]); }
        // (low_delay: some hold several pictures back without it.)
        "h264_mf" => v.extend(["-hw_encoding", "1", "-flags", "+low_delay", "-scenario", if screen { "display_remoting" } else { "video_conference" }, "-rate_control", "cbr", "-b:v", &b, "-pix_fmt", "nv12"]),
        _ => { v.extend(["-preset", "veryfast", "-tune", "zerolatency", "-profile:v", "baseline"]); v.extend(flow); v.extend(["-forced-idr", "1", "-pix_fmt", "yuv420p"]); }
    }
    v.extend(["-g", &gop, "-bf", "0", "-force_key_frames", "expr:gte(t,n_forced*2)"]);
    v.into_iter().map(String::from).collect()
}

// ── Running it ───────────────────────────────────────────────────────────────

/// One that's on; off when dropped.
pub struct Camera { stop: Arc<AtomicBool>, kid: Arc<Mutex<Option<Child>>> }
impl Camera {
    /// `send` gets each picture and its time (ms), and `tell` how it goes;
    /// `own` shows it to you.
    pub fn start(w: Want, own: Own, send: Box<dyn Fn(f64, &[u8]) + Send>, tell: Box<dyn Fn(State) + Send>) -> Camera {
        let c = Camera { stop: Default::default(), kid: Default::default() };
        let (stop, kid) = (c.stop.clone(), c.kid.clone());
        let _ = std::thread::Builder::new().name("camera".into()).spawn(move || {
            let r = run(&w, own, &send, &tell, &stop, &kid);
            if let Some(mut k) = kid.lock().unwrap().take() { let _ = k.kill(); let _ = k.wait(); }
            if stop.load(Relaxed) { return; }
            let why = r.err().unwrap_or("The camera stopped".into());
            log!("camera: {why}");
            tell(State::Off(why));
        });
        c
    }
}
impl Drop for Camera { fn drop(&mut self) { self.stop.store(true, Relaxed); if let Some(mut k) = self.kid.lock().unwrap().take() { let _ = k.kill(); let _ = k.wait(); } } }

fn run(w: &Want, mut own: Own, send: &dyn Fn(f64, &[u8]), tell: &dyn Fn(State), stop: &AtomicBool, kid: &Arc<Mutex<Option<Child>>>) -> Res<()> {
    if w.again { std::thread::sleep(Duration::from_millis(300)); }
    let f = ffmpeg().ok_or("Cameras need FFmpeg, and there's none that works on this computer")?;
    let all = list();
    let cam = all.iter().find(|c| c.0 == w.id).or(all.first()).ok_or("No camera found")?;
    let (m, fps) = choose(&modes(&cam.0, false)?, w.size, w.fps).ok_or("Couldn't find a size this camera supports")?;
    let enc = encoder(&w.encoder)?;
    let mut c = Command::new(f);
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-fflags", "nobuffer"]).args(opening(&cam.0, &m));
    if fps < m.fps { c.args(["-vf", &format!("fps={fps}")]); }
    c.arg("-an").args(encoding(enc, bits(m.w, m.h, fps), fps, false)).args(["-f", "flv", "-flvflags", "no_duration_filesize", "-flush_packets", "1", "pipe:1"]);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    quiet(&mut c);
    // (A step above the usual: it's live, and a busy game shouldn't hold it up.)
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000 | 0x8000); }
    let (out, mut err) = {
        let mut g = kid.lock().unwrap();
        if stop.load(Relaxed) { return Ok(()); }
        let mut k = c.spawn().map_err(|e| format!("FFmpeg didn't start: {e}"))?;
        let p = (k.stdout.take().unwrap(), k.stderr.take().unwrap());
        *g = Some(k);
        p
    };
    log!("camera: {} at {}×{}, {fps} of its {} a second ({}), {enc}", cam.1, m.w, m.h, m.fps, m.format);
    let err = std::thread::spawn(move || { let mut b = vec![]; let _ = err.by_ref().take(8192).read_to_end(&mut b); let _ = std::io::copy(&mut err, &mut std::io::sink()); String::from_utf8_lossy(&b).into_owned() });
    // One that never gives a picture isn't going to.
    let (first, late) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    { let (first, late, kid) = (first.clone(), late.clone(), Arc::downgrade(kid)); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(10)); if !first.load(Relaxed) { if let Some(k) = kid.upgrade() { if let Some(k) = k.lock().unwrap().as_mut() { late.store(true, Relaxed); let _ = k.kill(); } } } }); }
    let mut r = Flv::new(BufReader::with_capacity(1 << 18, out));
    let mut t0 = None;
    let (mut n, mut bytes, mut since) = (0, 0, Instant::now());
    while let Some((ts, key, au)) = r.next() {
        if stop.load(Relaxed) { return Ok(()); }
        if !first.swap(true, Relaxed) { tell(State::On(Info { w: m.w, h: m.h, fps, how: called(enc).into() })); }
        // On the app's clock, so it doesn't go back when the camera's turned off and on.
        let t0 = *t0.get_or_insert_with(|| super::video::now_ms() - ts as f64);
        send(t0 + ts as f64, &au);
        n += 1;
        bytes += au.len();
        if since.elapsed() >= Duration::from_secs(1) {
            let s = since.elapsed().as_secs_f64();
            own.say(format!("{}×{} · {}\nsent {:.0} fps (of {fps}) · {:.0} kbps", m.w, m.h, called(enc), n as f64 / s, bytes as f64 * 8.0 / 1000.0 / s));
            (n, bytes, since) = (0, 0, Instant::now());
        }
        own.give(key, au);
    }
    if stop.load(Relaxed) { return Ok(()); }
    if let Some(k) = kid.lock().unwrap().as_mut() { let _ = k.kill(); }
    if late.load(Relaxed) { return Err("The camera didn't start within 10 seconds".into()); }
    Err(why(&err.join().unwrap_or_default()))
}
fn opening(id: &str, m: &Mode) -> Vec<String> {
    let mut v: Vec<String> = if WINDOWS { vec!["-f", "dshow", "-rtbufsize", "16M"] } else { vec!["-f", "v4l2"] }.into_iter().map(String::from).collect();
    v.extend(["-video_size".into(), format!("{}x{}", m.w, m.h), "-framerate".into(), m.fps.to_string()]);
    if !m.format.is_empty() { v.extend([if !WINDOWS { "-input_format" } else if matches!(m.format.as_str(), "mjpeg" | "h264") { "-vcodec" } else { "-pixel_format" }.into(), m.format.clone()]); }
    v.extend(["-i".into(), if WINDOWS { format!("video={id}") } else { id.into() }]);
    v
}
/// FFmpeg's complaint, in a sentence.
fn why(e: &str) -> String {
    let low = e.to_lowercase();
    let has = |v: &[&str]| v.iter().any(|s| low.contains(s));
    if has(&["could not run graph", "resource busy", "being used by another"]) { return "Your camera is busy: another app may be using it".into(); }
    if has(&["permission denied"]) { return "Your account isn't allowed to use the camera (on Linux, it may need to be in the “video” group)".into(); }
    if has(&["could not find video device", "no such file or directory", "no such device"]) { return "That camera isn't connected any more".into(); }
    if has(&["could not set video options", "invalid argument"]) { return "The camera refused that size: try Re-check in Settings › Voice & Video".into(); }
    match e.trim().lines().last() { Some(l) => format!("The camera stopped: {}", l.chars().take(160).collect::<String>()), None => "The camera stopped".into() }
}

/// The pictures in an FLV file, as they come: (ms, whether it's a keyframe,
/// its pieces, each after 00 00 00 01).
pub struct Flv<R> { r: R, head: Vec<u8>, len: usize, begun: bool }
impl<R: Read> Flv<R> {
    pub fn new(r: R) -> Flv<R> { Flv { r, head: vec![], len: 4, begun: false } }
    pub fn next(&mut self) -> Option<(u32, bool, Vec<u8>)> {
        if !self.begun { let mut h = [0; 13]; self.r.read_exact(&mut h).ok()?; if &h[..3] != b"FLV" { return None; } self.begun = true; }
        loop {
            let mut t = [0; 11];
            self.r.read_exact(&mut t).ok()?;
            let n = u32::from_be_bytes([0, t[1], t[2], t[3]]) as usize;
            let mut b = vec![0; n + 4]; // (and how long it was, again)
            self.r.read_exact(&mut b).ok()?;
            b.truncate(n);
            if t[0] != 9 || n < 5 || b[0] & 15 != 7 { continue; }
            let (key, b) = (b[0] >> 4 == 1, (b[1], &b[5..]));
            match b { (0, c) => { self.setup(c); continue; } (1, p) => { let au = self.unpack(p, key); if !au.is_empty() { return Some((u32::from_be_bytes([t[7], t[4], t[5], t[6]]), key, au)); } } _ => {} }
        }
    }
    /// What a decoder needs to know first (SPS and PPS).
    fn setup(&mut self, c: &[u8]) -> Option<()> {
        self.len = (c.get(4)? & 3) as usize + 1;
        self.head.clear();
        let mut at = 5;
        for mask in [0x1f, 0xff] {
            let k = c.get(at)? & mask;
            at += 1;
            for _ in 0..k { let n = u16::from_be_bytes([*c.get(at)?, *c.get(at + 1)?]) as usize; self.head.extend([0, 0, 0, 1]); self.head.extend(c.get(at + 2..at + 2 + n)?); at += 2 + n; }
        }
        Some(())
    }
    fn unpack(&self, mut p: &[u8], key: bool) -> Vec<u8> {
        let (mut out, mut own) = (Vec::with_capacity(p.len() + self.head.len() + 16), false);
        while p.len() > self.len {
            let n = p[..self.len].iter().fold(0usize, |a, b| a << 8 | *b as usize);
            let Some(u) = p.get(self.len..self.len + n).filter(|u| !u.is_empty()) else { break };
            own |= u[0] & 31 == 7;
            out.extend([0, 0, 0, 1]);
            out.extend(u);
            p = &p[self.len + n..];
        }
        // (Nobody can start from a keyframe without them.)
        if key && !own && !out.is_empty() { out.splice(0..0, self.head.iter().copied()); }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_there_is() {
        let s = "[dshow @ 0001] \"Integrated \"HD\" Camera\" (video)\r\n[dshow @ 0001]   Alternative name \"@device_pnp_\\\\?\\usb#vid_1\"\r\n[dshow @ 0001] \"Microphone (Realtek)\" (audio)\r\n[dshow @ 0001]   Alternative name \"@device_cm_x\"\r\n[dshow @ 0001] \"OBS Virtual Camera\" (video)\r\n[dshow @ 0001]   Alternative name \"@device_sw_y\"\r\ndummy: Immediate exit requested\r\n";
        assert_eq!(windows_list(s), [("@device_pnp_\\\\?\\usb#vid_1".to_string(), "Integrated \"HD\" Camera".to_string()), ("@device_sw_y".into(), "OBS Virtual Camera".into())]);
        let s = "[dshow @ 01]  Pin \"Capture\" (alternative pin name \"0\")\n[dshow @ 01]   pixel_format=yuyv422  min s=1280x720 fps=5 max s=1280x720 fps=10\n[dshow @ 01]   pixel_format=yuyv422  min s=640x480 fps=5 max s=640x480 fps=30 (tv, bt470bg/bt709/unknown, topleft)\n[dshow @ 01]   vcodec=mjpeg  min s=1280x720 fps=5 max s=1280x720 fps=60.0002\n[dshow @ 01]   vcodec=mjpeg  min s=640x480 fps=5 max s=640x480 fps=30\n[dshow @ 01]   unknown compression type 0x1  min s=1x1 fps=1 max s=1x1 fps=1\n";
        let v = best(windows_modes(s));
        assert_eq!(v, [Mode { w: 1280, h: 720, fps: 60, format: "mjpeg".into() }, Mode { w: 640, h: 480, fps: 30, format: "yuyv422".into() }]);
        let s = "[video4linux2,v4l2 @ 0x1] Raw       :     yuyv422 :           YUYV 4:2:2 : 640x480 1280x720\n[video4linux2,v4l2 @ 0x1] Compressed:       mjpeg :          Motion-JPEG : 640x480 1280x720 1920x1080\n[in#0 @ 0x2] Error opening input: Immediate exit requested\n";
        let v = best(linux_modes(s));
        assert_eq!(v.iter().map(|m| (m.h, m.fps, m.format.as_str())).collect::<Vec<_>>(), [(1080, 30, "mjpeg"), (720, 30, "mjpeg"), (480, 30, "yuyv422")]);
        // What's chosen, if it has it.
        assert_eq!(choose(&v, (0, 0), 0).map(|c| (c.0.h, c.1)), Some((720, 30)));
        assert_eq!(choose(&v, (1920, 1080), 15).map(|c| (c.0.h, c.1)), Some((1080, 15)));
        assert_eq!(choose(&v, (9, 9), 60).map(|c| (c.0.h, c.1)), Some((720, 30)));
        assert_eq!((rates(30), rates(7)), (vec![5, 10, 15, 24, 25, 30], vec![5, 7]));
        assert_eq!((bits(1280, 720, 30), bits(1920, 1080, 60), bits(640, 480, 5)), (1_800_000, 7_000_000, 400_000));
    }
    #[test]
    fn flv() {
        let tag = |kind: u8, ms: u32, d: &[u8]| { let (n, t) = ((d.len() as u32).to_be_bytes(), ms.to_be_bytes()); [&[kind, n[1], n[2], n[3], t[1], t[2], t[3], t[0], 0, 0, 0][..], d, &[0; 4]].concat() };
        let f = [b"FLV\x01\x01\0\0\0\x09\0\0\0\0".to_vec(), tag(18, 0, b"words"), tag(9, 0, &[0x17, 0, 0, 0, 0, 1, 0x42, 0xe0, 0x1f, 0xff, 0xe1, 0, 2, 0x67, 9, 1, 0, 1, 0x68]),
            tag(9, 0x0100_0005, &[0x17, 1, 0, 0, 0, 0, 0, 0, 2, 0x65, 7]), tag(9, 40, &[0x27, 1, 0, 0, 0, 0, 0, 0, 1, 0x41, 0, 0, 0, 1, 0x41]), tag(9, 80, &[0x27, 1, 0, 0, 0, 0, 0, 9, 9, 1])].concat();
        let mut r = Flv::new(&f[..]);
        assert_eq!(r.next(), Some((0x0100_0005, true, vec![0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 7])));
        assert_eq!(r.next(), Some((40, false, vec![0, 0, 0, 1, 0x41, 0, 0, 0, 1, 0x41])));
        assert_eq!(r.next(), None);
    }
}
