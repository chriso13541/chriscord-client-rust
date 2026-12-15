//! The window on Linux: plain Xlib (on Wayland desktops it runs through
//! XWayland). It gives the app input as `Input` and takes a finished picture
//! to show; everything platform-specific is in this file.
//!
//! The window has no frame from the window manager: the app draws its own
//! title bar, and asks the window manager to do the moving and resizing.

use super::gfx::P;
use crate::net::ws::{poll, PollFd, Wake};
use std::path::PathBuf;
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString};
use std::ptr::{null, null_mut};

type XID = c_ulong;

/// An XEvent: 24 longs, read through the accessors below.
#[repr(C)]
#[derive(Clone, Copy)]
union Event { kind: c_int, pad: [c_long; 24], key: Key, conf: Conf, sel: Sel, req: Req, cm: Client, prop: Prop }
#[repr(C)]
#[derive(Clone, Copy)]
struct Key { kind: c_int, serial: c_ulong, sent: c_int, dpy: P, win: XID, root: XID, sub: XID, time: c_ulong, x: c_int, y: c_int, xr: c_int, yr: c_int, state: c_uint, code: c_uint, same: c_int }
#[repr(C)]
#[derive(Clone, Copy)]
struct Conf { kind: c_int, serial: c_ulong, sent: c_int, dpy: P, event: XID, win: XID, x: c_int, y: c_int, w: c_int, h: c_int }
#[repr(C)]
#[derive(Clone, Copy)]
struct Sel { kind: c_int, serial: c_ulong, sent: c_int, dpy: P, req: XID, sel: XID, target: XID, prop: XID, time: c_ulong }
#[repr(C)]
#[derive(Clone, Copy)]
struct Req { kind: c_int, serial: c_ulong, sent: c_int, dpy: P, owner: XID, req: XID, sel: XID, target: XID, prop: XID, time: c_ulong }
#[repr(C)]
#[derive(Clone, Copy)]
struct Prop { kind: c_int, serial: c_ulong, sent: c_int, dpy: P, win: XID, atom: XID, time: c_ulong, state: c_int }
#[repr(C)]
#[derive(Clone, Copy)]
struct Client { kind: c_int, serial: c_ulong, sent: c_int, dpy: P, win: XID, typ: XID, format: c_int, data: [c_long; 5] }

extern "C" {
    fn XInitThreads() -> c_int;
    fn XOpenDisplay(n: *const c_char) -> P;
    fn XDefaultScreen(d: P) -> c_int;
    fn XRootWindow(d: P, s: c_int) -> XID;
    fn XDefaultVisual(d: P, s: c_int) -> P;
    fn XCreateSimpleWindow(d: P, p: XID, x: c_int, y: c_int, w: c_uint, h: c_uint, b: c_uint, bc: c_ulong, bg: c_ulong) -> XID;
    fn XSelectInput(d: P, w: XID, m: c_long) -> c_int;
    fn XMapWindow(d: P, w: XID) -> c_int;
    fn XIconifyWindow(d: P, w: XID, s: c_int) -> c_int;
    fn XInternAtom(d: P, n: *const c_char, e: c_int) -> XID;
    fn XChangeProperty(d: P, w: XID, p: XID, t: XID, f: c_int, m: c_int, v: *const c_void, n: c_int) -> c_int;
    fn XGetWindowProperty(d: P, w: XID, p: XID, o: c_long, l: c_long, del: c_int, t: XID, at: *mut XID, af: *mut c_int, n: *mut c_ulong, left: *mut c_ulong, v: *mut *mut u8) -> c_int;
    fn XDeleteProperty(d: P, w: XID, p: XID) -> c_int;
    fn XSetWMProtocols(d: P, w: XID, p: *mut XID, n: c_int) -> c_int;
    fn XStoreName(d: P, w: XID, n: *const c_char) -> c_int;
    fn XPending(d: P) -> c_int;
    fn XNextEvent(d: P, e: *mut Event) -> c_int;
    fn XFilterEvent(e: *mut Event, w: XID) -> c_int;
    fn XSendEvent(d: P, w: XID, p: c_int, m: c_long, e: *mut Event) -> c_int;
    fn XFlush(d: P) -> c_int;
    fn XConnectionNumber(d: P) -> c_int;
    fn XFree(p: P) -> c_int;
    fn XUngrabPointer(d: P, t: c_ulong) -> c_int;
    fn XSetLocaleModifiers(m: *const c_char) -> *mut c_char;
    fn XOpenIM(d: P, db: P, n: *mut c_char, c: *mut c_char) -> P;
    fn XCreateIC(im: P, ...) -> P;
    fn XSetICFocus(ic: P);
    fn Xutf8LookupString(ic: P, e: *mut Event, b: *mut c_char, n: c_int, k: *mut XID, s: *mut c_int) -> c_int;
    fn XLookupString(e: *mut Event, b: *mut c_char, n: c_int, k: *mut XID, s: P) -> c_int;
    fn XCreateFontCursor(d: P, s: c_uint) -> XID;
    fn XDefineCursor(d: P, w: XID, c: XID) -> c_int;
    fn XSetSelectionOwner(d: P, s: XID, w: XID, t: c_ulong) -> c_int;
    fn XConvertSelection(d: P, s: XID, t: XID, p: XID, w: XID, tm: c_ulong) -> c_int;
    fn XGetDefault(d: P, p: *const c_char, o: *const c_char) -> *mut c_char;
    fn XSetWMNormalHints(d: P, w: XID, h: *const [c_long; 18]);
    fn XSetErrorHandler(f: extern "C" fn(P, P) -> c_int) -> P;
    fn setlocale(c: c_int, l: *const c_char) -> *mut c_char;
    fn cairo_xlib_surface_create(d: P, w: XID, v: P, x: c_int, y: c_int) -> P;
    fn cairo_xlib_surface_set_size(s: P, x: c_int, y: c_int);
    fn cairo_create(s: P) -> P;
    fn cairo_destroy(c: P);
    fn cairo_set_source_surface(c: P, s: P, x: f64, y: f64);
    fn cairo_paint(c: P);
    fn cairo_surface_flush(s: P);
}
extern "C" fn ignore(_: P, _: P) -> c_int { 0 } // a window that's just gone isn't worth exiting over

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum K { Enter, Back, Del, Left, Right, Up, Down, Home, End, PageUp, PageDown, Esc, Tab, Char(char) }
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Mods { pub ctrl: bool, pub shift: bool, pub alt: bool }

#[derive(Debug)]
pub enum Input {
    Redraw, Resized, Move(f64, f64), Leave, Down(f64, f64, u32, Mods), Up(f64, f64), Scroll(f64, Mods), Key(K, Mods), Text(String), Paste(String), PasteImage(Vec<u8>, &'static str), Files(Vec<PathBuf>), DragOver(bool), /** While `raw` is on: a key or mouse button by the name browsers give it, and whether it went down. */ Raw(String, bool), Focus(bool), Maximised(bool), Close,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cursor { Arrow, Hand, Text, EdgeX, EdgeY, Corner }

pub struct Window { d: P, w: XID, root: XID, ic: P, surf: P, atoms: [XID; N], cursors: [XID; 6], cursor: Cursor, pub pw: i32, pub ph: i32, pub dpi: f64, clip: String, time: c_ulong, last_press: (c_int, c_int), pub maximised: bool, incoming: Option<Incoming>, drag: Option<(XID, bool)>, clip_png: Vec<u8>, pub raw: bool }

/// Something big arriving in pieces (X's INCR): from where, as what, so far.
struct Incoming { sel: XID, target: XID, data: Vec<u8> }

const N: usize = 35;
const ATOMS: [&CStr; N] = [c"WM_PROTOCOLS", c"WM_DELETE_WINDOW", c"_MOTIF_WM_HINTS", c"_NET_WM_MOVERESIZE", c"CLIPBOARD", c"UTF8_STRING", c"TARGETS", c"CHRISCORD_PASTE", c"_NET_WM_NAME", c"_NET_WM_STATE", c"_NET_WM_STATE_MAXIMIZED_VERT", c"_NET_WM_STATE_MAXIMIZED_HORZ", c"WM_CLASS", c"_NET_WM_PID", c"_NET_WM_STATE_DEMANDS_ATTENTION", c"INCR",
    c"XdndAware", c"XdndEnter", c"XdndPosition", c"XdndStatus", c"XdndLeave", c"XdndDrop", c"XdndFinished", c"XdndSelection", c"XdndTypeList", c"XdndActionCopy", c"CHRISCORD_DROP",
    c"text/uri-list", c"x-special/gnome-copied-files", c"image/png", c"image/jpeg", c"image/gif", c"image/webp", c"image/bmp", c"_NET_WM_ICON"];
// Indexes into it, where a bare number would be a riddle.
const CLIP: usize = 4;
const UTF8: usize = 5;
const TARGETS: usize = 6;
const PASTE: usize = 7;
const INCR: usize = 15;
const DND: usize = 16; // XdndAware; Enter, Position, Status, Leave, Drop, Finished, Selection, TypeList, ActionCopy follow
const DROP: usize = 26;
const URIS: usize = 27;
const COPIED: usize = 28;
const IMAGES: usize = 29;
const ICON: usize = 34;
const MOST: usize = 64 << 20;
const A_STRING: XID = 31;

impl Window {
    pub fn open(w: i32, h: i32) -> Result<Window, String> {
        unsafe {
            setlocale(6, c"".as_ptr());
            XInitThreads();
            let d = XOpenDisplay(null());
            if d.is_null() { return Err("couldn't open a window: no X display (DISPLAY isn't set, or XWayland isn't running)".into()); }
            XSetErrorHandler(ignore);
            let (s, root) = (XDefaultScreen(d), XRootWindow(d, XDefaultScreen(d)));
            let dpi = XGetDefault(d, c"Xft".as_ptr(), c"dpi".as_ptr());
            let dpi = if dpi.is_null() { 96.0 } else { CStr::from_ptr(dpi).to_str().ok().and_then(|s| s.parse().ok()).unwrap_or(96.0) };
            let k: f64 = dpi / 96.0;
            let (w, h) = ((w as f64 * k) as i32, (h as f64 * k) as i32);
            let win = XCreateSimpleWindow(d, root, 0, 0, w as c_uint, h as c_uint, 0, 0, 0x0e1117);
            let a = ATOMS.map(|n| XInternAtom(d, n.as_ptr(), 0));
            XSelectInput(d, win, 1 | 2 | 4 | 8 | 0x20 | 0x40 | 0x8000 | 0x20000 | 0x200000 | 0x400000);
            XSetWMProtocols(d, win, [a[1]].as_mut_ptr(), 1);
            XChangeProperty(d, win, a[2], a[2], 32, 0, [2 as c_long, 0, 0, 0, 0].as_ptr().cast(), 5); // no frame
            XChangeProperty(d, win, a[12], A_STRING, 8, 0, b"chriscord-rust\0Chriscord-rust\0".as_ptr().cast(), 30);
            XChangeProperty(d, win, a[13], 6, 32, 0, [std::process::id() as c_long].as_ptr().cast(), 1);
            XChangeProperty(d, win, a[DND], 4, 32, 0, [5 as c_long].as_ptr().cast(), 1); // files can be dropped here
            let mut hints = [0 as c_long; 18];
            hints[0] = 16; // smallest size
            let hp = hints.as_mut_ptr() as *mut c_int;
            *hp.add(2 + 4) = (700.0 * k) as c_int;
            *hp.add(2 + 5) = (420.0 * k) as c_int;
            XSetWMNormalHints(d, win, &hints);
            XSetLocaleModifiers(c"".as_ptr());
            let mut im = XOpenIM(d, null_mut(), null_mut(), null_mut());
            if im.is_null() { XSetLocaleModifiers(c"@im=none".as_ptr()); im = XOpenIM(d, null_mut(), null_mut(), null_mut()); }
            let ic = if im.is_null() { null_mut() } else { XCreateIC(im, c"inputStyle".as_ptr(), 0x0408 as c_long, c"clientWindow".as_ptr(), win, c"focusWindow".as_ptr(), win, null::<c_char>()) };
            let surf = cairo_xlib_surface_create(d, win, XDefaultVisual(d, s), w, h);
            let cursors = [68, 60, 152, 108, 116, 14].map(|c| XCreateFontCursor(d, c));
            let mut x = Window { d, w: win, root, ic, surf, atoms: a, cursors, cursor: Cursor::Arrow, pw: w, ph: h, dpi: k, clip: String::new(), time: 0, last_press: (0, 0), maximised: false, incoming: None, drag: None, clip_png: vec![], raw: false };
            x.icon(super::gfx::Image::decode(include_bytes!("../../assets/icon.png"), 128.0));
            x.title("Chriscord Rust");
            XDefineCursor(d, win, x.cursors[0]);
            XMapWindow(d, win);
            XFlush(d);
            Ok(x)
        }
    }

    fn icon(&self, i: Option<super::gfx::Image>) {
        let Some((px, w, h)) = i.as_ref().map(|i| i.pixels()) else { return };
        // Width, height, then the pixels: not multiplied by their opacity.
        let mut v = vec![w as c_long, h as c_long];
        v.extend(px.iter().map(|p| { let a = p >> 24; if a == 0 { return 0; } let f = |s: u32| ((p >> s & 255) * 255 / a).min(255) << s; (a << 24 | f(16) | f(8) | f(0)) as c_long }));
        unsafe { XChangeProperty(self.d, self.w, self.atoms[ICON], 6, 32, 0, v.as_ptr().cast(), v.len() as c_int) };
    }

    pub fn title(&mut self, t: &str) {
        let Ok(c) = CString::new(t) else { return };
        unsafe { XStoreName(self.d, self.w, c.as_ptr()); XChangeProperty(self.d, self.w, self.atoms[8], self.atoms[5], 8, 0, c.as_ptr().cast(), t.len() as c_int) };
    }

    /// Shows a finished frame.
    pub fn present(&self, s: P) {
        unsafe { let c = cairo_create(self.surf); cairo_set_source_surface(c, s, 0.0, 0.0); cairo_paint(c); cairo_destroy(c); cairo_surface_flush(self.surf); XFlush(self.d) };
    }
    pub fn set_cursor(&mut self, c: Cursor) { if c != self.cursor { self.cursor = c; unsafe { XDefineCursor(self.d, self.w, self.cursors[c as usize]); XFlush(self.d) }; } }

    fn tell_wm(&self, typ: XID, data: [c_long; 5]) {
        let mut e = Event { pad: [0; 24] };
        e.cm = Client { kind: 33, serial: 0, sent: 1, dpy: self.d, win: self.w, typ, format: 32, data };
        unsafe { XSendEvent(self.d, self.root, 0, 0x180000, &mut e); XFlush(self.d) };
    }
    /// Hands a drag to the window manager: 8 moves, 0–7 resize from an edge
    /// (clockwise from the top left).
    pub fn drag(&self, dir: i64) {
        unsafe { XUngrabPointer(self.d, 0) };
        self.tell_wm(self.atoms[3], [self.last_press.0 as c_long, self.last_press.1 as c_long, dir, 1, 1]);
    }
    pub fn minimise(&self) { unsafe { XIconifyWindow(self.d, self.w, XDefaultScreen(self.d)); XFlush(self.d) }; }
    pub fn toggle_max(&self) { self.tell_wm(self.atoms[9], [2, self.atoms[10] as c_long, self.atoms[11] as c_long, 1, 0]); }
    pub fn attention(&self) { self.tell_wm(self.atoms[9], [1, self.atoms[14] as c_long, 0, 1, 0]); }

    /// Puts a picture (a PNG) on the clipboard.
    pub fn copy_picture(&mut self, png: Vec<u8>) { self.clip.clear(); self.clip_png = png; unsafe { XSetSelectionOwner(self.d, self.atoms[4], self.w, self.time); XFlush(self.d) }; }
    pub fn copy(&mut self, s: &str) { self.clip = s.into(); self.clip_png.clear(); unsafe { XSetSelectionOwner(self.d, self.atoms[4], self.w, self.time); XFlush(self.d) }; }
    /// Asks for what's on the clipboard: first what forms it comes in, then
    /// the best of them. It arrives as Paste, PasteImage or Files.
    pub fn ask_paste(&mut self) { self.incoming = None; self.want(CLIP, self.atoms[TARGETS], PASTE, self.time); }
    fn want(&self, sel: usize, target: XID, into: usize, time: c_ulong) { unsafe { XConvertSelection(self.d, self.atoms[sel], target, self.atoms[into], self.w, time); XFlush(self.d) }; }

    /// A selection that's arrived whole.
    fn arrived(&mut self, sel: XID, target: XID, b: Vec<u8>, out: &mut Vec<Input>) {
        let a = self.atoms;
        if sel == a[DND + 7] {
            let files = files_in(&b);
            if let Some((from, _)) = self.drag.take() { self.tell(from, a[DND + 6], [self.w as c_long, !files.is_empty() as c_long, if files.is_empty() { 0 } else { a[DND + 9] as c_long }, 0, 0]); }
            out.push(Input::DragOver(false));
            if !files.is_empty() { out.push(Input::Files(files)); }
        } else if target == a[TARGETS] {
            let has: Vec<XID> = b.chunks_exact(8).map(|c| u64::from_ne_bytes(c.try_into().unwrap())).collect();
            // Copied files come as text too, and a picture as nothing else;
            // cells from a spreadsheet come as both, and are wanted as text.
            let order = [URIS, COPIED, UTF8].into_iter().chain(IMAGES..ICON);
            self.want(CLIP, order.map(|i| a[i]).find(|t| has.contains(t)).unwrap_or(a[UTF8]), PASTE, self.time);
        } else if target == a[URIS] || target == a[COPIED] {
            let files = files_in(&b);
            if files.is_empty() { self.want(CLIP, a[UTF8], PASTE, self.time); } else { out.push(Input::Files(files)); } // (links, not files)
        } else if let Some(i) = (IMAGES..ICON).find(|i| a[*i] == target) {
            if !b.is_empty() { out.push(Input::PasteImage(b, ATOMS[i].to_str().unwrap_or("image/png"))); }
        } else if !b.is_empty() { out.push(Input::Paste(String::from_utf8_lossy(&b).into())); }
    }

    fn tell(&self, to: XID, typ: XID, data: [c_long; 5]) {
        let mut e = Event { pad: [0; 24] };
        e.cm = Client { kind: 33, serial: 0, sent: 1, dpy: self.d, win: to, typ, format: 32, data };
        unsafe { XSendEvent(self.d, to, 0, 0, &mut e); XFlush(self.d) };
    }

    /// The drag-and-drop messages (XDND) of whoever's dragging over us.
    unsafe fn dragging(&mut self, m: Client, out: &mut Vec<Input>) {
        let (a, from) = (self.atoms, m.data[0] as XID);
        let Some(what) = (1..6).find(|i| m.typ == a[DND + i]) else { return };
        match what {
            1 => {
                let types: Vec<XID> = if m.data[1] & 1 != 0 { self.read(from, a[DND + 8], false).1.chunks_exact(8).map(|c| u64::from_ne_bytes(c.try_into().unwrap())).collect() } else { m.data[2..].iter().map(|t| *t as XID).collect() };
                self.drag = Some((from, types.contains(&a[URIS])));
            }
            2 => if let Some((_, files)) = self.drag {
                self.tell(from, a[DND + 3], [self.w as c_long, files as c_long | 2, 0, 0, if files { a[DND + 9] as c_long } else { 0 }]);
                out.push(Input::DragOver(files));
            },
            4 => { self.drag = None; out.push(Input::DragOver(false)); }
            5 => match self.drag {
                Some((_, true)) => self.want(DND + 7, a[URIS], DROP, m.data[2] as c_ulong),
                _ => { self.drag = None; self.tell(from, a[DND + 6], [self.w as c_long, 0, 0, 0, 0]); out.push(Input::DragOver(false)); }
            },
            _ => {}
        }
    }

    /// Waits for input (or the wake pipe, or `ms`), then gives all there is.
    pub fn wait(&mut self, wake: &Wake, ms: i32) -> Vec<Input> {
        let mut out = vec![];
        unsafe {
            if XPending(self.d) == 0 {
                let mut f = [PollFd { fd: XConnectionNumber(self.d), events: 1, revents: 0 }, PollFd { fd: wake.fd(), events: 1, revents: 0 }];
                poll(f.as_mut_ptr(), 2, ms);
                if f[1].revents != 0 { wake.drain(); }
            }
            while XPending(self.d) > 0 {
                let mut e = Event { pad: [0; 24] };
                XNextEvent(self.d, &mut e);
                if XFilterEvent(&mut e, 0) != 0 { continue; }
                self.event(e, &mut out);
            }
        }
        out
    }

    unsafe fn event(&mut self, mut e: Event, out: &mut Vec<Input>) {
        let mods = |s: c_uint| Mods { shift: s & 1 != 0, ctrl: s & 4 != 0, alt: s & 8 != 0 };
        match e.kind {
            2 | 3 if self.raw => { self.time = e.key.time; if let Some(c) = code_name(e.key.code) { out.push(Input::Raw(c, e.kind == 2)); } }
            2 => {
                self.time = e.key.time;
                let m = mods(e.key.state);
                let (mut b, mut sym, mut st) = ([0u8; 64], 0, 0);
                let n = if self.ic.is_null() { XLookupString(&mut e, b.as_mut_ptr().cast(), 64, &mut sym, null_mut()) } else { Xutf8LookupString(self.ic, &mut e, b.as_mut_ptr().cast(), 64, &mut sym, &mut st) };
                let key = match sym {
                    0xff0d | 0xff8d => Some(K::Enter), 0xff08 => Some(K::Back), 0xffff | 0xff9f => Some(K::Del), 0xff51 | 0xff96 => Some(K::Left), 0xff53 | 0xff98 => Some(K::Right),
                    0xff52 | 0xff97 => Some(K::Up), 0xff54 | 0xff99 => Some(K::Down), 0xff50 | 0xff95 => Some(K::Home), 0xff57 | 0xff9c => Some(K::End),
                    0xff55 => Some(K::PageUp), 0xff56 => Some(K::PageDown), 0xff1b => Some(K::Esc), 0xff09 | 0xfe20 => Some(K::Tab),
                    0x20..=0x7e if m.ctrl => Some(K::Char((sym as u8 as char).to_ascii_lowercase())),
                    _ => None,
                };
                if let Some(k) = key { return out.push(Input::Key(k, m)); }
                let t = String::from_utf8_lossy(&b[..n.clamp(0, 64) as usize]).chars().filter(|c| !c.is_control()).collect::<String>();
                if !t.is_empty() && !m.ctrl && !m.alt { out.push(Input::Text(t)); }
            }
            4 => {
                self.time = e.key.time;
                self.last_press = (e.key.xr, e.key.yr);
                let m = mods(e.key.state);
                match e.key.code { 4 => out.push(Input::Scroll(1.0, m)), 5 => out.push(Input::Scroll(-1.0, m)), 6 | 7 => {} b if self.raw && b != 1 && b != 3 => out.push(Input::Raw(match b { 2 => "Mouse3", 8 => "Mouse4", _ => "Mouse5" }.into(), true)), b => out.push(Input::Down(e.key.x as f64, e.key.y as f64, b, m)) }
            }
            5 => if e.key.code == 1 { out.push(Input::Up(e.key.x as f64, e.key.y as f64)) },
            6 => { if let Some(Input::Move(..)) = out.last() { out.pop(); } out.push(Input::Move(e.key.x as f64, e.key.y as f64)); }
            8 => out.push(Input::Leave),
            9 | 10 => { if e.kind == 9 && !self.ic.is_null() { XSetICFocus(self.ic); } out.push(Input::Focus(e.kind == 9)); }
            12 => out.push(Input::Redraw),
            22 => if (e.conf.w, e.conf.h) != (self.pw, self.ph) {
                (self.pw, self.ph) = (e.conf.w, e.conf.h);
                cairo_xlib_surface_set_size(self.surf, self.pw, self.ph);
                out.push(Input::Resized);
            },
            28 if e.prop.atom == self.atoms[9] => {
                let b = self.read(self.w, self.atoms[9], false).1;
                let max = b.chunks_exact(8).any(|c| u64::from_ne_bytes(c.try_into().unwrap()) == self.atoms[10]);
                if max != self.maximised { self.maximised = max; out.push(Input::Maximised(max)); }
            }
            // The next piece of something big; an empty one is the end.
            28 if e.prop.state == 0 && self.incoming.is_some() && (e.prop.atom == self.atoms[PASTE] || e.prop.atom == self.atoms[DROP]) => {
                let b = self.read(self.w, e.prop.atom, true).1;
                let mut i = self.incoming.take().unwrap();
                if b.is_empty() { self.arrived(i.sel, i.target, i.data, out); }
                else if i.data.len() + b.len() <= MOST { i.data.extend(b); self.incoming = Some(i); }
            }
            33 => if e.cm.typ == self.atoms[0] { if e.cm.data[0] as XID == self.atoms[1] { out.push(Input::Close) } } else { self.dragging(e.cm, out) },
            31 => {
                let s = e.sel;
                if s.prop == 0 { // not to be had in that form
                    if s.target == self.atoms[TARGETS] { self.want(CLIP, self.atoms[UTF8], PASTE, self.time); }
                    if s.sel == self.atoms[DND + 7] { self.arrived(s.sel, s.target, vec![], out); }
                    return;
                }
                let (t, b) = self.read(self.w, s.prop, true);
                if t == self.atoms[INCR] { self.incoming = Some(Incoming { sel: s.sel, target: s.target, data: vec![] }); } else { self.arrived(s.sel, s.target, b, out); }
            }
            30 => { // someone pasting what was copied here
                let q = e.req;
                let mut a = Event { pad: [0; 24] };
                let prop = if q.prop == 0 { q.target } else { q.prop };
                let ok = if !self.clip_png.is_empty() {
                    let png = self.atoms[IMAGES];
                    if q.target == self.atoms[6] { XChangeProperty(self.d, q.req, prop, 4, 32, 0, [self.atoms[6], png].as_ptr().cast(), 2); true }
                    else if q.target == png { XChangeProperty(self.d, q.req, prop, png, 8, 0, self.clip_png.as_ptr().cast(), self.clip_png.len() as c_int); true } else { false }
                } else if q.target == self.atoms[6] { XChangeProperty(self.d, q.req, prop, 4, 32, 0, [self.atoms[6], self.atoms[5], A_STRING].as_ptr().cast(), 3); true }
                    else if q.target == self.atoms[5] || q.target == A_STRING { XChangeProperty(self.d, q.req, prop, q.target, 8, 0, self.clip.as_ptr().cast(), self.clip.len() as c_int); true } else { false };
                a.sel = Sel { kind: 31, serial: 0, sent: 1, dpy: self.d, req: q.req, sel: q.sel, target: q.target, prop: if ok { prop } else { 0 }, time: q.time };
                XSendEvent(self.d, q.req, 0, 0, &mut a);
                XFlush(self.d);
            }
            _ => {}
        }
    }

    /// A window's property: its type and bytes. Reading with `del` also says
    /// "got it", which is what brings the next piece of something big.
    unsafe fn read(&self, w: XID, p: XID, del: bool) -> (XID, Vec<u8>) {
        let (mut t, mut f, mut n, mut left, mut v) = (0, 0, 0, 0, null_mut());
        if XGetWindowProperty(self.d, w, p, 0, MOST as c_long / 4, 0, 0, &mut t, &mut f, &mut n, &mut left, &mut v) != 0 || v.is_null() { return (0, vec![]); }
        let size = match f { 8 => 1, 16 => 2, _ => 8 };
        let b = std::slice::from_raw_parts(v, n as usize * size).to_vec();
        XFree(v.cast());
        if del { XDeleteProperty(self.d, w, p); XFlush(self.d); }
        (t, b)
    }
}

/// A key by the name browsers give it (KeyboardEvent.code), which is how
/// keybinds are kept: where it is on the keyboard, whatever it types.
fn code_name(x: c_uint) -> Option<String> {
    const ROWS: &[(u32, &str)] = &[(9, "Escape"), (20, "Minus Equal Backspace Tab"), (34, "BracketLeft BracketRight Enter ControlLeft"), (47, "Semicolon Quote Backquote ShiftLeft Backslash"), (59, "Comma Period Slash ShiftRight NumpadMultiply AltLeft Space CapsLock"),
        (77, "NumLock ScrollLock Numpad7 Numpad8 Numpad9 NumpadSubtract Numpad4 Numpad5 Numpad6 NumpadAdd Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal"), (94, "IntlBackslash F11 F12"),
        (104, "NumpadEnter ControlRight NumpadDivide PrintScreen AltRight"), (110, "Home ArrowUp PageUp ArrowLeft ArrowRight End ArrowDown PageDown Insert Delete"), (121, "AudioVolumeMute AudioVolumeDown AudioVolumeUp"), (127, "Pause"), (133, "MetaLeft MetaRight ContextMenu"), (171, "MediaTrackNext MediaPlayPause MediaTrackPrevious MediaStop")];
    if let (Some(c), true) = (("QWERTYUIOP".chars().nth(x.wrapping_sub(24) as usize)).or("ASDFGHJKL".chars().nth(x.wrapping_sub(38) as usize)).or("ZXCVBNM".chars().nth(x.wrapping_sub(52) as usize)), true) { return Some(format!("Key{c}")); }
    match x { 10..=19 => return Some(format!("Digit{}", (x - 9) % 10)), 67..=76 => return Some(format!("F{}", x - 66)), 191..=202 => return Some(format!("F{}", x - 178)), _ => {} }
    ROWS.iter().find_map(|(at, names)| names.split(' ').nth(x.checked_sub(*at)? as usize)).map(String::from)
}

/// The local files in a list of addresses (text/uri-list, or what file
/// managers copy, which starts with "copy" or "cut").
fn files_in(b: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    String::from_utf8_lossy(b).split(['\r', '\n', '\0']).filter_map(|l| {
        let p = l.trim().strip_prefix("file://")?;
        let p = &p.as_bytes()[p.find('/')?..]; // past a host name, if it says one
        let (mut out, mut i) = (vec![], 0);
        while i < p.len() {
            let h = (p[i] == b'%').then(|| p.get(i + 1..i + 3)).flatten().and_then(|h| crate::util::unhex(std::str::from_utf8(h).ok()?));
            match h { Some(h) => { out.push(h[0]); i += 3; } None => { out.push(p[i]); i += 1; } }
        }
        Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
    }).collect()
}

#[cfg(test)]
#[test]
fn key_names() {
    for (x, n) in [(24, "KeyQ"), (38, "KeyA"), (46, "KeyL"), (58, "KeyM"), (10, "Digit1"), (19, "Digit0"), (67, "F1"), (96, "F12"), (37, "ControlLeft"), (105, "ControlRight"), (65, "Space"), (50, "ShiftLeft"), (119, "Delete"), (191, "F13"), (49, "Backquote"), (135, "ContextMenu")] { assert_eq!(code_name(x).as_deref(), Some(n)); }
    assert_eq!(code_name(8), None);
}

#[cfg(test)]
#[test]
fn dropped_files() {
    assert_eq!(files_in(b"# x\r\nfile:///a%20b/%C3%A9.png\r\nhttps://x/y\r\nfile://host/c%\r\n"), [PathBuf::from("/a b/\u{e9}.png"), "/c%".into()]);
    assert_eq!(files_in(b"copy\nfile:///tmp/x"), [PathBuf::from("/tmp/x")]);
}
