//! The icon by the clock, for closing the window without closing Chriscord:
//! click it to open the window, right-click it for Open and Quit.
//!
//! On Windows that's the notification area. On Linux it's a status icon
//! (StatusNotifierItem, over D-Bus), which KDE, Cinnamon, Xfce, LXQt and
//! others show, and GNOME with an extension (Ubuntu's has it). Where nothing
//! shows them `there()` is false, and the window's never hidden: there'd be
//! no way back to it.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Said { Open, Quit, /** Whether there's a tray has changed. */ Changed }
type Tell = std::sync::Arc<dyn Fn(Said) + Send + Sync>;
pub use sys::*;

/// The icon at that size, a pixel at a time: alpha, red, green, blue.
fn icon(size: u32) -> Vec<u32> {
    let i = super::gfx::Image::decode(include_bytes!("../../assets/icon.png"), 128.0).map(|i| { let all = super::r(0.0, 0.0, i.w, i.h); i.cut(all, size as f64, size as f64) });
    i.map(|i| i.rgba().chunks_exact(4).map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]])).collect()).unwrap_or_default()
}

// ── Linux ────────────────────────────────────────────────────────────────────

#[cfg(target_os = "linux")]
mod sys {
    use super::{Said, Tell};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{mpsc, Mutex};
    use std::time::Duration;
    use zbus::blocking::{Connection, Proxy};
    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{OwnedValue, Value};

    /// Something here shows status icons (and has ours, if it's wanted).
    static THERE: AtomicBool = AtomicBool::new(false);
    static TO: Mutex<Option<mpsc::Sender<Do>>> = Mutex::new(None);
    enum Do { Show(bool), Look }
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";

    pub fn there() -> bool { THERE.load(Relaxed) }
    pub fn show(on: bool) { if let Some(t) = &*TO.lock().unwrap() { let _ = t.send(Do::Show(on)); } }
    /// Starts looking after it, for as long as the app runs.
    pub fn start(tell: Tell) {
        let (tx, rx) = mpsc::channel();
        *TO.lock().unwrap() = Some(tx.clone());
        std::thread::Builder::new().name("tray".into()).spawn(move || { let _ = run(tell, tx, rx); }).ok();
    }
    fn run(tell: Tell, tx: mpsc::Sender<Do>, rx: mpsc::Receiver<Do>) -> zbus::Result<()> {
        let c = zbus::blocking::connection::Builder::session()?.method_timeout(Duration::from_secs(5)).build()?;
        // The panel can start after this does, or be started again.
        let d = zbus::blocking::fdo::DBusProxy::new(&c)?;
        let names = d.receive_name_owner_changed_with_args(&[(0, WATCHER)])?;
        std::thread::spawn(move || for _ in names { if tx.send(Do::Look).is_err() { break; } });
        let (mut want, mut item) = (false, None::<Connection>);
        let mut first = true;
        loop {
            let msg = if std::mem::take(&mut first) { Do::Look } else { let Ok(m) = rx.recv() else { return Ok(()) }; m };
            match msg {
                Do::Show(on) if on == want && (item.is_some() || !on) => continue,
                Do::Show(on) => want = on,
                // (It goes by its connection: a new panel wants it told again.)
                Do::Look => item = None,
            }
            let mut ok = has_tray(&c);
            if !want { item = None; } else if ok && item.is_none() {
                match place(&tell) { Ok(i) => item = Some(i), Err(e) => { crate::log!("tray: {e}"); ok = false; } }
            }
            if THERE.swap(ok, Relaxed) != ok { tell(Said::Changed); }
        }
    }
    /// A panel that's just come needs a moment to say it shows icons.
    fn has_tray(c: &Connection) -> bool {
        for i in 0..8 {
            if i > 0 { std::thread::sleep(Duration::from_millis(250)); }
            let Ok(p) = Proxy::new(c, WATCHER, "/StatusNotifierWatcher", WATCHER) else { return false };
            match p.get_property::<bool>("IsStatusNotifierHostRegistered") { Ok(true) => return true, Ok(false) => {} Err(_) => return false }
        }
        false
    }
    fn place(tell: &Tell) -> zbus::Result<Connection> {
        static NO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let name = format!("org.kde.StatusNotifierItem-{}-{}", std::process::id(), NO.fetch_add(1, Relaxed));
        let pics = [16u32, 22, 24, 32, 48, 64].map(|s| (s as i32, s as i32, super::icon(s).iter().flat_map(|p| p.to_be_bytes()).collect::<Vec<u8>>())).to_vec();
        let c = zbus::blocking::connection::Builder::session()?.method_timeout(Duration::from_secs(5))
            .serve_at("/StatusNotifierItem", Item { tell: tell.clone(), pics })?.serve_at("/Menu", Menu { tell: tell.clone() })?.name(name.as_str())?.build()?;
        Proxy::new(&c, WATCHER, "/StatusNotifierWatcher", WATCHER)?.call_method("RegisterStatusNotifierItem", &(name.as_str(),))?;
        Ok(c)
    }

    struct Item { tell: Tell, pics: Vec<(i32, i32, Vec<u8>)> }
    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Item {
        fn activate(&self, _x: i32, _y: i32) { (self.tell)(Said::Open); }
        fn secondary_activate(&self, _x: i32, _y: i32) { (self.tell)(Said::Open); }
        fn context_menu(&self, _x: i32, _y: i32) {} // (they draw /Menu themselves)
        fn scroll(&self, _d: i32, _way: &str) {}
        #[zbus(property)] fn category(&self) -> &str { "Communications" }
        #[zbus(property)] fn id(&self) -> &str { "chriscord-rust" }
        #[zbus(property)] fn title(&self) -> &str { "Chriscord Rust" }
        #[zbus(property)] fn status(&self) -> &str { "Active" }
        #[zbus(property)] fn window_id(&self) -> i32 { 0 }
        #[zbus(property)] fn icon_name(&self) -> &str { "" }
        #[zbus(property)] fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> { self.pics.clone() }
        #[zbus(property)] fn overlay_icon_name(&self) -> &str { "" }
        #[zbus(property)] fn attention_icon_name(&self) -> &str { "" }
        #[zbus(property)] fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) { (String::new(), vec![], "Chriscord Rust".into(), String::new()) }
        #[zbus(property)] fn item_is_menu(&self) -> bool { false }
        #[zbus(property)] fn menu(&self) -> zbus::zvariant::ObjectPath<'static> { zbus::zvariant::ObjectPath::from_static_str_unchecked("/Menu") }
    }

    type Node = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);
    const ITEMS: [(i32, &str); 3] = [(1, "Open Chriscord"), (2, ""), (3, "Quit Chriscord")];
    fn props(id: i32) -> HashMap<String, OwnedValue> {
        let v = |v: Value<'static>| OwnedValue::try_from(v).unwrap();
        match ITEMS.iter().find(|i| i.0 == id) {
            None => [("children-display".to_string(), v("submenu".into()))].into(),
            Some((_, "")) => [("type".to_string(), v("separator".into()))].into(),
            Some((_, t)) => [("label".to_string(), v((*t).into())), ("enabled".into(), v(true.into())), ("visible".into(), v(true.into()))].into(),
        }
    }
    /// The same two things as on Windows, the way panels ask for a menu.
    struct Menu { tell: Tell }
    impl Menu { fn click(&self, id: i32, what: &str) { if what == "clicked" { match id { 1 => (self.tell)(Said::Open), 3 => (self.tell)(Said::Quit), _ => {} } } } }
    #[zbus::interface(name = "com.canonical.dbusmenu")]
    impl Menu {
        fn get_layout(&self, parent: i32, depth: i32, _names: Vec<String>) -> (u32, Node) {
            let kids = if parent == 0 && depth != 0 { ITEMS.iter().map(|i| { let n: Node = (i.0, props(i.0), vec![]); OwnedValue::try_from(Value::from(n)).unwrap() }).collect() } else { vec![] };
            (1, (parent, props(parent), kids))
        }
        fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, HashMap<String, OwnedValue>)> {
            let ids = if ids.is_empty() { vec![0, 1, 2, 3] } else { ids };
            ids.into_iter().filter(|i| (0..4).contains(i)).map(|i| (i, props(i))).collect()
        }
        fn get_property(&self, id: i32, name: &str) -> zbus::fdo::Result<OwnedValue> { props(id).remove(name).ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such thing".into())) }
        fn event(&self, id: i32, what: &str, _data: Value<'_>, _at: u32) { self.click(id, what); }
        fn event_group(&self, all: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> { for e in all { self.click(e.0, &e.1); } vec![] }
        fn about_to_show(&self, _id: i32) -> bool { false }
        fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) { (vec![], vec![]) }
        #[zbus(property)] fn version(&self) -> u32 { 3 }
        #[zbus(property)] fn text_direction(&self) -> &str { "ltr" }
        #[zbus(property)] fn status(&self) -> &str { "normal" }
        #[zbus(property)] fn icon_theme_path(&self) -> Vec<String> { vec![] }
        #[zbus(signal)] async fn layout_updated(e: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;
    }
}

// ── Windows ──────────────────────────────────────────────────────────────────

#[cfg(windows)]
#[allow(clashing_extern_declarations)] // (handles are numbers here, pointers in share/windows.rs)
mod sys {
    use super::{Said, Tell};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
    use std::sync::OnceLock;
    type H = isize;

    #[repr(C)]
    struct Class { size: u32, style: u32, proc_: unsafe extern "system" fn(H, u32, usize, isize) -> isize, extra: i32, wextra: i32, inst: H, icon: H, cursor: H, back: H, menu: *const u16, name: *const u16, small: H }
    #[repr(C)]
    #[derive(Default)]
    struct Msg { w: H, m: u32, wp: usize, lp: isize, time: u32, x: i32, y: i32, _p: u32 }
    #[repr(C)]
    struct Data { size: u32, w: H, id: u32, flags: u32, msg: u32, icon: H, tip: [u16; 128], state: u32, mask: u32, info: [u16; 256], ver: u32, title: [u16; 64], iflags: u32, guid: [u32; 4], balloon: H }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassExW(c: *const Class) -> u16;
        fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: H, menu: H, inst: H, p: *const c_void) -> H;
        fn DefWindowProcW(w: H, m: u32, wp: usize, lp: isize) -> isize;
        fn GetMessageW(m: *mut Msg, w: H, a: u32, b: u32) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
        fn PostMessageW(w: H, m: u32, wp: usize, lp: isize) -> i32;
        fn SendMessageTimeoutW(w: H, m: u32, wp: usize, lp: isize, flags: u32, ms: u32, out: *mut usize) -> isize;
        fn RegisterWindowMessageW(s: *const u16) -> u32;
        fn FindWindowW(class: *const u16, name: *const u16) -> H;
        fn AllowSetForegroundWindow(pid: u32) -> i32;
        fn SetForegroundWindow(w: H) -> i32;
        fn CreatePopupMenu() -> H;
        fn AppendMenuW(m: H, f: u32, id: usize, s: *const u16) -> i32;
        fn SetMenuDefaultItem(m: H, id: u32, by: u32) -> i32;
        fn TrackPopupMenu(m: H, f: u32, x: i32, y: i32, r: i32, w: H, rc: *const c_void) -> i32;
        fn DestroyMenu(m: H) -> i32;
        fn GetCursorPos(p: *mut [i32; 2]) -> i32;
        fn GetSystemMetrics(n: i32) -> i32;
        fn CreateIconFromResourceEx(b: *const u8, n: u32, icon: i32, ver: u32, w: i32, h: i32, f: u32) -> H;
        fn GetShellWindow() -> H;
        fn GetWindowThreadProcessId(w: H, pid: *mut u32) -> u32;
    }
    #[link(name = "shell32")]
    unsafe extern "system" { fn Shell_NotifyIconW(what: u32, d: *const Data) -> i32; }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(n: *const u16) -> H;
        fn GetCurrentProcess() -> H;
        fn OpenProcess(a: u32, inherit: i32, pid: u32) -> H;
        fn CloseHandle(h: H) -> i32;
        fn GetProcessTimes(h: H, made: *mut u64, a: *mut u64, b: *mut u64, c: *mut u64) -> i32;
    }
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

    const CLASS: &str = "ChriscordRustTray";
    const CLICKED: u32 = 0x8001; // (WM_APP + 1: from the icon)
    const SET: u32 = 0x8002; // the icon, on or off
    const SHOW: u32 = 0x8003; // another copy's been started
    static TELL: OnceLock<Tell> = OnceLock::new();
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static ICON: AtomicIsize = AtomicIsize::new(0);
    static MADE: AtomicU32 = AtomicU32::new(0); // "TaskbarCreated": the taskbar's started again
    static WANT: AtomicBool = AtomicBool::new(false);
    static SHOWN: AtomicBool = AtomicBool::new(false);

    /// There always is one.
    pub fn there() -> bool { true }
    pub fn show(on: bool) { WANT.store(on, SeqCst); let w = WINDOW.load(SeqCst); if w != 0 { unsafe { PostMessageW(w, SET, 0, 0); } } }
    /// Starts looking after it, for as long as the app runs.
    pub fn start(tell: Tell) {
        let _ = TELL.set(tell);
        std::thread::Builder::new().name("tray".into()).spawn(|| unsafe { run() }).ok();
    }
    fn tell(s: Said) { if let Some(t) = TELL.get() { t(s); } }

    /// An icon as Windows keeps them: rows from the bottom up, then a mask.
    fn picture(n: i32) -> Vec<u8> {
        let px = super::icon(n as u32);
        let mut b: Vec<u8> = [40, n as u32, n as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
        for row in px.chunks_exact(n as usize).rev() { b.extend(row.iter().flat_map(|p| p.to_le_bytes())); }
        b.resize(b.len() + (n as usize).div_ceil(32) * 4 * n as usize, 0);
        b
    }
    unsafe fn set(w: H, on: bool) {
        unsafe {
            if on == SHOWN.load(SeqCst) { return; }
            let mut d: Data = std::mem::zeroed();
            (d.size, d.w, d.id) = (std::mem::size_of::<Data>() as u32, w, 1);
            if on {
                (d.flags, d.msg, d.icon) = (1 | 2 | 4, CLICKED, ICON.load(SeqCst));
                for (o, c) in d.tip.iter_mut().zip(wide("Chriscord Rust")) { *o = c; }
                if Shell_NotifyIconW(0, &d) != 0 { SHOWN.store(true, SeqCst); }
            } else { Shell_NotifyIconW(2, &d); SHOWN.store(false, SeqCst); }
        }
    }
    unsafe extern "system" fn hear(w: H, m: u32, wp: usize, lp: isize) -> isize {
        unsafe {
            match m {
                CLICKED => { match lp as u32 & 0xffff { 0x202 | 0x203 => tell(Said::Open), 0x205 => menu(w), _ => {} } 0 }
                SET => { set(w, WANT.load(SeqCst)); 0 }
                SHOW => { tell(Said::Open); 1 }
                m if m != 0 && m == MADE.load(SeqCst) => { SHOWN.store(false, SeqCst); set(w, WANT.load(SeqCst)); 0 }
                _ => DefWindowProcW(w, m, wp, lp),
            }
        }
    }
    unsafe fn menu(w: H) {
        unsafe {
            let m = CreatePopupMenu();
            if m == 0 { return; }
            AppendMenuW(m, 0, 1, wide("Open Chriscord").as_ptr());
            SetMenuDefaultItem(m, 1, 0);
            AppendMenuW(m, 0x800, 0, std::ptr::null());
            AppendMenuW(m, 0, 2, wide("Quit Chriscord").as_ptr());
            let mut at = [0; 2];
            GetCursorPos(&mut at);
            // (Both needed for it to close when something else is clicked.)
            SetForegroundWindow(w);
            let got = TrackPopupMenu(m, 0x100 | 2, at[0], at[1], 0, w, std::ptr::null());
            PostMessageW(w, 0, 0, 0);
            DestroyMenu(m);
            match got { 1 => tell(Said::Open), 2 => tell(Said::Quit), _ => {} }
        }
    }
    unsafe fn run() {
        unsafe {
            let (class, inst) = (wide(CLASS), GetModuleHandleW(std::ptr::null()));
            let c = Class { size: std::mem::size_of::<Class>() as u32, style: 0, proc_: hear, extra: 0, wextra: 0, inst, icon: 0, cursor: 0, back: 0, menu: std::ptr::null(), name: class.as_ptr(), small: 0 };
            RegisterClassExW(&c);
            let n = GetSystemMetrics(49).clamp(16, 64); // (a small icon's side)
            let pic = picture(n);
            ICON.store(CreateIconFromResourceEx(pic.as_ptr(), pic.len() as u32, 1, 0x30000, n, n, 0), SeqCst);
            MADE.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), SeqCst);
            // (A plain window that's never shown: one only for messages isn't told about the taskbar.)
            let w = CreateWindowExW(0, class.as_ptr(), wide(&crate::once::name(&crate::util::config_dir())).as_ptr(), 0, 0, 0, 0, 0, 0, 0, inst, std::ptr::null());
            if w == 0 { return; }
            WINDOW.store(w, SeqCst);
            set(w, WANT.load(SeqCst));
            let mut m = Msg::default();
            while GetMessageW(&mut m, 0, 0, 0) > 0 { DispatchMessageW(&m); }
        }
    }
    /// Taken away as the app ends, or it'd stay until the mouse passes it.
    pub fn remove() { let w = WINDOW.load(SeqCst); if w != 0 { unsafe { set(w, false) } } }

    /// Has the copy that's open with that name show itself. Windows only lets
    /// it come to the front if the one just started, this one, allows it.
    pub fn show_other(name: &str) -> bool {
        unsafe {
            let w = FindWindowW(wide(CLASS).as_ptr(), wide(name).as_ptr());
            let mut got = 0;
            w != 0 && { AllowSetForegroundWindow(u32::MAX); SendMessageTimeoutW(w, SHOW, 0, 0, 2, 2000, &mut got) != 0 && got == 1 }
        }
    }
    /// How long after the desktop this was started, in seconds.
    pub fn since_desktop() -> Option<u64> {
        unsafe {
            let w = GetShellWindow();
            if w == 0 { return Some(0); } // not there yet: as early as it gets
            let mut pid = 0;
            GetWindowThreadProcessId(w, &mut pid);
            let made = |h: H| { let mut t = [0u64; 4]; let [a, b, c, d] = &mut t; (h != 0 && GetProcessTimes(h, a, b, c, d) != 0).then_some(t[0]) };
            let h = OpenProcess(0x1000, 0, pid);
            let shell = made(h);
            if h != 0 { CloseHandle(h); }
            Some(made(GetCurrentProcess())?.saturating_sub(shell?) / 10_000_000)
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    pub fn there() -> bool { false }
    pub fn show(_: bool) {}
    pub fn start(_: super::Tell) {}
}
#[cfg(not(windows))]
pub fn remove() {}

#[cfg(test)]
#[test]
fn icons() {
    let i = icon(32);
    assert_eq!(i.len(), 1024);
    assert!(i.iter().any(|p| p >> 24 == 255) && i.iter().any(|p| p >> 24 == 0));
}
