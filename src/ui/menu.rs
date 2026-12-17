//! Right-click menus (the Go client's, item for item, where this client can
//! do what they offer) and the small questions some of them ask.

use super::theme::line as line_;
use super::*;
use crate::jobj;

/// What your roles on a server let you do.
pub mod perm {
    pub const SEND: i64 = 1; pub const REACT: i64 = 4; pub const MANAGE: i64 = 8; pub const KICK: i64 = 32; pub const BAN: i64 = 64; pub const PIN: i64 = 128; pub const ADMIN: i64 = 256; pub const EMOJI: i64 = 512;
    pub const NICK: i64 = 1 << 14; pub const MANAGE_NICKS: i64 = 1 << 15; pub const MUTE: i64 = 1 << 19; pub const DEAFEN: i64 = 1 << 20; pub const MOVE: i64 = 1 << 21; pub const SERVER: i64 = 1 << 26; pub const CHANNELS: i64 = 1 << 22; pub const CONNECT: i64 = 1 << 4; pub const VIDEO: i64 = 1 << 18; pub const INVITE: i64 = 1 << 13;
    pub const ALL: i64 = (1 << 27) - 1;
    /// Before the server has said.
    pub const USUAL: i64 = 1 | 2 | 4 | 16 | 128 | 1 << 11 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 16 | 1 << 17 | 1 << 18 | 1 << 23;
    /// What servers from before these existed (versions 1 and 2) leave free.
    pub const FREE1: i64 = 1 << 11 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 16 | 1 << 17 | 1 << 18 | 1 << 23;
    pub const FREE2: i64 = 1 << 23;
}

#[derive(Default)]
pub struct Roles { pub mine: i64, pub version: i64, pub roles: HashMap<String, i64>, /** What each may do. */ pub powers: HashMap<String, i64>, pub members: Json }

#[derive(Clone, PartialEq)]
enum Kind { Item, Line, Head, /** How loud someone is to you, 0–200. */ Volume(String, i64), /** The connection's panel (conn.rs), all there is in its menu. */ Conn }
#[derive(Clone)]
pub struct Item { label: String, icon: &'static str, act: Act, kind: Kind, danger: bool, off: bool, check: Option<bool>, bold: bool }
pub struct Menu { items: Vec<Item>, at: (f64, f64) }
impl Menu { pub fn conn(&self) -> bool { self.items.first().is_some_and(|i| i.kind == Kind::Conn) } }
pub fn conn() -> Item { Item { kind: Kind::Conn, ..it("", "", Act::None) } }

pub fn it(label: impl Into<String>, icon: &'static str, act: Act) -> Item { Item { label: label.into(), icon, act, kind: Kind::Item, danger: false, off: false, check: None, bold: false } }
pub fn line() -> Item { Item { kind: Kind::Line, ..it("", "", Act::None) } }
pub fn head(t: impl Into<String>) -> Item { Item { kind: Kind::Head, ..it(t, "", Act::None) } }
impl Item {
    fn danger(self) -> Item { Item { danger: true, ..self } }
    pub fn off(self, off: bool) -> Item { Item { off, ..self } }
    pub fn check(self, on: bool) -> Item { Item { check: Some(on), ..self } }
}
pub fn say(what: &'static str, arg: impl Into<String>) -> Act { Act::Do(what, arg.into()) }

/// A question with boxes to fill in.
#[derive(Default)]
pub struct Ask {
    pub what: &'static str, pub arg: Json, pub title: String, pub text: String,
    /// The box, its label, its hint.
    pub boxes: Vec<(Box_, &'static str, String)>,
    pub voice: Option<bool>, pub private: Option<bool>, pub roles: Vec<(String, String, bool)>, /** Your own roles, to start a private one with. */ pub mine: Vec<String>,
    pub go: &'static str, pub danger: bool, pub busy: bool,
}
const A: [Box_; 3] = [Box_::S("ask1"), Box_::S("ask2"), Box_::S("ask3")];

const TEXTY: &[&str] = &["txt", "md", "log", "json", "toml", "yaml", "yml", "ini", "cfg", "conf", "csv", "xml", "html", "css", "js", "ts", "rs", "go", "py", "c", "h", "cpp", "hpp", "java", "kt", "sh", "bat", "ps1", "lua", "sql", "diff", "patch", "svg", "srt"];
fn texty(a: &Att) -> bool { a.size < 1 << 20 && (a.mime.starts_with("text/") || a.name.rsplit_once('.').is_some_and(|x| TEXTY.contains(&x.1.to_lowercase().as_str()))) }

/// How many columns a list of roles takes, and how many rows.
fn role_rows(n: usize) -> (usize, usize) { let c = match n { 0..=8 => 1, 9..=24 => 2, _ => 3 }; (c, n.div_ceil(c).max(1)) }

impl App {
    pub fn can(&self, p: i64) -> bool { self.roles.mine & p == p }
    /// Whether someone's roles let them do any of these.
    pub fn user_can(&self, u: &str, p: i64) -> bool { u == self.people.owner || self.roles.members.get(u).arr().iter().filter_map(|r| self.roles.powers.get(r.str())).any(|x| x & (p | perm::ADMIN) != 0) }
    fn top_role(&self, u: &str) -> i64 { self.roles.members.get(u).arr().iter().filter_map(|r| self.roles.roles.get(r.str())).copied().max().unwrap_or(-1) }
    fn outranks(&self, u: &str) -> bool { u != self.me && u != self.people.owner && self.top_role(&self.me) > self.top_role(u) }
    pub fn got_roles(&mut self, j: &Json) {
        let v = j.i("permissions_version");
        let mine = if j.get("my_permissions").is_null() { perm::USUAL } else { j.i("my_permissions") } | if v < 2 { perm::FREE1 } else if v < 3 { perm::FREE2 } else { 0 };
        self.roles = Roles { version: v, mine: if mine & perm::ADMIN != 0 { perm::ALL } else { mine }, roles: j.get("roles").arr().iter().map(|r| (r.s("id"), r.i("position"))).collect(), powers: j.get("roles").arr().iter().map(|r| (r.s("id"), r.i("permissions"))).collect(), members: j.get("members").clone() };
    }
    pub fn api(&self, what: &'static str, note: impl Into<String>, method: &'static str, path: String, body: Option<Json>) { self.send(Cmd::Api { what, note: note.into(), method, path, body }); }

    // ── What's under the mouse ───────────────────────────────────────────────

    pub fn context(&mut self) {
        let m = self.mouse;
        let over: Vec<Act> = self.hits.iter().rev().filter(|h| h.at.has(m)).map(|h| h.act.clone()).collect();
        let spot = self.link_at(m);
        let link = match &spot { Some(Act::Link(u)) => Some(u.clone()), _ => None };
        self.menu = None;
        self.dirty = true;
        if let Some(Act::Profile(u)) = spot { let v = self.member_menu(&u); return self.show_menu(v, m); }
        let items = over.iter().find_map(|a| match a {
            Act::Focus(b) => Some(self.box_menu(*b)),
            Act::Do(w, _) if w.starts_with("share") => Some(self.share_menu()),
            Act::Do(w, id) if w.starts_with("tile") => Some(self.stage_menu(Some(&if matches!(*w, "tile-watch" | "tile-unwatch" | "tile-hush") { format!(">{id}") } else { id.clone() }))),
            Act::Do(w, _) if w.starts_with("stage") => Some(self.stage_menu(None)),
            Act::Voice(u) => if *u == self.me { self.toast("Your own volume is under Settings › Voice & Video › Input Volume"); Some(vec![]) } else { Some(self.voice_menu(u)) },
            Act::Member(u) => Some(self.member_menu(u)),
            Act::Fold(r) if self.roles.version >= 5 && self.can(perm::CHANNELS) => { let id = self.rooms.iter().find(|x| x.name == *r)?.id.clone(); Some(vec![it("Create Channel", "add", say("manage", format!("new-board {id}"))), it("Edit Category", "edit", say("manage", format!("edit-room {id}"))), it("Create Category", "add", say("manage", "new-room")), line(), it("Delete Category", "delete", say("manage", format!("drop-room {id}"))).danger()]) }
            Act::Open(b) | Act::Call(b) if self.roles.version >= 5 && self.can(perm::CHANNELS) => { let room = self.rooms.iter().find(|r| r.boards.iter().any(|x| x.id == *b))?.id.clone(); Some(vec![it("Edit Channel", "edit", say("manage", format!("edit-board {b}"))), it("Create Channel", "add", say("manage", format!("new-board {room}"))), line(), it("Delete Channel", "delete", say("manage", format!("drop-board {b}"))).danger()]) }
            Act::Join(i) | Act::Server(i) => Some(self.server_menu(*i)),
            Act::PickEmoji(k) => { let id = k.strip_prefix("c:").filter(|_| self.can(perm::EMOJI))?; let n = self.emoji.iter().find(|e| e.id == id)?.name.clone(); Some(vec![it("Rename", "edit", say("emoji-rename", id)), it("Hide from picker", "visibility_off", say("emoji-hide", id)), line(), it(format!("Delete :{n}:"), "delete", say("emoji-drop", id)).danger()]) }
            Act::Row(id) => Some(self.message_menu(id, &over, link.clone())),
            Act::CloseDialog | Act::None => Some(vec![]), // a dialog's own background
            _ => None,
        }).unwrap_or_default();
        self.show_menu(items, m);
    }

    pub fn show_menu(&mut self, items: Vec<Item>, at: (f64, f64)) {
        // Lines left at the ends, or two together, by items that don't apply.
        let mut out: Vec<Item> = vec![];
        for i in items { if i.kind != Kind::Line || out.last().is_some_and(|l| l.kind != Kind::Line) { out.push(i); } }
        if out.last().is_some_and(|l| l.kind == Kind::Line) { out.pop(); }
        if !out.is_empty() { self.menu = Some(Menu { items: out, at }); }
    }

    fn box_menu(&mut self, b: Box_) -> Vec<Item> {
        self.focus(Some(b));
        let mut v = vec![];
        if b == Box_::Compose && self.client.b("spellcheck") {
            let m = self.mouse;
            let f = self.field(b);
            let i = f.at(m);
            if let Some(r) = f.wrong.iter().find(|r| r.contains(&i) || r.end == i).cloned() {
                let w = f.text[r].to_string();
                let s = self.spell.suggest(&w);
                if s.is_empty() { v.push(it("No suggestions", "", Act::None).off(true)); }
                v.extend(s.into_iter().map(|x| Item { bold: true, ..it(x.clone(), "", say("respell", format!("{w}\0{x}"))) }));
                v.extend([it("Add to Dictionary", "add", say("learn", w)), line()]);
            }
        }
        let f = &self.boxes[&b];
        let (sel, empty, secret) = (f.selected(), f.text.is_empty(), f.secret);
        v.extend([it("Cut", "content_cut", say("edit", "x")).off(!sel || secret), it("Copy", "content_copy", say("edit", "c")).off(!sel || secret), it("Paste", "content_paste", say("edit", "v")), line(), it("Select All", "select_all", say("edit", "a")).off(empty)]);
        v
    }

    pub fn message_menu(&mut self, id: &str, over: &[Act], link: Option<String>) -> Vec<Item> {
        let Some(m) = self.msg(id).cloned() else { return vec![] };
        if m.system() { return vec![]; }
        let own = m.user == self.me;
        let (mut v, mut on_file) = (vec![], false);
        for a in over { match a {
            Act::Save(_, i) => if let Some(f) = m.atts.get(*i) {
                on_file = true;
                if texty(f) || App::shows_text(f) { v.extend([it("Copy File Contents", "content_copy", say("file-copy", format!("{id}#{i}"))), it("View Whole File", "open_in_full", say("tf-view", format!("{id}#{i}")))]); }
                if pdfview::is_pdf(f) { v.push(it("Open", "open_in_full", say("pdf-view", format!("{id}#{i}")))); }
                v.extend([it("Copy File Name", "description", say("copy", f.name.clone())), it("Save File", "download", a.clone()), line()]);
            },
            Act::Picture(k) => if let Some(i) = k.rsplit_once('#').and_then(|x| x.1.parse().ok()) {
                on_file = true;
                v.extend([it("Open Image", "zoom_in", a.clone()), it("Copy Image", "content_copy", say("image-copy", k.clone())), it("Save Image", "download", Act::Save(id.into(), i)), line()]);
            },
            _ => {}
        } }
        if let Some(u) = link { v.extend([it("Open Link", "open_in_new", Act::Link(u.clone())), it("Copy Link", "link", say("copy", u)), line()]); }
        if self.can(perm::SEND) { v.push(it("Reply", "reply", Act::Reply(id.into()))); }
        if self.can(perm::REACT) { v.push(it("Add Reaction", "add_reaction", Act::Emoji(Some(id.into())))); }
        if !m.text.is_empty() && m.state != State::Locked { v.push(it("Copy Text", "content_copy", Act::Copy(id.into()))); }
        v.push(it("Copy Message Link", "link", say("copy", format!("{}/channels/{}/{id}", crate::net::normalise(&self.domain), m.board))));
        if self.can(perm::PIN) || self.can(perm::MANAGE) { v.push(if m.pinned { it("Unpin Message", "keep_off", say("unpin", id)) } else { it("Pin Message", "keep", say("pin", id)) }); }
        if own && m.kind.is_empty() && m.state != State::Locked { v.push(it("Edit Message", "edit", Act::Edit(id.into()))); }
        let have = m.atts.iter().filter(|a| !a.missing).count();
        if !on_file { v.extend(m.atts.iter().enumerate().filter(|a| !a.1.missing).map(|(i, a)| it(format!("Download {}", a.name), "download", Act::Save(id.into(), i)))); if have >= 2 { v.push(it("Download All as .zip", "folder_zip", say("zip", id))); } }
        if own || self.can(perm::MANAGE) { v.extend([line(), it("Delete Message", "delete", Act::Delete(id.into())).danger()]); }
        v
    }

    fn member_menu(&self, u: &str) -> Vec<Item> {
        let (me, owner) = (u == self.me, u == self.people.owner);
        let mut v = vec![it("View Profile", "person", Act::Profile(u.into()))];
        if if me { self.can(perm::NICK) } else { self.roles.version >= 2 && self.can(perm::MANAGE_NICKS) && self.outranks(u) } { v.push(it("Change Nickname", "edit", say("nick", u))); }
        if !me && !owner {
            v.push(line());
            if self.can(perm::KICK) { v.push(it(format!("Kick {u}"), "person_remove", say("kick", u)).danger()); }
            if self.can(perm::BAN) { v.push(it(format!("Ban {u}"), "block", say("ban", u)).danger()); }
        }
        v
    }

    fn voice_menu(&self, u: &str) -> Vec<Item> {
        let a = self.prefs.get("people").get(u);
        let loud = if a.get("volume").is_null() { 100 } else { a.i("volume") };
        let mut v = vec![head(self.display(u)), it("View Profile", "person", Act::Profile(u.into()))];
        if u != self.me { v.extend([it("Mute", "", say("hush", u)).check(a.b("muted")), head("User volume"), Item { kind: Kind::Volume(u.into(), loud), ..it("", "", Act::None) }, it("Reset to 100%", "", say("loud", format!("{u}\0{}", 100)))]); }
        let here = self.voice.iter().find(|b| b.1.iter().any(|x| x == u)).map(|b| b.0.clone());
        if let (Some(here), true) = (here, self.roles.version >= 2 && self.outranks(u)) {
            v.push(line());
            if self.can(perm::MUTE) { v.extend([it("Server Mute", "mic", say("server-mute", format!("{u}\0on"))), it("Lift Server Mute", "", say("server-mute", format!("{u}\0")))]); }
            if self.can(perm::DEAFEN) { v.extend([it("Server Deafen", "headphones", say("server-deafen", format!("{u}\0on"))), it("Lift Server Deafen", "", say("server-deafen", format!("{u}\0")))]); }
            if self.can(perm::MOVE) {
                let to: Vec<_> = self.rooms.iter().filter(|r| r.voice).flat_map(|r| &r.boards).filter(|b| b.id != here).map(|b| it(b.name.clone(), "volume_up", say("move", format!("{u}\0{}", b.id)))).collect();
                if !to.is_empty() { v.push(head("Move to")); v.extend(to); }
                v.push(it("Disconnect", "logout", say("move", format!("{u}\0"))).danger());
            }
        }
        v
    }

    pub fn is_auto(&self, domain: &str) -> bool { let a = self.prefs.get("auto_join").get(&self.slug).str(); !a.is_empty() && crate::net::host_port(a) == crate::net::host_port(domain) }
    fn server_menu(&self, i: usize) -> Vec<Item> {
        let Some(s) = self.servers.get(i) else { return vec![] };
        let here = s.domain == self.domain && self.screen == Screen::Chat;
        let mut v = vec![head(s.name.clone())];
        if !here { v.push(it("Open", "arrow_forward", Act::Join(i))); }
        v.extend([it("Auto-join", "", say("auto-join", s.domain.clone())).check(self.is_auto(&s.domain)), it("Edit", "edit", say("edit-server", s.domain.clone())), it("Copy Address", "content_copy", say("copy", s.domain.clone())), line(), it("Remove Server", "close", Act::Forget(i)).danger()]);
        v
    }

    // ── Drawing ──────────────────────────────────────────────────────────────

    pub fn paint_menu(&mut self, a: Rect) {
        let Some(m) = self.menu.take() else { return };
        self.hits.clear();
        self.links.clear();
        self.hit(a, Act::CloseMenu, Cursor::Arrow, "");
        if m.conn() {
            let (w, h) = self.conn_size();
            let b = r(m.at.0, (m.at.1 - h).max(a.y + 6.0).floor(), w, h);
            self.shadow(b, 10.0);
            self.g.round(b, 10.0, bg2());
            self.g.border(b, 10.0, 1.0, line_());
            self.hit(b, Act::None, Cursor::Arrow, "");
            self.conn_panel(b);
            self.menu = Some(m);
            return;
        }
        let s = st(13.76, 400);
        let w = m.items.iter().map(|i| match i.kind { Kind::Volume(..) => 200.0, _ => self.g.layout(&i.label, s, &[]).w + 16.0 + if i.icon.is_empty() && i.check.is_none() { 0.0 } else { 27.0 } }).fold(174.0, f64::max).min(266.0).ceil();
        let tall = |i: &Item| match i.kind { Kind::Line => 9.0, Kind::Head => 23.0, Kind::Conn => 0.0, Kind::Volume(..) => 26.0, Kind::Item => 31.0 };
        let h = m.items.iter().map(tall).sum::<f64>() + 14.0;
        let flip = |p: f64, size: f64, lo: f64, hi: f64| if p + size > hi - 6.0 { (p - size).max(lo + 6.0) } else { p.max(lo + 6.0) };
        let b = r(flip(m.at.0, w + 14.0, a.x, a.right()).floor(), flip(m.at.1, h, a.y, a.bottom()).floor(), w + 14.0, h);
        self.shadow(b, 8.0);
        self.g.round(b, 8.0, bg2());
        self.g.border(b, 8.0, 1.0, line_());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let mut y = b.y + 7.0;
        for i in &m.items {
            let q = r(b.x + 7.0, y, w, tall(i));
            y += q.h;
            match &i.kind {
                Kind::Conn => {}
                Kind::Line => self.g.rect(r(q.x + 6.0, q.y + 4.0, q.w - 12.0, 1.0), line_()),
                Kind::Head => { self.g.textc(&i.label.to_uppercase(), q.x + 8.0, q.y + 13.5, st(10.88, 700).spacing(0.44).max(q.w - 16.0), muted()); }
                Kind::Volume(u, v) => {
                    let t = r(q.x + 8.0, q.y + 4.0, q.w - 64.0, 18.0);
                    self.track(t, *v as f64 / 200.0);
                    self.hit(t.grow(4.0), Act::Slide("menu-volume", u.clone()), Cursor::Hand, "");
                    self.slides.insert("menu-volume", (t, 0.0, 200.0));
                    self.g.textc(&format!("{v}%"), q.right() - 44.0, q.mid().1, st(13.12, 400), ink());
                }
                Kind::Item => {
                    let hot = !i.off && self.hot(q);
                    if hot { self.g.round(q, 4.0, if i.danger { RED } else { accent() }); }
                    let c = if hot { WHITE } else if i.danger { RED } else { ink() };
                    let c = if i.off { fade(c, 0.4) } else { c };
                    self.g.textc(&i.label, q.x + 8.0, q.mid().1, st(13.76, if i.bold { 700 } else { 400 }).max(q.w - if i.icon.is_empty() && i.check.is_none() { 16.0 } else { 43.0 }), c);
                    if let Some(on) = i.check {
                        let x = r(q.right() - 24.0, q.y + 7.5, 16.0, 16.0);
                        if on { self.g.round(x, 4.0, if hot { WHITE } else { accent() }); self.g.icon("check", x.x + 1.5, x.y + 1.5, 13.0, if hot { accent() } else { WHITE }); } else { self.g.border(x, 4.0, 1.5, if hot { WHITE } else { muted() }); }
                    } else if !i.icon.is_empty() { self.g.icon(i.icon, q.right() - 25.0, q.y + 7.0, 17.0, c); }
                    if !i.off { self.hit(q, Act::Menu(Box::new(i.act.clone())), Cursor::Hand, ""); }
                }
            }
        }
        self.menu = Some(m);
    }
    pub fn shadow(&self, b: Rect, q: f64) { for i in 1..9 { self.g.round(r(b.x, b.y + 4.0, b.w, b.h).grow(i as f64 * 2.0), q + i as f64 * 2.0, 0x0000000a); } }

    /// Runs what was chosen. Ticks stay open, to see them change.
    pub fn chosen(&mut self, act: Act) {
        let stays = self.menu.as_ref().is_some_and(|m| m.items.iter().any(|i| i.check.is_some() && i.act == act));
        if stays { for i in &mut self.menu.as_mut().unwrap().items { if i.act == act { i.check = i.check.map(|c| !c); } } } else { self.menu = None; }
        if let Act::Do("loud", _) = &act { self.menu = None; }
        self.act(act);
    }
    pub fn set_menu_volume(&mut self, to: i64) { if let Some(m) = &mut self.menu { for i in &mut m.items { if let Kind::Volume(_, v) = &mut i.kind { *v = to; } } } }

    // ── Asking ───────────────────────────────────────────────────────────────

    pub fn ask(&mut self, q: Ask, with: &[&str]) {
        for (i, (b, _, _)) in q.boxes.iter().enumerate() { self.need(*b, false, false); self.field(*b).set(with.get(i).unwrap_or(&"")); self.field(*b).key(K::Char('a'), Mods { ctrl: true, ..Default::default() }); }
        self.focus(q.boxes.first().map(|b| b.0));
        self.error.clear();
        self.dialog = Some(Dialog::Ask(Box::new(q)));
    }

    /// A question a menu leads to. True if it was one.
    pub fn menu_do(&mut self, what: &'static str, arg: &str) -> bool {
        let (one, two) = arg.split_once('\0').unwrap_or((arg, ""));
        let (one, two) = (one.to_string(), two.to_string());
        let path = |p: &str, x: &str, end: &str| format!("/api/{p}/{}{end}", crate::util::pct(x));
        match what {
            "more" => { let v = self.message_menu(arg, &[], None); let m = self.mouse; self.show_menu(v, m); }
            "copy" => { self.win.copy(arg); self.toast("Copied"); }
            "edit" => { if let Some(b) = self.focus { let k = arg.chars().next().unwrap_or('a'); self.key(K::Char(k), Mods { ctrl: true, ..Default::default() }); self.focus(Some(b)); } }
            "respell" => {
                let at = self.mouse;
                let f = self.field(Box_::Compose);
                let i = f.wrong.iter().position(|r| f.text.get(r.clone()) == Some(one.as_str()));
                let _ = at;
                if let Some(i) = i { let r = f.wrong.remove(i); f.replace(r, &two); }
                self.typed_in(Box_::Compose);
            }
            "learn" => { let mut v = self.client.get("spellWords").arr().to_vec(); v.push(one.as_str().into()); self.client.set("spellWords", Json::Arr(v)); self.save_client(); self.typed_in(Box_::Compose); }
            "pin" | "unpin" => self.api("pin", "", if what == "pin" { "PUT" } else { "DELETE" }, path("messages", arg, "/pin"), None),
            "file-copy" | "image-copy" => if let Some((id, i)) = arg.rsplit_once('#') { if let Some(meta) = self.msg(id).and_then(|m| m.atts.get(i.parse::<usize>().ok()?)).cloned() { self.send(Cmd::File { id: format!("{what}:{}", meta.name), meta }); } },
            "zip" => if let Some(m) = self.msg(arg) { let v = m.atts.iter().filter(|a| !a.missing).cloned().collect(); self.send(Cmd::Zip(v)); self.toast("Downloading…"); },
            "nick" => {
                let me = arg == self.me;
                let now = self.people.list.iter().find(|p| p.user == arg).map(|p| p.server_nick.clone()).unwrap_or_default();
                self.ask(Ask { what, arg: arg.into(), title: "Change Nickname".into(), text: if me { "Your nickname on this server. Leave it blank to reset it.".into() } else { format!("{arg}’s nickname on this server. Leave it blank to reset it.") }, boxes: vec![(A[0], "NICKNAME", arg.into())], go: "Save", ..Default::default() }, &[&now]);
            }
            "kick" | "ban" => { let ban = what == "ban"; let n = self.display(arg); let n = if n == arg { n } else { format!("{n} ({arg})") }; self.ask(Ask { what, arg: arg.into(), title: format!("{} {n}?", if ban { "Ban" } else { "Kick" }), text: if ban { "They’re removed now and can’t rejoin unless the server owner unbans them." } else { "They’re removed now, but can rejoin later." }.into(), boxes: vec![(A[0], "REASON (OPTIONAL, SHOWN TO THEM)", String::new())], go: if ban { "Ban" } else { "Kick" }, danger: true, ..Default::default() }, &[]); }
            "hush" | "loud" => {
                let p = self.prefs.at("people").at(&one);
                if what == "hush" { let on = !p.b("muted"); p.set("muted", on); } else { p.set("volume", two.parse::<i64>().unwrap_or(100)); }
                self.save_prefs();
            }
            "server-mute" => self.send(Cmd::Say(jobj! { "type": "voice_server_mute", "target": one, "muted": !two.is_empty() })),
            "server-deafen" => self.send(Cmd::Say(jobj! { "type": "voice_server_deafen", "target": one, "deafened": !two.is_empty() })),
            "move" => self.send(Cmd::Say(jobj! { "type": "voice_move", "target": one, "board_id": two })),
            "auto-join" => {
                let on = !self.is_auto(arg);
                let slug = self.slug.clone();
                let a = self.prefs.at("auto_join");
                if on { a.set(&slug, arg); } else { a.remove(&slug); }
                self.save_prefs();
                let n = self.servers.iter().find(|s| s.domain == arg).map_or(arg.into(), |s| s.name.clone());
                self.toast(if on { format!("{n} will open when you sign in") } else { "Auto-join turned off".into() });
            }
            "edit-server" => if let Some(s) = self.servers.iter().find(|s| s.domain == arg).cloned() {
                self.ask(Ask { what, arg: arg.into(), title: "Edit Server".into(), boxes: vec![(A[0], "YOUR NAME FOR IT", if s.own.is_empty() { s.domain.clone() } else { s.own.clone() }), (A[1], "SERVER ADDRESS", String::new()), (A[2], "JOIN KEY", "None saved".into())], go: "Save", ..Default::default() }, &[&s.custom, &s.domain, &s.key]);
                self.field(A[2]).secret = true;
            },
            "emoji-rename" => { let n = self.emoji.iter().find(|e| e.id == arg).map(|e| e.name.clone()).unwrap_or_default(); self.ask(Ask { what, arg: arg.into(), title: format!("Rename :{n}:"), text: "2–32 letters, numbers or underscores. Old messages show the new name.".into(), boxes: vec![(A[0], "NAME", String::new())], go: "Save", ..Default::default() }, &[&n]); }
            "emoji-hide" => { let n = self.emoji.iter().find(|e| e.id == arg).map(|e| e.name.clone()).unwrap_or_default(); self.api("emoji", format!(":{n}: is hidden — old messages still show it."), "PATCH", path("emojis", arg, ""), Some(jobj! { "name": n, "hidden": true })); }
            "emoji-drop" => { let n = self.emoji.iter().find(|e| e.id == arg).map(|e| e.name.clone()).unwrap_or_default(); self.ask(Ask { what, arg: arg.into(), title: format!("Delete :{n}:?"), text: "It goes from the picker, and old messages show its name instead.".into(), go: "Delete", danger: true, ..Default::default() }, &[]); }
            "manage" => self.api("manage", arg, "GET", "/api/manage/channels".into(), None),
            _ => return false,
        }
        true
    }

    /// What the server says about its channels: now the question about them.
    pub fn managing(&mut self, note: &str, d: &Json) {
        let (what, id) = note.split_once(' ').unwrap_or((note, ""));
        let cats = d.get("categories").arr();
        let cat = cats.iter().find(|c| c.s("id") == id || c.get("channels").arr().iter().any(|b| b.s("id") == id));
        let ch = cat.and_then(|c| c.get("channels").arr().iter().find(|b| b.s("id") == id));
        let of = |x: Option<&Json>| { let on: Vec<&str> = x.map(|x| x.get("role_ids").arr().iter().map(|r| r.str()).collect()).unwrap_or_default(); d.get("roles").arr().iter().map(|r| (r.s("id"), r.s("name"), on.contains(&r.s("id").as_str()))).collect::<Vec<_>>() };
        let private = |x: Option<&Json>| Some(x.is_some_and(|x| x.b("private")));
        let name = |x: Option<&Json>| x.map(|x| x.s("name")).unwrap_or_default();
        let n = vec![(A[0], "NAME", String::new())];
        let gone = cat.is_none() && what != "new-room";
        if gone { return self.toast("Not found — it may have just been deleted"); }
        let voice = cat.is_some_and(|c| c.s("room_type") == "voice");
        let (q, with) = match what {
            "new-room" => (Ask { what: "new-room", title: "Create Category".into(), boxes: n, voice: Some(false), private: private(None), roles: of(None), go: "Create", ..Default::default() }, String::new()),
            "edit-room" => (Ask { what: "edit-room", arg: id.into(), title: "Edit Category".into(), boxes: n, private: private(cat), roles: of(cat), go: "Save", ..Default::default() }, name(cat)),
            "new-board" => (Ask { what: "new-board", arg: id.into(), title: format!("Create {} Channel", if voice { "Voice" } else { "Text" }), text: format!("In {}", name(cat)), boxes: n, private: private(None), roles: of(None), go: "Create", ..Default::default() }, String::new()),
            "edit-board" => (Ask { what: "edit-board", arg: id.into(), title: "Edit Channel".into(), text: format!("In {}", name(cat)), boxes: n, private: private(ch), roles: of(ch), go: "Save", ..Default::default() }, name(ch)),
            "drop-room" => {
                if cat.is_some_and(|c| c.i("hidden_channels") > 0) { return self.toast("This category has channels you can’t see, so you can’t delete it"); }
                let k = cat.map_or(0, |c| c.get("channels").arr().len());
                (Ask { what: "drop-room", arg: id.into(), title: format!("Delete {}?", name(cat)), text: format!("This deletes the category{}. It can’t be undone.", match k { 0 => String::new(), 1 => ", its 1 channel and every message in it".into(), k => format!(", its {k} channels and every message in them") }), go: "Delete", danger: true, ..Default::default() }, String::new())
            }
            _ => (Ask { what: "drop-board", arg: id.into(), title: format!("Delete {}{}?", if voice { "" } else { "#" }, name(ch)), text: "This deletes the channel and every message in it. It can’t be undone.".into(), go: "Delete", danger: true, ..Default::default() }, String::new()),
        };
        // (Administrators see everything as it is.)
        let mine = if d.b("sees_all") { vec![] } else { d.get("my_role_ids").arr().iter().map(|r| r.str().to_string()).collect() };
        self.ask(Ask { mine, ..q }, &[&with]);
    }

    pub fn ask_go(&mut self) {
        let t = |a: &App, i: usize| a.boxes.get(&A[i]).map(|f| f.text.trim().to_string()).unwrap_or_default();
        let (a, b, c) = (t(self, 0), t(self, 1), t(self, 2));
        let Some(Dialog::Ask(q)) = &mut self.dialog else { return };
        if q.busy { return; }
        let (arg, q_arg) = (q.arg.str().to_string(), q.arg.clone());
        let what = q.what;
        let seg = crate::util::pct(&arg);
        let who: Vec<Json> = q.roles.iter().filter(|r| r.2).map(|r| r.0.as_str().into()).collect();
        let (private, voice) = (q.private == Some(true), q.voice == Some(true));
        if matches!(what, "new-room" | "edit-room" | "new-board" | "edit-board") && a.is_empty() { self.error = "Give it a name".into(); return; }
        q.busy = true;
        self.error.clear();
        let access = |mut j: Json| { j.set("private", private).set("role_ids", Json::Arr(if private { who.clone() } else { vec![] })); Some(j) };
        match what {
            "nick" => {
                if a.chars().count() > 32 { self.error = "Nicknames can be at most 32 characters".into(); if let Some(Dialog::Ask(q)) = &mut self.dialog { q.busy = false; } return; }
                self.send(Cmd::Say(if arg == self.me { jobj! { "type": "set_nickname", "nickname": a } } else { jobj! { "type": "set_member_nickname", "target": arg, "nickname": a } }));
                self.act(Act::CloseDialog);
            }
            "join-invite" => { self.act(Act::CloseDialog); self.joining = session::invite(&arg).map(|i| i.base).unwrap_or_default(); self.send(Cmd::Connect { domain: arg, key: String::new() }); }
            "kick" | "ban" => self.api("ask", format!("{arg} was {}.", if what == "ban" { "banned" } else { "kicked" }), "POST", format!("/api/members/{seg}/kick"), Some(jobj! { "ban": what == "ban", "reason": a })),
            "leave-server" => self.send(Cmd::LeaveServer),
            "manage-drop" => self.manage_dropped(),
            "manage-link" => { let (p, u) = (q_arg.s("path"), q_arg.s("user")); self.api("ask", q_arg.s("say"), "POST", format!("/api/manage/imported/{p}/link"), Some(jobj! { "username": u })) }
            "manage-unlink" => self.api("ask", "", "POST", format!("/api/manage/imported/{arg}/unlink"), None),
            "edit-server" => self.send(Cmd::EditServer { old: arg, domain: b, key: c, name: a }),
            "emoji-rename" => self.api("ask", "", "PATCH", format!("/api/emojis/{seg}"), Some(jobj! { "name": a, "hidden": false })),
            "emoji-drop" => self.api("ask", "", "DELETE", format!("/api/emojis/{seg}"), None),
            "new-room" => self.api("ask", "", "POST", "/api/manage/rooms".into(), access(jobj! { "name": a, "room_type": if voice { "voice" } else { "text" } })),
            "edit-room" => self.api("ask", "", "PATCH", format!("/api/manage/rooms/{seg}"), access(jobj! { "name": a })),
            "new-board" => self.api("ask", "", "POST", "/api/manage/boards".into(), access(jobj! { "room_id": arg, "name": a })),
            "edit-board" => self.api("ask", "", "PATCH", format!("/api/manage/boards/{seg}"), access(jobj! { "name": a })),
            "drop-room" | "drop-board" => self.api("ask", "", "DELETE", format!("/api/manage/{}/{seg}", if what == "drop-room" { "rooms" } else { "boards" }), None),
            w if w.starts_with("list-") => { let a = q_arg; self.list_yes(w, a) }
            _ => self.settings_ask(what, arg),
        }
    }

    pub fn paint_ask(&mut self, q: &Ask, a: Rect) {
        let w = 420f64.min(a.w * 0.95);
        let l = (!q.text.is_empty()).then(|| self.g.layout(&q.text, st(14.4, 400).wrap(w - 60.0, 21.6), &[]));
        let err = if self.error.is_empty() { 0.0 } else { self.g.layout(&self.error, st(13.6, 400).wrap(w - 86.0, 18.0), &[]).h + 30.0 };
        let shown = if q.private == Some(true) { role_rows(q.roles.len()).1 as f64 * 24.0 + 24.0 } else { 0.0 };
        let h = 28.0 + 24.0 + 16.0 + l.as_ref().map_or(0.0, |l| l.h + 16.0) + err + q.boxes.len() as f64 * 70.0 + if q.voice.is_some() { 34.0 } else { 0.0 } + if q.private.is_some() { 34.0 + shown } else { 0.0 } + 20.0 + 30.0 + 28.0;
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - h / 2.0).max(a.y + 8.0).floor(), w, h);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line_());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let (x, w) = (b.x + 30.0, b.w - 60.0);
        let mut y = b.y + 28.0;
        self.g.text(&q.title, x, y, st(19.2, 700).max(w), strong());
        y += 40.0;
        if let Some(l) = l { self.g.draw(&l, x, y, muted()); y += l.h + 16.0; }
        y += self.problem(x, y, w) + if err > 0.0 { 6.0 } else { 0.0 };
        for (k, label, hint) in &q.boxes { self.label(label, x, y); self.input_box(*k, r(x, y + 19.0, w, 37.0), hint); y += 70.0; }
        if let Some(v) = q.voice { for (i, (n, on)) in [("Text", !v), ("Voice", v)].into_iter().enumerate() { self.tick(x + 110.0 * i as f64, y, 100.0, n, on, true, say("ask-voice", if i == 0 { "" } else { "1" })); } y += 34.0; }
        if let Some(p) = q.private {
            self.tick(x, y, w, "Private: only some roles see it", p, false, say("ask-private", ""));
            y += 34.0;
            if p {
                if q.roles.is_empty() { self.g.text("No roles yet: only the owner and administrators.", x + 26.0, y, st(12.8, 400).max(w - 26.0), muted()); }
                let (cols, rows) = role_rows(q.roles.len());
                let cw = (w - 26.0) / cols as f64;
                for (i, (_, n, on)) in q.roles.iter().enumerate() {
                    // (Cut short rather than onto another line.)
                    let mut n = n.clone();
                    let t = st(14.08, 400);
                    if self.g.layout(&n, t, &[]).w > cw - 32.0 { while !n.is_empty() && self.g.layout(&format!("{n}…"), t, &[]).w > cw - 32.0 { n.pop(); } n.push('…'); }
                    self.tick(x + 26.0 + cw * (i / rows) as f64, y + 24.0 * (i % rows) as f64, cw, &n, *on, false, say("ask-role", i.to_string()));
                }
            }
        }
        let gw = self.g.layout(q.go, st(13.6, 600), &[]).w + 32.0;
        let by = b.bottom() - 58.0;
        self.button(if q.busy { "…" } else { q.go }, r(b.right() - 30.0 - gw, by, gw, 30.0), 13.6, if q.danger { RED } else { accent() }, WHITE, Act::AskGo);
        self.button("Cancel", r(b.right() - 38.0 - gw - 80.0, by, 80.0, 30.0), 13.6, bg3(), ink(), Act::CloseDialog);
    }
}
