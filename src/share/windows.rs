//! Sharing from Windows (the Go client's screen_windows.go). Whole screens go
//! by Desktop Duplication, which draws no border and sees full-screen games;
//! windows by Windows Graphics Capture on Windows 11, which can leave its
//! yellow border out, and on Windows 10, where it can't, by asking each
//! window to draw itself (capture/screen_gdi_windows.c). If the graphics card
//! can do neither, as in a virtual machine, a screen's simply copied.
//!
//! Sound is the program's that owns the window, or everything but this app's
//! (capture/sysaudio_windows.c).

#![allow(non_snake_case)]
use super::*;
use std::ffi::{c_char, c_int, c_void};

type H = *mut c_void;
#[repr(C)] #[derive(Clone, Copy, Default, Debug)] struct Rect { l: i32, t: i32, r: i32, b: i32 }
#[repr(C)] struct MonitorInfo { size: u32, all: Rect, work: Rect, flags: u32, name: [u16; 32] }
#[repr(C)] #[derive(Default)] struct Bitmap { size: u32, w: i32, h: i32, planes: u16, bits: u16, comp: u32, bytes: u32, xp: i32, yp: i32, used: u32, vital: u32, colour: [u32; 3] }

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumDisplayMonitors(dc: H, clip: *const Rect, f: unsafe extern "system" fn(H, H, *const Rect, isize) -> i32, p: isize) -> i32;
    fn GetMonitorInfoW(m: H, i: *mut MonitorInfo) -> i32;
    fn EnumDisplaySettingsW(name: *const u16, mode: u32, out: *mut u8) -> i32;
    fn EnumWindows(f: unsafe extern "system" fn(H, isize) -> i32, p: isize) -> i32;
    fn IsWindow(w: H) -> i32;
    fn IsWindowVisible(w: H) -> i32;
    fn IsIconic(w: H) -> i32;
    fn GetForegroundWindow() -> H;
    fn GetAncestor(w: H, f: u32) -> H;
    fn GetWindowTextW(w: H, b: *mut u16, n: c_int) -> c_int;
    fn GetClassNameW(w: H, b: *mut u16, n: c_int) -> c_int;
    fn GetWindow(w: H, c: u32) -> H;
    fn GetWindowLongW(w: H, i: c_int) -> i32;
    fn GetWindowRect(w: H, r: *mut Rect) -> i32;
    fn GetWindowThreadProcessId(w: H, pid: *mut u32) -> u32;
    fn GetDC(w: H) -> H;
    fn ReleaseDC(w: H, dc: H) -> c_int;
    fn PrintWindow(w: H, dc: H, f: u32) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: H) -> H;
    fn CreateCompatibleBitmap(dc: H, w: c_int, h: c_int) -> H;
    fn SelectObject(dc: H, o: H) -> H;
    fn DeleteObject(o: H) -> i32;
    fn DeleteDC(dc: H) -> i32;
    fn StretchBlt(d: H, x: c_int, y: c_int, w: c_int, h: c_int, s: H, sx: c_int, sy: c_int, sw: c_int, sh: c_int, op: u32) -> i32;
    fn SetStretchBltMode(dc: H, m: c_int) -> c_int;
    fn GetDIBits(dc: H, b: H, from: u32, n: u32, out: *mut u8, i: *mut Bitmap, how: u32) -> c_int;
}
#[link(name = "dwmapi")]
unsafe extern "system" { fn DwmGetWindowAttribute(w: H, a: u32, out: *mut c_void, n: u32) -> i32; }
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(a: u32, inherit: i32, pid: u32) -> H;
    fn CloseHandle(h: H) -> i32;
    fn QueryFullProcessImageNameW(h: H, f: u32, b: *mut u16, n: *mut u32) -> i32;
    fn GetModuleHandleW(n: *const u16) -> H;
    fn LoadLibraryW(n: *const u16) -> H;
    fn GetProcAddress(m: H, n: *const c_char) -> *const c_void;
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegCreateKeyExW(k: isize, sub: *const u16, r: u32, class: *const u16, o: u32, sam: u32, sec: *const c_void, out: *mut isize, disp: *mut u32) -> i32;
    fn RegQueryValueExW(k: isize, n: *const u16, r: *const u32, kind: *mut u32, d: *mut u8, len: *mut u32) -> i32;
    fn RegSetValueExW(k: isize, n: *const u16, r: u32, kind: u32, d: *const u8, len: u32) -> i32;
    fn RegCloseKey(k: isize) -> i32;
}
#[link(name = "ole32")]
unsafe extern "system" {}
// capture/*.c
unsafe extern "C" {
    fn gdicap_open(w: u64, ow: c_int, oh: c_int) -> *mut u8;
    fn gdicap_open_screen(x: c_int, y: c_int, w: c_int, h: c_int, ow: c_int, oh: c_int) -> *mut u8;
    fn gdicap_frame(c: *mut u8, pointer: c_int) -> c_int;
    fn gdicap_bits(c: *mut u8) -> *mut u8;
    fn gdicap_close(c: *mut u8);
    fn gdicap_video_size(w: u64, ow: *mut c_int, oh: *mut c_int) -> c_int;
    fn dxgi_find_output(m: u64, adapter: *mut c_int, output: *mut c_int, vendor: *mut u32, same: *mut c_int) -> c_int;
    fn sa_start(pid: u32, exclude: c_int, err: *mut c_char, n: c_int) -> c_int;
    fn sa_read(out: *mut f32, frames: c_int) -> c_int;
    fn sa_available() -> c_int;
    fn sa_stop();
}
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn words(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }

/// 19045 is Windows 10's last; 22000 and up are Windows 11.
fn build() -> u32 {
    static B: LazyLock<u32> = LazyLock::new(|| unsafe {
        let mut v = [0u32; 69]; // OSVERSIONINFOW
        v[0] = 276;
        let f = GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"RtlGetVersion".as_ptr());
        if f.is_null() { return 0; }
        let f: unsafe extern "system" fn(*mut u32) -> i32 = std::mem::transmute(f);
        if f(v.as_mut_ptr()) != 0 || v[1] < 10 { 0 } else { v[3] }
    });
    *B
}
fn eleven() -> bool { build() >= 22000 }
fn filter(n: &str) -> bool { has("-filters", n) }

pub fn unavailable() -> Option<String> {
    if !filter("gfxcapture") && !filter("ddagrab") { return Some("This FFmpeg can't capture screens (the one that comes inside the app can)".into()); }
    None
}
pub fn windows() -> bool { true }
pub fn sound_note(window: bool) -> &'static str { if window { "Only that program's sound." } else { "Everything you hear except Chriscord, so nobody hears the call twice." } }
pub fn choosing() {}
/// Ahead of a game on the graphics card: one with no limit on its frame rate
/// keeps the card busy, and the capture would wait in line behind it.
/// ("High", not "realtime": that can freeze NVENC.)
pub fn boost(k: &Child) {
    use std::os::windows::io::AsRawHandle;
    unsafe {
        let f = GetProcAddress(LoadLibraryW(wide("gdi32.dll").as_ptr()), c"D3DKMTSetProcessSchedulingPriorityClass".as_ptr());
        if f.is_null() { return; }
        let f: unsafe extern "system" fn(H, c_int) -> i32 = std::mem::transmute(f);
        let r = f(k.as_raw_handle() as H, 4);
        if r != 0 { log!("screen: Windows didn't put FFmpeg ahead on the graphics card (0x{:08x}): a game with no frame limit may make it stutter", r as u32); }
    }
}

// ── What there is ────────────────────────────────────────────────────────────

struct Monitor { h: usize, at: Rect, w: usize, ht: usize, main: bool, /** Windows' own number for it. */ no: usize }
/// Left to right.
fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn one(m: H, _: H, _: *const Rect, p: isize) -> i32 {
        unsafe {
            let mut i: MonitorInfo = std::mem::zeroed();
            i.size = size_of::<MonitorInfo>() as u32;
            if GetMonitorInfoW(m, &mut i) != 0 {
                let (mut w, mut h) = ((i.all.r - i.all.l) as usize, (i.all.b - i.all.t) as usize);
                let mut d = [0u32; 55]; // DEVMODEW: what it's really set to
                (d.as_mut_ptr() as *mut u16).add(34).write(220);
                if EnumDisplaySettingsW(i.name.as_ptr(), !0, d.as_mut_ptr() as *mut u8) != 0 && d[43] > 0 && d[44] > 0 { (w, h) = (d[43] as usize, d[44] as usize); }
                let no = words(&i.name).to_uppercase().rsplit_once("DISPLAY").and_then(|n| n.1.parse().ok()).unwrap_or(0);
                (*(p as *mut Vec<Monitor>)).push(Monitor { h: m as usize, at: i.all, w, ht: h, main: i.flags & 1 != 0, no });
            }
        }
        1
    }
    let mut v: Vec<Monitor> = vec![];
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), one, &mut v as *mut _ as isize); }
    v.sort_by_key(|m| (m.at.l, m.at.t));
    v
}
fn title(w: H) -> String { let mut b = [0u16; 512]; unsafe { GetWindowTextW(w, b.as_mut_ptr(), 512); } words(&b).trim().into() }
fn pid(w: H) -> u32 { let mut p = 0; unsafe { GetWindowThreadProcessId(w, &mut p); } p }
fn program(pid: u32) -> String {
    unsafe {
        let h = OpenProcess(0x1000, 0, pid);
        if h.is_null() { return String::new(); }
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        if ok { words(&b).rsplit('\\').next().unwrap_or("").into() } else { String::new() }
    }
}
/// What's seen of it (without the edges it can be dragged by), and where it is.
fn size(w: H) -> (usize, usize, Rect) {
    let (mut r, mut f) = (Rect::default(), Rect::default());
    unsafe { GetWindowRect(w, &mut r); if DwmGetWindowAttribute(w, 9, &mut f as *mut _ as *mut c_void, 16) == 0 && f.r > f.l { return ((f.r - f.l) as usize, (f.b - f.t) as usize, r); } }
    ((r.r - r.l).max(0) as usize, (r.b - r.t).max(0) as usize, r)
}
/// The ones Alt+Tab has, but for this app's.
fn ordinary(w: H) -> bool {
    unsafe {
        if IsWindowVisible(w) == 0 || !GetWindow(w, 4).is_null() || GetWindowLongW(w, -20) & 0x80 != 0 { return false; }
        let mut hidden = 0u32;
        if DwmGetWindowAttribute(w, 14, &mut hidden as *mut _ as *mut c_void, 4) == 0 && hidden != 0 { return false; }
        let mut c = [0u16; 128];
        GetClassNameW(w, c.as_mut_ptr(), 128);
        !matches!(words(&c).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") && !title(w).is_empty() && pid(w) != std::process::id()
    }
}
/// Part of the desktop, or a window (drawn by itself, so it can be covered), made small.
fn look(w: H, at: Rect) -> Option<(Vec<u32>, usize, usize)> {
    let (sw, sh) = (at.r - at.l, at.b - at.t);
    if sw <= 0 || sh <= 0 { return None; }
    let (tw, th) = (sw.min(320), (sh * sw.min(320) / sw).max(1));
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() { return None; }
        let (to, pic) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, tw, th));
        let old = SelectObject(to, pic);
        SetStretchBltMode(to, 4);
        const COPY: u32 = 0x00CC0020;
        let ok = if w.is_null() { StretchBlt(to, 0, 0, tw, th, screen, at.l, at.t, sw, sh, COPY) != 0 } else {
            let (all, b) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, sw, sh));
            let o = SelectObject(all, b);
            let ok = PrintWindow(w, all, 2) != 0 && StretchBlt(to, 0, 0, tw, th, all, 0, 0, sw, sh, COPY) != 0;
            SelectObject(all, o);
            DeleteObject(b);
            DeleteDC(all);
            ok
        };
        SelectObject(to, old);
        let mut px = vec![0u8; (tw * th * 4) as usize];
        let mut i = Bitmap { size: 40, w: tw, h: -th, planes: 1, bits: 32, ..Default::default() };
        let ok = ok && GetDIBits(to, pic, 0, th as u32, px.as_mut_ptr(), &mut i, 0) != 0;
        DeleteObject(pic);
        DeleteDC(to);
        ReleaseDC(std::ptr::null_mut(), screen);
        ok.then(|| (px.chunks_exact(4).map(|p| 0xff000000 | (p[2] as u32) << 16 | (p[1] as u32) << 8 | p[0] as u32).collect(), tw as usize, th as usize))
    }
}
pub fn list() -> Res<Vec<Source>> {
    let mut out = vec![];
    let mut looks: Vec<(usize, usize, Rect)> = vec![];
    // By Windows' own numbers for them, which Settings shows.
    let mut m = monitors();
    m.sort_by_key(|m| if m.no == 0 { 1000 } else { m.no });
    for (i, m) in m.iter().enumerate() {
        looks.push((out.len(), 0, m.at));
        out.push(Source { id: format!("m:{}", m.h), name: format!("Screen {}", if m.no == 0 { i + 1 } else { m.no }), w: m.w, h: m.ht, main: m.main, ..Default::default() });
    }
    unsafe extern "system" fn one(w: H, p: isize) -> i32 { unsafe { (*(p as *mut Vec<usize>)).push(w as usize); } 1 }
    let mut all: Vec<usize> = vec![];
    unsafe { EnumWindows(one, &mut all as *mut _ as isize); }
    for w in all {
        let h = w as H;
        if !ordinary(h) { continue; }
        let (sw, sh, at) = size(h);
        let min = unsafe { IsIconic(h) } != 0;
        if !min && (sw < 40 || sh < 40) { continue; }
        if !min { looks.push((out.len(), w, at)); }
        out.push(Source { id: format!("w:{w}"), window: true, name: title(h), app: program(pid(h)), w: sw, h: sh, note: if min { "Minimised".into() } else { String::new() }, ..Default::default() });
    }
    // A few at a time; one that's frozen is left without a picture.
    let (tx, rx) = std::sync::mpsc::channel();
    let todo = Arc::new(Mutex::new(looks));
    let mut left = todo.lock().unwrap().len();
    for _ in 0..4 { let (tx, todo) = (tx.clone(), todo.clone()); std::thread::spawn(move || loop { let Some((i, w, at)) = todo.lock().unwrap().pop() else { return }; let _ = tx.send((i, look(w as H, at))); }); }
    let until = Instant::now() + Duration::from_millis(2500);
    while left > 0 { let Ok((i, p)) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) else { break }; out[i].look = p; left -= 1; }
    Ok(out)
}
fn handle(w: &Want) -> usize { w.id.get(2..).and_then(|n| n.parse().ok()).unwrap_or(0) }
pub fn window(w: &Want) -> Option<&'static str> {
    if !w.window { return None; }
    let h = handle(w) as H;
    unsafe {
        if IsWindow(h) == 0 { return Some("background"); }
        if IsIconic(h) != 0 { return Some("minimized"); }
        let f = GetForegroundWindow();
        Some(if !f.is_null() && (f == h || GetAncestor(f, 3) == h) { "focused" } else { "background" }) // (or a dialog of its own)
    }
}

pub fn closed(w: &Want) -> bool { unsafe { IsWindow(handle(w) as H) == 0 } }

// ── Capturing ────────────────────────────────────────────────────────────────

pub fn ways(w: &Want) -> Vec<Way> { if w.window { vec![Way::Plain, Way::Border] } else { vec![Way::Plain, Way::Border, Way::Copy] } }
pub fn notice(way: Way, bad: &[String]) -> Option<String> {
    match way {
        Way::Plain => None,
        Way::Border => Some(format!("Couldn’t hide the yellow border on this computer ({}), so it’s showing.", bad.first().map_or("", |s| s))),
        Way::Copy => Some("This computer’s graphics driver doesn’t do fast screen capture (common in virtual machines), so a slower way is being used. High frame rates may stutter.".into()),
    }
}
pub fn input(want: &Want, height: usize, fps: u32, way: Way, tee: &Arc<Tee>, _: &Arc<AtomicBool>) -> Res<Input> {
    let id = handle(want);
    let plain = |f: String, w, h| Input { args: vec!["-filter_complex".into(), f], w, h, feed: None };
    let wgc = |what: &str, w: usize, h: usize| plain(format!("gfxcapture={what}={id}:max_framerate={fps}:capture_cursor=1:display_border={}:width={w}:height={h}:resize_mode=scale_aspect,hwdownload,format=bgra", (way == Way::Border) as u8), w, h);
    if !want.window {
        let m = monitors().into_iter().find(|m| m.h == id).ok_or("that screen isn't connected any more")?;
        let (w, h) = fit(m.w, m.ht, height);
        if way == Way::Copy { return Ok(Input { args: raw(w, h, fps), w, h, feed: Some(copy(0, m.at, w, h, fps, tee.clone())) }); }
        if way == Way::Border { return if filter("gfxcapture") { Ok(wgc("hmonitor", w, h)) } else { Err("this FFmpeg has no Windows Graphics Capture".into()) }; }
        if !filter("ddagrab") { return Err("this FFmpeg has no Desktop Duplication".into()); }
        let (a, o) = duplicated(id, m.w, m.ht).ok_or("Desktop Duplication couldn't capture this screen")?;
        let mut i = plain(format!("ddagrab=output_idx={o}:framerate={fps}:draw_mouse=1,hwdownload,format=bgra,scale={w}:{h}"), w, h);
        // The first card needs no setting up, and on a laptop mustn't have
        // it: that moves FFmpeg to the other one, which hasn't got the screen.
        if a != 0 { i.args.splice(0..0, ["-init_hw_device".into(), format!("d3d11va=dda:{a}"), "-filter_hw_device".into(), "dda".into()]); }
        return Ok(i);
    }
    let win = id as H;
    if unsafe { IsWindow(win) } == 0 { return Err("that window's been closed".into()); }
    if unsafe { IsIconic(win) } != 0 { return Err("that window's minimised: bring it back up, then share it".into()); }
    let (mut vw, mut vh) = (0, 0);
    let video = unsafe { gdicap_video_size(id as u64, &mut vw, &mut vh) } != 0; // a player showing a video: just that
    let (sw, sh, _) = size(win);
    let (w, h) = if video { fit(vw as usize, vh as usize, height) } else { fit(sw, sh, height) };
    if way == Way::Plain && (video || !eleven() || !filter("gfxcapture")) { return Ok(Input { args: raw(w, h, fps), w, h, feed: Some(copy(id, Rect::default(), w, h, fps, tee.clone())) }); }
    if !filter("gfxcapture") { return Err("this FFmpeg has no Windows Graphics Capture".into()); }
    Ok(wgc("hwnd", w, h))
}
/// capture/nv12.c, for pictures that are the right size already.
#[repr(C)]
struct Nv12 { _state: [usize; 24] }
unsafe extern "C" { fn nv12_from(s: *mut Nv12, src: *const u8, stride: c_int, sw: c_int, sh: c_int, rgb: c_int, dst: *mut u8, w: c_int, h: c_int) -> c_int; }
impl Default for Nv12 { fn default() -> Nv12 { Nv12 { _state: [0; 24] } } }
impl Nv12 {
    fn make(&mut self, f: &[u8], w: usize, h: usize, to: &mut [u8]) { assert!(f.len() >= w * h * 4 && to.len() >= w * h * 3 / 2); unsafe { nv12_from(self, f.as_ptr(), (w * 4) as c_int, w as c_int, h as c_int, 0, to.as_mut_ptr(), w as c_int, h as c_int); } }
}
/// Copies a window (or, with none, that part of the desktop) a picture at a time.
fn copy(win: usize, at: Rect, w: usize, h: usize, fps: u32, tee: Arc<Tee>) -> Feed {
    Box::new(move |out, on| {
        struct Open(*mut u8);
        impl Drop for Open { fn drop(&mut self) { unsafe { gdicap_close(self.0) } } }
        let c = Open(unsafe { if win != 0 { gdicap_open(win as u64, w as c_int, h as c_int) } else { gdicap_open_screen(at.l, at.t, at.r - at.l, at.b - at.t, w as c_int, h as c_int) } });
        if c.0.is_null() { std::mem::forget(c); return Err("Windows couldn't set up copying it".into()); }
        let f = unsafe { std::slice::from_raw_parts(gdicap_bits(c.0), w * h * 4) };
        let (mut pace, mut failed, mut first) = (Pace::new(fps), 0, true);
        let (mut n, mut s) = (vec![0u8; w * h * 3 / 2], Nv12::default());
        while pace.next(on) {
            match unsafe { gdicap_frame(c.0, 1) } {
                0 => failed = 0,
                1 => return Err("the window was closed".into()),
                3 => { failed += 1; if first || win != 0 && failed >= 3 * fps { return Err("Windows wouldn't copy it".into()); } }
                _ => {} // (minimised: the last picture goes on)
            }
            first = false;
            s.make(f, w, h, &mut n);
            tee.offer(&n, w, h);
            if out.write_all(&n).is_err() { break; }
        }
        Ok(())
    })
}
/// Which card and which of its outputs FFmpeg finds a screen at. Windows
/// counts them differently for each program, so it's found by trying, and
/// remembered.
fn duplicated(id: usize, w: usize, h: usize) -> Option<(i32, i32)> {
    static KNOWN: LazyLock<Mutex<std::collections::HashMap<usize, (i32, i32)>>> = LazyLock::new(Default::default);
    let mut k = KNOWN.lock().unwrap();
    if let Some(v) = k.get(&id) { return Some(*v); }
    real_size();
    // (It's this one; there may be more outputs; there's such a card.)
    let try_ = |a: i32, o: i32| -> (bool, bool, bool) {
        let s = ask(&["-v", "verbose", "-init_hw_device", &format!("d3d11va=p:{a}"), "-filter_hw_device", "p", "-filter_complex", &format!("ddagrab=output_idx={o}:framerate=5,hwdownload,format=bgra,scale,format=yuv420p"), "-frames:v", "1", "-c:v", "libx264", "-preset", "ultrafast", "-f", "null", "-"], 6).map(|r| r.1).unwrap_or_default();
        let found = s.split_once("with dimensions ").filter(|_| s.contains("Opened dxgi output")).map(|p| p.1.split(|c: char| !c.is_ascii_digit() && c != 'x').next().unwrap_or("").to_string());
        log!("screen: Desktop Duplication, card {a} output {o}: {}", found.as_deref().unwrap_or("no"));
        (found.as_deref() == Some(&format!("{w}x{h}")), found.is_some() || !s.contains("Failed to enumerate DXGI output"), s.contains("Using device"))
    };
    let (mut a, mut o, mut v, mut n) = (0, 0, 0, 0);
    if unsafe { dxgi_find_output(id as u64, &mut a, &mut o, &mut v, &mut n) } == 0 && try_(a, o).0 { k.insert(id, (a, o)); return Some((a, o)); }
    for a in 0..4 { for o in 0..6 {
        let (it, more, there) = try_(a, o);
        if !there { return None; }
        if it { k.insert(id, (a, o)); return Some((a, o)); }
        if !more { break; }
    } }
    None
}
/// With display scaling on, Windows tells FFmpeg that screens are smaller
/// than they are, and only their top left corner would be captured. This is
/// the switch that its Properties › Compatibility has for that, for this
/// FFmpeg and this user only.
fn real_size() {
    let Some(exe) = crate::player::ffmpeg().and_then(|p| std::path::absolute(p).ok()) else { return };
    let (name, mut key) = (wide(&exe.to_string_lossy()), 0isize);
    unsafe {
        if RegCreateKeyExW(0x80000001u32 as i32 as isize, wide(r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers").as_ptr(), 0, std::ptr::null(), 0, 0x20019 | 0x20006, std::ptr::null(), &mut key, std::ptr::null_mut()) != 0 { return; }
        let (mut b, mut n, mut kind) = ([0u16; 512], 1022, 0);
        let now = if RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, b.as_mut_ptr() as *mut u8, &mut n) == 0 && kind == 1 { words(&b) } else { String::new() };
        if !now.split_whitespace().any(|f| f.eq_ignore_ascii_case("HIGHDPIAWARE")) {
            let v = wide(&format!("~ {}", now.split_whitespace().filter(|f| *f != "~").chain(["HIGHDPIAWARE"]).collect::<Vec<_>>().join(" ")));
            if RegSetValueExW(key, name.as_ptr(), 0, 1, v.as_ptr() as *const u8, (v.len() * 2) as u32) == 0 { log!("screen: FFmpeg's been set to see screens at their real size"); }
        }
        RegCloseKey(key);
    }
}

// ── Its sound ────────────────────────────────────────────────────────────────

pub fn sound_start(w: &Want) -> Res<()> {
    let (pid, not) = if w.window { (pid(handle(w) as H), false) } else { (std::process::id(), true) };
    if pid == 0 { return Err("couldn't tell which program owns that window".into()); }
    let mut e = [0 as c_char; 256];
    if unsafe { sa_start(pid, not as c_int, e.as_mut_ptr(), 256) } != 0 { return Err(unsafe { std::ffi::CStr::from_ptr(e.as_ptr()) }.to_string_lossy().into_owned()); }
    Ok(())
}
pub fn sound_stop() { unsafe { sa_stop() } }
pub fn sound_ready() -> usize { unsafe { sa_available() }.max(0) as usize }
pub fn sound_read(out: &mut [f32]) -> usize { unsafe { sa_read(out.as_mut_ptr(), (out.len() / 2) as c_int) }.max(0) as usize }
