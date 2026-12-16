//! Sharing from Linux, through X11: FFmpeg's x11grab takes a monitor's part
//! of the screen, or one window by its number (just it, wherever it goes).
//! On Wayland a program can't see the screen: there the desktop's own dialog
//! picks, and hands over the pictures (portal.rs). CHRISCORD_X11_CAPTURE=1
//! goes through XWayland instead, which only sees programs that do too.
//!
//! Its sound is everything the computer plays, recorded from the sound server
//! itself; the call's taken back out (echo.rs).

use super::*;
use crate::call::sound::{Stream, Use};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, ImageFormat, MapState, Window};
use x11rb::rust_connection::RustConnection;

pub fn wayland() -> bool {
    let is = |k: &str| std::env::var(k).unwrap_or_default();
    (is("XDG_SESSION_TYPE").eq_ignore_ascii_case("wayland") || !is("WAYLAND_DISPLAY").is_empty()) && is("CHRISCORD_X11_CAPTURE") != "1"
}
fn display() -> String { std::env::var("DISPLAY").unwrap_or_default() }

pub fn unavailable() -> Option<String> {
    if wayland() { return portal::unavailable(); }
    if display().is_empty() { return Some("There's no X11 display to share (DISPLAY isn't set)".into()); }
    if !has("-devices", "x11grab") { return Some("This FFmpeg can't capture X11 screens".into()); }
    None
}
pub fn windows() -> bool { !wayland() }
pub fn sound_note(_: bool) -> &'static str { "Everything you hear, with the call itself taken back out." }
pub fn ways(_: &Want) -> Vec<Way> { vec![Way::Plain] }
pub fn notice(_: Way, _: &[String]) -> Option<String> { None }
pub fn boost(_: &Child) {}
pub fn choosing() { if wayland() { portal::choosing(); } }

// ── What there is ────────────────────────────────────────────────────────────

struct X { c: RustConnection, root: Window, atoms: std::collections::HashMap<&'static str, u32> }
const ATOMS: [&str; 11] = ["_NET_CLIENT_LIST", "_NET_CLIENT_LIST_STACKING", "_NET_ACTIVE_WINDOW", "_NET_WM_NAME", "_NET_WM_STATE", "_NET_WM_STATE_HIDDEN", "_NET_WM_STATE_SKIP_TASKBAR", "_NET_WM_WINDOW_TYPE", "_NET_WM_WINDOW_TYPE_NORMAL", "_NET_WM_WINDOW_TYPE_DIALOG", "_NET_WM_PID"];
impl X {
    fn open() -> Option<X> {
        let (c, n) = x11rb::connect(None).ok()?;
        let root = c.setup().roots.get(n)?.root;
        let atoms = ATOMS.iter().filter_map(|a| Some((*a, c.intern_atom(true, a.as_bytes()).ok()?.reply().ok()?.atom))).collect();
        Some(X { c, root, atoms })
    }
    fn atom(&self, n: &str) -> u32 { self.atoms.get(n).copied().unwrap_or(0) }
    fn prop(&self, w: Window, a: u32) -> Option<x11rb::protocol::xproto::GetPropertyReply> { if a == 0 { return None; } self.c.get_property(false, w, a, AtomEnum::ANY, 0, 1 << 16).ok()?.reply().ok().filter(|r| r.value_len > 0) }
    fn nums(&self, w: Window, a: u32) -> Vec<u32> { self.prop(w, a).and_then(|r| Some(r.value32()?.collect())).unwrap_or_default() }
    fn text(&self, w: Window, a: u32) -> String { self.prop(w, a).filter(|r| r.format == 8).map(|r| String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string()).unwrap_or_default() }
    fn title(&self, w: Window) -> String { let t = self.text(w, self.atom("_NET_WM_NAME")); if t.trim().is_empty() { self.text(w, AtomEnum::WM_NAME.into()) } else { t }.trim().into() }
    fn hidden(&self, w: Window) -> bool { self.nums(w, self.atom("_NET_WM_STATE")).contains(&self.atom("_NET_WM_STATE_HIDDEN")) || self.c.get_window_attributes(w).ok().and_then(|r| r.reply().ok()).is_none_or(|a| a.map_state != MapState::VIEWABLE) }
    /// What part of something looks like, made small.
    fn look(&self, of: Window, x: i16, y: i16, w: usize, h: usize) -> Option<(Vec<u32>, usize, usize)> {
        if w == 0 || h == 0 || w > 16384 || h > 8192 { return None; }
        let i = self.c.get_image(ImageFormat::Z_PIXMAP, of, x, y, w as u16, h as u16, !0).ok()?.reply().ok()?;
        if i.data.len() < w * h * 4 || !matches!(i.depth, 24 | 32) { return None; }
        Some(small(&i.data, w, h))
    }
}
/// 320 across at most, each pixel the average of what it covers.
fn small(d: &[u8], w: usize, h: usize) -> (Vec<u32>, usize, usize) {
    let tw = w.min(320);
    let th = (h * tw / w).max(1);
    let mut out = Vec::with_capacity(tw * th);
    for y in 0..th {
        let (y0, y1) = (y * h / th, ((y + 1) * h / th).max(y * h / th + 1));
        for x in 0..tw {
            let (x0, x1) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1));
            let mut s = [0u32; 3];
            for yy in y0..y1 { for p in d[(yy * w + x0) * 4..(yy * w + x1) * 4].chunks_exact(4) { for k in 0..3 { s[k] += p[k] as u32; } } }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            out.push(0xff000000 | s[2] / n << 16 | s[1] / n << 8 | s[0] / n);
        }
    }
    (out, tw, th)
}

pub fn list() -> Res<Vec<Source>> {
    if wayland() { return Ok(vec![Source { id: portal::ID.into(), name: "Screen or window".into(), app: "You'll pick it in the desktop's own dialog next".into(), main: true, ..Default::default() }]); }
    let x = X::open().ok_or(format!("Couldn't reach the X display {}", display()))?;
    // Monitors, left to right; or the whole screen, if it can't tell them apart.
    let mut mons: Vec<(String, i16, i16, u16, u16, bool)> = x.c.randr_get_monitors(x.root, true).ok().and_then(|r| r.reply().ok()).map(|r| r.monitors.iter().filter(|m| m.width > 0 && m.height > 0).map(|m| (x.c.get_atom_name(m.name).ok().and_then(|r| r.reply().ok()).map(|r| String::from_utf8_lossy(&r.name).into_owned()).unwrap_or_default(), m.x, m.y, m.width, m.height, m.primary)).collect()).unwrap_or_default();
    if mons.is_empty() { let g = x.c.get_geometry(x.root).ok().and_then(|r| r.reply().ok()).ok_or("The X display didn't say how big it is")?; mons.push((String::new(), 0, 0, g.width, g.height, true)); }
    mons.sort_by_key(|m| (m.1, m.2));
    let one = mons.len() == 1;
    let mut out: Vec<Source> = mons.into_iter().enumerate().map(|(i, (app, mx, my, w, h, main))| Source { id: format!("x:{w}x{h}+{mx}+{my}"), name: if one { "Your screen".into() } else { format!("Screen {}", i + 1) }, app, w: w as usize, h: h as usize, main, look: x.look(x.root, mx, my, w as usize, h as usize), ..Default::default() }).collect();
    // Windows, the front one first: as the window manager has them, or else
    // whatever's at the top.
    let mut ids = x.nums(x.root, x.atom("_NET_CLIENT_LIST_STACKING"));
    if ids.is_empty() { ids = x.nums(x.root, x.atom("_NET_CLIENT_LIST")); }
    let managed = !ids.is_empty();
    if !managed { ids = x.c.query_tree(x.root).ok().and_then(|r| r.reply().ok()).map(|r| r.children).unwrap_or_default(); }
    for w in ids.into_iter().rev() {
        if x.nums(w, x.atom("_NET_WM_PID")).first() == Some(&std::process::id()) { continue; } // ours
        if managed {
            if x.nums(w, x.atom("_NET_WM_STATE")).contains(&x.atom("_NET_WM_STATE_SKIP_TASKBAR")) { continue; }
            let kind = x.nums(w, x.atom("_NET_WM_WINDOW_TYPE")); // (panels, menus, the desktop)
            if !kind.is_empty() && !kind.contains(&x.atom("_NET_WM_WINDOW_TYPE_NORMAL")) && !kind.contains(&x.atom("_NET_WM_WINDOW_TYPE_DIALOG")) { continue; }
        }
        let name = x.title(w);
        let Some(g) = x.c.get_geometry(w).ok().and_then(|r| r.reply().ok()) else { continue };
        let hidden = x.hidden(w);
        if name.is_empty() || g.width < 64 || g.height < 48 || hidden && !managed { continue; }
        let app = x.text(w, AtomEnum::WM_CLASS.into()).split('\0').filter(|s| !s.is_empty()).last().unwrap_or("").to_lowercase();
        out.push(Source { id: format!("xw:{w}"), window: true, name, app, w: g.width as usize, h: g.height as usize, main: false, note: if hidden { "Minimised".into() } else { String::new() }, look: if hidden { None } else { x.look(w, 0, 0, g.width as usize, g.height as usize) } });
    }
    Ok(out)
}
fn window_of(w: &Want) -> Option<u32> { w.id.strip_prefix("xw:")?.parse().ok() }
/// Where a shared window is; None if it isn't one.
pub fn window(w: &Want) -> Option<&'static str> {
    static KEPT: Mutex<Option<X>> = Mutex::new(None);
    let id = window_of(w)?;
    let mut k = KEPT.lock().unwrap();
    if k.is_none() { *k = X::open(); }
    let Some(x) = &*k else { return Some("background") };
    match x.c.get_window_attributes(id).ok().map(|r| r.reply()) {
        Some(Ok(_)) => {}
        Some(Err(x11rb::errors::ReplyError::X11Error(_))) => return Some("background"), // (gone: FFmpeg will say)
        _ => { *k = None; return Some("background"); }
    }
    if x.hidden(id) { return Some("minimized"); }
    let front = x.nums(x.root, x.atom("_NET_ACTIVE_WINDOW")).first().copied().unwrap_or(0);
    // (A dialog of its own counts as it being in front.)
    Some(if front == id || front != 0 && x.nums(front, AtomEnum::WM_TRANSIENT_FOR.into()).first() == Some(&id) { "focused" } else { "background" })
}

/// Whether a shared window's gone for good.
pub fn closed(w: &Want) -> bool { window_of(w).zip(X::open()).is_some_and(|(id, x)| matches!(x.c.get_window_attributes(id).ok().map(|r| r.reply()), Some(Err(x11rb::errors::ReplyError::X11Error(_))))) }
pub fn input(want: &Want, height: usize, fps: u32, _: Way, tee: &Arc<Tee>, stop: &Arc<AtomicBool>) -> Res<Input> {
    if want.id == portal::ID { return portal::input(height, fps, tee, stop); }
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    if let Some(id) = window_of(want) {
        let x = X::open().ok_or("couldn't reach the X display")?;
        let g = x.c.get_geometry(id).ok().and_then(|r| r.reply().ok()).ok_or("that window's been closed")?;
        if x.hidden(id) { return Err("that window's minimised: bring it back up, then share it".into()); }
        let (w, h) = fit(g.width as usize, g.height as usize, height);
        // (Always scaled, so it goes on at this size if the window changes.)
        return Ok(Input { args: s(&["-f", "x11grab", "-window_id", &id.to_string(), "-framerate", &fps.to_string(), "-draw_mouse", "1", "-thread_queue_size", "64", "-i", &display(), "-vf", &format!("scale={w}:{h}:flags=bilinear")]), w, h, feed: None });
    }
    let mut n = want.id.strip_prefix("x:").unwrap_or("").split(['x', '+']).map(|n| n.parse::<i64>().ok());
    let (Some(Some(mw)), Some(Some(mh)), Some(Some(x)), Some(Some(y))) = (n.next(), n.next(), n.next(), n.next()) else { return Err("that isn't a screen this app knows".into()) };
    let (w, h) = fit(mw as usize, mh as usize, height);
    let mut a = s(&["-f", "x11grab", "-framerate", &fps.to_string(), "-video_size", &format!("{mw}x{mh}"), "-draw_mouse", "1", "-thread_queue_size", "64", "-i", &format!("{}+{x},{y}", display())]);
    if (w, h) != (mw as usize, mh as usize) { a.extend(s(&["-vf", &format!("scale={w}:{h}:flags=bilinear")])); }
    Ok(Input { args: a, w, h, feed: None })
}

// ── What the computer's playing ──────────────────────────────────────────────

static HEARD: Mutex<VecDeque<f32>> = Mutex::new(VecDeque::new());
static TAP: Mutex<Option<Stream>> = Mutex::new(None);
pub fn sound_start(_: &Want) -> Res<()> {
    sound_stop();
    if !crate::call::sound::there() { return Err("no PulseAudio or PipeWire sound server is running".into()); }
    *TAP.lock().unwrap() = Some(Stream::open("", Use::Tap(Box::new(|f| { let mut q = HEARD.lock().unwrap(); q.extend(f.iter().map(|s| *s as f32 / 32768.0)); let over = q.len().saturating_sub(48000 * 4); q.drain(..over); }))));
    Ok(())
}
pub fn sound_stop() { let t = TAP.lock().unwrap().take(); drop(t); HEARD.lock().unwrap().clear(); }
pub fn sound_ready() -> usize { HEARD.lock().unwrap().len() / 2 }
pub fn sound_read(out: &mut [f32]) -> usize { let mut q = HEARD.lock().unwrap(); let n = out.len().min(q.len()) / 2 * 2; for (o, v) in out.iter_mut().zip(q.drain(..n)) { *o = v; } n / 2 }
