//! The window, the same on every system: winit opens it and says what the
//! mouse and keyboard do, softbuffer puts a finished picture in it. Neither
//! needs a graphics card. It gives the app input as `Input`; everything that
//! depends on the platform is in this file.
//!
//! The window has no frame from the system: the app draws its own title bar,
//! and asks the system to do the moving and resizing.
//!
//! On Linux it's an X11 window (through XWayland on Wayland desktops), where
//! files can be dropped on it; CHRISCORD_WAYLAND=1 has it speak Wayland
//! itself when built with the `wayland` feature.

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey, PhysicalKey};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::{CursorIcon, ResizeDirection, UserAttentionType, WindowId};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum K { Enter, Back, Del, Left, Right, Up, Down, Home, End, PageUp, PageDown, Esc, Tab, Char(char) }
/// `ctrl` is ⌘ on a Mac.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Mods { pub ctrl: bool, pub shift: bool, pub alt: bool }

#[derive(Debug)]
pub enum Input {
    Redraw, Resized, Move(f64, f64), Leave, Down(f64, f64, u32, Mods), Up(f64, f64),
    /// How far, in the app's own pixels; whether it's from a wheel with
    /// notches (which is smoothed) or a touchpad (which is smooth already).
    Scroll(f64, bool, Mods),
    Key(K, Mods), Text(String), Paste(String), PasteImage(Vec<u8>, &'static str), Files(Vec<PathBuf>), DragOver(bool),
    /// While `raw` is on: a key or mouse button by the name browsers give it, and whether it went down.
    Raw(String, bool),
    Focus(bool), Maximised(bool), Close,
    /// None of the window can be seen: it's minimised, or (where that's said) covered.
    Unseen(bool),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cursor { Arrow, Hand, Text, EdgeX, EdgeY, Corner, Hidden }

/// Where a window is: its place and size when it isn't maximised, in the screen's own pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place { pub x: i32, pub y: i32, pub w: u32, pub h: u32, pub max: bool }
/// How it opens. (Hidden: there's only the tray's icon.)
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Start { Shown, Minimised, Hidden }

type Pane = softbuffer::Surface<Rc<winit::window::Window>, Rc<winit::window::Window>>;

pub struct Window {
    /// How long the screen shows a frame, and how long the last took to show (ms).
    rate: i32, pub took: f64,
    ev: Option<EventLoop<()>>, win: Rc<winit::window::Window>, pane: Pane, clip: Option<arboard::Clipboard>,
    pub pw: i32, pub ph: i32, pub dpi: f64, cursor: Cursor, pub maximised: bool, pub raw: bool,
    mods: Mods, at: (f64, f64), out: Vec<Input>, dropped: Vec<PathBuf>,
    /// In the tray; to be maximised when it's back; where it is, and whether it's been moved since that was looked at.
    pub hidden: bool, to_max: bool, place: Option<Place>, pub moved: bool,
    /// What's in the window now, to send only what's changed.
    shown: Vec<u32>,
}

/// Wakes the window from another thread.
#[derive(Clone)]
pub struct Wake(Arc<EventLoopProxy<()>>);
impl Wake { pub fn wake(&self) { let _ = self.0.send_event(()); } }

struct Opening { size: (i32, i32), place: Option<Place>, start: Start, got: Option<Result<(Rc<winit::window::Window>, Pane), String>> }
impl ApplicationHandler for Opening {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.got.is_some() { return; }
        let icon = super::gfx::Image::decode(include_bytes!("../../assets/icon.png"), 128.0).and_then(|i| winit::window::Icon::from_rgba(i.rgba(), i.w as u32, i.h as u32).ok());
        let a = winit::window::Window::default_attributes().with_title("Chriscord Rust").with_decorations(false).with_window_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(self.size.0, self.size.1)).with_min_inner_size(winit::dpi::LogicalSize::new(700, 420)).with_visible(false);
        #[cfg(target_os = "linux")]
        let a = { use winit::platform::x11::WindowAttributesExtX11; a.with_name("Chriscord-rust", "chriscord-rust") };
        #[cfg(windows)]
        let a = { use winit::platform::windows::WindowAttributesExtWindows; a.with_undecorated_shadow(true) };
        // Only where there's still a screen to show it, and a piece to hold it by.
        self.place = self.place.filter(|p| el.available_monitors().any(|m| { let (a, s) = (m.position(), m.size()); p.x + p.w as i32 > a.x + 80 && p.x + 80 < a.x + s.width as i32 && p.y >= a.y - 10 && p.y + 40 < a.y + s.height as i32 }));
        let a = if let Some(p) = self.place { a.with_position(winit::dpi::PhysicalPosition::new(p.x, p.y)).with_inner_size(winit::dpi::PhysicalSize::new(p.w, p.h)) } else { a };
        self.got = Some((|| {
            let w = Rc::new(el.create_window(a).map_err(|e| e.to_string())?);
            let c = softbuffer::Context::new(w.clone()).map_err(|e| e.to_string())?;
            let p = softbuffer::Surface::new(&c, w.clone()).map_err(|e| e.to_string())?;
            let max = self.place.is_some_and(|p| p.max);
            if self.start != Start::Hidden {
                if cfg!(windows) && self.start == Start::Minimised { w.set_minimized(true); }
                w.set_visible(true);
                if max && self.start == Start::Shown { w.set_maximized(true); }
                if self.start == Start::Minimised { w.set_minimized(true); }
            }
            w.set_ime_allowed(true);
            Ok((w, p))
        })());
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

impl Window {
    pub fn open(w: i32, h: i32, place: Option<Place>, start: Start) -> Result<Window, String> {
        let mut b = EventLoop::builder();
        #[cfg(target_os = "linux")]
        if std::env::var_os("DISPLAY").is_some() && std::env::var_os("CHRISCORD_WAYLAND").is_none() { use winit::platform::x11::EventLoopBuilderExtX11; b.with_x11(); }
        let mut ev = b.build().map_err(|e| format!("couldn't open a window: {e}"))?;
        let mut o = Opening { size: (w, h), place, start, got: None };
        for _ in 0..200 { ev.pump_app_events(Some(Duration::from_millis(10)), &mut o); if o.got.is_some() { break; } }
        let place = o.place;
        let (win, pane) = o.got.unwrap_or(Err("the desktop didn't answer".into())).map_err(|e| format!("couldn't open a window: {e}"))?;
        let s = win.inner_size();
        Ok(Window { pw: s.width.max(1) as i32, ph: s.height.max(1) as i32, dpi: win.scale_factor(), rate: Self::rate(&win), took: 0.0, maximised: win.is_maximized(), ev: Some(ev), win, pane, clip: None, cursor: Cursor::Arrow, raw: false, mods: Mods::default(), at: (-1.0, -1.0), out: vec![], dropped: vec![], shown: vec![], hidden: start == Start::Hidden, to_max: start != Start::Shown && place.is_some_and(|p| p.max), place, moved: false })
    }
    pub fn waker(&self) -> Wake { Wake(Arc::new(self.ev.as_ref().unwrap().create_proxy())) }

    pub fn title(&mut self, t: &str) { self.win.set_title(t); }

    /// Shows a finished frame: only the part that differs is sent.
    pub fn present(&mut self, px: &[u32]) { let t = std::time::Instant::now(); self.show(px); self.took = t.elapsed().as_secs_f64() * 1000.0; }
    fn show(&mut self, px: &[u32]) {
        let (w, h) = (self.pw as usize, self.ph as usize);
        if px.len() != w * h { return; }
        let same = self.shown.len() == px.len();
        // What's changed: these rows, and in them these columns. (While the
        // chat scrolls, that leaves out the panels beside it.)
        let (mut a, mut b, mut x0, mut x1) = (0, h, 0, w);
        if same {
            let row = |y: usize| y * w..(y + 1) * w;
            let Some(first) = (0..h).find(|y| self.shown[row(*y)] != px[row(*y)]) else { return };
            a = first;
            b = (a..h).rev().find(|y| self.shown[row(*y)] != px[row(*y)]).unwrap_or(a) + 1;
            (x0, x1) = (w, 0);
            for (o, n) in self.shown[a * w..b * w].chunks_exact(w).zip(px[a * w..b * w].chunks_exact(w)) {
                if o[..x0] != n[..x0] { x0 = o.iter().zip(n).position(|(o, n)| o != n).unwrap_or(0); }
                if o[x1..] != n[x1..] { x1 = w - o.iter().rev().zip(n.iter().rev()).position(|(o, n)| o != n).unwrap_or(0); }
            }
        } else if self.pane.resize(NonZeroU32::new(w as u32).unwrap(), NonZeroU32::new(h as u32).unwrap()).is_err() { return; }
        let Ok(mut buf) = self.pane.buffer_mut() else { return };
        // An older buffer is behind by more than this frame's changes.
        if buf.age() != 1 { (a, b, x0, x1) = (0, h, 0, w); }
        for (d, s) in buf[a * w..b * w].chunks_exact_mut(w).zip(px[a * w..b * w].chunks_exact(w)) { for (d, s) in d[x0..x1].iter_mut().zip(&s[x0..x1]) { *d = s & 0xffffff; } }
        let n = |v: usize| NonZeroU32::new(v.max(1) as u32).unwrap();
        self.win.pre_present_notify();
        if buf.present_with_damage(&[softbuffer::Rect { x: x0 as u32, y: a as u32, width: n(x1 - x0), height: n(b - a) }]).is_err() { self.shown.clear(); return; }
        if same { for (d, s) in self.shown[a * w..b * w].chunks_exact_mut(w).zip(px[a * w..b * w].chunks_exact(w)) { d[x0..x1].copy_from_slice(&s[x0..x1]); } } else { self.shown = px.to_vec(); }
    }

    /// How long this screen shows a frame, in ms.
    pub fn frame_ms(&self) -> i32 { self.rate }
    fn rate(w: &winit::window::Window) -> i32 { w.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(16, |r| (1_000_000 / r.clamp(24_000, 250_000)) as i32) }
    /// Windows: waits until the desktop has shown this one, so each is on
    /// screen for the same time. Elsewhere a timer does it.
    pub fn next_frame(&self) -> bool {
        #[cfg(windows)]
        {
            #[link(name = "dwmapi")]
            unsafe extern "system" { fn DwmFlush() -> i32; }
            let t = std::time::Instant::now();
            // (One that comes back at once didn't wait for anything.)
            return unsafe { DwmFlush() } == 0 && t.elapsed() > Duration::from_micros(500);
        }
        #[cfg(not(windows))]
        false
    }
    pub fn set_cursor(&mut self, c: Cursor) {
        if c == self.cursor { return; }
        if (c == Cursor::Hidden) != (self.cursor == Cursor::Hidden) { self.win.set_cursor_visible(c != Cursor::Hidden); }
        self.cursor = c;
        self.win.set_cursor(match c { Cursor::Arrow | Cursor::Hidden => CursorIcon::Default, Cursor::Hand => CursorIcon::Pointer, Cursor::Text => CursorIcon::Text, Cursor::EdgeX => CursorIcon::EwResize, Cursor::EdgeY => CursorIcon::NsResize, Cursor::Corner => CursorIcon::NwseResize });
    }
    /// Hands a drag to the system: 8 moves, 0–7 resize from an edge
    /// (clockwise from the top left).
    pub fn drag(&self, dir: i64) {
        use ResizeDirection::*;
        let _ = if dir == 8 { self.win.drag_window() } else { self.win.drag_resize_window([NorthWest, North, NorthEast, East, SouthEast, South, SouthWest, West][dir as usize & 7]) };
    }
    /// All of the screen it's on, or back to how it was.
    pub fn fullscreen(&self, on: bool) { self.win.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None))); }
    pub fn minimise(&self) { self.win.set_minimized(true); }
    /// Whether it can be hidden: Wayland itself has no way to.
    pub fn can_hide(&self) -> bool { use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle}; !self.win.window_handle().is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_))) }
    /// Out of sight, with only the tray's icon left.
    pub fn hide(&mut self) {
        self.placed();
        self.to_max = self.win.is_maximized();
        self.hidden = true;
        self.win.set_visible(false);
        self.out.push(Input::Unseen(true));
    }
    /// Back, as it was, and in front of the others.
    pub fn reveal(&mut self) {
        let was = std::mem::take(&mut self.hidden);
        if was {
            self.win.set_visible(true);
            // (Desktops put a window that's back wherever they like.)
            if let (false, Some(p)) = (cfg!(windows), self.place) { self.win.set_outer_position(winit::dpi::PhysicalPosition::new(p.x, p.y)); }
            self.shown.clear();
        }
        if self.win.is_minimized() != Some(false) { self.win.set_minimized(false); }
        if std::mem::take(&mut self.to_max) { self.win.set_maximized(true); }
        self.win.focus_window();
        #[cfg(target_os = "linux")]
        self.to_front();
        self.out.extend([Input::Unseen(false), Input::Redraw]);
    }
    /// winit asks as a program would, which KDE may answer with only a
    /// flashing taskbar. This asks as the taskbar does: it's been clicked.
    #[cfg(target_os = "linux")]
    fn to_front(&self) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use x11rb::{connection::Connection, protocol::xproto::*};
        let Some(RawWindowHandle::Xlib(h)) = self.win.window_handle().ok().map(|h| h.as_raw()) else { return };
        let Ok((c, n)) = x11rb::connect(None) else { return };
        let Some(a) = c.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok().and_then(|a| a.reply().ok()) else { return };
        let _ = c.send_event(false, c.setup().roots[n].root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ClientMessageEvent::new(32, h.window as u32, a.atom, [2u32, 0, 0, 0, 0]));
        let _ = c.flush();
    }
    /// Where it is, to open there again. (Maximised, minimised or hidden, it
    /// keeps where it was before.)
    pub fn placed(&mut self) -> Option<Place> {
        self.moved = false;
        if self.hidden || self.win.fullscreen().is_some() || self.win.is_minimized() == Some(true) { return self.place; }
        let max = self.win.is_maximized();
        if max { if let Some(p) = &mut self.place { p.max = true; } return self.place; }
        if let Ok(at) = self.win.outer_position() { let s = self.win.inner_size(); if s.width >= 200 && s.height >= 200 { self.place = Some(Place { x: at.x, y: at.y, w: s.width, h: s.height, max: false }); } }
        self.place
    }
    pub fn toggle_max(&self) { self.win.set_maximized(!self.win.is_maximized()); }
    pub fn attention(&self) { self.win.request_user_attention(Some(UserAttentionType::Informational)); }
    /// Where what's being typed goes, for input methods to put their list by.
    pub fn typing_at(&self, x: f64, y: f64, h: f64) { self.win.set_ime_cursor_area(winit::dpi::PhysicalPosition::new(x, y), winit::dpi::PhysicalSize::new(1.0, h)); }

    // ── The clipboard ────────────────────────────────────────────────────────

    fn clip(&mut self) -> Option<&mut arboard::Clipboard> { if self.clip.is_none() { self.clip = arboard::Clipboard::new().ok(); } self.clip.as_mut() }
    pub fn copy(&mut self, s: &str) { if let Some(c) = self.clip() { let _ = c.set_text(s); } }
    pub fn copy_picture(&mut self, i: &super::gfx::Image) { let d = arboard::ImageData { width: i.w as usize, height: i.h as usize, bytes: i.rgba().into() }; if let Some(c) = self.clip() { let _ = c.set_image(d); } }
    /// What's on the clipboard, as Paste, PasteImage or Files. Copied files
    /// come as text too, and cells from a spreadsheet as a picture too.
    pub fn ask_paste(&mut self) {
        let Some(c) = self.clip() else { return };
        let got = if let Some(f) = c.get().file_list().ok().filter(|f| !f.is_empty()) { Input::Files(f) }
            else if let Some(t) = c.get_text().ok().filter(|t| !t.is_empty()) { Input::Paste(t) }
            else if let Ok(i) = c.get_image() { Input::PasteImage(super::gfx::Image::from_rgba(&i.bytes, i.width, i.height).png(), "image/png") }
            else { return };
        self.out.push(got);
    }

    /// Waits for input (or being woken, or `ms`), then gives all there is.
    pub fn wait(&mut self, ms: i32) -> Vec<Input> {
        let mut ev = self.ev.take().unwrap();
        let d = if !self.out.is_empty() { Some(Duration::ZERO) } else if ms < 0 { None } else { Some(Duration::from_millis(ms as u64)) };
        if let winit::platform::pump_events::PumpStatus::Exit(_) = ev.pump_app_events(d, self) { self.out.push(Input::Close); }
        self.ev = Some(ev);
        if !self.dropped.is_empty() { self.out.push(Input::DragOver(false)); let f = std::mem::take(&mut self.dropped); self.out.push(Input::Files(f)); }
        let mut all = std::mem::take(&mut self.out);
        // (Going, it can still say it's seen.)
        if self.hidden { for i in &mut all { if matches!(i, Input::Unseen(_) | Input::Redraw) { *i = Input::Unseen(true); } } }
        all
    }
}

impl ApplicationHandler for Window {
    fn resumed(&mut self, _: &ActiveEventLoop) {}
    fn new_events(&mut self, el: &ActiveEventLoop, _: StartCause) { el.set_control_flow(ControlFlow::Wait); }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        match e {
            WindowEvent::CloseRequested => self.out.push(Input::Close),
            WindowEvent::RedrawRequested => { self.shown.clear(); self.out.push(Input::Unseen(false)); self.out.push(Input::Redraw); }
            WindowEvent::Occluded(o) => self.out.push(Input::Unseen(o)),
            WindowEvent::Resized(s) => {
                self.moved = true;
                // (What Windows makes of a minimised one.)
                if cfg!(windows) { self.out.push(Input::Unseen(s.width == 0 || s.height == 0)); }
                if (s.width as i32, s.height as i32) != (self.pw, self.ph) && s.width > 0 && s.height > 0 { (self.pw, self.ph) = (s.width as i32, s.height as i32); self.out.push(Input::Resized); }
                let m = self.win.is_maximized();
                if m != self.maximised { self.maximised = m; self.out.push(Input::Maximised(m)); }
            }
            WindowEvent::Moved(_) => { self.rate = Self::rate(&self.win); self.moved = true; }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => { self.dpi = scale_factor; self.rate = Self::rate(&self.win); self.out.push(Input::Resized); }
            // (X11 doesn't say it's been minimised. One that's in front is always
            // taken to be seen: better to draw for nobody than not to draw.)
            WindowEvent::Focused(f) => { let min = !f && self.win.is_minimized() == Some(true); self.out.extend([Input::Unseen(min), Input::Focus(f)]); }
            WindowEvent::ModifiersChanged(m) => { let s = m.state(); self.mods = Mods { ctrl: if cfg!(target_os = "macos") { s.super_key() } else { s.control_key() }, shift: s.shift_key(), alt: s.alt_key() }; }
            WindowEvent::CursorMoved { position: p, .. } => { self.at = (p.x, p.y); if let Some(Input::Move(..)) = self.out.last() { self.out.pop(); } self.out.push(Input::Move(p.x, p.y)); }
            WindowEvent::CursorLeft { .. } => self.out.push(Input::Leave),
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                let (x, y) = self.at;
                let n = match button { MouseButton::Left => 1, MouseButton::Middle => 2, MouseButton::Right => 3, MouseButton::Back => 8, MouseButton::Forward => 9, MouseButton::Other(n) => n as u32 + 8 };
                if self.raw && n != 1 && n != 3 { self.out.push(Input::Raw(match n { 2 => "Mouse3", 8 => "Mouse4", _ => "Mouse5" }.into(), down)); }
                else if down { self.out.push(Input::Down(x, y, n, self.mods)); } else if n == 1 { self.out.push(Input::Up(x, y)); }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (d, notch) = match delta { // (Part of a notch is a touchpad, or a wheel that's as smooth as one.)
                    MouseScrollDelta::LineDelta(_, y) => (y as f64 * 80.0, y.fract() == 0.0), MouseScrollDelta::PixelDelta(p) => (p.y / self.dpi, false) };
                if d == 0.0 { return; }
                if let Some(Input::Scroll(all, n, m)) = self.out.last_mut() { if *n == notch && *m == self.mods { *all += d; return; } }
                self.out.push(Input::Scroll(d, notch, self.mods));
            }
            WindowEvent::Ime(Ime::Commit(t)) => self.out.push(Input::Text(t)),
            WindowEvent::HoveredFile(_) => self.out.push(Input::DragOver(true)),
            WindowEvent::HoveredFileCancelled => self.out.push(Input::DragOver(false)),
            WindowEvent::DroppedFile(p) => self.dropped.push(p),
            WindowEvent::KeyboardInput { event: k, is_synthetic: false, .. } => {
                let down = k.state == ElementState::Pressed;
                if self.raw { if !k.repeat { if let PhysicalKey::Code(c) = k.physical_key { self.out.push(Input::Raw(code_name(&format!("{c:?}")), down)); } } return; }
                if !down { return; }
                let m = self.mods;
                use NamedKey as N;
                let key = match &k.logical_key {
                    Key::Named(n) => match n { N::Enter => Some(K::Enter), N::Backspace => Some(K::Back), N::Delete => Some(K::Del), N::ArrowLeft => Some(K::Left), N::ArrowRight => Some(K::Right), N::ArrowUp => Some(K::Up), N::ArrowDown => Some(K::Down), N::Home => Some(K::Home), N::End => Some(K::End), N::PageUp => Some(K::PageUp), N::PageDown => Some(K::PageDown), N::Escape => Some(K::Esc), N::Tab => Some(K::Tab), _ => None },
                    Key::Character(c) if m.ctrl && !m.alt => c.chars().next().map(|c| K::Char(c.to_ascii_lowercase())),
                    _ => None,
                };
                if let Some(key) = key { return self.out.push(Input::Key(key, m)); }
                // (AltGr types things: it's only Ctrl or Alt alone that don't.)
                if let Some(t) = k.text.filter(|_| m.ctrl == m.alt) { let t: String = t.chars().filter(|c| !c.is_control()).collect(); if !t.is_empty() { self.out.push(Input::Text(t)); } }
            }
            _ => {}
        }
    }
}

/// winit's names for keys are the ones browsers use (KeyboardEvent.code),
/// which is how keybinds are kept — all but these.
fn code_name(n: &str) -> String { match n { "SuperLeft" => "MetaLeft", "SuperRight" => "MetaRight", n => n }.into() }
