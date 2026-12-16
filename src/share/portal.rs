//! Sharing on Wayland (the Go client's portal_linux.go): the desktop's
//! ScreenCast portal shows its own dialog and hands back a PipeWire stream of
//! what's picked there. capture/pwcapture_linux.c reads it, and the pictures
//! go to FFmpeg from here.
//!
//! It asks once for each share chosen in the picker. One that's only being
//! started again (another size, a dropped connection) goes on with the same
//! stream, which stays open for a little while after it was last used.

use super::*;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr};
use std::os::fd::IntoRawFd;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};

pub const ID: &str = "portal";
const AT: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CAST: &str = "org.freedesktop.portal.ScreenCast";

unsafe extern "C" {
    fn pwcap_load(err: *mut c_char, n: c_int) -> c_int;
    fn pwcap_open(fd: c_int, node: u32, fps: c_int, err: *mut c_char, n: c_int) -> *mut u8;
    fn pwcap_frame(c: *mut u8, to: *mut u8, w: c_int, h: c_int) -> c_int;
    fn pwcap_size(c: *mut u8, w: *mut c_int, h: *mut c_int);
    fn pwcap_close(c: *mut u8);
}
fn words(b: &[c_char; 256]) -> String { unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned() }

fn bus() -> Res<Connection> { zbus::blocking::connection::Builder::session().and_then(|b| b.method_timeout(Duration::from_secs(10)).build()).map_err(|_| "there's no D-Bus session".into()) }
fn number(c: &Connection, n: &str) -> Option<u32> { Proxy::new(c, AT, PATH, CAST).ok()?.get_property::<u32>(n).ok() }
pub fn unavailable() -> Option<String> {
    let mut e = [0; 256];
    if unsafe { pwcap_load(e.as_mut_ptr(), 256) } != 0 { return Some(format!("Sharing your screen on Wayland needs PipeWire: {}", words(&e))); }
    let why = match bus().map(|c| number(&c, "AvailableSourceTypes")) { Err(e) => e, Ok(None) => "its screen-sharing service (xdg-desktop-portal) isn't running".into(), Ok(Some(t)) if t & 3 == 0 => "it offers nothing to share".into(), _ => return None };
    Some(format!("Sharing your screen on Wayland goes through the desktop, but {why}. It needs xdg-desktop-portal and the one for your desktop, like xdg-desktop-portal-gnome."))
}

/// Something picked, and open. (It lasts as long as its connection does.)
struct Picked { bus: Connection, session: OwnedObjectPath, cap: Mutex<*mut u8>, w: usize, h: usize, /** Stopped from the desktop's side. */ gone: Arc<AtomicBool> }
unsafe impl Send for Picked {}
unsafe impl Sync for Picked {}
impl Picked {
    fn size(&self) -> (usize, usize) { let (mut w, mut h) = (0, 0); unsafe { pwcap_size(*self.cap.lock().unwrap(), &mut w, &mut h); } (w as usize, h as usize) }
    /// 1: there's a new one; 0: there isn't; -1: it's over; -2: none yet.
    fn frame(&self, to: &mut [u8], w: usize, h: usize) -> i32 { if self.gone.load(Relaxed) { return -1; } let r = unsafe { pwcap_frame(*self.cap.lock().unwrap(), to.as_mut_ptr(), w as c_int, h as c_int) }; if r == -1 { self.gone.store(true, Relaxed); } r }
}
impl Drop for Picked { fn drop(&mut self) { unsafe { pwcap_close(*self.cap.lock().unwrap()) }; let _ = Proxy::new(&self.bus, AT, self.session.as_str(), "org.freedesktop.portal.Session").and_then(|p| p.call_method("Close", &())); } }

#[derive(Default)]
struct Kept { now: Option<Arc<Picked>>, /** The picker's been opened: ask again. */ ask: bool, used: Option<Instant> }
static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Default::default);
pub fn choosing() { let mut k = KEPT.lock().unwrap(); k.ask = true; if k.now.as_ref().is_some_and(|p| Arc::strong_count(p) == 1) { let old = k.now.take(); drop(k); drop(old); } }
/// Closes it if nothing's used it for a while.
fn let_go() {
    KEPT.lock().unwrap().used = Some(Instant::now());
    std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(16)); let mut k = KEPT.lock().unwrap(); if k.used.is_some_and(|t| t.elapsed() > Duration::from_secs(15)) && k.now.as_ref().is_some_and(|p| Arc::strong_count(p) == 1) { let old = k.now.take(); drop(k); drop(old); } });
}

/// Asks for something that's answered later, by a signal.
fn ask(c: &Connection, what: &str, secs: u64, stop: &AtomicBool, call: impl FnOnce(&Proxy, HashMap<&str, Value>) -> zbus::Result<OwnedObjectPath>) -> Res<HashMap<String, OwnedValue>> {
    let token = format!("chriscord{}", u32::from_be_bytes(crate::crypto::random_n()));
    let me = c.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let path = format!("{PATH}/request/{me}/{token}");
    let said = |e: zbus::Error| format!("the desktop's screen sharing failed ({what}: {e})");
    let request = Proxy::new(c, AT, path.clone(), "org.freedesktop.portal.Request").map_err(said)?;
    let mut answers = request.receive_signal("Response").map_err(said)?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { if let Some(m) = answers.next() { let _ = tx.send(m.body().deserialize::<(u32, HashMap<String, OwnedValue>)>()); } });
    let cast = Proxy::new(c, AT, PATH, CAST).map_err(said)?;
    call(&cast, HashMap::from([("handle_token", Value::from(token))])).map_err(said)?;
    let t = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok((0, r))) => return Ok(r),
            Ok(Ok((1, _))) => return Err("it was cancelled".into()),
            Ok(_) => return Err(format!("the desktop said no ({what})")),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !stop.load(Relaxed) && t.elapsed() < Duration::from_secs(secs) => {}
            Err(_) => { let _ = request.call_method("Close", &()); return Err("the desktop's dialog wasn't answered".into()); }
        }
    }
}
fn pick(fps: u32, stop: &AtomicBool) -> Res<Picked> {
    let c = bus()?;
    let none: HashMap<&str, Value> = HashMap::new();
    let r = ask(&c, "CreateSession", 30, stop, |p, mut o| { o.insert("session_handle_token", Value::from("chriscord")); p.call("CreateSession", &(o,)) })?;
    // (Words in older ones, a path in newer.)
    let s = r.get("session_handle").ok_or("the desktop didn't start a session")?;
    let s: String = match &**s { Value::Str(s) => s.to_string(), Value::ObjectPath(p) => p.to_string(), _ => String::new() };
    let session = OwnedObjectPath::try_from(s).map_err(|_| "the desktop didn't start a session")?;
    let kinds = number(&c, "AvailableSourceTypes").unwrap_or(1) & 3;
    let pointer = number(&c, "AvailableCursorModes").unwrap_or(0) & 2 != 0;
    ask(&c, "SelectSources", 30, stop, |p, mut o| { o.insert("types", Value::from(kinds.max(1))); o.insert("multiple", Value::from(false)); if pointer { o.insert("cursor_mode", Value::from(2u32)); } p.call("SelectSources", &(&session, o)) })?;
    // The dialog: as long as they need.
    let r = ask(&c, "Start", 600, stop, |p, o| p.call("Start", &(&session, "", o)))?;
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> = r.get("streams").and_then(|s| s.try_clone().ok()).and_then(|s| s.try_into().ok()).unwrap_or_default();
    let (node, about) = streams.into_iter().next().ok_or("nothing was picked")?;
    let (w, h): (i32, i32) = about.get("size").and_then(|s| s.try_clone().ok()).and_then(|s| s.try_into().ok()).unwrap_or((0, 0));
    let fd: OwnedFd = Proxy::new(&c, AT, PATH, CAST).and_then(|p| p.call("OpenPipeWireRemote", &(&session, none))).map_err(|e| format!("couldn't open the screen's pictures: {e}"))?;
    let fd: std::os::fd::OwnedFd = fd.into();
    let mut e = [0; 256];
    let cap = unsafe { pwcap_open(fd.into_raw_fd(), node, fps as c_int, e.as_mut_ptr(), 256) };
    if cap.is_null() { return Err(words(&e)); }
    log!("screen: the desktop gave node {node} ({w}×{h})");
    let gone = Arc::new(AtomicBool::new(false));
    // Its own "stop sharing" button.
    if let Ok(mut closed) = Proxy::new(&c, AT, session.as_str().to_string(), "org.freedesktop.portal.Session").and_then(|p| p.receive_signal("Closed")) { let g = Arc::downgrade(&gone); std::thread::spawn(move || { if closed.next().is_some() { if let Some(g) = g.upgrade() { g.store(true, Relaxed); } } }); }
    Ok(Picked { bus: c, session, cap: Mutex::new(cap), w: w.max(0) as usize, h: h.max(0) as usize, gone })
}

pub fn input(height: usize, fps: u32, tee: &Arc<Tee>, stop: &Arc<AtomicBool>) -> Res<Input> {
    let kept = { let mut k = KEPT.lock().unwrap(); if k.ask || k.now.as_ref().is_some_and(|p| p.gone.load(Relaxed)) { k.now = None; } k.ask = false; k.now.clone() };
    let p = match kept { Some(p) => p, None => { let p = Arc::new(pick(fps, stop)?); KEPT.lock().unwrap().now = Some(p.clone()); p } };
    // Its pictures take a moment to start.
    let t = Instant::now();
    let (mut w, mut h) = p.size();
    while w == 0 && t.elapsed() < Duration::from_secs(5) && !p.gone.load(Relaxed) && !stop.load(Relaxed) { std::thread::sleep(Duration::from_millis(20)); (w, h) = p.size(); }
    if w == 0 { (w, h) = (p.w, p.h); } // (one may still come: black until then)
    if w == 0 || h == 0 { return Err("no picture came from the screen".into()); }
    let (w, h) = fit(w, h, height);
    let tee = tee.clone();
    Ok(Input { args: raw(w, h, fps), w, h, feed: Some(Box::new(move |out, on| {
        let mut f = [vec![16u8; w * h], vec![128; w * h / 2]].concat(); // (black)
        let mut pace = Pace::new(fps);
        let mut r = Ok(());
        while pace.next(on) {
            match p.frame(&mut f, w, h) { 1 => tee.offer(&f, w, h), -1 => { r = Err("you stopped it from the desktop".into()); break; } _ => tee.still(&f, w, h) } // (nothing new: the last again)
            if out.write_all(&f).is_err() { break; }
        }
        drop(p);
        let_go();
        r
    })) })
}
