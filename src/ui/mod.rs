//! The window: what's on screen, drawn fresh from the app's state whenever
//! something changes (never otherwise: idle costs nothing), and what the
//! mouse and keyboard do to it.
//!
//! Drawing also notes what can be clicked where (`hits`); the mouse is
//! checked against those. Sizes and colours are the Go client's, measured
//! from its page — docs/PARITY.md says how.

mod attach;
mod calls; mod camera; mod share;
mod chat; mod code;
mod conn;
mod emoji; mod everyday;
mod extra;
mod field;
mod gfx;
mod icons;
mod keys;
mod list; mod manage;
mod menu;
mod motion;
mod moving;
pub mod pick;
mod pdfview;
mod player;
mod plugins;
mod popups;
mod profile;
mod results;
mod screens;
mod server;
mod settings;
mod signin;
mod spell;
mod stage;
mod suggest; mod textfile;
mod theme;
mod win;

use crate::account::{Server, Summary};
use crate::json::Json;
use crate::session::{self, *};
use crate::util;
use field::{Did, Field};
use gfx::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use win::{Cursor, Input, Mods, Window, K};

pub use chat::find_links;
pub use manage::{pic_path, picture};
pub use gfx::Image;
pub use theme::*;
pub const RUST: Col = rgb(0xe0703a);
pub const GREEN: Col = rgb(0x43b581);
pub const RED: Col = rgb(0xf04747);
pub const YELLOW: Col = rgb(0xfaa61a);
pub const TITLE: f64 = 32.0;

pub fn avatar_colour(n: &str) -> Col {
    const C: [u32; 8] = [0x7289da, 0x43b581, 0xfaa61a, 0xf04747, 0x1abc9c, 0xe91e63, 0x9c27b0, 0x3f51b5];
    rgb(C[n.encode_utf16().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32)) as usize % 8])
}

#[derive(Clone, Copy, PartialEq, Debug, Eq, Hash)]
pub enum Box_ { Pass, Name, New, Again, Addr, Key, Compose, Edit, Find, Search,
    /// One of the many in settings and questions, by name.
    S(&'static str) }

/// What a click does.
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    None, Focus(Box_), Drag, Min, Max, Close, Edge(i64),
    Pick(String), Gate(signin::Gate), GateGo, LogOut,
    AddServer, Join(usize), Forget(usize), ForgetYes(String), CloseDialog, AddGo, ServerList,
    Open(String), Fold(String), Members, Status, SetStatus(&'static str),
    Row(String), Link(String), Reply(String), NoReply, Copy(String), Edit(String), EditSave, EditCancel, Delete(String), DeleteYes(String),
    React(String, String), Picture(String), Save(String, usize), Goto(String), Bottom, Send, Soon(&'static str),
    /// One of the message box's suggestions; a plugin's panel, or the list of them.
    Suggest(usize), Plugin(String),
    Attach, DropFile(u64), RetryFile(u64), Spoil(u64), DropWaiting(u64), RetryWaiting(u64),
    Emoji(Option<String>), PickEmoji(String), PickerTo(i64),
    Menu(Box<Act>), CloseMenu, Slide(&'static str, String), Settings(&'static str), CloseSettings, AskGo,
    Profile(String), Member(String), Voice(String), Call(String), Server(usize),
    /// Anything a menu or a settings page does: what, and to what.
    Do(&'static str, String),
}

/// What other threads tell the window.
pub enum Note { Engine(Ev), /** What's in a file that can be played (or how it looks at some moment); there's something new from the one playing. */ Looked(String, Option<f64>, player::Look), Playing, Preview(u64, Option<Image>), Picked(Result<Vec<std::path::PathBuf>, String>),
    /// A file or folder chosen for something in settings.
    Chosen(&'static str, Result<Option<std::path::PathBuf>, String>),
    Devices([Vec<(String, String)>; 3]), Encoder(bool, Result<bool, String>), Programs(Vec<(String, String)>), /** What your camera can do. */ Camera(camera::Known), /** What there is to share. */ Sources(Result<Vec<crate::share::Source>, String>),
    /// A background picture, softened and ready.
    Backdrop(u64, Option<Image>), /** Bound keys that are down, in any window. */ Keys(HashSet<String>), Unpacked(motion::Slot, Option<Image>),
    /// A text file, read (or that it isn't one); something from a PDF that's open, and whether it's the viewer's.
    Text(String, Option<textfile::Doc>), Pdf(String, bool, crate::pdf::Said) }

pub struct Hit { at: Rect, act: Act, cursor: Cursor, tip: std::borrow::Cow<'static, str> }

#[derive(PartialEq, Clone, Copy)]
enum Screen { Gate, Servers, Chat }
pub enum Dialog { Add, Forget(usize), Delete(String), Picture(String), Plugin(String), Downloads, Stickers, Custom, /** What to share. */ Share, /** The card about the server. */ Server, /** Who's left it. */ Gone, /** The signed member list; making an invite. */ List, Invite,
    /// The emoji picker: for reacting to a message, or the box; where the mouse was.
    Emoji(Option<String>, (f64, f64)),
    Ask(Box<menu::Ask>), Profile(String, Rect, profile::Place), Programs, /** A text file, and a PDF, filling the window. */ Text, Pdf, /** Server Settings. */ Manage,
    Token { title: String, text: String, token: String, link: String, saved: String, ok: bool } }

/// A channel's messages, as far as they've been loaded.
#[derive(Default)]
pub struct Chan {
    msgs: Vec<Msg>, loaded: bool, start: bool, older: bool, scroll: f64, most: f64, heights: HashMap<String, (f64, bool, f64)>, /** Older ones that have come and aren't in yet; whether those are the first there are. */ coming: Vec<Msg>, first: bool,
    /// An older part is showing, with a gap between it and now; how many
    /// messages have come since; whether the next part's been asked for.
    old: bool, missed: usize, newer: bool,
    /// Where newer ones were added on (what was last before); and a message
    /// being kept in the middle, since when.
    kept: Option<String>, hold: Option<(String, Instant)>,
}

#[derive(Default)]
pub enum Pic { #[default] Asked, Failed, Got(Image) }

pub struct App {
    win: Window,
    g: Gfx,
    core: Sender<Cmd>,
    screen: Screen,
    dialog: Option<Dialog>,
    dirty: bool,
    zoom: f64,
    mouse: (f64, f64),
    hits: Vec<Hit>,
    hover: Vec<Act>,
    held: Option<Box_>,
    boxes: HashMap<Box_, Field>,
    focus: Option<Box_>,
    active: bool,
    /// Nothing of the window can be seen.
    unseen: bool,
    last_key: Instant,
    beat: (bool, u128),
    toasts: Vec<(String, Instant)>,
    busy: bool,
    error: String,

    accounts: Vec<Summary>,
    picked: String,
    servers: Vec<Server>,
    me: String,
    domain: String,
    name: String,
    joining: String,
    offline: bool,
    warning: String,
    rooms: Vec<Room>,
    folded: HashSet<String>,
    board: String,
    chans: HashMap<String, Chan>,
    unread: HashMap<String, usize>,
    people: People,
    voice: HashMap<String, Vec<String>>, calls: Calls,
    /// The call you're in; you're (muted, deafened); who's talking, and
    /// since when they have been or haven't.
    call: Option<Now>, hushed: (bool, bool), talking: HashMap<String, (bool, Instant)>, keys: calls::Binds,
    typing: HashMap<String, Instant>,
    typed: Option<Instant>,
    members: bool,
    status: &'static str,
    reply: Option<(String, String)>,
    editing: Option<String>,
    flash: Option<(String, Instant)>,
    pics: HashMap<String, Pic>,
    files: HashMap<String, (Pic, Instant)>,
    links: Vec<chat::Links>,

    post: Arc<dyn Fn(Note) + Send + Sync>,
    mods: Mods,
    next_id: u64,
    files_up: Vec<attach::File>,
    waiting: Vec<attach::Waiting>,
    picking: bool,
    dropping: bool,
    emoji: Vec<Emoji>,
    emoji_pics: HashMap<String, Pic>,
    recent: Vec<String>,
    picker_scroll: f64,
    /// The message box's top right corner.
    box_at: (f64, f64),

    slug: String,
    account_id: String,
    /// chriscord_rust.json and the account's client-settings.json, as they are.
    prefs: Json,
    client: Json,
    set: Option<settings::Settings>,
    menu: Option<menu::Menu>,
    roles: menu::Roles,
    profiles: HashMap<String, profile::Profile>,
    spell: spell::Spell,
    games: Option<Sender<()>>,
    game: String,
    /// Where each slider is, for dragging it, and the one being dragged.
    slides: HashMap<&'static str, (Rect, f64, f64)>,
    sliding: Option<(&'static str, String)>,
    picking_what: &'static str,
    /// The server's own theme, if it has one, and its picture.
    server_theme: Json,
    server_pic: Option<Arc<Vec<u8>>>,
    backdrop: Option<Image>,
    backdrop_no: u64,
    dim: u32,
    /// Painting what's behind something: nothing there is under the mouse.
    cold: bool,
    /// How far the chat is pulled past its end, and when it last was.
    stretch: (f64, Instant),
    tried_auto: bool,
    x: extra::Extra,
}

fn prefs_path() -> std::path::PathBuf { util::config_dir().join("chriscord_rust.json") }

pub fn run() -> Result<(), String> {
    wear(&DEFAULT);
    let win = Window::open(1280, 800)?;
    let wake = win.waker();
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let post = { let (q, w) = (queue.clone(), wake.clone()); move |e: Note| { q.lock().unwrap().push_back(e); w.wake(); } };
    let engine = { let p = post.clone(); move |e: Ev| p(Note::Engine(e)) };
    let _ = EMIT.set(Box::new(engine.clone()));
    let core = session::start(Box::new(engine));
    let prefs = std::fs::read_to_string(prefs_path()).ok().and_then(|s| Json::parse(&s)).unwrap_or_default();
    let boxes = [(Box_::Pass, true, false), (Box_::Name, false, false), (Box_::New, true, false), (Box_::Again, true, false), (Box_::Addr, false, false), (Box_::Key, true, false), (Box_::Compose, false, true), (Box_::Edit, false, true), (Box_::Find, false, false), (Box_::Search, false, false)];
    let mut a = App {
        win, g: Gfx::new(), core, screen: Screen::Gate, dialog: None, dirty: true, zoom: (prefs.i("zoom") as f64 / 100.0).clamp(0.5, 3.0), mouse: (-1.0, -1.0), hits: vec![], hover: vec![], held: None,
        boxes: boxes.into_iter().map(|(b, s, m)| (b, Field::new(s, m))).collect(), focus: Some(Box_::Pass), active: true, unseen: false, last_key: Instant::now(), beat: (true, 0), toasts: vec![], busy: false, error: String::new(),
        accounts: vec![], picked: String::new(), servers: vec![], me: String::new(), domain: String::new(), name: String::new(), joining: String::new(), offline: false, warning: String::new(),
        rooms: vec![], folded: HashSet::new(), board: String::new(), chans: HashMap::new(), unread: HashMap::new(), people: People::default(), voice: HashMap::new(), calls: Calls::default(), call: None, hushed: (false, false), talking: HashMap::new(), keys: Default::default(), typing: HashMap::new(), typed: None,
        members: prefs.b("members") || prefs.is_null(), status: "online", reply: None, editing: None, flash: None, pics: HashMap::new(), files: HashMap::new(), links: vec![],
        post: Arc::new(post), mods: Mods::default(), next_id: 0, files_up: vec![], waiting: vec![], picking: false, dropping: false, emoji: vec![], emoji_pics: HashMap::new(),
        recent: prefs.get("recent_emoji").arr().iter().map(|e| e.str().to_string()).filter(|e| !e.is_empty()).collect(), picker_scroll: 0.0, box_at: (0.0, 0.0),
        slug: String::new(), account_id: String::new(), prefs: Json::obj(), client: crate::prefs::client(""), set: None, menu: None, roles: Default::default(), profiles: HashMap::new(), spell: Default::default(), games: None, game: String::new(),
        slides: HashMap::new(), sliding: None, picking_what: "", server_theme: Json::Null, server_pic: None, backdrop: None, backdrop_no: 0, dim: 0, cold: false, stretch: (0.0, Instant::now()), tried_auto: false, x: extra::Extra { keep: prefs.b("keep"), seen_loads: true, shown: App::spoilers_load(), ..Default::default() },
    };
    if prefs.i("zoom") == 0 { a.zoom = 1.0; }
    signin::find_out();
    a.prefs = prefs;
    a.hear();
    let timing = std::env::var_os("CHRISCORD_TIMING").is_some();
    loop {
        let evs: Vec<Note> = queue.lock().unwrap().drain(..).collect();
        for e in evs { a.note(e); }
        a.timers();
        if a.dirty && a.frame_left() == 0 {
            if a.gliding() { a.glide_on(); }
            a.dirty = false;
            let t = Instant::now();
            a.paint();
            if timing { eprintln!("frame {:.1} ms, {:.1} of it showing it", t.elapsed().as_secs_f64() * 1000.0, a.win.took); }
            a.shot();
            // One frame for each the screen shows, while things move.
            if (a.gliding() || a.x.motion.on) && a.win.next_frame() { a.x.motion.drawn = None; }
        } else if !a.dirty && !(a.media_redraw() && a.stage_redraw()) { a.dirty = true; }
        let wait = a.next_wake();
        let wait = match a.media_wake() { Some(m) if wait < 0 || m < wait => m, _ => wait };
        // (Something new already: only a look at what's been typed and clicked,
        // which mustn't be kept waiting however fast pictures come.)
        let wait = if queue.lock().unwrap().is_empty() { wait } else { 0 };
        for i in a.win.wait(wait) {
            a.input(i);
        }
    }
}

impl App {
    fn send(&self, c: Cmd) { let _ = self.core.send(c); }
    fn toast(&mut self, t: impl Into<String>) { let t = t.into(); self.toasts.retain(|x| x.1.elapsed() < Duration::from_secs(5) && x.0 != t); if self.toasts.len() > 2 { self.toasts.remove(0); } self.toasts.push((t, Instant::now())); self.dirty = true; }
    fn save_prefs(&mut self) {
        self.prefs.set("zoom", (self.zoom * 100.0).round() as i64).set("members", self.members).set("recent_emoji", self.recent.iter().map(Json::from).collect::<Vec<_>>());
        self.hear();
        self.stage_limits();
        if let Err(e) = util::write_atomic(&prefs_path(), self.prefs.pretty().as_bytes()) { self.toast(format!("Couldn't save that: {e}")); }
    }
    fn field(&mut self, b: Box_) -> &mut Field { self.boxes.get_mut(&b).unwrap() }
    fn focus(&mut self, b: Option<Box_>) { if let Some(old) = self.focus.filter(|o| Some(*o) != b) { self.settings_left(old); } self.focus = b; self.last_key = Instant::now(); self.dirty = true; }
    fn display(&self, user: &str) -> String { self.people.list.iter().find(|p| p.user == user && !p.nick.is_empty()).map_or(user, |p| &p.nick).to_string() }

    // ── Time ─────────────────────────────────────────────────────────────────

    fn blinking(&self) -> bool { self.focus.is_some() && self.active && self.last_key.elapsed() < Duration::from_secs(10) }
    /// The caret blinks for a while after a key, then stays on: an app left
    /// alone never wakes up to draw it.
    fn caret(&self) -> bool { self.active && (!self.blinking() || self.last_key.elapsed().as_millis() / 530 % 2 == 0) }
    fn next_wake(&self) -> i32 {
        if self.dirty { return self.frame_left(); }
        let more = self.extra_wake().unwrap_or(i32::MAX).min(self.call_wake().unwrap_or(i32::MAX)).min(self.list_wake().unwrap_or(i32::MAX));
        let w = self.own_wake();
        if w < 0 { if more == i32::MAX { -1 } else { more } } else { w.min(more) }
    }
    fn own_wake(&self) -> i32 {
        if self.stretch.0 != 0.0 { return 16; }
        if !self.typing.is_empty() { return 250; }
        let also = self.set.as_ref().and_then(|s| s.wake());
        if let (Some(w), false) = (also, self.blinking()) { return w; }
        if self.blinking() { return 530 - (self.last_key.elapsed().as_millis() % 530) as i32; }
        if !self.toasts.is_empty() || self.typed.is_some() || self.flash.is_some() { return 500; }
        -1
    }
    fn timers(&mut self) {
        self.pdf_closed();
        if self.x.picking { self.pick_tick(); }
        self.media_tick();
        self.extra_timers();
        self.call_timers();
        if self.list_wake().is_some() && self.x.list.tick.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) { self.x.list.tick = Some(Instant::now()); self.dirty = true; }
        if self.stretch.0 != 0.0 { self.dirty = true; if self.stretch.1.elapsed() > Duration::from_millis(490) { self.stretch.0 = 0.0; } }
        if self.set.as_mut().is_some_and(|s| s.tick()) { self.dirty = true; }
        let n = self.toasts.len() + self.typing.len();
        self.toasts.retain(|t| t.1.elapsed() < Duration::from_secs(5));
        self.typing.retain(|_, t| t.elapsed() < Duration::from_secs(8));
        if self.typed.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) { self.typed = None; self.send(Cmd::Typing(false)); }
        if self.flash.as_ref().is_some_and(|f| f.1.elapsed() > Duration::from_secs(2)) { self.flash = None; self.dirty = true; }
        // The caret and the typing dots: drawn again only when they'd differ
        // (X sends an event after every frame, so "each time round" is a loop).
        let beat = (self.caret(), if self.typing.is_empty() { 0 } else { self.last_key.elapsed().as_millis() / 250 });
        if n != self.toasts.len() + self.typing.len() || beat != self.beat { self.beat = beat; self.dirty = true; }
        if self.x.faces.len() > 4 { self.x.faces.retain(|_, f| matches!(f.0, Pic::Asked) || f.1.elapsed() < Duration::from_secs(20)); }
        if self.files.len() > 24 { self.files.retain(|_, f| f.1.elapsed() < Duration::from_secs(60)); }
    }

    // ── From the engine ──────────────────────────────────────────────────────

    fn note(&mut self, n: Note) {
        if matches!(n, Note::Playing) { return; } // (media_tick sees to it)
        if matches!(n, Note::Engine(Ev::Frame)) { return self.stage_pics(); }
        self.dirty = true;
        match n {
            Note::Playing => {}
            Note::Looked(k, at, l) => self.looked(k, at, l),
            Note::Engine(e) => self.event(e),
            Note::Preview(id, p) => self.previewed(id, p),
            Note::Chosen(then, r) => self.chosen_file(then, r),
            Note::Keys(k) => self.keys_held(k),
            Note::Devices(d) => if let Some(s) = &mut self.set { s.devices = d; },
            Note::Encoder(f, n) => if let Some(s) = &mut self.set { (s.ffmpeg, s.nvenc) = (f, Some(n)); },
            Note::Sources(r) => self.share_found(r),
            Note::Camera(k) => self.camera_known(k),
            Note::Programs(p) => if let Some(s) = &mut self.set { s.programs = Some(p); },
            Note::Backdrop(no, i) => if no == self.backdrop_no { self.backdrop = i; },
            Note::Unpacked(what, i) => self.unpacked(what, i),
            Note::Text(u, d) => self.read_text(u, d),
            Note::Pdf(u, view, s) => self.pdf_said(u, view, s),
            Note::Picked(r) => { self.picking = false; match r { Ok(p) => self.add_files(p), Err(e) => self.toast(e) } }
        }
    }

    fn event(&mut self, e: Ev) {
        self.dirty = true;
        match e {
            Ev::Slug(id) => {
                self.slug = id[..16].into();
                self.account_id = id;
                self.client = crate::prefs::client(&self.slug);
                self.spell.mine = self.client.get("spellWords").arr().iter().map(|w| w.str().into()).collect();
                crate::video::set(&self.client);
                if matches!(self.focus, Some(Box_::S(_))) { self.focus = None; }
                self.signed_in_boxes();
                self.boxes.retain(|b, _| !matches!(b, Box_::S(_))); // nothing typed for another account
                self.x.said_custom = Json::Null;
                self.dress();
                if self.games.is_none() { self.games = Some(crate::games::watch(self.core.clone())); }
            }
            Ev::Game(g) => self.game = g,
            Ev::Converting(id, p) => self.converting(id, p),
            Ev::Info(i) => {
                self.server_theme = i.get("theme").clone();
                self.got_banner_time(&i);
                // (Unless you call it something else yourself.)
                let n = i.s("name");
                if !n.is_empty() && n != self.name && self.servers.iter().find(|s| s.domain == self.domain).is_none_or(|s| s.custom.is_empty()) { self.name = n; let t = format!("Chriscord Rust — {}", self.name); self.win.title(&t); }
                self.x.info = i.clone();
                self.manage_info();
                self.server_pic = None;
                if i.i("icon_updated_at") > 0 { self.send(Cmd::Blob { what: "icon", note: self.domain.clone(), path: "/api/server/icon".into() }); } else { let d = self.domain.clone(); self.got_server_icon(&d, b""); }
                if self.server_theme.i("bg_updated_at") > 0 { self.send(Cmd::Blob { what: "theme", note: String::new(), path: "/api/server/theme/background".into() }); }
                self.dress();
                self.api("roles", "", "GET", "/api/roles".into(), None);
            }
            Ev::Profile(u) => { if let Some(p) = self.profiles.get_mut(&u) { p.asked = false; } }
            Ev::Blob { what, note, data } => match what {
                "icon" => self.got_server_icon(&note, &data),
                "view" => self.unpack(motion::Slot::View(note), data),
                "server-banner" => self.unpack(motion::Slot::Server(note), data),
                "theme" => { self.server_pic = Some(Arc::new(data)).filter(|d| !d.is_empty()); self.manage_bg(); self.dress(); }
                _ => self.unpack(motion::Slot::Banner(note), data),
            },
            Ev::Answer { what, note, got } => match (what, got) {
                ("roles", Ok(j)) => self.got_roles(&j),
                ("authors", got) => if let Ok(j) = got { self.got_authors(&j) },
                ("roles", Err(_)) => {}
                ("roles-changed", _) => self.api("roles", "", "GET", "/api/roles".into(), None),
                ("list", got) => self.list_answer(&note, got),
                ("profile", Ok(j)) => self.got_profile(&note, &j),
                ("profile", Err(_)) => {}
                ("online", got) => self.online_answer(&note, got),
                ("bot-new" | "bot-forget" | "bot-revoke", got) => self.bot_answer(what, got),
                ("manage", Ok(j)) => self.managing(&note, &j),
                (what @ ("manage-page" | "manage-save" | "manage-pic" | "manage-linked"), got) => self.manage_answer(what, &note, got),
                ("layout", Ok(_)) => {}
                ("layout", Err(e)) => { self.toast(format!("Couldn’t move that {note}: {e}")); self.send(Cmd::Rooms); }
                ("claim", Ok(_)) => { self.profiles.remove(&note); }
                ("ask" | "edit-server", Ok(_)) => { if matches!(self.dialog, Some(Dialog::Ask(_))) { self.act(Act::CloseDialog); } if what == "ask" && !note.is_empty() { self.toast(note); } self.manage_again(); }
                ("leave-server", Ok(_)) => {
                    let name = std::mem::take(&mut self.name);
                    self.dialog = None;
                    if self.is_auto(&note) { let slug = self.slug.clone(); self.prefs.at("auto_join").remove(&slug); self.save_prefs(); }
                    self.toast(format!("You left {name}"));
                    self.view_forget(&note);
                    self.rooms.clear(); // (so it isn't kept on the way out)
                }
                ("departed", got) => { self.x.gone = Some(got); }
                ("ask" | "edit-server" | "leave-server", Err(e)) => { self.error = e.clone(); if let Some(Dialog::Ask(q)) = &mut self.dialog { q.busy = false; } else { self.toast(e); } }
                (_, Ok(_)) => if !note.is_empty() { self.toast(note) },
                (_, Err(e)) => { let mut c = e.chars(); let e = c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str()); self.toast(e) }
            },
            Ev::File(id, d) if id.starts_with("file-copy:") => match String::from_utf8(d) {
                Ok(t) if !t.contains('\0') => { self.win.copy(&t); self.toast("File contents copied"); }
                _ => self.toast("Couldn’t read that file as text"),
            },
            Ev::Peeked(id, f, r) => if id.starts_with("text:") { self.got_text(f.url, f.name, r) } else { self.got_pdf(f.url, r) },
            Ev::File(id, d) if id.starts_with("view:") => self.unpack(motion::Slot::View(id[5..].into()), d),
            Ev::File(id, d) if id.starts_with("image-copy:") => match Image::still(&d, 4096.0) { Some(i) => { self.win.copy_picture(&i); self.toast("Image copied"); } None => self.toast("Could not copy the image") },
            Ev::Emoji(e) => { self.emoji = e; self.chans.values_mut().for_each(|c| c.heights.clear()); }
            Ev::EmojiPicture(id, d) => self.unpack(motion::Slot::Emoji(id), d),
            Ev::Progress(id, p) => self.progress(id, p),
            Ev::Uploaded(id, m) => self.uploaded(id, m),
            Ev::UploadFailed { id, short, why } => self.upload_failed(id, short, why),
            Ev::Sent(tag) => self.sent(tag),
            Ev::Accounts { list, active } => { self.picked = active.filter(|a| list.iter().any(|x| x.slug == *a)).or(list.first().map(|x| x.slug.clone())).unwrap_or_default(); let none = list.is_empty(); self.accounts = list; if self.screen == Screen::Gate && !self.busy { self.show_gate(if none { signin::Gate::Create } else { signin::Gate::Unlock }); } }
            Ev::Unlocked(me) => { self.me = me; self.busy = false; self.error.clear(); self.screen = Screen::Servers; self.focus(None); }
            Ev::Failed(w) => { self.busy = false; self.x.waiting = None; self.error = w; }
            Ev::Waiting(mail) => self.x.waiting = Some(mail),
            Ev::Recovery(Ok(key)) => { self.recovery_key(&key); self.online_answer("make", Ok(Json::Null)); }
            Ev::Recovery(Err(e)) => self.online_answer("make", Err(e)),
            Ev::Synced(r) => self.synced(r),
            Ev::Around { board, id, msgs } => self.around(board, id, msgs),
            Ev::Pins { board, msgs } => self.got_pins(board, msgs),
            Ev::Found(f) => self.got_found(f),
            Ev::Plugins(j) => self.got_plugins(j),
            Ev::Reply(plugin, board, text, bad) => self.plugin_said(plugin, board, text, bad),
            Ev::Notice(n) => { let v = self.x.notices.entry(n.board.clone()).or_default(); v.retain(|x| x.id != n.id || n.id.is_empty()); v.push(n); if v.len() > 50 { v.remove(0); } }
            Ev::Stickers(v) => self.x.stickers = v,
            Ev::StickerPicture(id, d) => self.unpack(motion::Slot::Sticker(id), d),
            Ev::Web(u, d) => { let k = format!("web:{u}"); self.unpack(if self.x.view.key() == k { motion::Slot::View(k) } else { motion::Slot::Web(u) }, d); }
            Ev::Identity(u, j) => { self.x.who.insert(u, j); }
            Ev::Download { id, state } => self.loaded(id, state),
            Ev::LoggedOut => { self.x.views.clear(); self.waiting.clear(); (self.x.sent, self.x.texts, self.x.pdfs) = Default::default(); self.set = None; self.servers.clear(); self.x.old.clear(); self.x.old_off.clear(); self.tried_auto = false; self.screen = Screen::Gate; self.leave(); self.focus(Some(Box_::Pass)); }
            Ev::Servers(s, old) => { self.servers = s; self.x.old = old; self.x.old_off.retain(|d| self.x.old.iter().any(|s| s.domain == *d)); if self.screen == Screen::Servers && !self.tried_auto { self.tried_auto = true; if let Some(i) = self.servers.iter().position(|s| self.is_auto(&s.domain)) { self.act(Act::Join(i)); } } }
            Ev::Connecting(d) => { self.joining = d; self.error.clear(); }
            // Another server that can't be reached leaves the one on screen as it was.
            Ev::ConnectFailed(w) if self.screen == Screen::Chat && !self.joining.is_empty() => { self.joining.clear(); self.toast(w); }
            Ev::ConnectFailed(w) => { self.joining.clear(); self.error = w.clone(); self.offline = false; if self.screen == Screen::Chat { self.leave(); self.screen = Screen::Servers; } if self.dialog.is_none() { self.toast(w); } }
            Ev::Connected { domain, name, me } => {
                let back = self.domain == domain && self.screen == Screen::Chat;
                self.joining.clear();
                self.dialog = None;
                for b in [Box_::Addr, Box_::Key] { self.field(b).take(); }
                if !back { self.view_save(); self.leave(); }
                (self.domain, self.name, self.me, self.offline, self.screen) = (domain, name, me, false, Screen::Chat);
                let t = format!("Chriscord Rust — {}", self.name);
                self.win.title(&t);
                if !back { self.view_back(); }
                self.files_again();
                self.outbox_back();
            }
            Ev::Dropped => { self.offline = true; self.typed = None; }
            Ev::Frame => {} // (see note)
            Ev::Media(k, u) => self.media_at(k, u),
            Ev::Ping(ms) => self.x.conn.ping(ms),
            Ev::Secure(s) => self.x.conn.secure(s),
            Ev::Left => { self.view_save(); self.leave(); self.screen = Screen::Servers; }
            Ev::Rooms(r) => {
                if !matches!(self.dialog, Some(Dialog::Ask(_))) { self.manage_again(); }
                self.rooms = r;
                let all: Vec<&Board> = self.rooms.iter().filter(|r| !r.voice).flat_map(|r| &r.boards).collect();
                if !all.iter().any(|b| b.id == self.board) { let last = self.x.last.get(&self.domain); let b = all.iter().find(|b| Some(&b.id) == last).or(all.first()).map(|b| b.id.clone()).unwrap_or_default(); self.open(b); }
            }
            Ev::History { board, msgs } => {
                let c = self.chans.entry(board).or_default();
                if c.old { return; } // somewhere further back is being read
                (c.start, c.loaded, c.older) = (msgs.len() < HISTORY_PAGE, true, false);
                c.msgs = msgs;
                c.coming.clear();
                c.heights.clear();
            }
            Ev::Older { board, mut msgs } => if let Some(c) = self.chans.get_mut(&board) {
                c.first = msgs.len() < HISTORY_PAGE;
                msgs.retain(|m| !c.msgs.iter().any(|x| x.id == m.id));
                c.coming = msgs; // put in as they're measured (paint_messages)
                if c.coming.is_empty() { (c.older, c.start) = (false, c.first); }
            },
            Ev::Message(m) => self.message(m),
            Ev::Edited { id, text, state } => self.change(&id, |m| { m.text = text; m.state = state; m.edited = true; }),
            Ev::Deleted(id) => { for c in self.chans.values_mut() { c.msgs.retain(|m| m.id != id); c.heights.clear(); } }
            Ev::Pinned(id, on) => { self.change(&id, |m| m.pinned = on); self.pins_changed(); }
            Ev::Reaction { id, emoji, user, on } => self.change(&id, |m| {
                let i = m.reactions.iter().position(|r| r.0 == emoji).unwrap_or_else(|| { m.reactions.push((emoji, 0, vec![])); m.reactions.len() - 1 });
                let r = &mut m.reactions[i];
                if r.2.contains(&user) != on { if on { r.2.push(user); r.1 += 1; } else { r.2.retain(|u| *u != user); r.1 -= 1; } }
                m.reactions.retain(|r| r.1 > 0);
            }),
            Ev::People(p) => self.people = p,
            Ev::Typing(u, on) => { if on { self.typing.insert(u, Instant::now()); } else { self.typing.remove(&u); } }
            Ev::Call(c) => {
                // (What was known of who's talking was about that channel, while it was connected.)
                if c.as_ref().is_none_or(|c| c.stage == crate::session::Stage::Back || self.call.as_ref().is_none_or(|o| (&o.board, &o.domain) != (&c.board, &c.domain))) { self.talking.clear(); }
                if c.is_none() || self.call.as_ref().zip(c.as_ref()).is_some_and(|(o, c)| (&o.board, &o.domain) != (&c.board, &c.domain)) { self.stage_over(); }
                self.call = c; self.hear(); }
            Ev::Camera(s) => self.camera_said(s),
            Ev::Share(s) => self.share_said(s),
            Ev::Viewers(v) => self.share_viewers(v),
            Ev::CameraLook(s) => self.camera_looked(s),
            Ev::Mute(m, d) => self.hushed = (m, d),
            Ev::Speaking(u, on) => if self.talking.get(&u).is_some_and(|t| t.0) != on { self.talking.insert(u, (on, Instant::now())); },
            Ev::List(p) => self.got_list(p),
            Ev::Moved { by, to } => { self.toast(format!("{} moved you to {to}", if by.is_empty() { "A moderator" } else { &by })); }
            Ev::Sound(s) => self.sound(s),
            Ev::Voice(mut v) => { self.voice = std::mem::take(&mut v.channels); self.calls = v; self.stage_voice(); }
            Ev::Picture(u, d) => self.got_face(u, d),
            Ev::File(id, d) => self.unpack(motion::Slot::File(id), d),
            Ev::SendFailed { tag: 0, why } => self.toast(format!("That wasn’t sent: {why}")),
            Ev::SendFailed { tag, why } => self.not_sent(tag, why),
            Ev::Toast(t) => self.toast(t),
            Ev::Warning(w) => self.warning = w,
        }
    }

    fn change(&mut self, id: &str, f: impl FnOnce(&mut Msg)) {
        for c in self.chans.values_mut() { if let Some(m) = c.msgs.iter_mut().find(|m| m.id == id) { c.heights.remove(id); return f(m); } }
    }

    fn message(&mut self, m: Msg) {
        self.typing.remove(&m.user);
        let mine = m.user == self.me;
        let pinged = !mine && self.pings(&m);
        if !mine && (m.board != self.board || !self.active) {
            if m.board != self.board { *self.unread.entry(m.board.clone()).or_default() += pinged as usize; }
            if pinged { self.win.attention(); if self.client.get("sounds").b("mention") && !self.hushed() { self.sound("mention"); } }
        }
        let Some(c) = self.chans.get_mut(&m.board).filter(|c| c.loaded && !c.msgs.iter().any(|x| x.id == m.id)) else { return };
        if c.old { c.missed += 1; if mine { let b = m.board.clone(); self.to_present(&b); } return; } // there's a gap before it
        if mine { c.scroll = 0.0; }
        // A channel left open for days doesn't grow without end.
        if c.scroll == 0.0 && c.msgs.len() > 400 { c.msgs.drain(..200); c.coming.clear(); (c.start, c.older) = (false, false); c.heights.clear(); }
        c.msgs.push(m);
    }

    fn leave(&mut self) {
        self.files_up.clear(); self.x.paste = None; self.emoji.clear(); self.emoji_pics.clear();
        if !self.board.is_empty() { self.x.last.insert(std::mem::take(&mut self.domain), std::mem::take(&mut self.board)); }
        (self.board, self.domain, self.warning) = Default::default();
        self.x.conn.reset();
        self.media_clear();
        self.x.list.page = Default::default();
        self.x.info = Json::Null;
        self.chans.clear(); self.rooms.clear(); self.unread.clear(); self.people = People::default(); self.voice.clear(); self.calls = Default::default(); self.typing.clear(); self.pics.clear(); self.x.large.clear(); self.files.clear();
        (self.reply, self.editing, self.offline, self.status) = (None, None, false, "online");
        self.win.title("Chriscord Rust");
        (self.server_theme, self.server_pic) = (Json::Null, None);
        self.profiles.clear();
        self.close_results();
        if self.x.manage.open { self.x.manage = Default::default(); self.dialog = None; }
        { let x = &mut self.x; (x.drag, x.side) = (None, (0.0, 0.0)); x.plugins.clear(); x.panels_at.clear(); x.notices.clear(); x.stickers.clear(); x.sticker_pics.clear(); x.who.clear(); (x.said, x.asked, x.picked) = (None, None, None); x.sug = Default::default(); x.res = Default::default(); x.icons.retain(|k, _| k.starts_with("server:")); }
        self.roles = menu::Roles { mine: menu::perm::USUAL, ..Default::default() };
        self.dress();
    }

    fn open(&mut self, b: String) {
        self.board = b.clone();
        self.unread.remove(&b);
        (self.reply, self.editing) = (None, None);
        self.files_up.clear(); // not sent: they were for the channel you left
        if self.chans.len() > 40 { let keep = b.clone(); self.chans.retain(|k, _| *k == keep); }
        self.chans.entry(b.clone()).or_default().scroll = 0.0;
        if !b.is_empty() { self.send(Cmd::Open(b)); }
        self.stop_gliding();
        self.x.picked = None;
        self.focus(Some(Box_::Compose));
        self.pins_changed();
    }

    /// A part of a channel's history that was asked for: around a message
    /// that's been jumped to, or what comes next after the part that's here.
    fn around(&mut self, board: String, id: String, mut msgs: Vec<Msg>) {
        let half = HISTORY_PAGE / 2;
        let at = msgs.iter().position(|m| m.id == id);
        let full = at.is_some_and(|i| msgs.len() - 1 - i >= half); // there's more after it
        let c = self.chans.entry(board.clone()).or_default();
        if c.newer && c.old && c.msgs.last().is_some_and(|m| m.id == id) {
            c.newer = false;
            let Some(i) = at else { return };
            let next = msgs.split_off(i + 1);
            c.kept = Some(id);
            c.msgs.extend(next);
            if !full { c.old = false; c.missed = 0; } // caught up with now
            return;
        }
        *c = Chan { start: at.is_some_and(|i| i < half), loaded: true, old: full, msgs, ..Default::default() };
        if board != self.board { return; }
        if at.is_none() { self.toast("That message has since been deleted"); }
        self.light(&id);
    }
    /// Back to the newest messages.
    fn to_present(&mut self, b: &str) {
        self.stop_gliding();
        let Some(c) = self.chans.get_mut(b) else { return };
        if c.old { *c = Chan::default(); self.send(Cmd::Open(b.into())); } else if c.scroll < 4000.0 { let s = c.scroll; self.glide(-s - 1.0); } else { c.scroll = 0.0; }
    }

    // ── Painting ─────────────────────────────────────────────────────────────

    fn scale(&self) -> f64 { self.win.dpi * self.zoom }
    fn hit(&mut self, at: Rect, act: Act, cursor: Cursor, tip: &'static str) { let at = at.meet(&self.g.clip()); if at.w > 0.0 && at.h > 0.0 { self.hits.push(Hit { at, act, cursor, tip: tip.into() }); } }
    /// One whose tip is made up on the spot.
    fn hit_tip(&mut self, at: Rect, act: Act, cursor: Cursor, tip: String) { let n = self.hits.len(); self.hit(at, act, cursor, ""); if let Some(h) = self.hits.get_mut(n) { h.tip = tip.into(); } }
    fn hot(&self, at: Rect) -> bool { !self.cold && at.meet(&self.g.clip()).has(self.mouse) }

    fn paint(&mut self) {
        let (pw, ph, k) = (self.win.pw, self.win.ph, self.scale());
        self.motion_start();
        self.g.begin(pw, ph, k);
        self.hits.clear();
        self.links.clear();
        self.x.frame_at = None;
        self.x.play.spot = None;
        self.x.stage.spots.clear();
        let all = r(0.0, 0.0, self.g.w, self.g.h);
        if self.stage_screen(all) { self.x.motion.old = None; self.tooltip(all); self.stage_seen(); self.g.end(); self.win.present(&self.g.px.borrow()); return self.point(); }
        if self.media_over(all) { self.x.motion.old = None; self.media_seen(); self.g.end(); self.win.present(&self.g.px.borrow()); return self.point(); }
        if self.backdrop.is_none() || self.set.is_some() { self.x.back = None; self.g.rect(all, bg0()); }
        let body = r(0.0, TITLE, all.w, all.h - TITLE);
        self.cold = self.menu.is_some() || self.dialog.is_some();
        if self.set.is_some() { self.paint_settings(body); } else {
            loop {
                if self.backdrop.is_some() { self.back_on((self.backdrop_no, pw, ph, k.to_bits(), self.dim), all); if self.screen != Screen::Chat { self.tint(body, fade(bg0(), 0.45)); } }
                match self.screen { Screen::Gate => self.gate(body), Screen::Servers => self.server_list(body), Screen::Chat => self.chat(body) }
                if self.back_right() { break; }
                self.hits.clear();
                self.links.clear();
            }
        }
        self.view_leaving(body);
        self.cold = self.menu.is_some();
        if let Some(d) = self.dialog.take() { self.paint_dialog(&d, body); self.dialog = Some(d); }
        self.cold = false;
        self.paint_toasts(all);
        self.title_bar(all);
        self.paint_menu(body);
        self.motion_end();
        self.view_over();
        self.tooltip(all);
        self.conn_watch();
        self.media_seen();
        self.stage_seen();
        self.g.end();
        self.win.present(&self.g.px.borrow());
        self.point();
    }
    fn shot(&self) {
        if let Ok(p) = std::env::var("CHRISCORD_SHOT") { // for the checks: the picture, and what can be clicked where
            self.g.save_png(&p);
            let k = self.scale();
            let hits: String = self.hits.iter().map(|h| { let (x, y) = h.at.mid(); format!("{} {} {:?}\n", (x * k) as i64, (y * k) as i64, h.act) }).collect();
            let _ = std::fs::write(format!("{p}.hits"), hits);
        }
    }

    /// What the mouse is over now; repaints if that changes how things look.
    fn point(&mut self) {
        let m = self.mouse;
        let over: Vec<&Hit> = self.hits.iter().rev().filter(|h| h.at.has(m)).collect();
        let link = self.link_at(m);
        let words = link.is_none() && over.first().is_none_or(|h| matches!(h.act, Act::Row(_) | Act::Do("tv-text", _))) && self.text_at(m).is_some();
        let cursor = if self.x.sizing.is_some() { Cursor::EdgeX } else if link.is_some() { Cursor::Hand } else if words || self.x.picking { Cursor::Text } else { over.first().map_or(Cursor::Arrow, |h| h.cursor) };
        let hover: Vec<Act> = link.into_iter().chain(over.iter().take(3).map(|h| h.act.clone())).collect();
        self.win.set_cursor(cursor);
        if hover != self.hover { self.hover = hover; self.dirty = true; }
    }

    fn title_bar(&mut self, a: Rect) {
        let bar = r(0.0, 0.0, a.w, TITLE);
        self.g.rect(bar, if self.backdrop.is_none() || self.set.is_some() { bg0() } else { self.pane() });
        self.g.rect(r(0.0, TITLE - 1.0, a.w, 1.0), line());
        self.hit(bar, Act::Drag, Cursor::Arrow, "");
        let w = self.logo(12.0, 15.5 - 7.0, 11.52, ink());
        if self.screen == Screen::Chat { let b = self.board_name(); let t = format!("›  {}{}", self.name, if b.is_empty() { b } else { format!(" #{b}") }); self.g.textc(&t, 20.0 + w, 15.5, st(12.48, 400).max(a.w - 260.0), muted()); }
        for (i, act) in [Act::Close, Act::Max, Act::Min].into_iter().enumerate() {
            let b = r(a.w - 46.0 * (i + 1) as f64, 0.0, 46.0, TITLE - 1.0);
            let hot = self.hot(b);
            if hot { self.g.rect(b, if act == Act::Close { rgb(0xe81123) } else { bg3() }); }
            let (x, y) = (b.mid().0.floor() - 5.0, b.mid().1.floor() - 5.0);
            let c = if hot && act == Act::Close { strong() } else { ink() };
            match act {
                Act::Close => { self.g.lines(&[(x, y), (x + 10.0, y + 10.0)], 1.1, c); self.g.lines(&[(x + 10.0, y), (x, y + 10.0)], 1.1, c); }
                Act::Max if self.win.maximised => { self.g.border(r(x, y + 2.0, 8.0, 8.0), 0.0, 1.0, c); self.g.lines(&[(x + 2.5, y + 2.0), (x + 2.5, y + 0.5), (x + 9.5, y + 0.5), (x + 9.5, y + 7.5), (x + 8.0, y + 7.5)], 1.0, c); }
                Act::Max => self.g.border(r(x, y, 10.0, 10.0), 0.0, 1.0, c),
                _ => self.g.lines(&[(x, y + 5.5), (x + 10.0, y + 5.5)], 1.0, c),
            }
            self.hit(b, act, Cursor::Arrow, "");
        }
        if !self.win.maximised {
            let (w, h, e) = (a.w, a.h, 5.0);
            for (at, d, c) in [(r(0.0, 0.0, w, 3.0), 1, Cursor::EdgeY), (r(w - 3.0, 0.0, 3.0, h), 3, Cursor::EdgeX), (r(0.0, h - 3.0, w, 3.0), 5, Cursor::EdgeY), (r(0.0, 0.0, 3.0, h), 7, Cursor::EdgeX),
                (r(0.0, 0.0, e, e), 0, Cursor::Corner), (r(w - e, 0.0, e, e), 2, Cursor::Corner), (r(w - 12.0, h - 12.0, 12.0, 12.0), 4, Cursor::Corner), (r(0.0, h - e, e, e), 6, Cursor::Corner)] { self.hit(at, Act::Edge(d), c, ""); }
        }
    }

    /// The name, tagged so nobody takes this for the Go client. Gives its width.
    fn logo(&mut self, x: f64, y: f64, size: f64, c: Col) -> f64 {
        let l = self.g.layout("CHRISCORD", st(size, 800).spacing(size * if size > 20.0 { 0.125 } else { 0.06 }), &[]);
        let t = self.g.layout("RUST", st(size * if size > 20.0 { 0.38 } else { 0.62 }, 800).spacing(size * 0.03), &[]);
        self.g.draw(&l, x, y, c);
        // Below the line, like the 2 in H₂O.
        self.g.draw(&t, x + l.w + size * 0.08, y + l.base - t.base + size * 0.2, RUST);
        l.w + size * 0.08 + t.w
    }

    /// Puts on the colours and picture in force: the server's, unless you'd
    /// rather have your own.
    fn dress(&mut self) {
        let theirs = self.screen == Screen::Chat && !self.server_theme.is_null() && !self.client.b("appearanceOverride");
        let a = if theirs { self.server_theme.clone() } else { self.client.get("appearance").clone() };
        wear(&palette_of(&a));
        self.dirty = true;
        let or = |k: &str, d: i64| if a.get(k).is_null() { d } else { a.i(k) };
        self.dim = (or("dim", 40) * 255 / 100).clamp(0, 255) as u32;
        let data = if theirs { self.server_pic.clone() } else { settings::data_url(a.get("image").str()).map(Arc::new) };
        self.backdrop_no += 1;
        let Some(d) = data else { self.backdrop = None; return };
        // Unpacked and softened on a thread of its own: it's a big picture.
        let (post, no, blur) = (self.post.clone(), self.backdrop_no, or("blur", 30) as f64 * 0.3);
        std::thread::spawn(move || post(Note::Backdrop(no, Image::still(&d, 1920.0).map(|i| if blur >= 1.0 { i.soften(blur) } else { i }))));
    }
    /// The channel and member lists' background: see-through over a picture.
    fn pane(&self) -> Col { if self.backdrop.is_some() { fade(bg1(), 0.72) } else { bg1() } }

    /// Plays one of the app's sounds, through whichever player is here.
    fn sound(&self, name: &str) {
        macro_rules! wavs { ($($n:literal)*) => { match name { $($n => include_bytes!(concat!("../../assets/sounds/", $n, ".wav")),)* _ => return } } }
        let data: &[u8] = wavs!("mention" "join" "leave" "mute" "unmute" "deafen" "undeafen" "error" "webcam_start" "webcam_stop");
        if name != "mention" && !self.client.get("sounds").b("voice") { return; }
        let v = self.client.get("sounds").i("volume").clamp(0, 100);
        if v == 0 { return; }
        #[cfg(windows)]
        std::thread::spawn(move || {
            // 16-bit samples, made quieter; played from memory.
            #[link(name = "winmm")]
            extern "system" { fn PlaySoundW(s: *const u8, module: isize, flags: u32) -> i32; }
            let mut d = data.to_vec();
            let at = d.windows(4).position(|w| w == b"data").map_or(44, |i| i + 8).min(d.len());
            for s in d[at..].chunks_exact_mut(2) { let x = (i16::from_le_bytes([s[0], s[1]]) as i64 * v / 100) as i16; s.copy_from_slice(&x.to_le_bytes()); }
            unsafe { PlaySoundW(d.as_ptr(), 0, 4 | 2); } // from memory; silence rather than the default sound
        });
        #[cfg(not(windows))]
        {
        let p = util::cache_dir().join(format!("{name}.wav"));
        if !p.exists() && util::write_atomic(&p, data).is_err() { return; }
        let out = self.prefs.get("audio").s("speaker");
        std::thread::spawn(move || {
            use std::process::{Command, Stdio};
            let run = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
            let to = out.strip_prefix("sys:").unwrap_or("").to_string();
            let mut a = Command::new("pw-play"); a.arg(format!("--volume={:.2}", v as f64 / 100.0)); if !to.is_empty() { a.arg(format!("--target={to}")); } a.arg(&p);
            let mut b = Command::new("paplay"); b.arg(format!("--volume={}", 65536 * v / 100)); if !to.is_empty() { b.arg(format!("--device={to}")); } b.arg(&p);
            let _ = (cfg!(target_os = "macos") && run(Command::new("afplay").arg("-v").arg(format!("{:.2}", v as f64 / 100.0)).arg(&p))) || run(&mut a) || run(&mut b) || run(Command::new("aplay").arg("-q").arg(&p));
        });
        }
    }

    fn paint_toasts(&mut self, a: Rect) {
        let mut y = a.h - if self.screen == Screen::Chat && self.set.is_none() { 84.0 } else { 20.0 }; // clear of the message box
        for (t, _) in self.toasts.iter().rev() {
            let l = self.g.layout(t, st(14.0, 400).wrap(380.0_f64.min(a.w * 0.8), 19.0), &[]);
            let b = r((a.w - l.w - 38.0) / 2.0, y - l.h - 20.0, l.w + 38.0, l.h + 20.0);
            self.g.round(b, 8.0, bg3());
            self.g.border(b, 8.0, 1.0, line());
            self.g.draw(&l, b.x + 19.0, b.y + 10.0, ink());
            y = b.y - 8.0;
        }
    }

    fn tooltip(&mut self, a: Rect) {
        let m = self.mouse;
        let Some((at, tip)) = self.hits.iter().rev().find(|h| h.at.has(m)).filter(|h| !h.tip.is_empty()).map(|h| (h.at, h.tip.clone())) else { return };
        let l = self.g.layout(&tip, st(12.5, 600), &[]);
        let l = if l.w > 320.0 { self.g.layout(&tip, st(12.5, 600).wrap(320.0, 17.0), &[]) } else { l };
        let (w, h) = (l.w + 16.0, l.h + 10.0);
        let y = if at.y - h - 6.0 > TITLE { at.y - h - 6.0 } else { at.bottom() + 6.0 };
        let b = r((at.mid().0 - w / 2.0).clamp(4.0, a.w - w - 4.0), y, w, h);
        self.g.round(b, 6.0, rgb(0x05070b));
        self.g.border(b, 6.0, 1.0, line());
        self.g.draw(&l, b.x + 8.0, b.y + 5.0, ink());
    }

    // ── Pieces ───────────────────────────────────────────────────────────────

    /// Someone's picture, or their initial on their colour.
    fn avatar(&mut self, user: &str, x: f64, y: f64, size: f64, font: f64, alpha: f64) {
        let a = r(x, y, size, size);
        if !self.pics.contains_key(user) && self.screen == Screen::Chat { self.pics.insert(user.into(), Pic::Asked); self.send(Cmd::Picture(user.into())); }
        if let Some(Pic::Got(i)) = self.pics.get(user) { return self.g.image(i, a, size / 2.0, alpha); }
        self.g.round(a, size / 2.0, fade(avatar_colour(user), alpha));
        let first: String = user.chars().take(1).flat_map(char::to_uppercase).collect();
        self.g.centre(&first, a, st(font, 700), fade(WHITE, alpha));
    }

    fn button(&mut self, t: &str, a: Rect, size: f64, bg: Col, fg: Col, act: Act) {
        let c = if self.hot(a) && !self.busy { lighten(bg) } else { bg };
        self.g.round(a, 6.0, if self.busy { fade(c, 0.6) } else { c });
        self.g.centre(t, a, st(size, 600), fg);
        if !self.busy { self.hit(a, act, Cursor::Hand, ""); }
    }

    /// A one-line box to type in.
    fn input_box(&mut self, b: Box_, a: Rect, hint: &str) {
        let focus = self.focus == Some(b);
        self.g.round(a, 6.0, bg0());
        self.g.border(a, 6.0, 1.0, if focus { accent() } else { line() });
        let caret = self.caret();
        self.boxes[&b].draw(&self.g, r(a.x + 13.0, a.y, a.w - 26.0, a.h), st(14.4, 400), 0.0, hint, focus, caret);
        self.hit(a, Act::Focus(b), Cursor::Text, "");
    }

    // ── Input ────────────────────────────────────────────────────────────────

    fn input(&mut self, i: Input) {
        let k = self.scale();
        match i {
            Input::Redraw | Input::Resized => self.dirty = true,
            Input::Maximised(_) => self.dirty = true,
            Input::Unseen(u) => if u != self.unseen { self.unseen = u; self.dirty = true; if u { self.stage_rest(); } }
            Input::Focus(f) => { self.active = f; if !f { self.menu = None; } self.last_key = Instant::now(); self.dirty = true; if f { let b = self.board.clone(); self.unread.remove(&b); } }
            Input::Move(x, y) => {
                self.mouse = (x / k, y / k);
                if self.unseen { self.unseen = false; self.dirty = true; } // (it's being pointed at)
                if self.x.drag.is_some() { return self.drag_to(); }
                if (self.x.sizing.is_some() || self.x.carry.is_some()) && self.dragged() { return; }
                self.media_moved();
                self.stage_moved();
                if let (true, Some((_, p))) = (self.x.titled, self.x.title) { if (p.0 - self.mouse.0).abs() + (p.1 - self.mouse.1).abs() >= 4.0 { self.x.title = None; self.x.titled = false; return self.win.drag(8); } }
                if let Some((w, a)) = self.sliding.clone() { self.slid(w, &a, false); }
                if let Some(b) = self.held { let m = self.mouse; self.field(b).click(m, true); self.dirty = true; }
                if self.x.picking { let m = self.mouse; self.pick_to(m); }
                if matches!(self.dialog, Some(Dialog::Picture(_))) && self.view_drag(self.mouse, false) { return; }
                self.point();
            }
            Input::Leave => { self.mouse = (-1.0, -1.0); self.point(); }
            Input::DragOver(on) => if on != self.dropping { self.dropping = on; self.dirty = true; },
            Input::Files(p) => self.add_files(p),
            Input::PasteImage(d, mime) => self.add_file(attach::pasted_name(mime), crate::files::Source::Bytes(Arc::new(d))),
            Input::Down(x, y, b, m) => {
                self.mods = m;
                self.mouse = (x / k, y / k);
                if b == 2 { return; }
                if b == 3 {
                    // What's under an open menu, once it's gone.
                    if self.menu.take().is_some() { self.paint(); }
                    return self.context();
                }
                if b != 1 { return; }
                self.point();
                if let Some(i) = self.set.as_ref().and_then(|s| s.rec.as_ref()).map(|r| r.0) { if !matches!(self.hover.first(), Some(Act::Do("kb-rec" | "kb-drop", _))) { self.stop_recording(i); self.dirty = true; return; } }
                let act = self.hover.first().cloned().unwrap_or(Act::None);
                if matches!(self.dialog, Some(Dialog::Picture(_))) && self.view_fresh() && !matches!(act, Act::Min | Act::Max | Act::Close | Act::Drag | Act::Edge(_)) { return; }
                if matches!(self.dialog, Some(Dialog::Picture(_))) && act == Act::None && self.view_drag(self.mouse, true) { return; }
                // (With shift, what's picked out goes on to here.)
                let more = m.shift && self.x.picked.is_some() && matches!(act, Act::Row(_) | Act::Do("tv-text", _));
                if !more && self.x.picked.take().is_some() { self.dirty = true; }
                self.media_clicked(&act);
                // On a message's words: picking them out starts here.
                if more { let m = self.mouse; self.pick_to(m); self.x.picking = true; } else if matches!(act, Act::Row(_) | Act::Do("tv-text", _)) { if let Some(p) = self.near(self.mouse) { self.x.picked = Some((p.clone(), p)); self.x.picking = true; } }
                if let Act::Server(i) = act { if let Some((d, at)) = self.servers.get(i).map(|s| s.domain.clone()).zip(self.hits.iter().rev().find(|h| h.act == act).map(|h| h.at)) { let rail = self.screen == Screen::Chat; self.carry(&d, at.y + if rail { 4.0 } else { 0.0 }, rail); } }
                if self.x.res.open && !matches!(act, Act::Focus(Box_::Search) | Act::Do("search-pick", _) | Act::None) { self.x.res.open = false; }
                if self.dialog.is_none() && self.menu.is_none() && self.drag_start(&act) { return; }
                self.act(act);
            }
            Input::Up(..) => { self.drag_end(); self.dropped(); self.x.titled = false; self.held = None; self.x.picking = false; self.view_up(); if let Some((w, _)) = self.sliding.take() { self.slide_done(w); self.dirty = true; } }
            Input::Raw(c, down) => { self.recorded(&c, down); self.dirty = true; }
            Input::Scroll(d, _, m) if m.ctrl && matches!(self.dialog, Some(Dialog::Pdf)) => self.pdf_wheel(d),
            Input::Scroll(d, _, m) if m.ctrl && !matches!(self.dialog, Some(Dialog::Picture(_))) => self.zoom_by(d.signum() * 0.1),
            // A wheel's notches are smoothed out; a touchpad is already smooth.
            Input::Scroll(d, notch, m) => if { self.mods = m; notch } && !matches!(self.dialog, Some(Dialog::Picture(_))) { self.glide(d) } else { self.stop_gliding(); self.scroll(d) },
            Input::Text(t) => {
                if self.media_key(None, &t, Mods::default()) { return; }
                if self.focus.is_none() && self.screen == Screen::Chat && self.dialog.is_none() { self.focus(Some(Box_::Compose)); }
                if let Some(b) = self.focus { self.field(b).insert(&t); self.typed_in(b); }
            }
            Input::Paste(t) => if let Some(b) = self.focus { let at = self.field(b).start(); self.field(b).insert(&t); if b == Box_::Compose { self.pasted(&t, at); } self.typed_in(b); },
            Input::Key(key, m) => self.key(key, m),
            Input::Close => self.act(Act::Close),
        }
    }

    fn zoom_by(&mut self, d: f64) { self.zoom = if d == 0.0 { 1.0 } else { ((self.zoom + d) * 10.0).round() / 10.0 }.clamp(0.5, 3.0); self.chans.values_mut().for_each(|c| c.heights.clear()); self.forget_sizes(); self.save_prefs(); self.dirty = true; }
    fn scroll(&mut self, d: f64) {
        self.menu = None;
        self.x.res.open = false;
        match &self.dialog {
            Some(Dialog::Picture(_)) => { if self.view_fresh() { return; } let m = self.mouse; return self.view_zoom(if d > 0.0 { 1.2 } else { 1.0 / 1.2 }, m); }
            None if self.screen == Screen::Servers && self.set.is_none() && !self.x.old.is_empty() => { self.x.pop_scroll = (self.x.pop_scroll - d).max(0.0); self.dirty = true; return; }
            Some(Dialog::Plugin(_) | Dialog::Downloads | Dialog::List | Dialog::Share | Dialog::Gone) => { self.x.pop_scroll = (self.x.pop_scroll - d).max(0.0); self.dirty = true; return; }
            Some(Dialog::Profile(..) | Dialog::Server) => { self.x.card_scroll = (self.x.card_scroll - d).max(0.0); self.dirty = true; return; }
            Some(Dialog::Stickers) => { self.picker_scroll = (self.picker_scroll - d).max(0.0); self.dirty = true; return; }
            _ => {}
        }
        if self.screen == Screen::Chat && self.set.is_none() && self.dialog.is_none() && self.x.res.mode != results::Mode::None && self.mouse.0 > self.g.w - results::WIDE { return self.scroll_results(d); }
        if matches!(self.dialog, Some(Dialog::Manage)) { return self.manage_scroll(d); }
        if self.dialog.is_none() && self.screen == Screen::Chat && self.set.is_none() && self.x.side.1 > 0.0 && self.x.chan_spots.first().is_some_and(|s| (s.at.x..s.at.right() + 9.0).contains(&self.mouse.0)) { self.x.side.0 = (self.x.side.0 - d).clamp(0.0, self.x.side.1); self.dirty = true; return; }
        if matches!(self.dialog, Some(Dialog::Text)) { return self.text_scroll_by(d); }
        if matches!(self.dialog, Some(Dialog::Pdf)) { return self.pdf_scroll(d); }
        if self.dialog.is_none() && self.screen == Screen::Chat && self.set.is_none() && self.scroll_card(d) { return; }
        if let (Some(s), None) = (&mut self.set, &self.dialog) { s.scroll(d); if let Some(p) = &s.picking { let _ = p; s.picking = None; } self.dirty = true; return; }
        if matches!(self.dialog, Some(Dialog::Emoji(..))) { self.picker_scroll = (self.picker_scroll - d).max(0.0); self.dirty = true; return; } if self.screen == Screen::Chat && self.dialog.is_none() { if let Some(c) = self.chans.get_mut(&self.board) {
            // Past the end: a little give, less the further it goes.
            if (c.scroll == 0.0 && d < 0.0) || (c.scroll >= c.most && c.start && d > 0.0) { if self.client.b("elasticScroll") { let o = self.stretch.0; self.stretch = ((o + d * 0.18 * (1.0 - (o.abs() / 36.0).min(1.0))).clamp(-36.0, 36.0), Instant::now()); } }
            c.hold = None;
            c.scroll = (c.scroll + d).max(0.0); self.dirty = true; } }
    }

    fn typed_in(&mut self, b: Box_) {
        self.last_key = Instant::now();
        self.dirty = true;
        if b == Box_::Find { self.picker_scroll = 0.0; }
        self.settings_typed(b);
        if b == Box_::Search { return self.search_typed(); }
        if b == Box_::Compose {
            self.sent_edited();
            self.paste_check();
            let f = &self.boxes[&b];
            let names: Vec<String> = self.people.list.iter().flat_map(|p| [p.user.clone(), p.nick.clone()]).collect();
            let w = if self.client.b("spellcheck") { self.spell.check(&f.text, f.caret(), &names) } else { vec![] };
            self.field(b).wrong = w;
            self.suggest();
        }
        if b == Box_::Compose {
            let some = !self.field(b).text.trim().is_empty();
            if some { if self.typed.is_none() { self.send(Cmd::Typing(true)); } self.typed = Some(Instant::now()); } else if self.typed.take().is_some() { self.send(Cmd::Typing(false)); }
        }
    }

    fn key(&mut self, k: K, m: Mods) {
        self.mods = m;
        if k == K::Esc && self.x.drag.as_ref().is_some_and(|d| d.on) { self.x.drag = None; self.dirty = true; return; }
        if k == K::Esc && self.x.manage.esc() { self.dirty = true; return; }
        if self.menu.is_none() && matches!(self.dialog, Some(Dialog::Text)) && self.text_key(k, m) { return; }
        if self.menu.is_none() && matches!(self.dialog, Some(Dialog::Pdf)) && self.pdf_key(k, m) { return; }
        if self.stage_key(k) || self.media_key(Some(k), "", m) { return; }
        if self.menu.is_some() { self.menu = None; self.dirty = true; if k == K::Esc { return; } }
        if m.ctrl && m.shift { match k { K::Char('m' | 'M') => { self.call_do("mute"); return; } K::Char('d' | 'D') => { self.call_do("deafen"); return; } _ => {} } }
        if m.ctrl && k == K::Char('c') && self.focus.is_none_or(|b| !self.boxes[&b].selected()) { if let Some(t) = self.picked_text() { self.win.copy(&t); return; } }
        if self.dialog.is_none() && self.set.is_none() && self.screen == Screen::Chat {
            if m.ctrl && k == K::Char('f') { self.focus(Some(Box_::Search)); return self.search_typed(); }
            if self.search_key(k) || self.suggest_key(k, m) || self.sent_key(k, m) { return; }
        }
        if self.screen == Screen::Gate && self.dialog.is_none() { match k { K::Tab => return self.gate_tab(m.shift), K::Enter => return self.act(Act::GateGo), _ => {} } }
        if self.set.is_some() || matches!(self.dialog, Some(Dialog::Ask(_) | Dialog::Profile(..) | Dialog::Server | Dialog::List | Dialog::Gone | Dialog::Invite | Dialog::Custom | Dialog::Manage | Dialog::Token { .. })) { match k {
            K::Esc => { self.dirty = true; match &mut self.set { _ if self.dialog.is_some() => { if !matches!(self.dialog, Some(Dialog::Token { ok: false, .. })) { self.act(Act::CloseDialog); } } Some(s) if s.picking.is_some() => { s.picking = None; self.focus(None); } Some(s) if s.crop.is_some() => s.crop = None, _ => self.close_settings() } return; }
            K::Enter if matches!(self.dialog, Some(Dialog::Ask(_))) => return self.act(Act::AskGo),
            K::Enter if matches!(self.dialog, Some(Dialog::Custom)) => return self.act(Act::Do("custom-save", String::new())),
            K::Enter if self.x.nicking && matches!(self.dialog, Some(Dialog::Profile(..))) => return self.act(Act::Do("card-nick-save", String::new())),
            K::Enter if self.focus.is_some_and(|b| !self.boxes[&b].multi) => { self.focus(None); return; }
            K::Tab => {
                let ring: Vec<Box_> = self.hits.iter().filter_map(|h| if let Act::Focus(b) = h.act { Some(b) } else { None }).collect();
                let i = ring.iter().position(|b| Some(*b) == self.focus);
                if !ring.is_empty() { let n = ring.len(); let to = ring[match i { Some(i) => (i + if m.shift { n - 1 } else { 1 }) % n, None => 0 }]; self.focus(Some(to)); self.field(to).key(K::Char('a'), Mods { ctrl: true, ..Default::default() }); }
                return;
            }
            K::PageUp => return self.scroll(400.0),
            K::PageDown => return self.scroll(-400.0),
            _ => {}
        } }
        match k {
            K::Enter if matches!(self.dialog, Some(Dialog::Emoji(..))) => { if let Some(e) = self.first_emoji() { self.pick_emoji(e); self.dirty = true; } return; }
            K::Char('+' | '=') if m.ctrl => return self.zoom_by(0.1),
            K::Char('-') if m.ctrl => return self.zoom_by(-0.1),
            K::Char('0') if m.ctrl => return self.zoom_by(0.0),
            K::PageUp => return self.scroll(400.0),
            K::PageDown => return self.scroll(-400.0),
            K::Esc => {
                self.dirty = true;
                if self.dialog.take().is_some() { self.error.clear(); if self.screen == Screen::Chat { self.focus(Some(Box_::Compose)); } }
                else if self.editing.is_some() { self.act(Act::EditCancel); }
                else if self.reply.take().is_none() { if self.x.res.mode != results::Mode::None { self.close_results(); } else { let b = self.board.clone(); self.to_present(&b); } }
                return;
            }
            K::Enter if !m.shift && !matches!(self.focus, Some(Box_::S(_))) => match self.focus {
                _ if matches!(self.dialog, Some(Dialog::Add)) => return self.act(Act::AddGo),
                _ if matches!(self.dialog, Some(Dialog::Forget(_))) => { let Some(Dialog::Forget(i)) = self.dialog else { return }; if let Some(s) = self.servers.get(i) { let d = s.domain.clone(); self.act(Act::ForgetYes(d)); } return; }
                _ if matches!(self.dialog, Some(Dialog::Delete(_))) => { let Some(Dialog::Delete(id)) = &self.dialog else { return }; let id = id.clone(); return self.act(Act::DeleteYes(id)); }
                Some(Box_::Compose) => return self.act(Act::Send),
                Some(Box_::Edit) => return self.act(Act::EditSave),
                _ => return,
            },
            K::Tab => {
                let ring: &[Box_] = if matches!(self.dialog, Some(Dialog::Add)) { &[Box_::Addr, Box_::Key] } else { return };
                let i = ring.iter().position(|b| Some(*b) == self.focus).unwrap_or(0);
                return self.focus(Some(ring[(i + if m.shift { ring.len() - 1 } else { 1 }) % ring.len()]));
            }
            _ => {}
        }
        let Some(b) = self.focus else { return };
        match self.field(b).key(k, m) {
            Did::Nothing => {}
            Did::Moved => { self.last_key = Instant::now(); self.dirty = true; match b { Box_::Search => self.search_typed(), Box_::Compose => self.suggest(), _ => {} } }
            Did::Changed => self.typed_in(b),
            Did::Copy(t) => self.win.copy(&t),
            Did::Cut(t) => { self.win.copy(&t); self.typed_in(b); }
            Did::Paste => self.win.ask_paste(),
        }
    }

    fn msg(&self, id: &str) -> Option<&Msg> { self.chans.get(&self.board)?.msgs.iter().find(|m| m.id == id) }

    fn act(&mut self, a: Act) {
        self.dirty = true;
        match a {
            Act::None | Act::Row(_) | Act::Server(_) => {}
            Act::Menu(a) => self.chosen(*a),
            Act::CloseMenu => self.menu = None,
            Act::Slide(w, a) => { self.slid(w, &a, true); self.sliding = Some((w, a)); }
            Act::Settings(p) => self.open_settings(p),
            Act::CloseSettings => self.close_settings(),
            Act::AskGo => self.ask_go(),
            Act::Profile(_) | Act::Member(_) | Act::Voice(_) | Act::Status => {
                let m = self.mouse;
                let at = self.hits.iter().rev().find(|h| h.at.has(m) && h.act == a).map_or(r(m.0, m.1, 1.0, 1.0), |h| h.at);
                let place = match &a { Act::Member(_) => profile::Place::Left, Act::Status => profile::Place::Above, _ => profile::Place::Right };
                let u = match a { Act::Profile(u) | Act::Member(u) | Act::Voice(u) => u, _ => self.me.clone() };
                self.show_card(u, at, place);
            }
            Act::Suggest(i) => { self.accept(Some(i)); }
            Act::Plugin(id) => { let open = matches!(&self.dialog, Some(Dialog::Plugin(p)) if *p == id); if open { self.act(Act::CloseDialog); } else { self.x.pop_scroll = 0.0; self.dialog = Some(Dialog::Plugin(id)); self.focus(None); } }
            Act::Call(b) => self.call_click(b),
            Act::Do(what, arg) => if !(self.call_do(what) || self.camera_do(what, &arg) || self.share_do(what, &arg) || self.media_do(what, &arg) || self.stage_do(what, &arg) || self.list_do(what, &arg) || self.menu_do(what, &arg) || self.gate_do(what, &arg) || self.old_do(what, &arg) || self.manage_do(what, &arg) || self.text_do(what, &arg) || self.pdf_do(what, &arg) || self.everyday_do(what, &arg) || self.results_do(what, &arg) || self.plugin_do(what, &arg) || self.popup_do(what, &arg) || self.card_do(what, &arg) || self.chat_do(what, &arg)) { self.settings_do(what, &arg); },
            Act::Focus(b) => { self.focus(Some(b)); let m = self.mouse; self.field(b).click(m, false); self.held = Some(b); }
            // Twice quickly fills the screen, or stops; once and moving drags. (Not
            // until it moves: the system takes the mouse from then on, and
            // the second click would never get here.)
            Act::Drag => {
                let m = self.mouse;
                if self.x.title.take().is_some_and(|(t, p)| t.elapsed() < Duration::from_millis(500) && (p.0 - m.0).abs() + (p.1 - m.1).abs() < 6.0) { self.win.toggle_max(); } else { self.x.title = Some((Instant::now(), m)); self.x.titled = true; }
            }
            Act::Edge(d) => self.win.drag(d),
            Act::Min => self.win.minimise(),
            Act::Max => self.win.toggle_max(),
            Act::Close => { // say goodbye first, so the server doesn't wait for us
                self.send(Cmd::Disconnect);
                std::thread::sleep(Duration::from_millis(if self.screen == Screen::Chat { 120 } else { 0 }));
                std::process::exit(0)
            }
            Act::Pick(s) => { self.picked = s; self.error.clear(); self.focus(Some(Box_::Pass)); }
            Act::Gate(g) => self.show_gate(g),
            Act::GateGo => self.gate_go(),
            Act::LogOut => { self.dialog = None; self.send(Cmd::LogOut); }
            Act::AddServer => { self.dialog = Some(Dialog::Add); self.error.clear(); self.focus(Some(Box_::Addr)); }
            Act::AddGo => { let d = self.field(Box_::Addr).text.trim().to_string(); let key = self.field(Box_::Key).text.trim().to_string(); if d.is_empty() { self.error = "Enter the server's address, or an invite link".into(); } else if self.joining.is_empty() { self.send(Cmd::Connect { domain: d, key }); } }
            Act::Join(i) => if let Some(s) = self.servers.get(i).filter(|s| self.joining.is_empty() && (s.domain != self.domain || self.screen != Screen::Chat)) { self.joining = s.domain.clone(); self.send(Cmd::Connect { domain: s.domain.clone(), key: s.key.clone() }); },
            Act::Forget(i) => self.dialog = Some(Dialog::Forget(i)),
            Act::ForgetYes(d) => { self.dialog = None; self.view_forget(&d); self.send(Cmd::RemoveServer(d)); }
            Act::CloseDialog if self.x.manage.open && matches!(self.dialog, Some(Dialog::Manage)) => { self.manage_do("ss-close", ""); }
            Act::CloseDialog if self.x.manage.open && matches!(self.dialog, Some(Dialog::Ask(_))) => { self.error.clear(); self.focus(None); self.dialog = Some(Dialog::Manage); }
            Act::CloseDialog if matches!(&self.dialog, Some(Dialog::Ask(q)) if q.what.starts_with("list-")) => { self.error.clear(); self.dialog = Some(Dialog::List); }
            Act::CloseDialog => { if matches!(self.dialog, Some(Dialog::Token { ok: false, .. })) { return; } self.dialog = None; self.error.clear(); self.focus(None); if self.screen == Screen::Chat && self.set.is_none() { self.focus(Some(Box_::Compose)); } }
            Act::ServerList => self.send(Cmd::Disconnect),
            Act::Open(b) => if b != self.board { self.open(b) },
            Act::Fold(n) => if !self.folded.remove(&n) { self.folded.insert(n); },
            Act::Members => { if self.x.res.mode != results::Mode::None { self.close_results(); self.members = true; } else { self.members = !self.members; } self.save_prefs(); }
            Act::SetStatus(s) => { self.status = s; self.send(Cmd::Presence(s.into())); }
            Act::Link(u) if u.strip_prefix(&crate::net::normalise(&self.domain)).is_some_and(|r| r.starts_with("/channels/")) && self.screen == Screen::Chat => {
                // A message here: go to it.
                let v: Vec<&str> = u.trim_end_matches('/').rsplit('/').take(2).collect();
                let (id, b) = (v[0].to_string(), v[1].to_string());
                self.jump(&b, &id);
            }
            Act::Link(u) if session::invite(&u).is_some() => {
                let host = session::invite(&u).unwrap().base.split("://").nth(1).unwrap_or("").to_string();
                if self.screen == Screen::Chat && crate::net::host_port(&host) == crate::net::host_port(&self.domain) { return self.toast("That’s an invite to this server — you’re already here."); }
                self.ask(menu::Ask { what: "join-invite", arg: u.into(), title: format!("Join {host}?"), text: "You’ve been sent an invite to a Chriscord server. Joining adds it to your server list.".into(), go: "Join Server", ..Default::default() }, &[]);
            }
            Act::Link(u) => if u.starts_with("https://") || u.starts_with("http://") { if let Err(e) = util::open_outside(&u) { self.toast(format!("Couldn't open the link: {e}")); } },
            Act::Reply(id) => { if let Some(m) = self.msg(&id) { let u = m.user.clone(); self.reply = Some((id, u)); } self.focus(Some(Box_::Compose)); }
            Act::NoReply => self.reply = None,
            Act::Copy(id) => if let Some(t) = self.msg(&id).map(|m| self.plain(&m.text)) { self.win.copy(&t); self.toast("Copied"); },
            Act::Edit(id) => if let Some(t) = self.msg(&id).map(|m| self.plain(&m.text)) { self.field(Box_::Edit).set(&t); self.editing = Some(id); self.focus(Some(Box_::Edit)); },
            Act::EditCancel => { self.editing = None; self.focus(Some(Box_::Compose)); }
            Act::EditSave => if let Some(id) = self.editing.take() {
                let text = self.field(Box_::Edit).take().trim().to_string();
                let text = self.tokens(&text);
                let (old, files) = self.msg(&id).map(|m| (m.text.clone(), !m.atts.is_empty())).unwrap_or_default();
                if text.is_empty() && !files { self.dialog = Some(Dialog::Delete(id)); } else if text != old { self.send(Cmd::Edit { id, board: self.board.clone(), text }); }
                self.focus(Some(Box_::Compose));
            },
            Act::Delete(id) => self.dialog = Some(Dialog::Delete(id)),
            Act::DeleteYes(id) => { self.dialog = None; self.send(Cmd::Delete(id)); self.focus(Some(Box_::Compose)); }
            Act::React(id, emoji) => { let on = self.msg(&id).and_then(|m| m.reactions.iter().find(|r| r.0 == emoji)).is_none_or(|r| !r.2.contains(&self.me)); self.send(Cmd::React { id, emoji, on }); }
            Act::Picture(k) => self.view(&k),
            Act::Save(id, i) => if let Some(meta) = self.msg(&id).and_then(|m| m.atts.get(i)).cloned() { self.download(meta); },
            Act::Goto(id) => self.go_to(&id),
            Act::Bottom => { let b = self.board.clone(); self.to_present(&b); }
            Act::Send => if self.files_up.is_empty() && self.send_command() {} else { self.x.sug = Default::default(); self.send_box() },
            Act::Attach => if !self.picking {
                self.picking = true;
                let post = self.post.clone();
                std::thread::spawn(move || post(Note::Picked(pick::ask(pick::What::Files, "", ""))));
            },
            Act::DropFile(id) => self.files_up.retain(|f| f.id() != id),
            Act::RetryFile(id) => self.retry(id),
            Act::Spoil(id) => self.spoil(id),
            Act::DropWaiting(tag) => self.sent(tag),
            Act::RetryWaiting(tag) => self.retry_waiting(tag),
            Act::Emoji(to) => self.open_picker(to),
            Act::PickEmoji(k) => self.pick_emoji(k),
            Act::PickerTo(y) => { self.field(Box_::Find).take(); self.picker_scroll = y as f64; }
            Act::Soon(what) => self.toast(format!("{what} isn't in the Rust client yet")),
        }
    }
}

impl App {
    fn chat_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "reveal" => self.reveal(arg),
            "reactions" => { if !self.x.all_reactions.remove(arg) { self.x.all_reactions.insert(arg.into()); } if let Some(c) = self.chans.get_mut(&self.board) { c.heights.remove(arg); } }
            "hush-mentions" => {
                let (on, host) = (!self.hushed(), crate::net::host_port(&self.domain));
                let a = self.prefs.at("mentions_muted");
                if on { a.set(&host, true); } else { a.remove(&host); }
                self.save_prefs();
                self.toast(if on { "@mention sounds muted on this server" } else { "@mention sounds back on for this server" });
            }
            _ => return false,
        }
        true
    }
    /// The account's been synced with chriscord.app: what that changed here.
    fn synced(&mut self, r: Result<crate::cloud::Took, String>) {
        let Ok(t) = r else { return };
        if t.settings { self.client = crate::prefs::client(&self.slug); self.dress(); }
        if t.pfp { let me = self.me.clone(); self.pics.remove(&me); let s = self.slug.clone(); self.pics.remove(&s); }
        if t.profile { let me = self.me.clone(); self.profiles.remove(&me); }
        if t.name && self.screen == Screen::Servers { self.me = crate::account::meta(&self.slug).s("username"); }
    }
}

fn lighten(c: Col) -> Col { let f = |s: u32| (((c >> s & 255) as f64 * 1.15) as u32).min(255) << s; f(24) | f(16) | f(8) | c & 255 }
