//! Settings: the Go client's pages, in its order and words. What's kept
//! where is in prefs.rs. Screen sharing choices are saved but do
//! nothing until this client has them; their pages say so.

use super::menu::{it, Ask};
use super::profile::{Card, Crop};
use super::*;
use crate::{bots, games, jobj, prefs, video};

pub const PAGES: [(&str, &str); 11] = [("profile", "Profile"), ("account", "Account"), ("bots", "Bots"), ("appearance", "Appearance"), ("voice", "Voice & Video"), ("keybinds", "Keybinds"), ("screenshare", "Screen Sharing"), ("performance", "Performance"), ("system", "System"), ("search", "Search"), ("about", "About")];
const THEMES: [(&str, &str); 7] = [("Default", ""), ("Midnight", "#152238"), ("Forest", "#16261d"), ("Plum", "#2a1a2e"), ("Ember", "#2b1a17"), ("Charcoal", "#1e1e1e"), ("Light", "#f2f3f5")];
const ACTIONS: [(&str, &str, &str); 9] = [("push_to_talk", "Push to Talk", "Hold to talk. Only while Input Mode is Push to Talk (Voice & Video)."), ("push_to_mute", "Push to Mute", "Hold to stop sending your voice, in either input mode."), ("toggle_mute", "Toggle Mute", ""), ("toggle_deafen", "Toggle Deafen", ""), ("toggle_input_mode", "Toggle Voice Activity Mode", "Switches between Voice Activity and Push to Talk."), ("toggle_noise", "Toggle Noise Suppression", ""), ("toggle_camera", "Toggle Camera", ""), ("toggle_screen_share", "Toggle Screen Share", "Starting a share brings Chriscord up so you can pick what to share."), ("disconnect_voice", "Disconnect from Voice", "")];
const MODS: [(&str, [&str; 2]); 4] = [("Ctrl", ["ControlLeft", "ControlRight"]), ("Shift", ["ShiftLeft", "ShiftRight"]), ("Alt", ["AltLeft", "AltRight"]), ("Meta", ["MetaLeft", "MetaRight"])];

pub enum Banner { Kept, Gone, New(Vec<u8>, Image) }
/// A colour being picked: which, where its button is, and the colour as hue,
/// saturation and value (so grey keeps its hue while you drag).
pub struct Picking { pub what: &'static str, at: Rect, hsv: (f64, f64, f64) }

pub struct Settings {
    pub page: &'static str, scroll: f64, tall: f64, saved: Option<(String, Instant, bool)>,
    tint: Option<Col>, banner: Banner, old_banner: Option<Image>, pub crop: Option<Crop>,
    pub look: Json, look_pic: Option<(String, Image)>, pub picking: Option<Picking>,
    bots: Vec<Json>, bot_form: bool, bot_perms: i64, bot_rules: bool,
    online: Json, said: HashMap<String, (String, bool)>, busy: Option<&'static str>, sure: i64,
    usage: (u64, u64, Instant, Option<f64>), pub nvenc: Option<Result<bool, String>>, pub ffmpeg: bool,
    pub rec: Option<(usize, Vec<&'static str>)>,
    pub devices: [Vec<(String, String)>; 3],
    pub programs: Option<Vec<(String, String)>>, adding: Option<String>,
}

/// A row or block further down the page: where it is and how wide.
pub struct Pen { pub x: f64, pub y: f64, pub w: f64 }

fn act(what: &'static str, arg: impl Into<String>) -> Act { Act::Do(what, arg.into()) }
fn ago(t: i64) -> String { match crate::util::now() - t { s if s < 60 => "just now".into(), s if s < 3600 => format!("{} min ago", s / 60), s if s < 86400 => format!("{} h ago", s / 3600), s if s < 172800 => "yesterday".into(), s => format!("{} days ago", s / 86400) } }
fn day(t: i64) -> String { let l = crate::util::local(t); format!("{} {}, {}", ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][l.mon.min(11)], l.d, l.y) }
fn mb(b: u64) -> String { if b >= 1 << 30 { format!("{:.2} GB", b as f64 / (1u64 << 30) as f64) } else if b >= 1 << 20 { format!("{} MB", (b + (1 << 19)) >> 20) } else { format!("{} KB", (b + 1023) / 1024) } }
/// The keys that are a modifier, left and right.
pub fn mod_keys(m: &str) -> impl Iterator<Item = String> { MODS.iter().find(|x| x.0 == m).map(|x| x.1).into_iter().flatten().map(String::from) }
fn key_name(c: &str) -> String {
    for p in ["Key", "Digit"] { if let Some(k) = c.strip_prefix(p) { return k.into(); } }
    if let Some(k) = c.strip_prefix("Mouse") { return format!("Mouse {k}"); }
    for (m, both) in MODS { for (c2, side) in both.iter().zip(["Left", "Right"]) { if c == *c2 { return format!("{side} {}", if m == "Meta" { "Win" } else { m }); } } }
    let named = [("Backquote", "`"), ("Minus", "-"), ("Equal", "="), ("BracketLeft", "["), ("BracketRight", "]"), ("Backslash", "\\"), ("Semicolon", ";"), ("Quote", "'"), ("Comma", ","), ("Period", "."), ("Slash", "/"), ("IntlBackslash", "\\ (ISO)"), ("ArrowUp", "↑"), ("ArrowDown", "↓"), ("ArrowLeft", "←"), ("ArrowRight", "→"), ("Escape", "Esc"), ("PageUp", "Page Up"), ("PageDown", "Page Down"), ("CapsLock", "Caps Lock"), ("ScrollLock", "Scroll Lock"), ("NumLock", "Num Lock"), ("PrintScreen", "Print Screen"), ("ContextMenu", "Menu"), ("NumpadAdd", "Num +"), ("NumpadSubtract", "Num -"), ("NumpadMultiply", "Num *"), ("NumpadDivide", "Num /"), ("NumpadDecimal", "Num ."), ("NumpadEnter", "Num Enter"), ("MediaPlayPause", "Play/Pause"), ("MediaTrackNext", "Next Track"), ("MediaTrackPrevious", "Previous Track"), ("MediaStop", "Stop"), ("AudioVolumeMute", "Volume Mute"), ("AudioVolumeUp", "Volume Up"), ("AudioVolumeDown", "Volume Down")];
    if let Some(n) = named.iter().find(|n| n.0 == c) { return n.1.into(); }
    c.strip_prefix("Numpad").map_or(c.into(), |n| format!("Num {n}"))
}
/// This server's history copy, which the Go client's search keeps.
fn copy_path(slug: &str, domain: &str) -> std::path::PathBuf {
    let d = domain.trim().trim_end_matches('/').to_lowercase();
    let d = d.strip_prefix("https://").unwrap_or(&d);
    let d = d.strip_prefix("http://").unwrap_or(d);
    prefs::account_dir(slug).join("search").join(format!("{}.copy", crate::util::hex(&crate::crypto::sha256(format!("chriscord-search-copy\0{d}").as_bytes())[..12])))
}
fn beside(p: &std::path::Path, end: &str) -> std::path::PathBuf { let mut s = p.as_os_str().to_os_string(); s.push(end); s.into() }

/// Microphones, speakers and cameras, as (id, name).
fn devices() -> [Vec<(String, String)>; 3] {
    let run = |c: &str, a: &[&str]| std::process::Command::new(c).args(a).env("LC_ALL", "C").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let mut out: [Vec<(String, String)>; 3] = Default::default();
    #[cfg(not(target_os = "linux"))]
    { (out[0], out[1]) = (crate::call::sound::list(true), crate::call::sound::list(false)); }
    if cfg!(target_os = "linux") {
    if let Some(j) = run("pw-dump", &["--no-colors"]).and_then(|s| Json::parse(&s)) {
        for o in j.arr().iter().filter(|o| o.s("type") == "PipeWire:Interface:Node") {
            let p = o.get("info").get("props");
            let n = p.s("node.name");
            let label = [p.s("node.description"), p.s("node.nick"), n.clone()].into_iter().find(|l| !l.is_empty()).unwrap_or_default();
            match p.get("media.class").str() { "Audio/Source" | "Audio/Source/Virtual" => out[0].push((format!("sys:{n}"), label)), "Audio/Sink" | "Audio/Duplex" => out[1].push((format!("sys:{n}"), label)), _ => {} }
        }
    } else { for (i, kind) in ["sources", "sinks"].iter().enumerate() {
        let mut name = String::new();
        for l in run("pactl", &["list", kind]).unwrap_or_default().lines().map(str::trim) {
            if let Some(n) = l.strip_prefix("Name: ") { name = n.into(); } else if let Some(d) = l.strip_prefix("Description: ") { if !name.is_empty() && !name.ends_with(".monitor") { out[i].push((format!("sys:{name}"), d.into())); } name.clear(); }
        }
    } }
    }
    out[2] = crate::call::camera::list();
    for v in &mut out[..2] { v.sort_by_key(|d| d.1.to_lowercase()); }
    out
}

impl Settings {
    pub fn new(page: &'static str, client: &Json) -> Settings {
        Settings { page, scroll: 0.0, tall: 0.0, saved: None, tint: None, banner: Banner::Kept, old_banner: None, crop: None, look: client.get("appearance").clone(), look_pic: None, picking: None, bots: vec![], bot_form: false, bot_perms: bots::ASK, bot_rules: false, online: Json::Null, said: HashMap::new(), busy: None, sure: -1,
            usage: (0, 0, Instant::now(), None), nvenc: None, ffmpeg: true, rec: None, devices: Default::default(), programs: None, adding: None }
    }
    pub fn scroll(&mut self, d: f64) { self.scroll = (self.scroll - d).max(0.0); }
    /// About's readout changes by itself, and "Saved" goes away.
    pub fn wake(&self) -> Option<i32> { if self.page == "about" { Some(2000) } else if self.saved.is_some() { Some(400) } else { None } }
    pub fn tick(&mut self) -> bool {
        let mut d = false;
        if self.saved.as_ref().is_some_and(|s| s.1.elapsed() > Duration::from_millis(if s.2 { 1800 } else { 4000 })) { self.saved = None; d = true; }
        if self.page == "about" && self.usage.2.elapsed() >= Duration::from_secs(2) { self.measure(); d = true; }
        d
    }
    fn measure(&mut self) {
        let (m, t) = prefs::usage();
        let (_, old, at, _) = self.usage;
        let secs = at.elapsed().as_secs_f64();
        self.usage = (m, t, Instant::now(), (old > 0 && secs > 0.5).then(|| t.saturating_sub(old) as f64 / secs / video::cores() as f64));
    }
}

impl App {
    /// Makes sure a box exists.
    pub fn need(&mut self, b: Box_, secret: bool, multi: bool) { self.boxes.entry(b).or_insert_with(|| Field::new(secret, multi)); }

    pub fn open_settings(&mut self, page: &'static str) {
        let was = self.set.take();
        self.dialog = None;
        self.menu = None;
        self.win.raw = false;
        let mut s = Settings::new(page, &self.client);
        if let Some(w) = was { s.devices = w.devices; if w.page == "account" && page == "account" { s.online = w.online; } }
        let m = crate::account::meta(&self.slug);
        for (b, v, most, multi) in [(Box_::S("p-nick"), m.s("nickname"), 32, false), (Box_::S("p-bio"), m.s("bio"), 500, true)] { self.need(b, false, multi); let f = self.field(b); f.most = most; f.set(&v); }
        s.tint = parse(&m.s("tint"));
        s.old_banner = std::fs::read(prefs::account_dir(&self.slug).join("banner.png")).ok().and_then(|d| Image::decode(&d, 1020.0));
        let me = self.me.clone();
        if !matches!(self.pics.get(&me), Some(Pic::Got(_))) { if let Ok(d) = std::fs::read(prefs::account_dir(&self.slug).join("pfp.png")) { self.own_face(d); } }
        self.set = Some(s);
        self.focus(None);
        let post = self.post.clone();
        match page {
            "account" if self.online_here() => self.cloud("status", Json::obj()),
            "bots" => self.load_bots(),
            "voice" => { std::thread::spawn(move || post(Note::Devices(devices()))); self.camera_ask(false); }
            "performance" => { std::thread::spawn(move || post(Note::Encoder(video::has_ffmpeg(), video::nvenc(false)))); }
            "system" => self.game_boxes(),
            "about" => self.set.as_mut().unwrap().measure(),
            _ => {}
        }
    }
    pub fn devices_again(&self) { let post = self.post.clone(); std::thread::spawn(move || post(Note::Devices(devices()))); }
    pub fn close_settings(&mut self) { self.set = None; self.win.raw = false; self.menu = None; self.focus((self.screen == Screen::Chat).then_some(Box_::Compose)); }
    /// The settings open: yours, or the look in Server Settings (manage/more.rs), which uses the same pieces.
    pub fn s(&mut self) -> &mut Settings { self.set.as_mut().or(self.x.manage.look.as_deref_mut()).unwrap() }
    pub fn saved(&mut self, t: &str, ok: bool) { if let Some(s) = &mut self.set { s.saved = Some((t.into(), Instant::now(), ok)); } }
    fn kept(&mut self, r: crate::util::Res<()>) { match r { Ok(()) => self.saved("Saved", true), Err(e) => { self.saved("Couldn't save", false); self.toast(e); } } }
    pub fn save_client(&mut self) { let r = prefs::save_client(&self.slug, &self.client); video::set(&self.client); self.kept(r); self.send(Cmd::Sync); }

    // ── Pieces ───────────────────────────────────────────────────────────────

    /// A tick box (or one of a choice) with its words. Gives its height.
    pub fn tick(&mut self, x: f64, y: f64, w: f64, t: &str, on: bool, round: bool, act: Act) -> f64 {
        let l = self.g.layout(t, st(14.08, 400).wrap(w - 26.0, 19.0), &[]);
        let h = l.h.max(19.0);
        let b = r(x, y + h / 2.0 - 8.0, 16.0, 16.0);
        let hot = self.hot(r(x, y, l.w + 26.0, h));
        let q = if round { 8.0 } else { 3.0 };
        if on { self.g.round(b, q, if hot { lighten(accent()) } else { accent() }); if round { self.g.circle(b.mid().0, b.mid().1, 3.0, WHITE); } else { self.g.icon("check", b.x + 1.0, b.y + 1.0, 14.0, WHITE); } }
        else { self.g.round(b, q, bg2()); self.g.border(b, q, 1.5, if hot { ink() } else { muted() }); }
        self.g.draw(&l, x + 26.0, y + (h - l.h) / 2.0, ink());
        self.hit(r(x, y - 2.0, l.w + 26.0, h + 4.0), act, Cursor::Hand, "");
        h
    }
    /// A slider's line and knob.
    pub fn track(&self, b: Rect, at: f64) {
        let at = at.clamp(0.0, 1.0);
        let (y, x) = (b.mid().1, b.x + 8.0 + (b.w - 16.0) * at);
        self.g.round(r(b.x, y - 2.5, b.w, 5.0), 2.5, bg3());
        self.g.round(r(b.x, y - 2.5, x - b.x, 5.0), 2.5, accent());
        self.g.circle(x, y, 8.0, accent());
        self.g.circle(x, y, 3.0, WHITE);
    }
    fn h2(&mut self, p: &mut Pen, t: &str) { self.g.text(t, p.x, p.y, st(20.8, 700), strong()); p.y += 46.0; }
    pub fn sub(&mut self, p: &mut Pen, t: &str) { p.y += 28.0; self.g.rect(r(p.x, p.y, p.w, 1.0), line()); self.g.text(t, p.x, p.y + 18.0, st(16.0, 700), strong()); p.y += 48.0; }
    pub fn tag(&mut self, p: &mut Pen, t: &str) { self.g.text(&t.to_uppercase(), p.x, p.y, st(12.48, 700).spacing(0.25).max(p.w), muted()); p.y += 22.0; }
    pub fn say(&mut self, p: &mut Pen, t: &str) { self.words(p, t, 12.8, muted()) }
    pub fn words(&mut self, p: &mut Pen, t: &str, size: f64, c: Col) { if t.is_empty() { return; } let l = self.g.layout(t, st(size, 400).wrap(p.w, size * 1.5), &[]); self.g.draw(&l, p.x, p.y, c); p.y += l.h; }
    /// A grey button; gives its width.
    pub fn grey(&mut self, x: f64, y: f64, t: &str, icon: &str, a: Act, on: bool) -> f64 {
        let l = self.g.layout(t, st(13.6, 400), &[]);
        let iw = if icon.is_empty() { 0.0 } else { 22.0 };
        let b = r(x, y, l.w + iw + 34.0, 34.0);
        let k = if on { 1.0 } else { 0.45 };
        self.g.round(b, 6.0, if on && self.hot(b) { bg3() } else { bg2() });
        self.g.border(b, 6.0, 1.0, line());
        if iw > 0.0 { self.g.icon(icon, x + 16.0, b.mid().1 - 8.0, 16.0, fade(ink(), k)); }
        self.g.draw(&l, x + 17.0 + iw, b.mid().1 - l.h / 2.0, fade(ink(), k));
        if on { self.hit(b, a, Cursor::Hand, ""); }
        b.w
    }
    /// A coloured button; gives its width.
    pub fn main_button(&mut self, x: f64, y: f64, t: &str, a: Act, on: bool, c: Col) -> f64 {
        let w = self.g.layout(t, st(13.6, 600), &[]).w + 32.0;
        let b = r(x, y, w, 31.0);
        if on { self.button(t, b, 13.6, c, if c == bg3() { ink() } else { WHITE }, a); } else { self.g.round(b, 6.0, fade(c, 0.45)); self.g.centre(t, b, st(13.6, 600), fade(WHITE, 0.6)); }
        w
    }
    pub fn check(&mut self, p: &mut Pen, t: &str, on: bool, what: &'static str) { p.y += self.tick(p.x, p.y, p.w, t, on, false, act(what, "")) + 5.0; }
    fn hinted(&mut self, p: &mut Pen, t: &str, on: bool, what: &'static str, hint: &str) { self.check(p, t, on, what); self.say(p, hint); p.y += 14.0; }
    pub fn slider(&mut self, p: &mut Pen, what: &'static str, v: f64, lo: f64, hi: f64, shown: &str) {
        let b = r(p.x, p.y, p.w.min(460.0) - 60.0, 22.0);
        self.track(b, (v - lo) / (hi - lo));
        self.hit(b.grow(3.0), Act::Slide(what, String::new()), Cursor::Hand, "");
        self.slides.insert(what, (b, lo, hi));
        let l = self.g.layout(shown, st(13.12, 400), &[]);
        self.g.draw(&l, b.right() + 60.0 - l.w, b.mid().1 - l.h / 2.0, ink());
        p.y += 30.0;
    }
    /// A box that opens a list to choose from.
    pub fn choice(&mut self, b: Rect, shown: &str, what: &'static str, on: bool) {
        let hot = on && self.hot(b);
        self.g.round(b, 6.0, bg2());
        self.g.border(b, 6.0, 1.0, if hot { accent_dim() } else { line() });
        let k = if on { 1.0 } else { 0.5 };
        self.g.textc(shown, b.x + 13.0, b.mid().1, st(14.08, 400).max(b.w - 46.0), fade(ink(), k));
        self.g.icon("expand_more", b.right() - 28.0, b.mid().1 - 9.0, 18.0, fade(muted(), k));
        if on { self.hit(b, act("list", what), Cursor::Hand, ""); }
    }
    fn line_box(&mut self, p: &mut Pen, b: Box_, hint: &str, secret: bool) { self.need(b, secret, false); self.input_box(b, r(p.x, p.y, p.w, 37.0), hint); p.y += 45.0; }
    fn card(&self, b: Rect) { self.g.round(b, 8.0, bg2()); self.g.border(b, 8.0, 1.0, line()); }
    fn swatch(&mut self, x: f64, y: f64, c: Col, what: &'static str) { let b = r(x, y, 44.0, 32.0); self.g.round(b, 6.0, c); self.g.border(b, 6.0, 1.0, if self.hot(b) { ink() } else { line() }); self.hit(b, act("colour", what), Cursor::Hand, "Pick a colour"); }
    /// For choices that wait for something that isn't here yet.
    fn later(&mut self, p: &mut Pen, t: &str) {
        let l = self.g.layout(t, st(13.2, 400).wrap(p.w - 58.0, 19.0), &[]);
        let b = r(p.x, p.y, p.w, l.h + 22.0);
        self.g.round(b, 8.0, fade(accent(), 0.12));
        self.g.border(b, 8.0, 1.0, fade(accent(), 0.5));
        self.g.icon("info", b.x + 14.0, b.y + 11.0, 18.0, accent());
        self.g.draw(&l, b.x + 43.0, b.y + 11.0, ink());
        p.y += b.h + 20.0;
    }

    pub fn paint_settings(&mut self, a: Rect) {
        self.hits.clear();
        self.links.clear();
        self.g.rect(a, bg0());
        self.hit(a, Act::None, Cursor::Arrow, "");
        let side = r(a.x, a.y, 220.0, a.h);
        self.g.rect(side, bg1());
        let page = self.s().page;
        for (i, (id, name)) in PAGES.iter().enumerate() {
            let b = r(a.x + 12.0, a.y + 56.0 + 37.0 * i as f64, 196.0, 35.0);
            let hot = self.hot(b);
            if hot || *id == page { self.g.round(b, 4.0, bg3()); }
            self.g.textc(name, b.x + 12.0, b.mid().1, st(14.4, 600), if *id == page { strong() } else if hot { ink() } else { muted() });
            self.hit(b, Act::Settings(id), Cursor::Hand, "");
        }
        let pane = r(a.x + 220.0, a.y, a.w - 220.0, a.h);
        let wide = matches!(page, "profile" | "appearance");
        let mut p = Pen { x: pane.x + 40.0, y: pane.y + 56.0 - self.s().scroll, w: (if wide { 1040.0 } else { 640.0f64 }).min(pane.w) - 80.0 };
        let start = p.y;
        self.g.push(pane);
        match page { "profile" => self.page_profile(&mut p, pane), "account" => self.page_account(&mut p), "bots" => self.page_bots(&mut p), "appearance" => self.page_appearance(&mut p, pane), "voice" => self.page_voice(&mut p), "keybinds" => self.page_keybinds(&mut p), "screenshare" => self.page_share(&mut p), "performance" => self.page_performance(&mut p), "system" => self.page_system(&mut p), "search" => self.page_search(&mut p), _ => self.page_about(&mut p) }
        self.g.pop();
        let tall = p.y - start + 112.0;
        let most = (tall - pane.h).max(0.0);
        let s = self.s();
        s.tall = tall;
        if s.scroll > most { s.scroll = most; self.dirty = true; }
        if most > 0.0 { let th = (pane.h * pane.h / tall).max(30.0); let y = pane.y + (pane.h - th) * self.s().scroll / most; self.g.round(r(pane.right() - 7.0, y, 6.0, th), 3.0, bg3()); }
        let x = r(a.right() - 60.0, a.y + 18.0, 34.0, 34.0);
        self.tool("close", x, 22.0, muted(), Act::CloseSettings, "Close (Esc)");
        if let Some((t, _, ok)) = self.s().saved.clone() {
            let l = self.g.layout(&t, st(14.08, 700), &[]);
            let b = r(a.right() - 28.0 - l.w - 54.0, a.bottom() - 60.0, l.w + 54.0, 38.0);
            self.shadow(b, 19.0);
            self.g.round(b, 19.0, if ok { GREEN } else { RED });
            self.g.icon(if ok { "check" } else { "error" }, b.x + 13.0, b.y + 10.0, 18.0, WHITE);
            self.g.draw(&l, b.x + 38.0, b.mid().1 - l.h / 2.0, WHITE);
        }
        self.paint_picking(a);
    }

    // ── Profile ──────────────────────────────────────────────────────────────

    fn profile_changed(&self) -> bool {
        let (m, s) = (crate::account::meta(&self.slug), self.set.as_ref().unwrap());
        self.boxes[&Box_::S("p-nick")].text.trim() != m.s("nickname") || self.boxes[&Box_::S("p-bio")].text.trim() != m.s("bio") || s.tint != parse(&m.s("tint")) || !matches!(s.banner, Banner::Kept)
    }

    fn page_profile(&mut self, p: &mut Pen, pane: Rect) {
        self.h2(p, "Profile");
        let top = p.y;
        let side = p.w > 720.0;
        if side { p.w = (p.w - 340.0).min(520.0); }
        let full = p.w;
        self.tag(p, "Display Name");
        let me = self.me.clone();
        self.line_box(p, Box_::S("p-nick"), &me, false);
        self.say(p, "Shown instead of your username on every server you join. To use a different name on one server, click your own name there and set a server nickname.");
        self.rule(p);
        self.tag(p, "Profile Picture");
        let crop = self.s().crop.take();
        match &crop {
            Some(c) if !c.banner => self.cropper(p, c),
            _ => {
                self.face(&me, r(p.x, p.y, 80.0, 80.0), 28.8, 1.0, true);
                self.grey(p.x + 96.0, p.y + 23.0, "Choose Image", "", act("pick-pfp", ""), true);
                p.y += 88.0;
                self.say(p, "Drag the image to reposition it, and use the slider to zoom.");
            }
        }
        self.rule(p);
        self.tag(p, "Profile Banner");
        match &crop {
            Some(c) if c.banner => self.cropper(p, c),
            _ => {
                let b = r(p.x, p.y, 340f64.min(p.w), 120.0);
                let pic = match self.pics.get(&me) { Some(Pic::Got(i)) => i.main_colour(), _ => None };
                let s = self.set.as_ref().unwrap();
                let i = match &s.banner { Banner::New(_, i) => Some(i), Banner::Kept => s.old_banner.as_ref(), Banner::Gone => None };
                let has = i.is_some();
                match i { Some(i) => self.g.image(i, b, 8.0, 1.0), None => self.g.round(b, 8.0, s.tint.or(pic).unwrap_or(avatar_colour(&me))) }
                self.g.border(b, 8.0, 1.0, line());
                p.y += 130.0;
                let w = self.grey(p.x, p.y, "Choose Image", "", act("pick-banner", ""), true);
                self.grey(p.x + w + 8.0, p.y, "Remove Banner", "", act("drop-banner", ""), has);
                p.y += 44.0;
                self.say(p, "Without a banner image, your card uses a colour picked from your profile picture.");
            }
        }
        self.s().crop = crop;
        self.rule(p);
        self.tag(p, "Card Colour");
        let t = self.s().tint;
        self.swatch(p.x, p.y + 1.0, t.unwrap_or(rgb(0x5865f2)), "tint");
        self.grey(p.x + 52.0, p.y, "Use Default", "", act("tint-off", ""), t.is_some());
        p.y += 42.0;
        self.say(p, "Tints your profile card, and is the background behind your picture in a call while your camera is off.");
        self.rule(p);
        self.tag(p, "Bio");
        let b = r(p.x, p.y, p.w, 110.0f64.max(self.boxes[&Box_::S("p-bio")].height(&self.g, p.w - 26.0, st(14.08, 400), 20.4) + 22.0));
        self.area(Box_::S("p-bio"), b, "Tell people a little about yourself");
        p.y = b.bottom() + 4.0;
        let n = self.boxes[&Box_::S("p-bio")].text.chars().count();
        let l = self.g.layout(&format!("{n} / 500"), st(12.0, 400), &[]);
        self.g.draw(&l, p.x + p.w - l.w, p.y, muted());
        p.y += 36.0;
        let on = self.profile_changed();
        let w = self.main_button(p.x, p.y, "Save Changes", act("profile-save", ""), on, accent());
        let w2 = self.main_button(p.x + w + 10.0, p.y, "Reset", act("profile-reset", ""), on, bg3());
        if on { self.unsaved(p.x + w + w2 + 24.0, p.y + 15.5); }
        p.y += 31.0;
        // What others will see, beside it (or under it in a narrow window).
        let (x, mut y) = if side { (p.x + full + 40.0, top.max(pane.y + 16.0)) } else { (p.x, p.y + 30.0) };
        self.g.text("PREVIEW", x, y, st(12.48, 700).spacing(0.25), muted());
        y += 22.0;
        let nick = self.boxes[&Box_::S("p-nick")].text.trim().to_string();
        let s = self.set.take().unwrap();
        let c = Card { shown: if nick.is_empty() { me.clone() } else { nick }, user: me.clone(), bio: self.boxes[&Box_::S("p-bio")].text.trim().into(), tint: s.tint, since: String::new(), banner: match &s.banner { Banner::New(_, i) => Some(i), Banner::Kept => s.old_banner.as_ref(), Banner::Gone => None }, own: true, status: "online", ..Default::default() };
        let h = self.paint_card(&c, x, y, true);
        drop(c);
        self.set = Some(s);
        if !side { p.y = y + h; }
    }
    fn rule(&mut self, p: &mut Pen) { p.y += 24.0; self.g.rect(r(p.x, p.y, p.w, 1.0), line()); p.y += 22.0; }
    fn unsaved(&self, x: f64, cy: f64) { self.g.circle(x + 3.5, cy, 3.5, YELLOW); self.g.textc("Unsaved changes", x + 14.0, cy, st(13.6, 400), YELLOW); }
    /// A box of several lines.
    pub fn area(&mut self, b: Box_, a: Rect, hint: &str) {
        let f = self.focus == Some(b);
        self.g.round(a, 6.0, bg2());
        self.g.border(a, 6.0, 1.0, if f { accent() } else { line() });
        let c = self.caret();
        self.boxes[&b].draw(&self.g, r(a.x + 13.0, a.y + 11.0, a.w - 26.0, a.h - 22.0), st(14.08, 400), 20.4, hint, f, c);
        self.hit(a, Act::Focus(b), Cursor::Text, "");
    }
    fn cropper(&mut self, p: &mut Pen, c: &Crop) {
        let (w, h) = c.size();
        let b = r(p.x, p.y, w, h);
        c.paint(&self.g, b);
        if c.still { self.hit(b, Act::Slide("crop", String::new()), Cursor::Hand, ""); }
        self.slides.insert("crop", (b, 0.0, 0.0));
        p.y += h + 14.0;
        if c.still { let t = r(p.x, p.y, w, 22.0); self.track(t, (c.zoom - 1.0) / 2.0); self.hit(t, Act::Slide("crop-zoom", String::new()), Cursor::Hand, ""); self.slides.insert("crop-zoom", (t, 1.0, 3.0)); p.y += 34.0; }
        let x = self.main_button(p.x, p.y, "Cancel", act("crop-cancel", ""), true, bg3());
        self.main_button(p.x + x + 8.0, p.y, if c.banner { "Apply" } else { "Save" }, act("crop-done", ""), true, accent());
        p.y += 43.0;
        self.say(p, if c.still { "Drag the image to reposition it, and use the slider to zoom." } else { "Animated image — it’s kept exactly as it is so it keeps moving, filled and centred like this. (Cropping would freeze it on one frame.)" });
    }

    // ── Account ──────────────────────────────────────────────────────────────

    fn online_here(&self) -> bool { !crate::cloud::state(&self.slug).is_null() }
    fn cloud(&mut self, what: &'static str, a: Json) { self.s().busy = Some(what); self.s().said.remove(what); self.send(Cmd::Online(what, a)); }

    fn page_account(&mut self, p: &mut Pen) {
        self.h2(p, "Account");
        let st_ = crate::cloud::state(&self.slug);
        let (online, acc) = (!st_.is_null(), self.s().online.get("account").clone());
        let err = self.s().said.get("status").filter(|s| !s.1).map(|s| s.0.clone());
        let gone = err.as_deref() == Some("gone");
        let name = Some(acc.s("username")).filter(|n| !n.is_empty()).unwrap_or(st_.s("username"));
        let sync = crate::util::parse_time(st_.get("last_sync").str()).filter(|t| *t > 0);
        let (ic, c, main, sub) = if !online { ("devices", muted(), "Offline".to_string(), "This account is only on this computer.".to_string()) }
            else if gone { ("warning", YELLOW, "Not online any more".into(), "chriscord.app doesn’t have this account. The account on this computer is fine.".into()) }
            else if let Some(e) = err { ("warning", YELLOW, format!("Online as {name}"), format!("Couldn’t check: {e}")) }
            else { ("verified_user", GREEN, format!("Online as {name}"), sync.map_or("Not synced yet".into(), |t| format!("Last synced {}", ago(t)))) };
        self.card(r(p.x, p.y, p.w, 66.0));
        self.g.icon(ic, p.x + 16.0, p.y + 22.0, 22.0, c);
        self.g.textc(&main, p.x + 50.0, p.y + 24.0, st(14.72, 400).max(p.w - 70.0), strong());
        self.g.textc(&sub, p.x + 50.0, p.y + 44.0, st(12.48, 400).max(p.w - 70.0), muted());
        p.y += 84.0;
        self.tag(p, "Your key");
        let id = self.account_id.clone();
        self.say(p, &format!("{}\nThe start of your public key. It never changes, so people can check it's really you.", id[..32.min(id.len())].as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join(" ")));
        p.y += 20.0;
        if !online || gone {
            if gone { self.grey(p.x, p.y, "Keep It Offline", "", act("online-forget", ""), true); p.y += 50.0; }
            if gone { return; }
            self.say(p, "This account lives only on this computer. Making it online lets you sign in on your other computers with a password, keeps your profile, appearance and saved servers in sync, and lists your username with your public key on chriscord.app, so people can check it’s really you.");
            p.y += 8.0;
            self.say(p, "Everything that syncs is encrypted on this computer first. chriscord.app can’t read it and never sees your password. Your email is only for a confirmation link.");
            p.y += 16.0;
            self.tag(p, "Username");
            if !self.boxes.contains_key(&Box_::S("n-user")) { let m = crate::account::meta(&self.slug).s("username"); self.need(Box_::S("n-user"), false, false); self.field(Box_::S("n-user")).set(&m); }
            self.line_box(p, Box_::S("n-user"), "", false);
            self.say(p, "2–32 letters, numbers, _ . or -. You can change it later; your key stays the same.");
            p.y += 14.0;
            self.tag(p, "Email");
            self.line_box(p, Box_::S("n-mail"), "", false);
            p.y += 10.0;
            self.tag(p, "Password");
            self.line_box(p, Box_::S("n-pass"), "At least 10 characters", true);
            self.line_box(p, Box_::S("n-pass2"), "Type it again", true);
            self.say(p, "For signing in on other computers. This computer keeps using your passphrase.");
            self.told(p, "make");
            p.y += 14.0;
            let busy = self.s().busy == Some("make");
            self.button(if busy { "Making it online…" } else { "Make Account Online" }, r(p.x, p.y, 190.0, 34.0), 13.6, accent(), WHITE, act("online", "make"));
            p.y += 50.0;
            return;
        }
        self.say(p, "Your profile, appearance and servers are kept the same on every computer you’re signed in to: what you change goes up a few seconds later.");
        p.y += 8.0;
        self.grey(p.x, p.y, "Sync Now", "refresh", act("online-sync", ""), true);
        p.y += 56.0;
        if acc.is_null() { let b = self.s().busy.is_some(); self.say(p, if b { "Asking chriscord.app…" } else { "Couldn’t get the account’s details. Open this page again to retry." }); return; }
        self.tag(p, "Username");
        self.row_box(p, "a-user", &acc.s("username"), "", false, "Change", "username");
        self.say(p, "Your public key never changes, so the people who know you keep knowing it's you. Servers you've already joined keep the name you joined them with.");
        self.told(p, "username");
        p.y += 22.0;
        let ok = acc.b("email_verified");
        self.tag(p, "Email");
        self.row_box(p, "a-mail", &acc.s("email"), "", false, "Change", "email");
        let by = acc.i("verify_by");
        self.say(p, &if ok { "Confirmed. It confirms it’s you on a new computer, and you can sign in with it. Never shown to anyone.".into() } else { format!("Not confirmed yet: open the link sent to {}.{}", acc.s("email"), if by > 0 { format!(" Until you do, the online account is removed on {} (the one on this computer stays).", day(by)) } else { String::new() }) });
        if !ok { p.y += 8.0; let b = self.s().busy.is_none(); self.grey(p.x, p.y, "Send the Link Again", "", act("online", "resend"), b); p.y += 40.0; }
        self.told(p, "email"); self.told(p, "resend");
        p.y += 22.0;
        self.tag(p, "Password");
        for (b, h) in [("a-old", "Current password"), ("a-new", "New password (at least 10 characters)"), ("a-new2", "New password again")] { self.line_box(p, Box_::S(b), h, true); }
        let free = self.s().busy.is_none();
        let b = self.s().busy == Some("password");
        self.grey(p.x, p.y, if b { "Changing…" } else { "Change Password" }, "", act("online", "password"), free);
        p.y += 40.0;
        self.told(p, "password");
        p.y += 22.0;
        self.tag(p, "Recovery Key");
        self.say(p, "Lost yours? Make a new one. The old one stops working.");
        p.y += 8.0;
        self.row_box(p, "a-rec", "", "Your password", true, "New Recovery Key", "recovery");
        self.told(p, "recovery");
        p.y += 22.0;
        self.tag(p, "Computers");
        self.say(p, "Where this account is used. Signing in with your password on any other computer needs a confirmation from your email first. Remove one you don’t use any more, or don’t recognise, and change your password.");
        p.y += 10.0;
        let ds = self.s().online.get("devices").arr().to_vec();
        if ds.is_empty() { self.say(p, "None yet."); }
        for d in &ds {
            self.card(r(p.x, p.y, p.w, 56.0));
            self.g.icon("computer", p.x + 11.0, p.y + 18.0, 20.0, muted());
            self.g.textc(&d.s("name"), p.x + 42.0, p.y + 20.0, st(14.08, 400).max(p.w - 180.0), strong());
            self.g.textc(&format!("Added {} · last used {}", day(d.i("added_at")), ago(d.i("last_seen"))), p.x + 42.0, p.y + 38.0, st(12.16, 400).max(p.w - 180.0), muted());
            let sure = self.s().sure == d.i("id");
            let t = if sure { "Remove?" } else { "Remove" };
            let w = self.g.layout(t, st(13.6, 400), &[]).w + 34.0;
            self.grey(p.x + p.w - w - 11.0, p.y + 11.0, t, "", act("device", d.i("id").to_string()), free);
            p.y += 62.0;
        }
        p.y += 22.0;
        self.g.text("DELETE ONLINE ACCOUNT", p.x, p.y, st(12.48, 700).spacing(0.25), RED);
        p.y += 22.0;
        self.say(p, "Removes it from chriscord.app and stops syncing. The account on this computer stays exactly as it is, offline.");
        p.y += 8.0;
        self.row_box(p, "a-del", "", "Your password", true, "Delete", "delete");
        self.told(p, "delete");
    }
    /// A box with its button beside it, filled in the first time.
    fn row_box(&mut self, p: &mut Pen, b: &'static str, v: &str, hint: &str, secret: bool, go: &str, what: &'static str) {
        let k = Box_::S(b);
        if !self.boxes.contains_key(&k) { self.need(k, secret, false); self.field(k).set(v); }
        let busy = self.s().busy;
        let t = if busy == Some(what) { "…" } else { go };
        let w = self.g.layout(t, st(13.6, 400), &[]).w + 34.0;
        self.input_box(k, r(p.x, p.y, p.w - w - 8.0, 37.0), hint);
        self.grey(p.x + p.w - w, p.y + 1.5, t, "", act("online", what), busy.is_none());
        p.y += 45.0;
    }
    fn told(&mut self, p: &mut Pen, what: &str) { if let Some((t, ok)) = self.s().said.get(what).cloned() { p.y += 4.0; self.words(p, &t, 13.12, if ok { GREEN } else { RED }); } }

    pub fn online_answer(&mut self, what: &str, got: crate::util::Res<Json>) {
        let Some(s) = &mut self.set else { return };
        s.busy = None;
        if what == "make" {
            match got {
                Ok(_) => { for b in ["n-pass", "n-pass2", "n-user", "n-mail"] { self.boxes.remove(&Box_::S(b)); } if matches!(self.focus, Some(Box_::S(_))) { self.focus = None; } self.cloud("status", Json::obj()); }
                Err(e) => { s.said.insert(what.into(), (e, false)); }
            }
            return;
        }
        match got {
            Ok(j) => {
                s.online = j.clone();
                let said = j.s("said");
                match what {
                    "recovery" => { s.said.insert(what.into(), ("New recovery key made. The old one no longer works.".into(), true)); self.token_dialog("Your recovery key", "Write it down or save it somewhere safe. It’s the only way back into your online account if you forget your password, and it’s only shown this once.", said, "I’ve saved it somewhere safe"); }
                    "delete" => { self.toast(said); self.boxes.retain(|b, _| !matches!(b, Box_::S(n) if n.starts_with("a-"))); return; }
                    "username" => { let n = j.get("account").s("username"); s.said.insert(what.into(), (said, true)); self.send(Cmd::Renamed(n)); }
                    _ => if !said.is_empty() { s.said.insert(what.into(), (said, true)); }
                }
                for b in ["a-old", "a-new", "a-new2", "a-rec", "a-del"] { if let Some(f) = self.boxes.get_mut(&Box_::S(b)) { f.take(); } }
            }
            Err(e) => { s.said.insert(what.into(), (e, false)); }
        }
    }
    /// A recovery key, shown this once.
    pub fn recovery_key(&mut self, key: &str) { self.token_dialog("Save Your Recovery Key", "If you forget your chriscord.app password, this key is the only way back into your online account. Nobody can reset it for you, because nobody else can open your data. It’s only shown this once.", key.into(), "I’ve saved it somewhere safe"); }
    /// Something shown once, to be copied.
    fn token_dialog(&mut self, title: &str, text: &str, token: String, saved: &str) { self.dialog = Some(Dialog::Token { title: title.into(), text: text.into(), token, link: String::new(), saved: saved.into(), ok: false }); }

    pub fn paint_token(&mut self, title: &str, text: &str, token: &str, link: &str, saved: &str, ok: bool, a: Rect) {
        let w = 520f64.min(a.w * 0.95);
        let lt = self.g.layout(text, st(14.4, 400).wrap(w - 60.0, 21.6), &[]);
        // Broken into lines here, by width: left to wrap by itself the text
        // would get hyphens that aren't in it.
        let mono = |g: &Gfx, t: &str, size: f64| {
            let (mut wide, mut o, mut at) = (HashMap::new(), String::new(), 0.0);
            for c in t.chars() { let k = *wide.entry(c).or_insert_with(|| g.layout(&c.to_string(), st(size, 400), &[]).w); if at + k > w - 92.0 { o.push('\n'); at = 0.0; } o.push(c); at += k; }
            g.layout(&o, st(size, 400).wrap(w - 60.0, size * 1.45), &[])
        };
        let (l1, l2) = (mono(&self.g, token, 12.16), (!link.is_empty()).then(|| mono(&self.g, link, 11.2)));
        let h = 28.0 + 40.0 + lt.h + 16.0 + l1.h + 24.0 + 52.0 + l2.as_ref().map_or(0.0, |l| l.h.min(80.0) + 24.0 + 52.0 + 64.0) + 34.0 + 58.0;
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - h / 2.0).max(a.y + 4.0).floor(), w, h);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let (x, w, mut y) = (b.x + 30.0, w - 60.0, b.y + 28.0);
        self.g.text(title, x, y, st(19.2, 700).max(w), strong());
        y += 40.0;
        self.g.draw(&lt, x, y, muted());
        y += lt.h + 16.0;
        let boxed = |s: &mut App, l: &Layout, y: f64, most: f64| { let q = r(x, y, w, l.h.min(most) + 24.0); s.g.round(q, 8.0, bg0()); s.g.border(q, 8.0, 1.0, line()); s.g.push(q.grow(-6.0)); s.g.draw(l, x + 12.0, y + 12.0, strong()); s.g.pop(); q.bottom() + 10.0 };
        y = boxed(self, &l1, y, 400.0);
        self.grey(x, y, "Copy", "content_copy", act("copy", token), true);
        y += 42.0;
        if let Some(l) = l2 {
            self.g.text("ADD TO SERVER LINK", x, y, st(12.48, 700).spacing(0.25), muted());
            self.g.text("Someone with Manage Bots on a server opens this to add the bot. It doesn’t contain the token.", x, y + 20.0, st(12.8, 400).wrap(w, 18.0), muted());
            y = boxed(self, &l, y + 58.0, 80.0);
            self.grey(x, y, "Copy Link", "link", act("copy", link), true);
            y += 42.0;
        }
        self.tick(x, y + 4.0, w, saved, ok, false, act("token-ok", ""));
        let dw = self.g.layout("Done", st(13.6, 600), &[]).w + 32.0;
        self.main_button(b.right() - 30.0 - dw, b.bottom() - 58.0, "Done", Act::CloseDialog, ok, accent());
    }

    // ── Bots ─────────────────────────────────────────────────────────────────

    fn load_bots(&mut self) { match bots::list(&self.slug) { Ok(b) => self.s().bots = b, Err(e) => self.toast(e) } }

    fn page_bots(&mut self, p: &mut Pen) {
        self.h2(p, "Bots");
        self.say(p, "A bot is a program that joins servers with an identity of its own, to play music in calls, answer commands, post reminders and so on. Make one here and you get its token, for whoever runs it, and an Add to server link: someone with Manage Bots on a server adds it from the link and picks which channels it sees. It always shows as a bot, made by you, and never needs a server’s join key or owner key.");
        p.y += 14.0;
        self.main_button(p.x, p.y, "New Bot", act("bot-form", "1"), !self.set.as_ref().unwrap().bot_form, accent());
        p.y += 45.0;
        if self.s().bot_form {
            let rules = ["Its description says what it keeps.", "It keeps only what its job needs, and doesn’t pass on what it reads.", "When it’s removed from a server, it forgets that server.", "It asks for no more than it needs.", "Its token stays secret, and you revoke it the moment it might have leaked."];
            let top = p.y;
            // Drawn after its size is known: the first pass only measures.
            for pass in 0..2 {
                let (n_hits, mut q) = (self.hits.len(), Pen { x: p.x + 16.0, y: top + 18.0, w: p.w - 32.0 });
                if pass == 0 { self.g.push(r(0.0, 0.0, 0.0, 0.0)); }
                q.y += self.problem(q.x, q.y, q.w);
                self.tag(&mut q, "Name");
                self.need(Box_::S("b-name"), false, false);
                self.field(Box_::S("b-name")).most = 32;
                self.line_box(&mut q, Box_::S("b-name"), "My Bot", false);
                self.say(&mut q, "2–32 characters. A server can show it under another name if this one’s taken there.");
                q.y += 14.0;
                self.need(Box_::S("b-about"), false, true);
                self.field(Box_::S("b-about")).most = 190;
                let n = self.boxes[&Box_::S("b-about")].text.chars().count();
                self.tag(&mut q, &format!("Description   {n}/190"));
                self.area(Box_::S("b-about"), r(q.x, q.y, q.w, 82.0), "Answers commands in chat. Keeps nothing after it replies.");
                q.y += 88.0;
                self.say(&mut q, "What it does, and what it keeps and for how long. People adding it read this.");
                q.y += 14.0;
                self.tag(&mut q, "What it asks for");
                let perms = self.s().bot_perms;
                for group in ["Text", "Voice", "Other"] {
                    self.g.text(&group.to_uppercase(), q.x, q.y + 4.0, st(11.2, 700).spacing(0.45), muted());
                    q.y += 24.0;
                    let mut i = 0;
                    for (bit, name, g) in bots::PERMS { if *g != group { continue; } self.tick(q.x + (i % 2) as f64 * (q.w / 2.0 + 8.0), q.y + (i / 2) as f64 * 25.0, q.w / 2.0 - 8.0, name, perms & bit != 0, false, act("bot-perm", bit.to_string())); i += 1; }
                    q.y += (i as f64 / 2.0).ceil() * 25.0 + 6.0;
                }
                self.say(&mut q, "Whoever adds it decides; this is only what’s ticked to start with. It never gets Administrator or Manage Bots.");
                q.y += 16.0;
                self.words(&mut q, "Making a bot, you agree to the bot rules:", 13.12, ink());
                self.words(&mut q, &rules.map(|r| format!("  •  {r}")).join("\n"), 13.12, muted());
                q.y += 8.0;
                let ok = self.s().bot_rules;
                q.y += self.tick(q.x, q.y, q.w, "I’ll follow these", ok, false, act("bot-rules", "")) + 14.0;
                let long = self.boxes[&Box_::S("b-name")].text.trim().chars().count() >= 2;
                let w = self.main_button(q.x + q.w - 90.0, q.y, "Make Bot", act("bot-make", ""), ok && long, accent());
                self.main_button(q.x + q.w - 90.0 - 84.0, q.y, "Cancel", act("bot-form", ""), true, bg3());
                let _ = w;
                q.y += 47.0;
                if pass == 0 { self.g.pop(); self.hits.truncate(n_hits); self.card(r(p.x, top, p.w, q.y - top)); }
                p.y = q.y + 10.0;
            }
        }
        let list = self.s().bots.clone();
        if list.is_empty() { p.y += 10.0; self.say(p, "You haven’t made any bots yet."); return; }
        p.y += 12.0;
        self.tag(p, "Your Bots");
        for b in &list {
            let c = b.get("cert");
            let (key, off) = (c.s("bot_key"), b.i("revoked_at"));
            let about = self.g.layout(&c.s("description"), st(13.6, 400).wrap(p.w - 30.0, 19.7), &[]);
            let ask: Vec<&str> = bots::PERMS.iter().filter(|x| b.i("permissions") & x.0 == x.0).map(|x| x.1).collect();
            let asks = self.g.layout(&format!("Asks for: {}", if ask.is_empty() { "nothing".into() } else { ask.join(", ") }), st(13.12, 400).wrap(p.w - 30.0, 18.4), &[(0..9, Mark::Bold)]);
            let h = 12.0 + 40.0 + if c.s("description").is_empty() { 0.0 } else { about.h + 8.0 } + asks.h + 6.0 + 24.0 + 44.0 + 12.0;
            let q = r(p.x, p.y, p.w, h);
            self.card(q);
            self.g.icon("smart_toy", q.x + 14.0, q.y + 13.0, 22.0, muted());
            let w = self.g.text(&c.s("name"), q.x + 46.0, q.y + 12.0, st(16.0, 700).max(q.w - 160.0), strong());
            if off > 0 { let g = r(q.x + 56.0 + w, q.y + 13.0, 62.0, 18.0); self.g.round(g, 9.0, fade(YELLOW, 0.18)); self.g.centre("Revoked", g, st(10.9, 700), YELLOW); }
            self.g.text(&format!("Made {}{}", day(c.i("created")), if off > 0 { format!(" · revoked {}", day(off)) } else { String::new() }), q.x + 46.0, q.y + 33.0, st(12.48, 400), muted());
            let mut y = q.y + 54.0;
            if !c.s("description").is_empty() { self.g.draw(&about, q.x + 15.0, y, ink()); y += about.h + 8.0; }
            self.g.draw(&asks, q.x + 15.0, y, muted());
            y += asks.h + 6.0;
            self.g.text(&format!("Key {}", key[..32.min(key.len())].as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join(" ")), q.x + 15.0, y, st(11.84, 400), muted());
            y += 26.0;
            if off > 0 { self.grey(q.x + 15.0, y, "Remove from List", "delete", act("bot-forget", key), true); }
            else { let w = self.grey(q.x + 15.0, y, "Copy Add to Server Link", "link", act("copy", bots::add_link(b)), true); self.grey(q.x + 23.0 + w, y, "Revoke", "key_off", act("bot-revoke", key), true); }
            p.y += h + 10.0;
        }
    }

    // ── Appearance ───────────────────────────────────────────────────────────

    fn boxed_tick(&mut self, p: &mut Pen, rows: &[(&str, bool, &'static str, String)]) {
        let w = p.w;
        let l: Vec<_> = rows.iter().map(|x| self.g.layout(&x.3, st(12.8, 400).wrap(w - 30.0, 19.2), &[])).collect();
        let h = l.iter().map(|l| 24.0 + if l.w > 0.0 { l.h } else { 0.0 } + 12.0).sum::<f64>() + 12.0;
        self.g.round(r(p.x, p.y, w, h), 8.0, bg1());
        self.g.border(r(p.x, p.y, w, h), 8.0, 1.0, line());
        let mut y = p.y + 13.0;
        for ((t, on, what, _), l) in rows.iter().zip(&l) { self.tick(p.x + 15.0, y, w - 30.0, t, *on, false, act(what, "")); self.g.draw(l, p.x + 15.0, y + 23.0, muted()); y += 36.0 + if l.w > 0.0 { l.h } else { 0.0 }; }
        p.y += h + 18.0;
    }

    fn page_appearance(&mut self, p: &mut Pen, pane: Rect) {
        self.h2(p, "Appearance");
        let (over, chat, theirs) = (self.client.b("appearanceOverride"), self.screen == Screen::Chat, !self.server_theme.is_null());
        let n = self.name.clone();
        let hint = if !chat { "You’re not on a server right now, so your own theme below is what you see.".into() } else if !theirs { format!("{n} uses the default look, so your own theme below is shown there.") } else if over { format!("{n} has its own theme, but you’re using yours instead.") } else { format!("{n} has its own theme, and you’re seeing it. Tick this to use your theme below instead.") };
        self.boxed_tick(p, &[("Use my own theme instead of the server's", over, "c-override", hint)]);
        let spells = self.spell.works();
        self.boxed_tick(p, &[
            ("Check spelling while typing", self.client.b("spellcheck"), "c-spell", if spells { "Misspelled words get a red underline in the message box; right-click one for suggestions or to add it to your dictionary.".into() } else { "There’s no spell checker on this computer: install Enchant and a dictionary (hunspell-en-us, say).".into() }),
            ("Make link previews for links I send", self.client.b("linkPreviews"), "c-previews", "This app looks at the page and puts the title and picture inside your message, encrypted. The site sees your computer ask for it; nobody else has to, and the server never sees the link.".into())]);
        let ring = self.client.s("ringStyle");
        let w = p.w;
        self.g.round(r(p.x, p.y, w, 140.0), 8.0, bg1());
        self.g.border(r(p.x, p.y, w, 140.0), 8.0, 1.0, line());
        self.g.text("SPEAKING RING", p.x + 15.0, p.y + 14.0, st(12.48, 700).spacing(0.25), muted());
        self.choice(r(p.x + 15.0, p.y + 36.0, w - 30.0, 36.0), match ring.as_str() { "instant" => "On / off", "grow" => "Grow", _ => "Fade" }, "ring", true);
        self.g.text("The green ring around someone in a call while they're talking: On / off shows and hides it at once, Fade fades it in and out, Grow gets bigger the louder they are.", p.x + 15.0, p.y + 82.0, st(12.8, 400).wrap(w - 30.0, 19.2), muted());
        p.y += 158.0;
        self.boxed_tick(p, &[("Animations", self.smooth(), "c-motion", "Things fade, slide and grow as they open and close, and pictures fly to their place. This doesn’t need a graphics card; turn it off if you’d rather everything happened at once. GIFs play either way.".into()), ("Elastic scrolling", self.client.b("elasticScroll"), "c-elastic", "A small bounce when you scroll past the top or bottom of the chat.".into())]);
        let side = p.w > 860.0;
        let (top, full) = (p.y, p.w);
        if side { p.w -= 520.0; }
        let look = self.s().look.clone();
        self.look_colours(p, &look);
        self.tag(p, "Background Image");
        let has = !look.s("image").is_empty();
        let w = self.grey(p.x, p.y, "Choose Image", "", act("look-image", ""), true);
        self.grey(p.x + w + 8.0, p.y, "Remove Image", "", act("look-noimage", ""), has);
        p.y += 46.0;
        if has {
            self.tag(p, "Blur");
            self.slider(p, "look-blur", look.i("blur") as f64, 0.0, 100.0, &format!("{}%", look.i("blur")));
            p.y += 6.0;
            self.tag(p, "Darken");
            self.slider(p, "look-dim", look.i("dim") as f64, 0.0, 90.0, &format!("{}%", look.i("dim")));
        }
        self.say(p, "Shows behind the channel list, chat and member list, which turn see-through to let it through. Darken it to keep text easy to read.");
        p.y += 20.0;
        let on = look != *self.client.get("appearance");
        let a = self.main_button(p.x, p.y, "Save Changes", act("look-save", ""), on, accent());
        let b = self.main_button(p.x + a + 10.0, p.y, "Revert", act("look-revert", ""), on, bg3());
        self.main_button(p.x + a + b + 20.0, p.y, "Reset to Default", act("look-default", ""), true, bg3());
        p.y += 41.0;
        if on { self.unsaved(p.x, p.y + 6.0); }
        p.y += 22.0;
        let q = r(p.x, p.y, p.w, 12.0 + 24.0 + 7.0 * 22.0 + 8.0);
        self.g.round(q, 8.0, bg1());
        self.g.border(q, 8.0, 1.0, line());
        self.g.text("DEFAULT COLORS, FOR REFERENCE", q.x + 14.0, q.y + 13.0, st(12.48, 700).spacing(0.25).max(q.w - 28.0), muted());
        for (i, (n, c)) in [("Chat background", 0), ("Panels (channels, members)", 1), ("Inputs, popups", 2), ("Hover, selected", 3), ("Borders", 4), ("Accent", 5), ("Text", 7)].iter().enumerate() {
            let y = q.y + 46.0 + 22.0 * i as f64;
            self.g.round(r(q.x + 14.0, y - 7.0, 14.0, 14.0), 3.0, DEFAULT[*c]);
            self.g.border(r(q.x + 14.0, y - 7.0, 14.0, 14.0), 3.0, 1.0, 0xffffff33);
            self.g.textc(n, q.x + 36.0, y, st(12.8, 400), ink());
            self.g.textc(&hex(DEFAULT[*c]), q.x + 226.0, y, st(12.8, 400), muted());
        }
        p.y = q.bottom();
        let (x, y) = if side { (p.x + full - 480.0, top.max(pane.y + 16.0)) } else { (p.x, p.y + 26.0) };
        self.g.text("PREVIEW", x, y, st(12.48, 700).spacing(0.25), muted());
        self.paint_preview(r(x, y + 22.0, 480f64.min(full), 300.0), &look);
        let b = r(x, y + 332.0, 120.0, 31.0);
        self.g.round(b, 6.0, palette_of(&look)[5]);
        self.g.centre("Sample button", b, st(13.6, 600), WHITE);
        if !side { p.y = b.bottom(); }
    }
    /// The theme colour and the accent, to choose.
    pub fn look_colours(&mut self, p: &mut Pen, look: &Json) {
        let (base, acc) = (parse(look.get("base").str()), parse(look.get("accent").str()));
        self.tag(p, "Theme Color");
        let mut x = p.x;
        for (name, c) in THEMES {
            if x + 34.0 > p.x + p.w { x = p.x; p.y += 42.0; }
            let col = parse(c);
            let b = r(x, p.y, 34.0, 34.0);
            if col == base { self.g.circle(b.mid().0, b.mid().1, 19.0, accent()); }
            self.g.circle(b.mid().0, b.mid().1, 17.0, if col == base { strong() } else { line() });
            self.g.circle(b.mid().0, b.mid().1, 15.0, col.unwrap_or(DEFAULT[1]));
            if col.is_none() { self.g.centre("DEF", b, st(9.6, 700), WHITE); }
            self.hit(b, act("look-base", c), Cursor::Hand, name);
            x += 42.0;
        }
        p.y += 46.0;
        self.colour_row(p, base.unwrap_or(DEFAULT[1]), base.is_some(), "base");
        self.say(p, "The panels, backgrounds and borders are all worked out from this one color. Pick a light one for a light theme.");
        p.y += 18.0;
        self.tag(p, "Accent Color");
        self.colour_row(p, acc.unwrap_or(DEFAULT[5]), acc.is_some(), "accent");
        self.say(p, "Buttons, links, highlights and your reactions.");
        p.y += 18.0;
    }
    fn colour_row(&mut self, p: &mut Pen, c: Col, on: bool, what: &'static str) {
        self.swatch(p.x, p.y, c, what);
        self.g.textc(&if on { hex(c).to_uppercase() } else { "Default".into() }, p.x + 54.0, p.y + 16.0, st(13.6, 400), ink());
        self.grey(p.x + 134.0, p.y - 1.0, "Reset", "", act(if what == "base" { "look-base" } else { "look-accent" }, ""), on);
        p.y += 42.0;
    }
    /// A little Chriscord, in the colours being tried.
    pub fn paint_preview(&mut self, b: Rect, look: &Json) {
        let c = palette_of(look);
        self.g.push_round(b, 10.0);
        self.g.rect(b, c[0]);
        let key = format!("{}/{}", look.s("image").len(), look.i("blur"));
        let img = look.s("image");
        if img.is_empty() { self.s().look_pic = None; }
        else if self.s().look_pic.as_ref().is_none_or(|p| p.0 != key) { let i = data_url(&img).and_then(|d| Image::still(&d, 960.0)).map(|i| if look.i("blur") > 0 { i.soften(look.i("blur") as f64 * 0.3 * 0.7) } else { i }); self.s().look_pic = i.map(|i| (key, i)); }
        let s = self.set.as_ref().or(self.x.manage.look.as_deref()).unwrap();
        let pic = s.look_pic.is_some();
        if let Some((_, i)) = &s.look_pic { self.g.image(i, b, 0.0, 1.0); self.g.rect(b, (look.i("dim") * 255 / 100) as u32); }
        let see = |x: Col, k: f64| if pic { fade(x, k) } else { x };
        let (s, m) = (r(b.x, b.y, 120.0, b.h), r(b.right() - 96.0, b.y, 96.0, b.h));
        let t = r(s.right(), b.y, m.x - s.right(), b.h);
        self.g.rect(s, see(c[1], 0.72)); self.g.rect(m, see(c[1], 0.72)); if pic { self.g.rect(t, fade(c[0], 0.45)); }
        for x in [s.right() - 1.0, m.x] { self.g.rect(r(x, b.y, 1.0, b.h), c[4]); }
        let f = st(11.5, 400);
        self.g.textc("My Server", s.x + 10.0, b.y + 18.0, st(11.5, 800), c[9]);
        self.g.rect(r(s.x + 6.0, b.y + 34.0, 107.0, 1.0), c[4]);
        self.g.textc("TEXT", s.x + 10.0, b.y + 50.0, st(9.6, 800), c[8]);
        self.g.round(r(s.x + 6.0, b.y + 59.0, 107.0, 21.0), 4.0, c[3]);
        for (n, y, k) in [("# general", 69.5, 9), ("# memes", 92.0, 8), ("Hangout", 138.0, 8)] { self.g.textc(n, s.x + if n == "Hangout" { 28.0 } else { 12.0 }, b.y + y, f, c[k]); }
        self.g.textc("VOICE", s.x + 10.0, b.y + 115.0, st(9.6, 800), c[8]);
        self.g.icon("volume_up", s.x + 11.0, b.y + 132.0, 12.0, c[8]);
        self.g.rect(r(s.x + 6.0, b.bottom() - 36.0, 107.0, 1.0), c[4]);
        let dot = |a: &App, x: f64, y: f64, t: &str, col: u32| { a.g.circle(x, y, 9.0, rgb(col)); a.g.centre(t, r(x - 9.0, y - 9.0, 18.0, 18.0), st(9.6, 700), WHITE); };
        dot(self, s.x + 19.0, b.bottom() - 18.0, "Y", 0x5865f2);
        self.g.textc("you", s.x + 34.0, b.bottom() - 18.0, st(11.5, 700), c[9]);
        self.g.textc("# general", t.x + 10.0, b.y + 17.0, st(11.5, 800), c[9]);
        self.g.rect(r(t.x, b.y + 34.0, t.w, 1.0), c[4]);
        for (i, (who, what, col)) in [("alex", "anyone on tonight?", 0xe67e22), ("sam", "yeah, hop in voice", 0x1abc9c)].into_iter().enumerate() {
            let y = b.y + 52.0 + 44.0 * i as f64;
            dot(self, t.x + 19.0, y, &who[..1].to_uppercase(), col);
            let w = self.g.textc(who, t.x + 36.0, y - 6.0, st(11.5, 700), c[9]);
            self.g.textc("Today", t.x + 42.0 + w, y - 5.5, st(9.6, 400), c[8]);
            let l = self.g.layout(what, f, &if i == 1 { vec![(what.len() - 5..what.len(), Mark::Color(c[5])), (what.len() - 5..what.len(), Mark::Underline)] } else { vec![] });
            self.g.draw(&l, t.x + 36.0, y + 2.0, c[7]);
            dot(self, m.x + 16.0, b.y + 44.0 + 26.0 * i as f64, &who[..1].to_uppercase(), col);
            self.g.textc(who, m.x + 31.0, b.y + 44.0 + 26.0 * i as f64, f, c[7]);
        }
        let q = r(t.x + 36.0, b.y + 116.0, 38.0, 20.0);
        self.g.round(q, 6.0, c[3]); self.g.border(q, 6.0, 1.0, c[5]);
        self.g.centre("👍 2", q, st(11.0, 400), c[9]);
        let q = r(t.x + 10.0, b.bottom() - 42.0, t.w - 20.0, 32.0);
        self.g.round(q, 6.0, c[2]);
        self.g.textc("Message #general", q.x + 10.0, q.mid().1, f, c[8]);
        self.g.textc("ONLINE — 2", m.x + 10.0, b.y + 20.0, st(9.6, 800), c[8]);
        self.g.pop();
        self.g.border(b, 10.0, 1.0, line());
    }

    /// The colour picker, by the button that opened it.
    pub fn paint_picking(&mut self, a: Rect) {
        let Some(Picking { what: _, at, hsv: (h, s, v) }) = self.s().picking.take() else { return };
        let what = self.picking_what;
        self.s().picking = Some(Picking { what, at, hsv: (h, s, v) });
        self.hit(a, act("colour", ""), Cursor::Arrow, "");
        let b = r(at.x.min(a.right() - 240.0), if at.bottom() + 260.0 < a.bottom() { at.bottom() + 8.0 } else { (at.y - 256.0).max(a.y + 4.0) }, 232.0, 248.0);
        self.shadow(b, 10.0);
        self.card(b);
        self.hit(b, Act::None, Cursor::Arrow, "");
        let q = r(b.x + 12.0, b.y + 12.0, 208.0, 150.0);
        self.g.shade(q, 6.0, WHITE, from_hsv(h, 1.0, 1.0), false);
        self.g.shade(q, 6.0, 0x00000000, 0x000000ff, true);
        let (x, y) = (q.x + q.w * s, q.y + q.h * (1.0 - v));
        self.g.circle(x, y, 7.0, WHITE);
        self.g.circle(x, y, 5.0, from_hsv(h, s, v));
        self.hit(q, Act::Slide("hsv", String::new()), Cursor::Hand, "");
        self.slides.insert("hsv", (q, 0.0, 1.0));
        let t = r(q.x, q.bottom() + 12.0, q.w, 14.0);
        self.g.shades(t, 7.0, &[0, 60, 120, 180, 240, 300, 360].map(|d| from_hsv(d as f64, 1.0, 1.0)), false);
        self.g.circle(t.x + t.w * h / 360.0, t.mid().1, 8.0, WHITE);
        self.g.circle(t.x + t.w * h / 360.0, t.mid().1, 6.0, from_hsv(h, 1.0, 1.0));
        self.hit(t.grow(3.0), Act::Slide("hue", String::new()), Cursor::Hand, "");
        self.slides.insert("hue", (t, 0.0, 360.0));
        self.input_box(Box_::S("hex"), r(q.x, t.bottom() + 12.0, q.w, 34.0), "#rrggbb");
    }
    fn pick_colour(&mut self, what: &'static str) {
        let at = self.hits.iter().find(|h| h.act == act("colour", what)).map_or(r(300.0, 200.0, 44.0, 32.0), |h| h.at);
        let s = self.s();
        let c = match what { "tint" => s.tint.unwrap_or(rgb(0x5865f2)), "base" => parse(s.look.get("base").str()).unwrap_or(DEFAULT[1]), _ => parse(s.look.get("accent").str()).unwrap_or(DEFAULT[5]) };
        s.picking = Some(Picking { what, at, hsv: hsv(c) });
        self.picking_what = what;
        self.need(Box_::S("hex"), false, false);
        self.field(Box_::S("hex")).set(&hex(c));
        self.focus(Some(Box_::S("hex")));
    }
    fn coloured(&mut self, c: Col) { let what = self.picking_what; let s = self.s(); match what { "tint" => s.tint = Some(c), "base" => { s.look.set("base", hex(c)); } _ => { s.look.set("accent", hex(c)); } } }

    // ── Voice, keybinds, screen sharing ──────────────────────────────────────

    pub fn own(&self, k: &str, n: &str, or: i64) -> i64 { let v = self.prefs.get(k).get(n); if v.is_null() { or } else if let Json::Bool(b) = v { *b as i64 } else { v.int() } }
    pub fn device(&self, n: &str, i: usize) -> String { let id = self.prefs.get("audio").s(n); if id.is_empty() { return if i == 2 { "First camera found" } else { "System default" }.into(); } self.set.as_ref().unwrap().devices[i].iter().find(|d| d.0 == id).map_or("Not plugged in right now".into(), |d| d.1.clone()) }

    fn page_voice(&mut self, p: &mut Pen) {
        self.h2(p, "Voice & Video Settings");
        for (t, n, i) in [("Microphone", "mic", 0), ("Speaker", "speaker", 1)] { self.tag(p, t); let d = self.device(n, i); self.choice(r(p.x, p.y, p.w, 37.0), &d, n, true); p.y += 55.0; }
        let a = |s: &App, n: &str, or: i64| s.own("audio", n, or);
        self.tag(p, "Input Volume");
        let v = a(self, "inputGain", 100); self.slider(p, "v-in", v as f64, 0.0, 200.0, &format!("{v}%"));
        let on = a(self, "autoGain", 1) != 0; self.hinted(p, "Automatically adjust my volume", on, "v-autoGain", "Brings your voice to a steady, normal loudness for everyone else, however quiet your microphone is. Turn off to send exactly what Input Volume gives.");
        let on = a(self, "noiseSuppression", 1) != 0; self.hinted(p, "Noise suppression", on, "v-noiseSuppression", "Takes background noise — fans, keyboards, hum, traffic — out of your microphone on this computer, so people only hear your voice.");
        self.tag(p, "Output Volume");
        let v = a(self, "outputVolume", 100); self.slider(p, "v-out", v as f64, 0.0, 200.0, &format!("{v}%"));
        let on = a(self, "smoothing", 1) != 0; self.hinted(p, "Smooth out network hiccups", on, "v-smoothing", "When someone's connection stutters, their voice can fall behind. This catches it back up by shortening the pauses between their words. Turn off to skip ahead instead.");
        self.tag(p, "Input Mode");
        let ptt = a(self, "ptt", 0) != 0;
        p.y += self.tick(p.x, p.y, p.w, "Voice Activity", !ptt, true, act("v-mode", "")) + 8.0;
        p.y += self.tick(p.x, p.y, p.w, "Push to Talk", ptt, true, act("v-mode", "1")) + 14.0;
        if ptt {
            self.tag(p, "Push to Talk Release Delay");
            let v = a(self, "pttDelay", 20); self.slider(p, "v-delay", v as f64, 0.0, 2000.0, &format!("{v} ms"));
            self.say(p, "How long your microphone stays on after you let go of the key, so the end of what you say isn't cut off. Set the key under Keybinds.");
            p.y += 14.0;
        }
        self.tag(p, "Input Sensitivity");
        let auto = a(self, "autoSensitivity", 1) != 0;
        self.check(p, "Automatically determine input sensitivity", auto, "v-autoSensitivity");
        if !auto { let v = a(self, "thresholdDB", -50); self.slider(p, "v-sens", v as f64, -100.0, 0.0, &format!("{v} dB")); }
        self.mic_meter(p, if auto { None } else { Some(a(self, "thresholdDB", -50)) });
        self.camera_page(p);
        self.sub(p, "Sounds");
        self.tag(p, "Sound Effects Volume");
        let s = self.client.get("sounds").clone();
        let y = p.y;
        self.slider(p, "snd", s.i("volume") as f64, 0.0, 100.0, &format!("{}%", s.i("volume")));
        self.grey(p.x + p.w.min(460.0) + 12.0, y - 6.0, "Test", "", act("snd-test", ""), true);
        self.say(p, "One volume for all of the app's sound effects. It doesn't change how loud people sound in calls (that's Output Volume, above).");
        p.y += 12.0;
        self.check(p, "Play call sounds: people joining or leaving your channel, your call dropping, and muting or deafening yourself", s.b("voice"), "snd-voice");
        p.y += 5.0;
        self.check(p, "Play a sound when someone @mentions you", s.b("mention"), "snd-mention");
    }

    /// Hearing yourself, and how loud the microphone is.
    fn mic_meter(&mut self, p: &mut Pen, at: Option<i64>) {
        use crate::call::audio;
        use std::sync::atomic::Ordering::Relaxed;
        p.y += 6.0;
        self.tag(p, "Mic Test");
        let on = self.keys.test;
        self.grey(p.x, p.y, if on { "Stop" } else { "Test my microphone" }, if on { "close" } else { "mic" }, act("mic-test", ""), true);
        p.y += 46.0;
        if on || self.call.is_some() {
            let (level, edge, open) = (audio::LEVEL.load(Relaxed), at.unwrap_or(audio::EDGE.load(Relaxed) as i64), audio::OPEN.load(Relaxed));
            let b = r(p.x, p.y, p.w.min(460.0), 10.0);
            self.g.round(b, 5.0, bg2());
            let k = (level as f64 + 100.0) / 100.0;
            if k > 0.02 { self.g.round(r(b.x, b.y, (b.w * k).max(10.0), b.h), 5.0, if open { GREEN } else { muted() }); }
            self.g.round(r(b.x + b.w * (edge as f64 + 100.0) / 100.0 - 1.0, b.y - 4.0, 2.0, b.h + 8.0), 1.0, ink());
            p.y += 22.0;
        }
        self.say(p, if on { "You're hearing yourself as the others would. The line is where it starts counting as speech. (With speakers rather than headphones it'll echo.)" } else { "Plays your microphone back to you, as the others would hear it." });
        p.y += 10.0;
    }

    fn binds(&self) -> Vec<Json> { self.prefs.get("keybinds").arr().to_vec() }
    fn set_binds(&mut self, v: Vec<Json>) { self.prefs.set("keybinds", Json::Arr(v)); self.save_prefs(); self.saved("Saved", true); }
    fn keys_of(b: &Json) -> Vec<String> {
        let k = b.s("key");
        if k.is_empty() { return vec![]; }
        let held: Vec<&str> = b.get("mods").arr().iter().map(|m| m.str()).collect();
        MODS.iter().filter(|m| held.contains(&m.0) && !m.1.contains(&k.as_str())).map(|m| if m.0 == "Meta" { "Win".into() } else { m.0.into() }).chain([key_name(&k)]).collect()
    }
    fn caps(&self, x: f64, cy: f64, keys: &[String]) -> f64 { let mut x = x; for k in keys { let l = self.g.layout(k, st(12.48, 600), &[]); let b = r(x, cy - 11.0, (l.w + 14.0).max(22.0), 22.0); self.g.round(b, 4.0, bg2()); self.g.border(b, 4.0, 1.0, line()); self.g.rect(r(b.x + 3.0, b.bottom() - 2.0, b.w - 6.0, 1.0), line()); self.g.draw(&l, b.mid().0 - l.w / 2.0, cy - l.h / 2.0, strong()); x = b.right() + 4.0; } x }

    fn page_keybinds(&mut self, p: &mut Pen) {
        self.h2(p, "Keybinds");
        if cfg!(target_os = "macos") { self.later(p, "Keybinds don’t work on macOS yet."); } else { self.say(p, "These work whichever window you're in: hold a key to talk in the middle of a game."); if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() { self.later(p, "Your desktop uses Wayland, which only lets apps see keys pressed in their own window. Keybinds work while Chriscord (or another app running through XWayland, as many games do) is in front."); } p.y += 10.0; }
        self.grey(p.x, p.y, "Add a Keybind", "add", act("kb-add", ""), true);
        p.y += 46.0;
        let v = self.binds();
        if v.is_empty() { self.words(p, "No keybinds yet.", 14.08, muted()); }
        let rec = self.s().rec.as_ref().map(|r| r.0);
        for (i, b) in v.iter().enumerate() {
            let a = ACTIONS.iter().find(|a| a.0 == b.s("action")).copied().unwrap_or(("", "Unknown", ""));
            let mut notes = vec![];
            if !a.2.is_empty() { notes.push((a.2.to_string(), muted())); }
            if !b.s("key").is_empty() && !super::keys::works(b.get("key").str()) { notes.push(("This key can’t be noticed on this computer.".into(), YELLOW)); }
            if a.0 == "push_to_talk" && self.own("audio", "ptt", 0) == 0 { notes.push(("Input Mode is Voice Activity right now, so this does nothing until you switch to Push to Talk.".into(), YELLOW)); }
            let key = b.s("key");
            if !key.is_empty() && v.iter().enumerate().any(|(j, o)| j != i && o.s("key") == key && o.get("mods") == b.get("mods")) { notes.push(("Another keybind uses the same keys — both will run.".into(), YELLOW)); }
            let plain = !key.is_empty() && b.get("mods").arr().is_empty() && !a.0.starts_with("push_") && !MODS.iter().any(|m| m.1.contains(&key.as_str())) && !["Mouse", "Numpad", "Media", "Audio", "Pause", "ScrollLock", "Insert"].iter().any(|s| key.starts_with(s)) && !(key.starts_with('F') && key.len() < 4);
            if plain { notes.push(("A key on its own also goes off while you type — anywhere, Chriscord included. Adding Ctrl, Alt or Shift avoids that.".into(), YELLOW)); }
            let ls: Vec<_> = notes.iter().map(|n| (self.g.layout(&n.0, st(12.48, 400).wrap(p.w - 22.0, 18.0), &[]), n.1)).collect();
            let h = 58.0 + ls.iter().map(|l| l.0.h + 4.0).sum::<f64>();
            self.g.border(r(p.x, p.y, p.w, h), 8.0, 1.0, line());
            let half = (p.w - 22.0 - 16.0 - 42.0) / 2.0;
            self.choice(r(p.x + 11.0, p.y + 11.0, half, 36.0), a.1, KB[i.min(KB.len() - 1)], true);
            let k = r(p.x + 19.0 + half, p.y + 11.0, half, 36.0);
            let on = rec == Some(i);
            self.g.round(k, 6.0, if self.hot(k) { bg3() } else { bg2() });
            self.g.border(k, 6.0, 1.0, if on { RED } else { line() });
            if on { self.g.textc("Press a key or combination…", k.x + 14.0, k.mid().1, st(13.6, 400).max(k.w - 20.0), rgb(0xf47373)); }
            else if key.is_empty() { self.g.textc("Click to record", k.x + 14.0, k.mid().1, st(13.6, 400), fade(ink(), 0.6)); }
            else { self.caps(k.x + 10.0, k.mid().1, &App::keys_of(b)); }
            self.hit(k, act("kb-rec", i.to_string()), Cursor::Hand, if on { "Esc to cancel" } else { "Click to record a new key combination" });
            self.tool("delete", r(p.x + p.w - 47.0, p.y + 11.0, 36.0, 36.0), 18.0, RED, act("kb-drop", i.to_string()), "Remove keybind");
            let mut y = p.y + 52.0;
            for (l, c) in ls { self.g.draw(&l, p.x + 11.0, y, c); y += l.h + 4.0; }
            p.y += h + 8.0;
        }
        self.sub(p, "Built-in shortcuts");
        self.say(p, "These work while Chriscord's window is focused, as on Discord.");
        p.y += 8.0;
        for (t, k) in [("Toggle Mute", vec!["Ctrl", "Shift", "M"]), ("Toggle Deafen", vec!["Ctrl", "Shift", "D"]), ("Zoom in / out / reset", vec!["Ctrl", "+", "-", "0"]), ("Edit your last message", vec!["↑"])] {
            self.g.textc(t, p.x, p.y + 15.0, st(14.08, 400), ink());
            let k: Vec<String> = k.into_iter().map(String::from).collect();
            let w: f64 = k.iter().map(|k| (self.g.layout(k, st(12.48, 600), &[]).w + 14.0).max(22.0) + 4.0).sum();
            self.caps(p.x + p.w - w, p.y + 15.0, &k);
            p.y += 32.0;
        }
    }
    /// A key while recording a keybind.
    pub fn recorded(&mut self, code: &str, down: bool) {
        let Some((i, mut held)) = self.s().rec.take() else { self.win.raw = false; return };
        let m = MODS.iter().find(|m| m.1.contains(&code)).map(|m| m.0);
        let done = match (m, down) {
            (None, true) if code == "Escape" && held.is_empty() => { self.stop_recording(i); return; }
            (Some(m), true) => { if !held.contains(&m) { held.push(m); } false }
            (None, true) => true,
            // A modifier let go by itself is the key.
            (Some(m), false) => held.contains(&m),
            _ => false,
        };
        if !done { self.s().rec = Some((i, held)); return; }
        self.win.raw = false;
        let mut v = self.binds();
        if let Some(b) = v.get_mut(i) { b.set("key", code).set("mods", Json::Arr(MODS.iter().filter(|x| held.contains(&x.0) && Some(x.0) != m).map(|x| x.0.into()).collect())); }
        self.set_binds(v);
    }
    /// Stops without a key: a new row that never got one goes away.
    pub fn stop_recording(&mut self, i: usize) {
        self.s().rec = None;
        self.win.raw = false;
        let mut v = self.binds();
        if v.get(i).is_some_and(|b| b.s("key").is_empty()) { v.remove(i); self.prefs.set("keybinds", Json::Arr(v)); self.save_prefs(); }
    }

    fn page_share(&mut self, p: &mut Pen) {
        self.h2(p, "Screen Sharing");
        self.g.text("Sharing your screen", p.x, p.y, st(16.0, 700), strong());
        p.y += 32.0;
        let on = self.own("share", "resume", 1) != 0;
        self.hinted(p, "Reshare automatically after a disconnect", on, "ss-resume", "If your connection drops while you're sharing, the same screen or window is shared again as soon as you're back in the call, at the same settings. Off: the share ends when the connection drops.");
        self.sub(p, "Watching streams");
        let on = self.own("share", "override", 0) != 0;
        self.hinted(p, "Override stream native settings", on, "ss-override", "Receive other people's streams at no more than the size and frame rate below, instead of whatever they're sharing at — less for this computer to download and decode. Their app sends a second, smaller version just for the people who ask for one.");
        let w = (p.w - 12.0) / 2.0;
        for (i, (t, n, unit, or)) in [("RESOLUTION", "res", "p", 720), ("FRAME RATE", "fps", " fps", 30)].into_iter().enumerate() {
            let x = p.x + i as f64 * (w + 12.0);
            self.g.text(t, x, p.y, st(12.48, 700).spacing(0.25), muted());
            let v = self.own("share", n, or);
            self.choice(r(x, p.y + 22.0, w, 37.0), &format!("{v}{unit}"), if i == 0 { "res" } else { "fps" }, on);
        }
        p.y += 62.0;
    }

    // ── Performance, system, search, about ───────────────────────────────────

    fn page_performance(&mut self, p: &mut Pen) {
        self.h2(p, "Performance");
        self.tag(p, "Drawing the window");
        self.say(p, "This client draws its own window, on the CPU, and only when something on it changes. There’s no web page inside to hand to a graphics card, so it looks and runs the same whatever card or driver you have, and there’s nothing to choose.");
        p.y += 24.0;
        self.tag(p, "Video transcoding");
        let (on, pf) = (self.client.b("videoConvert"), self.client.get("performance").clone());
        let have = self.s().ffmpeg;
        self.hinted(p, "Transcode videos before sending, so everyone can play them in the app", on, "c-convert", if have { "MKVs, HEVC, 10-bit and other formats become MP4s on your computer before they're sent; videos that already play everywhere are sent as they are. Turn this off to send untranscoded video — anyone whose app can't play it gets Open in video player and Download instead." } else { "This needs FFmpeg, which isn’t on this computer, so videos are sent as they are. Install ffmpeg and open this page again." });
        let on = on && have;
        self.tag(p, "CPU use while transcoding");
        let cpu = pf.i("cpu");
        let k = if on { 1.0 } else { 0.45 };
        let mut x = p.x;
        for (i, (v, t)) in [(25, "25%"), (50, "50%"), (75, "75%"), (100, "All")].into_iter().enumerate() {
            let b = r(x, p.y, 62.0, 34.0);
            self.g.corners(b, match i { 0 => [8.0, 0.0, 0.0, 8.0], 3 => [0.0, 8.0, 8.0, 0.0], _ => [0.0; 4] }, fade(if cpu == v { accent() } else if on && self.hot(b) { bg3() } else { bg1() }, k));
            self.g.centre(t, b, st(13.6, 600), fade(if cpu == v { WHITE } else { ink() }, k));
            if on { self.hit(b, act("cpu", v.to_string()), Cursor::Hand, ""); }
            x += 62.0;
        }
        self.g.border(r(p.x, p.y, 248.0, 34.0), 8.0, 1.0, line());
        p.y += 42.0;
        let n = video::cores();
        self.say(p, &match video::threads(cpu) { Some(t) => format!("Uses at most {t} of your {n} CPU threads. The graphics card, if used, isn’t limited by this."), None => format!("Can use all {n} of your CPU threads.") });
        p.y += 18.0;
        self.hinted(p, "Transcode at low priority", pf.b("lowPriority"), "c-low", "Games, calls and everything else you're doing come first; transcoding uses whatever's left over (so it can take longer while you're busy).");
        let nv = self.s().nvenc.clone();
        self.hinted(p, "Use the graphics card when it can", pf.b("gpu"), "c-gpu", match &nv { Some(Ok(true)) => "Using your NVIDIA card (NVENC). Much faster and lighter on the CPU; turn off to always use the CPU.", Some(Ok(false)) => "No graphics card encoder was found on this computer, so the CPU is used either way.", None => "Checking…", Some(Err(_)) => "Much faster and lighter on the CPU. Turn off to always use the CPU." });
        if let Some(Err(e)) = nv { p.y -= 8.0; self.words(p, &e, 12.8, YELLOW); p.y += 12.0; }
        self.grey(p.x, p.y, "Check again", "", act("gpu-again", ""), true);
        p.y += 40.0;
    }

    fn game_boxes(&mut self) { for (i, g) in games::custom().iter().enumerate().take(GAMES.len()) { let b = Box_::S(GAMES[i]); self.need(b, false, false); let f = self.field(b); f.most = 128; f.set(&g.s("name")); } }

    fn page_system(&mut self, p: &mut Pen) {
        self.h2(p, "System");
        self.tag(p, "Startup");
        self.hinted(p, "Open Chriscord when you sign in", prefs::starts_up(), "sys-startup", &format!("Opens this program, the Rust client. The Go client has its own switch, so you can have either, both or neither. It’s in {} too.", if cfg!(windows) { "Task Manager’s Startup apps" } else { "your desktop’s autostart settings" }));
        self.hinted(p, "Start minimized", prefs::window().b("start_minimized"), "sys-start-min", "When Chriscord opens at sign-in, it starts in the tray (or minimized to the taskbar, without Minimize to tray) instead of popping up.");
        self.tag(p, "Window");
        if tray::there() && self.win.can_hide() { self.hinted(p, "Minimize to tray", prefs::window().b("minimize_to_tray"), "sys-tray", "Closing the window keeps Chriscord running, with an icon by the clock: click it to open Chriscord again, right-click it to quit. You stay in your call; out of one, you show as offline until you open it again."); }
        else { self.say(p, if cfg!(target_os = "linux") { "Minimize to tray isn’t available: this desktop doesn’t show tray icons. (On GNOME, the AppIndicator extension adds them.)" } else { "Minimize to tray is only on Windows and Linux for now." }); p.y += 20.0; }
        self.tag(p, "Activity");
        self.hinted(p, "Show what game you’re playing", games::sharing(), "sys-game", "Shows “Playing …” by your name while a game is open. Only games count — installed through Steam and Proton, Heroic or Legendary (Epic and GOG), Minecraft, or a few well-known ones — never your browser or other apps.");
        let now = self.game.clone();
        let q = r(p.x, p.y, p.w, 42.0);
        self.card(q);
        self.g.icon("sports_esports", q.x + 14.0, q.y + 11.0, 20.0, if now.is_empty() { muted() } else { GREEN });
        let t = if now.is_empty() { "No game detected right now.".to_string() } else { format!("Playing {now} right now") };
        let l = self.g.layout(&t, st(14.08, 400).max(q.w - 60.0), &if now.is_empty() { vec![] } else { vec![(8..8 + now.len(), Mark::Bold)] });
        self.g.draw(&l, q.x + 44.0, q.mid().1 - l.h / 2.0, if now.is_empty() { muted() } else { ink() });
        p.y += 62.0;
        let w = self.g.layout("Add a game", st(13.6, 400), &[]).w + 56.0;
        self.grey(p.x + p.w - w, p.y - 10.0, "Add a game", "add", act("game-add", ""), true);
        self.tag(p, "Your games");
        p.y += 6.0;
        self.say(p, "Add a program that isn’t found by itself, call a game something else, or hide one you’d rather not show (the eye).");
        p.y += 10.0;
        let mine = games::custom();
        if mine.is_empty() { self.say(p, "No games added. Most are found by themselves — add one here if it isn’t."); }
        for (i, g) in mine.iter().enumerate().take(GAMES.len()) {
            let q = r(p.x, p.y, p.w, 66.0);
            self.card(q);
            let off = g.b("hidden");
            self.g.icon("sports_esports", q.x + 14.0, q.y + 22.0, 22.0, fade(ink(), if off { 0.4 } else { 1.0 }));
            self.input_box(Box_::S(GAMES[i]), r(q.x + 48.0, q.y + 8.0, q.w - 140.0, 31.0), "");
            let path = g.s("path");
            self.g.textc(&if path.chars().count() > 70 { format!("…{}", path.chars().skip(path.chars().count() - 69).collect::<String>()) } else { path.clone() }, q.x + 50.0, q.y + 51.0, st(11.84, 400).max(q.w - 144.0), muted());
            self.tool(if off { "visibility_off" } else { "visibility" }, r(q.right() - 82.0, q.y + 17.0, 32.0, 32.0), 19.0, muted(), act("game-hide", path.clone()), if off { "Hidden — never shown as what you’re playing. Click to show it." } else { "Shown while it’s open. Click to hide it." });
            self.tool("close", r(q.right() - 44.0, q.y + 17.0, 32.0, 32.0), 18.0, RED, act("game-drop", path), "Remove");
            p.y += 74.0;
        }
        p.y += 22.0;
        self.tag(p, "Downloads");
        self.hinted(p, "Ask where to save each file", prefs::ask_where(), "sys-ask", "Off: files go straight to the folder below (a name that's taken gets “(2)”).");
        let (d, usual) = prefs::downloads();
        let b1 = self.g.layout("Change…", st(13.6, 400), &[]).w + 56.0;
        let b2 = if usual { 0.0 } else { self.g.layout("Use Downloads", st(13.6, 400), &[]).w + 42.0 };
        let q = r(p.x, p.y, p.w - b1 - b2 - 8.0, 34.0);
        self.g.round(q, 6.0, bg0());
        self.g.border(q, 6.0, 1.0, line());
        self.g.textc(&d.display().to_string(), q.x + 11.0, q.mid().1, st(12.8, 400).max(q.w - 22.0), ink());
        self.grey(q.right() + 8.0, p.y, "Change…", "folder_open", act("dl-change", ""), true);
        if !usual { self.grey(q.right() + 16.0 + b1, p.y, "Use Downloads", "", act("dl-reset", ""), true); }
        p.y += 40.0;
    }

    fn page_search(&mut self, p: &mut Pen) {
        self.h2(p, "Search");
        self.later(p, "This client searches by going back through the server’s history each time, newest first. The Go client can also keep a copy of it in your account’s folder to search faster, and you can look after that copy from here.");
        self.say(p, "Messages are end-to-end encrypted, so the server can’t search them — the app does. The copy is encrypted with your account’s key so only you can open it.");
        p.y += 18.0;
        let here = self.screen == Screen::Chat;
        let n = self.name.clone();
        self.tag(p, &if here { format!("This server — {n}") } else { "This server".into() });
        let f = copy_path(&self.slug, &self.domain);
        let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
        let off = beside(&f, ".off").exists();
        let (t, s) = if !here { ("Not connected".to_string(), "Connect to a server to see this computer’s copy of its history.".to_string()) } else if off { ("Not keeping a copy".into(), "Searches fetch what they need from the server each time.".into()) } else if size > 0 { (format!("A copy is here ({})", mb(size)), "New messages are added to it as you search in the Go client.".into()) } else { ("Nothing copied yet".into(), "It’s made as you search in the Go client.".into()) };
        let q = r(p.x, p.y, p.w, 66.0);
        self.card(q);
        self.g.icon(if size > 0 { "check_circle" } else { "search" }, q.x + 16.0, q.y + 21.0, 24.0, if size > 0 { GREEN } else { muted() });
        self.g.textc(&t, q.x + 54.0, q.y + 24.0, st(14.72, 600).max(q.w - 210.0), strong());
        self.g.textc(&s, q.x + 54.0, q.y + 44.0, st(12.48, 400).max(q.w - if size > 0 { 210.0 } else { 70.0 }), muted());
        if size > 0 { self.grey(q.right() - 142.0, q.y + 16.0, "Clear Copy", "delete", act("copy-clear", ""), true); }
        p.y += 80.0;
        if here { self.hinted(p, "Keep a copy of this server’s history on this computer", !off, "copy-keep", "Off: searches fetch what they need from the server each time, and nothing is kept. Turning it off deletes this server’s copy. Each server has its own copy; switch servers to see another’s."); }
    }

    fn page_about(&mut self, p: &mut Pen) {
        self.h2(p, "About");
        let q = r(p.x, p.y, p.w, 112.0);
        self.card(q);
        self.logo(q.x + 20.0, q.y + 18.0, 12.8, muted());
        self.g.text(concat!("Version ", env!("CARGO_PKG_VERSION")), q.x + 20.0, q.y + 42.0, st(21.6, 700), strong());
        self.g.text("Rust client · drawn on the processor, so any graphics card will do", q.x + 20.0, q.y + 76.0, st(13.12, 400).max(q.w - 40.0), muted());
        let l = self.g.layout("Source on GitHub", st(13.12, 400), &[]);
        let b = r(q.right() - l.w - 20.0, q.y + 76.0, l.w, l.h);
        self.g.draw(&l, b.x, b.y, accent());
        self.hit(b, Act::Link("https://github.com/chriso13541/chriscord-client-rust".into()), Cursor::Hand, "");
        p.y += 138.0;
        self.tag(p, "Updates");
        let l = self.g.layout("This client has no updater yet: build the newest version from GitHub to update it. The Chriscord launcher only looks after the Go client.", st(12.8, 400).wrap(p.w - 78.0, 18.5), &[]);
        let q = r(p.x, p.y, p.w, l.h + 46.0);
        self.card(q);
        self.g.icon("info", q.x + 16.0, q.mid().1 - 12.0, 24.0, muted());
        self.g.text("Updates aren’t available", q.x + 54.0, q.y + 12.0, st(14.72, 600), strong());
        self.g.draw(&l, q.x + 54.0, q.y + 34.0, muted());
        p.y += q.h + 26.0;
        self.tag(p, "Using right now");
        let (m, _, _, cpu) = self.s().usage;
        let q = r(p.x, p.y, p.w, 72.0);
        self.card(q);
        for (i, (k, v)) in [("MEMORY", mb(m)), ("CPU", cpu.map_or("…".into(), |c| if c < 10.0 { format!("{c:.1}%") } else { format!("{c:.0}%") })), ("GPU", "None".into())].into_iter().enumerate() {
            let x = q.x + 16.0 + i as f64 * (q.w - 32.0) / 3.0;
            self.g.text(k, x, q.y + 14.0, st(11.52, 700).spacing(0.46), muted());
            self.g.text(&v, x, q.y + 31.0, st(20.0, 700), strong());
        }
        p.y += 86.0;
        self.say(p, "Memory is what’s this program’s own (not shared with other apps). It draws its window without the graphics card, and runs no other processes except while you choose files or a video is being converted.");
    }

    // ── What the controls do ─────────────────────────────────────────────────

    pub fn own_set(&mut self, k: &str, n: &str, v: impl Into<Json>) { self.prefs.at(k).set(n, v); self.save_prefs(); self.saved("Saved", true); }
    fn flip(&mut self, k: &str, n: &str, or: i64) { let v = self.own(k, n, or) == 0; self.own_set(k, n, v); }
    fn choose(&self, what: pick::What, then: &'static str) { let post = self.post.clone(); std::thread::spawn(move || post(Note::Chosen(then, pick::ask(what, "", "").map(|v| v.into_iter().next())))); }

    pub fn chosen_file(&mut self, then: &str, got: Result<Option<std::path::PathBuf>, String>) {
        let p = match got { Ok(Some(p)) => p, Ok(None) => return, Err(e) => return self.toast(e) };
        if then == "account-key" { self.x.import = Some(p); self.error.clear(); self.focus(Some(Box_::S("im-pass"))); return; }
        if let Some(k) = then.strip_prefix("server-") { return self.manage_chosen(k.to_string(), p); }
        if self.set.is_none() { return; }
        match then {
            "pfp" | "banner" | "look" => {
                let d = match std::fs::metadata(&p).map(|m| m.len()) { Ok(n) if n < 64 << 20 => std::fs::read(&p).unwrap_or_default(), _ => vec![] };
                if then == "look" {
                    let Some(i) = Image::still(&d, 1920.0) else { return self.toast("That file isn’t a readable image") };
                    let k = (1080.0 / i.h).min(1.0);
                    let j = if k < 1.0 { i.cut(r(0.0, 0.0, i.w, i.h), i.w * k, i.h * k) } else { i }.jpeg(85);
                    let s = self.s(); s.look_pic = None; s.look.set("image", format!("data:image/jpeg;base64,{}", crate::util::b64(&j)));
                } else { match Crop::new(then == "banner", d) { Some(c) => self.s().crop = Some(c), None => self.toast("That file isn’t a readable image") } }
            }
            "folder" => { let x = prefs::set_downloads(Some(&p)); self.kept(x); }
            "program" => { let p = p.to_string_lossy().into_owned(); let n = games::program_name(&p); self.add_game(p, &n); }
            _ => {}
        }
    }
    fn add_game(&mut self, path: String, name: &str) {
        self.s().adding = Some(path.clone());
        self.ask(Ask { what: "game", arg: path.as_str().into(), title: "Add a game".into(), text: path, boxes: vec![(Box_::S("ask1"), "SHOW IT AS", String::new())], go: "Add game", ..Default::default() }, &[name]);
    }

    /// The questions only settings ask.
    pub fn settings_ask(&mut self, what: &str, arg: String) {
        match what {
            "game" => {
                let n: String = self.boxes[&Box_::S("ask1")].text.trim().chars().filter(|c| !c.is_control()).take(128).collect();
                let n = if n.is_empty() { games::program_name(&arg) } else { n };
                let x = games::change_custom(|v| match v.iter_mut().find(|g| g.s("path").eq_ignore_ascii_case(&arg)) { Some(g) => { g.set("name", &n); } None => v.push(jobj! { "path": &arg, "name": &n }) });
                self.kept(x);
                self.look_for_games();
                self.act(Act::CloseDialog);
                self.game_boxes();
            }
            "bot-revoke" => self.send(Cmd::Bots("bot-revoke", jobj! { "key": arg })),
            "online-delete" => { self.act(Act::CloseDialog); let p = self.boxes[&Box_::S("a-del")].text.clone(); self.cloud("delete", jobj! { "password": p }); }
            _ => {}
        }
    }
    pub fn look_for_games(&self) { if let Some(g) = &self.games { let _ = g.send(()); } }

    pub fn bot_answer(&mut self, what: &str, got: crate::util::Res<Json>) {
        if let Some(Dialog::Ask(q)) = &mut self.dialog { q.busy = false; }
        match got {
            Err(e) => self.error = e,
            Ok(j) => {
                self.error.clear();
                if what == "bot-revoke" { self.act(Act::CloseDialog); self.toast(j.str().to_string()); }
                if self.set.is_some() { self.load_bots(); }
                if what == "bot-new" {
                    for b in ["b-name", "b-about"] { if let Some(f) = self.boxes.get_mut(&Box_::S(b)) { f.take(); } }
                    if let Some(s) = &mut self.set { s.bot_form = false; }
                    self.dialog = Some(Dialog::Token { title: format!("{} is ready", j.get("bot").get("cert").s("name")), text: "This is the bot’s token. Whoever runs the bot puts it in its settings. It’s the bot’s whole identity: anyone with it can be your bot, and it’s only shown this once.".into(), token: j.s("token"), link: bots::add_link(j.get("bot")), saved: "I’ve saved the token somewhere safe".into(), ok: false });
                }
            }
        }
    }

    pub fn settings_do(&mut self, what: &'static str, arg: &str) -> bool {
        if let Some(n) = what.strip_prefix("v-") {
            match n { "mode" => self.own_set("audio", "ptt", !arg.is_empty()), n => { let or = !matches!(n, "videoStats") as i64; let n = n.to_string(); self.flip("audio", &n, or) } }
            return true;
        }
        match what {
            // Boxes in the question being asked.
            "ask-voice" => if let Some(Dialog::Ask(q)) = &mut self.dialog { q.voice = Some(!arg.is_empty()); },
            "ask-private" => if let Some(Dialog::Ask(q)) = &mut self.dialog {
                q.private = q.private.map(|p| !p);
                // Your own roles come along, or you'd shut yourself out.
                if q.private == Some(true) && !q.roles.iter().any(|r| r.2) { for r in &mut q.roles { r.2 = q.mine.contains(&r.0); } }
            },
            "ask-role" => if let (Some(Dialog::Ask(q)), Ok(i)) = (&mut self.dialog, arg.parse::<usize>()) { if let Some(r) = q.roles.get_mut(i) { r.2 = !r.2; } },
            "token-ok" => if let Some(Dialog::Token { ok, .. }) = &mut self.dialog { *ok = !*ok; },
            "claim" => self.api("claim", arg, "POST", "/api/claims".into(), Some(jobj! { "username": arg })),
            // (Server Settings' look is picked with the same buttons.)
            _ if self.set.is_none() && !(self.x.manage.look.is_some() && matches!(what, "colour" | "look-base" | "look-accent")) => return false,
            // Profile
            "pick-pfp" => self.choose(pick::What::Picture, "pfp"),
            "pick-banner" => self.choose(pick::What::Picture, "banner"),
            "drop-banner" => self.s().banner = Banner::Gone,
            "tint-off" => self.s().tint = None,
            "crop-cancel" => self.s().crop = None,
            "crop-done" => if let Some(c) = self.s().crop.take() {
                match c.done() {
                    Err(e) => { self.s().crop = Some(c); self.toast(e); }
                    Ok(d) if c.banner => if let Some(i) = Image::decode(&d, 1020.0) { self.s().banner = Banner::New(d, i); },
                    Ok(d) => {
                        let at = crate::util::now();
                        let x = crate::util::write_atomic(&prefs::account_dir(&self.slug).join("pfp.png"), &d).and_then(|_| crate::account::change_meta(&self.slug, |m| { m.set("pfp_updated_at", at); }));
                        if x.is_ok() { self.own_face(d.clone()); self.pics.remove(&self.slug); if self.screen == Screen::Chat && !self.offline { self.send(Cmd::Say(jobj! { "type": "pfp_info", "pfp_updated_at": at })); } }
                        self.kept(x);
                    }
                }
            },
            "profile-reset" => self.open_settings("profile"),
            "profile-save" => {
                let (n, bio) = (self.boxes[&Box_::S("p-nick")].text.split_whitespace().collect::<Vec<_>>().join(" "), self.boxes[&Box_::S("p-bio")].text.trim().to_string());
                if n.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{ad}' | '\u{3164}' | '\u{115f}' | '\u{1160}')) { self.toast("That name has characters that can't be used"); return true; }
                let f = prefs::account_dir(&self.slug).join("banner.png");
                let at = crate::util::now();
                let tint = self.s().tint.map(hex).unwrap_or_default();
                let x = match &self.s().banner { Banner::Kept => Ok(()), Banner::Gone => std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e.to_string()) }), Banner::New(d, _) => crate::util::write_atomic(&f, d) }
                    .and_then(|_| crate::account::change_meta(&self.slug, |m| { for (k, v) in [("bio", &bio), ("tint", &tint), ("nickname", &n)] { if v.is_empty() { m.remove(k); } else { m.set(k, v); } } m.set("profile_updated_at", at); }));
                if x.is_ok() {
                    if self.screen == Screen::Chat && !self.offline { self.send(Cmd::Say(jobj! { "type": "profile_info", "profile_updated_at": at })); }
                    let me = self.me.clone();
                    self.profiles.remove(&me);
                    let s = self.s().scroll;
                    self.open_settings("profile");
                    self.s().scroll = s;
                }
                self.kept(x);
            }
            // Account
            "online" => {
                let t = |a: &App, b: &'static str| a.boxes.get(&Box_::S(b)).map(|f| f.text.clone()).unwrap_or_default();
                let no = |a: &mut App, w: &str, e: &str| { a.s().said.insert(w.into(), (e.into(), false)); };
                match arg {
                    "make" => {
                        let (n, m, w, w2) = (t(self, "n-user").trim().to_string(), t(self, "n-mail").trim().to_string(), t(self, "n-pass"), t(self, "n-pass2"));
                        if let Err(e) = crate::cloud::good_name(&n) { no(self, "make", &e); } else if !m.contains('@') { no(self, "make", "Enter your email address."); } else if w.chars().count() < 10 { no(self, "make", "Use at least 10 characters for the password."); } else if w != w2 { no(self, "make", "The passwords don’t match."); }
                        else { self.s().said.remove("make"); self.s().busy = Some("make"); self.send(Cmd::GoOnline { name: n, email: m, pass: w }); }
                    }
                    "username" => { let n = t(self, "a-user").trim().to_string(); self.cloud("username", jobj! { "name": n }); }
                    "email" => { let n = t(self, "a-mail"); self.cloud("email", jobj! { "email": n }); }
                    "resend" => self.cloud("resend", Json::obj()),
                    "password" => { let (o, n, m) = (t(self, "a-old"), t(self, "a-new"), t(self, "a-new2")); if o.is_empty() { no(self, "password", "Enter your current password."); } else if n.chars().count() < 10 { no(self, "password", "Use at least 10 characters for the new password."); } else if n != m { no(self, "password", "The new passwords don’t match."); } else { self.cloud("password", jobj! { "old": o, "new": n }); } }
                    "recovery" => { let n = t(self, "a-rec"); if n.is_empty() { no(self, "recovery", "Enter your password."); } else { self.cloud("recovery", jobj! { "password": n }); } }
                    "delete" => if t(self, "a-del").is_empty() { no(self, "delete", "Enter your password."); } else { self.ask(Ask { what: "online-delete", title: "Delete your online account?".into(), text: "It’s removed from chriscord.app. Your account on this computer stays, offline. Other computers you signed in on keep their copy too, but stop syncing.".into(), go: "Delete", danger: true, ..Default::default() }, &[]); },
                    _ => {}
                }
            }
            "device" => { let id = arg.parse().unwrap_or(-1); if self.s().sure == id { self.s().sure = -1; self.cloud("devices.remove", jobj! { "id": id }); } else { self.s().sure = id; } }
            "online-sync" => { self.send(Cmd::Sync); self.toast("Syncing…"); }
            "online-forget" => { let x = std::fs::remove_file(prefs::account_dir(&self.slug).join("cloud.json")).map_err(|e| e.to_string()); self.kept(x); }
            // Bots
            "bot-form" => { let s = self.s(); (s.bot_form, s.bot_rules, s.bot_perms) = (!arg.is_empty(), false, bots::ASK); self.error.clear(); if !arg.is_empty() { self.need(Box_::S("b-name"), false, false); self.focus(Some(Box_::S("b-name"))); } }
            "bot-perm" => { let b: i64 = arg.parse().unwrap_or(0); self.s().bot_perms ^= b; }
            "bot-rules" => { let s = self.s(); s.bot_rules = !s.bot_rules; }
            "bot-make" => { let (n, a, p) = (self.boxes[&Box_::S("b-name")].text.clone(), self.boxes[&Box_::S("b-about")].text.clone(), self.s().bot_perms); self.send(Cmd::Bots("bot-new", jobj! { "name": n, "about": a, "perms": p })); }
            "bot-forget" => self.send(Cmd::Bots("bot-forget", jobj! { "key": arg })),
            "bot-revoke" => { let n = self.s().bots.iter().find(|b| b.get("cert").s("bot_key") == arg).map(|b| b.get("cert").s("name")).unwrap_or_default(); self.ask(Ask { what, arg: arg.into(), title: format!("Revoke {n}?"), text: "Its token stops working for good. Every server you’ve saved is told; the ones that have it drop it straight away and won’t take it back. To run it again you’d make a new bot.".into(), go: "Revoke", danger: true, ..Default::default() }, &[]); }
            // Appearance
            "c-override" | "c-spell" | "c-previews" | "c-elastic" | "c-convert" => { let k = match what { "c-override" => "appearanceOverride", "c-spell" => "spellcheck", "c-previews" => "linkPreviews", "c-elastic" => "elasticScroll", _ => "videoConvert" }; let on = !self.client.b(k); self.client.set(k, on); self.save_client(); self.dress(); self.typed_in(Box_::Compose); }
            "c-motion" => { let on = !self.smooth(); self.prefs.set("animations", on); self.save_prefs(); }
            "c-low" | "c-gpu" => { let k = if what == "c-low" { "lowPriority" } else { "gpu" }; let p = self.client.at("performance"); let on = !p.b(k); p.set(k, on); self.save_client(); }
            "cpu" => { self.client.at("performance").set("cpu", arg.parse::<i64>().unwrap_or(100)); self.save_client(); }
            "gpu-again" => { self.s().nvenc = None; let post = self.post.clone(); std::thread::spawn(move || post(Note::Encoder(video::has_ffmpeg(), video::nvenc(true)))); }
            "colour" => if arg.is_empty() { self.s().picking = None; self.focus(None); } else { self.pick_colour(match arg { "tint" => "tint", "base" => "base", _ => "accent" }) },
            "look-base" | "look-accent" => { let k = if what == "look-base" { "base" } else { "accent" }; self.s().look.set(k, if arg.is_empty() { Json::Null } else { arg.into() }); }
            "look-image" => self.choose(pick::What::Picture, "look"),
            "look-noimage" => { self.s().look.set("image", ""); }
            "look-revert" => { let a = self.client.get("appearance").clone(); self.s().look = a; }
            "look-default" => self.s().look = jobj! { "base": Json::Null, "accent": Json::Null, "image": "", "blur": 30i64, "dim": 40i64 },
            "look-save" => {
                let l = self.s().look.clone();
                self.client.set("appearance", l);
                self.save_client();
                self.dress();
                if self.screen == Screen::Chat && !self.server_theme.is_null() && !self.client.b("appearanceOverride") { let n = self.name.clone(); self.toast(format!("{n} has its own theme, so you’ll see yours on the server list — or tick “Use my own theme” to use it here too.")); }
            }
            // Lists to choose from
            "list" if arg.starts_with("cam-") => { let h = self.hits.iter().find(|h| h.act == act("list", arg)).map_or(r(0.0, 0.0, 0.0, 0.0), |h| h.at); if let Some(v) = self.camera_list(arg) { self.show_menu(v, (h.x, h.bottom() + 4.0)); } }
            "list" => {
                let (at, rows): (Rect, Vec<(String, String, bool)>) = {
                    let h = self.hits.iter().find(|h| h.act == act("list", arg)).map_or(r(0.0, 0.0, 0.0, 0.0), |h| h.at);
                    let dev = |i: usize| { let now = self.prefs.get("audio").s(arg); std::iter::once((String::new(), if i == 2 { "First camera found".to_string() } else { "System default".into() })).chain(self.set.as_ref().unwrap().devices[i].iter().cloned()).map(|(id, n)| { let on = id == now; (id, n, on) }).collect() };
                    (h, match arg {
                        "mic" => dev(0), "speaker" => dev(1), "camera" => dev(2),
                        "ring" => [("instant", "On / off"), ("fade", "Fade"), ("grow", "Grow")].map(|(k, n)| (k.into(), n.into(), self.client.s("ringStyle") == k)).into(),
                        "res" => [1080, 720, 480, 360].map(|v| (v.to_string(), format!("{v}p"), self.own("share", "res", 720) == v)).into(),
                        "fps" => [60, 30, 15].map(|v| (v.to_string(), format!("{v} fps"), self.own("share", "fps", 30) == v)).into(),
                        k => { let i = KB.iter().position(|x| *x == k).unwrap_or(0); let now = self.binds().get(i).map(|b| b.s("action")).unwrap_or_default(); ACTIONS.iter().map(|a| (a.0.into(), a.1.into(), now == a.0)).collect() }
                    })
                };
                let items = rows.into_iter().map(|(id, n, on)| it(n, if on { "check" } else { "" }, act("listed", format!("{arg}\0{id}")))).collect();
                self.show_menu(items, (at.x, at.bottom() + 4.0));
            }
            "listed" => {
                let (k, v) = arg.split_once('\0').unwrap_or((arg, ""));
                match k {
                    "mic" | "speaker" => self.own_set("audio", k, v),
                    "camera" => { self.own_set("audio", k, v); self.camera_ask(false); }
                    "ring" => { self.client.set("ringStyle", v); self.save_client(); }
                    "res" | "fps" => self.own_set("share", k, v.parse::<i64>().unwrap_or(30)),
                    k => { let i = KB.iter().position(|x| *x == k).unwrap_or(0); let mut b = self.binds(); if let Some(b) = b.get_mut(i) { b.set("action", v); } self.set_binds(b); }
                }
            }
            // Sounds, sharing, keybinds
            "snd-voice" | "snd-mention" => { let k = &what[4..]; let s = self.client.at("sounds"); let on = !s.b(k); s.set(k, on); self.save_client(); }
            "snd-test" => self.sound("mention"),
            "ss-resume" => self.flip("share", "resume", 1),
            "ss-override" => self.flip("share", "override", 0),
            "kb-add" => { let mut b = self.binds(); if b.len() >= KB.len() { self.toast("That’s as many as fit here"); return true; } b.push(jobj! { "id": format!("kb{}", crate::util::hex(&crate::crypto::random_n::<5>())), "action": "toggle_mute", "key": "", "mods": Json::Arr(vec![]) }); let i = b.len() - 1; self.prefs.set("keybinds", Json::Arr(b)); self.save_prefs(); self.s().rec = Some((i, vec![])); self.win.raw = true; }
            "kb-rec" => { let i = arg.parse().unwrap_or(0); if self.s().rec.as_ref().is_some_and(|r| r.0 == i) { self.stop_recording(i); } else { self.s().rec = Some((i, vec![])); self.win.raw = true; self.focus(None); } }
            "kb-drop" => { self.s().rec = None; self.win.raw = false; let i: usize = arg.parse().unwrap_or(usize::MAX); let mut b = self.binds(); if i < b.len() { b.remove(i); } self.set_binds(b); }
            // System, search
            "sys-startup" => { let x = prefs::set_starts_up(!prefs::starts_up()); self.kept(x); }
            "sys-start-min" | "sys-tray" => {
                let k = if what == "sys-tray" { "minimize_to_tray" } else { "start_minimized" };
                let on = !prefs::window().b(k);
                let x = prefs::change_window(|w| { w.set(k, on); });
                if what == "sys-tray" && x.is_ok() { tray::show(on); }
                // (An entry made before it said that's what it's for.)
                let x = x.and_then(|_| if what == "sys-start-min" && on && prefs::starts_up() { prefs::set_starts_up(true) } else { Ok(()) });
                self.kept(x);
            }
            "sys-game" => { let on = !games::sharing(); let x = prefs::change_window(|w| { w.set("share_game", on); }); self.kept(x); self.look_for_games(); }
            "sys-ask" => { let x = prefs::set_ask_where(!prefs::ask_where()); self.kept(x); }
            "dl-change" => self.choose(pick::What::Folder, "folder"),
            "dl-reset" => { let x = prefs::set_downloads(None); self.kept(x); }
            "game-add" => { self.dialog = Some(Dialog::Programs); self.s().programs = None; self.need(Box_::S("prog"), false, false); self.field(Box_::S("prog")).take(); self.focus(Some(Box_::S("prog"))); let post = self.post.clone(); std::thread::spawn(move || post(Note::Programs(games::open_programs()))); }
            "game-pick" => { let g = self.s().programs.as_ref().and_then(|p| p.iter().find(|p| p.0 == arg)).map(|p| p.1.clone()).unwrap_or_default(); let n = if g.is_empty() { games::program_name(arg) } else { g }; self.add_game(arg.into(), &n); }
            "game-browse" => { self.dialog = None; self.choose(pick::What::Program, "program"); }
            "game-hide" | "game-drop" => { let drop = what == "game-drop"; let x = games::change_custom(|v| if drop { v.retain(|g| g.s("path") != arg) } else { for g in v { if g.s("path") == arg { if g.b("hidden") { g.remove("hidden"); } else { g.set("hidden", true); } } } }); self.kept(x); self.look_for_games(); self.game_boxes(); }
            "copy-clear" | "copy-keep" => {
                let f = copy_path(&self.slug, &self.domain);
                let off = beside(&f, ".off");
                let on = what == "copy-keep" && off.exists();
                let x = if on { std::fs::remove_file(&off).map_err(|e| e.to_string()) } else { for p in [f.clone(), beside(&f, ".info"), beside(&f, ".new")] { let _ = std::fs::remove_file(p); } if what == "copy-keep" { crate::util::write_atomic(&off, b"") } else { Ok(()) } };
                self.kept(x);
            }
            _ => return false,
        }
        true
    }

    /// A slider moved (or the cropper dragged) to where the mouse is.
    pub fn slid(&mut self, what: &'static str, arg: &str, start: bool) {
        self.dirty = true;
        let Some(&(b, lo, hi)) = self.slides.get(what) else { return };
        let m = self.mouse;
        let (fx, fy) = (((m.0 - b.x - if what == "hsv" || what == "hue" { 0.0 } else { 8.0 }) / (b.w - if what == "hsv" || what == "hue" { 0.0 } else { 16.0 })).clamp(0.0, 1.0), ((m.1 - b.y) / b.h).clamp(0.0, 1.0));
        let v = lo + (hi - lo) * fx;
        let n = v.round() as i64;
        match what {
            "menu-volume" => { self.prefs.at("people").at(arg).set("volume", n); self.hear(); self.set_menu_volume(n); }
            "stage-h" => self.stage_slid(what, arg, 0.0),
            "tile-loud" => self.stage_slid(what, arg, v),
            "mp-seek" | "mp-loud" => self.media_slid(what, arg, lo + (hi - lo) * ((m.0 - b.x - if what == "mp-loud" { 8.0 } else { 0.0 }) / (b.w - if what == "mp-loud" { 16.0 } else { 0.0 })).clamp(0.0, 1.0)),
            _ if self.set.is_none() && self.x.manage.look.is_none() => {}
            "crop" => if let Some(c) = &mut self.s().crop { c.drag(m, start); },
            "crop-zoom" => if let Some(c) = &mut self.s().crop { c.set_zoom(v); },
            "hsv" | "hue" => if let Some(p) = &mut self.s().picking { if what == "hue" { p.hsv.0 = v; } else { (p.hsv.1, p.hsv.2) = (fx, 1.0 - fy); } let c = from_hsv(p.hsv.0, p.hsv.1, p.hsv.2); self.coloured(c); self.field(Box_::S("hex")).set(&hex(c)); },
            "look-blur" => { self.s().look.set("blur", n); }
            "look-dim" => { self.s().look.set("dim", n); }
            "snd" => { self.client.at("sounds").set("volume", n); }
            "v-in" | "v-out" | "v-delay" | "v-sens" => { let k = match what { "v-in" => "inputGain", "v-out" => "outputVolume", "v-delay" => "pttDelay", _ => "thresholdDB" }; let n = if what == "v-delay" { n / 10 * 10 } else { n }; self.prefs.at("audio").set(k, n); self.hear(); }
            _ => {}
        }
    }
    pub fn slide_done(&mut self, what: &'static str) { match what { "mp-seek" | "mp-loud" => self.media_slide_done(what), "stage-h" | "tile-loud" => self.save_prefs(), "snd" => self.save_client(), "menu-volume" => self.save_prefs(), "v-in" | "v-out" | "v-delay" | "v-sens" => { self.save_prefs(); self.saved("Saved", true); } _ => {} } }

    /// Typing in a settings box.
    pub fn settings_typed(&mut self, b: Box_) { if b == Box_::S("hex") && self.set.as_ref().or(self.x.manage.look.as_deref()).is_some_and(|s| s.picking.is_some()) { let t = self.boxes[&b].text.trim().to_lowercase(); if let Some(c) = parse(&if t.starts_with('#') { t } else { format!("#{t}") }) { self.s().picking.as_mut().unwrap().hsv = hsv(c); self.coloured(c); } } }
    /// Leaving a box, or Enter in it: a game's name is saved then.
    pub fn settings_left(&mut self, b: Box_) {
        let Box_::S(n) = b else { return };
        let Some(i) = GAMES.iter().position(|g| *g == n).filter(|_| self.set.as_ref().is_some_and(|s| s.page == "system")) else { return };
        let t = self.boxes[&b].text.trim().to_string();
        if games::custom().get(i).is_some_and(|g| g.s("name") != t && !t.is_empty()) { let x = games::change_custom(|v| { v[i].set("name", &t); }); self.kept(x); self.look_for_games(); }
    }

    pub fn paint_programs(&mut self, a: Rect) {
        let w = 460f64.min(a.w * 0.95);
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - 240.0).max(a.y + 6.0).floor(), w, 480.0f64.min(a.h - 12.0));
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let (x, w) = (b.x + 30.0, b.w - 60.0);
        self.g.text("Add a game", x, b.y + 28.0, st(19.2, 700), strong());
        self.g.text("Choose one that’s open now — start the game first if it isn’t.", x, b.y + 60.0, st(12.8, 400).max(w), muted());
        self.input_box(Box_::S("prog"), r(x, b.y + 84.0, w, 37.0), "Search open programs");
        let q = r(x, b.y + 130.0, w, b.h - 200.0);
        self.g.push(q);
        let have: HashSet<String> = games::custom().iter().map(|g| g.s("path").to_lowercase()).collect();
        let find = self.boxes[&Box_::S("prog")].text.trim().to_lowercase();
        match self.set.as_ref().and_then(|s| s.programs.clone()) {
            None => self.g.centre("Looking…", q, st(13.6, 400), muted()),
            Some(v) => {
                let v: Vec<_> = v.into_iter().filter(|p| find.is_empty() || p.0.to_lowercase().contains(&find) || p.1.to_lowercase().contains(&find)).collect();
                if v.is_empty() { self.g.centre("Nothing open matches.", q, st(13.6, 400), muted()); }
                for (i, (path, as_)) in v.into_iter().enumerate() {
                    let e = r(q.x, q.y + 46.0 * i as f64, q.w, 44.0);
                    if e.y > q.bottom() { break; }
                    if self.hot(e) { self.g.round(e, 6.0, bg3()); }
                    self.g.icon("sports_esports", e.x + 10.0, e.y + 12.0, 20.0, muted());
                    self.g.textc(&games::program_name(&path), e.x + 42.0, e.y + 14.0, st(14.08, 600).max(e.w - 120.0), strong());
                    self.g.textc(&if as_.is_empty() { path.clone() } else { format!("Shown as {as_}") }, e.x + 42.0, e.y + 31.0, st(11.84, 400).max(e.w - 120.0), muted());
                    let t = if have.contains(&path.to_lowercase()) { "Added" } else if !as_.is_empty() { "Found" } else { "" };
                    if !t.is_empty() { self.g.textc(t, e.right() - 52.0, e.mid().1, st(11.5, 700), GREEN); }
                    self.hit(e, act("game-pick", path), Cursor::Hand, "");
                }
            }
        }
        self.g.pop();
        let y = b.bottom() - 58.0;
        let l = self.g.layout("Not open? Browse for it…", st(13.6, 400), &[]);
        self.g.draw(&l, x, y + 7.0, accent());
        self.hit(r(x, y, l.w, 30.0), act("game-browse", ""), Cursor::Hand, "");
        self.button("Cancel", r(b.right() - 110.0, y, 80.0, 30.0), 13.6, bg3(), ink(), Act::CloseDialog);
    }
}

// Names for the boxes and lists there can be several of.
const GAMES: [&str; 24] = ["g0", "g1", "g2", "g3", "g4", "g5", "g6", "g7", "g8", "g9", "g10", "g11", "g12", "g13", "g14", "g15", "g16", "g17", "g18", "g19", "g20", "g21", "g22", "g23"];
const KB: [&str; 24] = ["k0", "k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8", "k9", "k10", "k11", "k12", "k13", "k14", "k15", "k16", "k17", "k18", "k19", "k20", "k21", "k22", "k23"];

/// What's in a data: address.
pub fn data_url(s: &str) -> Option<Vec<u8>> { let (h, d) = s.split_once(',')?; if h.starts_with("data:image/") && h.ends_with(";base64") { crate::util::unb64(d) } else { None } }

#[cfg(test)]
#[test]
fn names() {
    assert_eq!(App::keys_of(&jobj! { "key": "KeyM", "mods": Json::Arr(vec!["Shift".into(), "Ctrl".into()]) }), ["Ctrl", "Shift", "M"]);
    assert_eq!(App::keys_of(&jobj! { "key": "ControlRight", "mods": Json::Arr(vec!["Ctrl".into()]) }), ["Right Ctrl"]);
    assert_eq!(key_name("Numpad7"), "Num 7");
    assert_eq!(data_url("data:image/png;base64,aGk="), Some(b"hi".to_vec()));
    // The Go client's historyName("https://Chat.example.com/").
    assert!(copy_path("x", "https://Chat.example.com/").ends_with(copy_path("x", "chat.example.com").file_name().unwrap()));
}
