//! Server Settings, for members whose roles have Manage Server (its name,
//! description, pictures and join messages) or Manage Channels (categories
//! and channels, and who sees the private ones), and dragging channels
//! about in the sidebar. Its look, what's stored and whose the imported
//! messages are: manage/more.rs. The server checks every change itself; the
//! join key, roles and the rest are in the owner's admin panel.

mod more;

use super::menu::{perm, Ask};
use super::*;
use crate::jobj;

const NAME: Box_ = Box_::S("ss-name");
const ABOUT: Box_ = Box_::S("ss-about");
const MOST: usize = 8 << 20;

#[derive(Default)]
pub struct Manage {
    /// Whether it's open (also while a question's in front of it), and which page.
    pub open: bool, page: &'static str,
    /// What the server says is set, and its channels, once they're here.
    now: Option<Json>, chans: Option<Json>, err: String,
    join: String, /** The list of channels to choose from is open, and how far down. */ picking: Option<f64>,
    /** The look being tried, as Settings has yours; and what's saved. */ pub look: Option<Box<settings::Settings>>, theme: Option<Json>,
    /** What's stored; who was imported, and which of them is being linked. */ stored: Option<Json>, people: Option<Json>, linking: String,
    saving: bool, saved: bool, scroll: f64, room: f64,
    /// Where to once unsaved changes are let go of: a page, or "" to close.
    then: &'static str,
}

impl Manage {
    /// Escape closes the list that's open first.
    pub fn esc(&mut self) -> bool { self.picking.take().is_some() || self.look.as_mut().is_some_and(|l| l.picking.take().is_some()) }
}

/// A category or channel being dragged.
pub struct Drag { pub act: Act, from: (f64, f64), pub on: bool, room: bool, id: String, home: String, voice: bool, to: Option<(String, Option<String>)>, line: Option<(Rect, bool)> }
/// Where one's drawn: its id, its category's, whether it is one, whether that's for voice, where, and where what's under it ends.
pub struct Spot { pub id: String, pub room: String, pub head: bool, pub voice: bool, pub at: Rect, pub end: f64 }

/// Each page, what it's called and its icon.
const PAGES: [(&str, &str, &str); 5] = [("overview", "Overview", "info"), ("look", "Appearance", "palette"), ("channels", "Channels", "tag"), ("storage", "Uploads", "upload"), ("imported", "Imported", "import")];
pub fn pic_path(kind: &str) -> String { if kind == "background" { "/api/manage/theme/background".into() } else { format!("/api/manage/server/{kind}") } }

/// A picture as the server takes it for that.
pub fn picture(kind: &str, d: &[u8]) -> Result<(Vec<u8>, &'static str), String> { match kind { "icon" => cover(d, 256.0, 256.0), "banner" => cover(d, 990.0, 420.0), _ => more::backdrop(d) } }
/// A still picture cut from its middle to fill that size, in its own kind;
/// one that moves as it is.
fn cover(d: &[u8], w: f64, h: f64) -> Result<(Vec<u8>, &'static str), String> {
    let big = || "the picture has to be 8 MB or smaller".to_string();
    if moving::moves(d) { let kind = if d.starts_with(b"GIF") { "image/gif" } else if d.starts_with(b"RIFF") { "image/webp" } else { "image/png" }; return if d.len() > MOST { Err(big()) } else { Ok((d.to_vec(), kind)) }; }
    let i = Image::still(d, 4096.0).ok_or("that file isn’t a readable image")?;
    let k = (w / i.w).max(h / i.h);
    let (pw, ph) = (w / k, h / k);
    let c = i.cut(r((i.w - pw) / 2.0, (i.h - ph) / 2.0, pw, ph), w, h);
    let photo = d.starts_with(&[0xff, 0xd8]) || d.starts_with(b"BM");
    let o = if photo { (c.jpeg(92), "image/jpeg") } else { (c.png(), "image/png") };
    if o.0.is_empty() { Err("that picture couldn’t be read".into()) } else if o.0.len() > MOST { Err(big()) } else { Ok(o) }
}

impl App {
    /// Whether there's anything in Server Settings for you.
    pub fn can_manage(&self) -> bool { self.roles.version >= 5 && (self.can(perm::SERVER) || self.can(perm::CHANNELS)) }
    fn unsaved_server(&self) -> bool {
        let m = &self.x.manage;
        match m.page { "look" => return self.unsaved_look(), "storage" => return self.unsaved_limit(), _ => {} }
        m.page == "overview" && m.now.as_ref().is_some_and(|n| self.boxes.contains_key(&NAME) && (self.boxes[&NAME].text.trim() != n.s("name") || self.boxes[&ABOUT].text.trim() != n.s("description") || m.join != n.s("join_channel")))
    }
    pub fn open_manage(&mut self) {
        if !self.can_manage() { return self.toast("You don’t have permission to manage this server"); }
        self.need(NAME, false, false);
        self.need(ABOUT, false, true);
        self.x.manage = Manage { open: true, ..Default::default() };
        self.dialog = Some(Dialog::Manage);
        self.focus(None);
        self.manage_page(if self.can(perm::SERVER) { "overview" } else { "channels" });
        // (How many are asking shows beside its name.)
        if self.may_open("imported") { self.api("manage-page", "imported", "GET", "/api/manage/imported".into(), None); }
    }
    fn manage_page(&mut self, page: &'static str) {
        let m = &mut self.x.manage;
        (m.page, m.scroll, m.saved, m.picking, m.saving) = (page, 0.0, false, None, false);
        (m.look, m.theme, m.stored) = (None, None, None);
        m.err.clear();
        self.focus(None);
        self.manage_load();
    }
    /// Asks the server for what's on the page that's open.
    fn manage_load(&mut self) { let p = self.x.manage.page; self.api("manage-page", p, "GET", match p { "overview" => "/api/manage/server", "look" => "/api/manage/theme", "storage" => "/api/manage/storage", "imported" => "/api/manage/imported", _ => "/api/manage/channels" }.into(), None); }
    /// Channels have changed: the page shows it, if that's what's open.
    pub fn manage_again(&mut self) { if self.x.manage.open && matches!(self.x.manage.page, "channels" | "imported") { self.manage_load(); } }
    pub fn manage_info(&mut self) { if self.x.manage.open && (self.x.manage.page == "look" || self.x.manage.page == "overview" && !self.unsaved_server()) && !self.x.manage.saving { self.manage_load(); } }

    pub fn manage_answer(&mut self, what: &str, note: &str, got: Result<Json, String>) {
        let cap = |e: String| { let mut c = e.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str()) };
        match (what, got) {
            ("manage-page" | "manage-save", got) if matches!(note.split(' ').next(), Some("look" | "storage" | "imported")) => self.more_answer(what, note, got.map_err(cap)),
            ("manage-linked", Ok(_)) => { if !note.is_empty() { self.toast(note.to_string()); } self.manage_again(); }
            ("manage-page", got) => {
                let first = self.x.manage.now.is_none();
                let keep = !first && self.unsaved_server();
                let m = &mut self.x.manage;
                if m.page != note { return; }
                match got {
                    Err(e) => m.err = cap(e),
                    Ok(j) if note == "channels" => { m.err.clear(); m.chans = Some(j); }
                    Ok(j) => {
                        m.err.clear();
                        if keep { m.now = Some(j); return; }
                        m.join = j.s("join_channel");
                        let (n, d, a, b) = (j.s("name"), j.s("description"), j.i("max_name_chars"), j.i("max_description_chars"));
                        m.now = Some(j);
                        for (k, v, most) in [(NAME, n, if a > 0 { a } else { 64 }), (ABOUT, d, if b > 0 { b } else { 300 })] { let f = self.field(k); f.most = most as usize; if f.text != v || first { f.set(&v); } }
                    }
                }
            }
            ("manage-save", Ok(_)) => {
                let (n, d) = (self.boxes[&NAME].text.trim().to_string(), self.boxes[&ABOUT].text.trim().to_string());
                let m = &mut self.x.manage;
                (m.saving, m.saved) = (false, true);
                m.err.clear();
                let j = m.join.clone();
                // (What was sent; anything typed since is still to be saved.)
                let sent = Json::parse(note).unwrap_or_default();
                let or = |k: &str, v: String| sent.get(k).opt_str().map(String::from).unwrap_or(v);
                let (n, d, j) = (or("name", n), or("description", d), or("join_channel", j));
                if let Some(now) = &mut m.now { now.set("name", n).set("description", d).set("join_channel", j); }
            }
            ("manage-save", Err(e)) => { self.x.manage.saving = false; self.x.manage.err = cap(e); }
            ("manage-pic", Ok(_)) => { let (k, on) = note.split_once(' ').unwrap_or((note, "")); self.toast(format!("Server {k} {on}.")); self.manage_info(); }
            (_, Err(e)) => self.toast(format!("Couldn’t change it: {e}")),
            _ => {}
        }
    }

    /// A picture's been chosen for it.
    pub fn manage_chosen(&mut self, kind: String, p: std::path::PathBuf) {
        let core = self.core.clone();
        let post = self.post.clone();
        std::thread::spawn(move || {
            let d = std::fs::metadata(&p).ok().filter(|m| m.len() < 64 << 20).and_then(|_| std::fs::read(&p).ok()).ok_or("that file couldn’t be read".to_string());
            match d.and_then(|d| picture(&kind, &d)) {
                Ok((body, mime)) => { let _ = core.send(Cmd::Put { what: "manage-pic", note: format!("{kind} updated"), path: pic_path(&kind), mime, body }); }
                Err(e) => post(Note::Engine(Ev::Answer { what: "manage-pic", note: String::new(), got: Err(e) })),
            }
        });
    }

    pub fn manage_do(&mut self, what: &'static str, arg: &str) -> bool {
        match what {
            "manage-open" => self.open_manage(),
            "ss-page" => { let p = PAGES.iter().find(|p| p.0 == arg).map_or("overview", |p| p.0); if p != self.x.manage.page { self.manage_go(p); } }
            "ss-close" => self.manage_go(""),
            "ss-none" => { self.x.manage.picking = None; self.focus(None); }
            "ss-pic" => { let to = match arg { "icon" => "server-icon", "banner" => "server-banner", _ => "server-background" }; let post = self.post.clone(); std::thread::spawn(move || post(Note::Chosen(to, pick::ask(pick::What::Picture, "", "").map(|v| v.into_iter().next())))); }
            "ss-unpic" => self.api("manage-pic", format!("{arg} removed"), "DELETE", pic_path(arg), None),
            w if w.starts_with("sm-") => self.more_do(w, arg),
            "ss-joins" => { let m = &mut self.x.manage; m.picking = if m.picking.is_some() { None } else { Some(0.0) }; }
            "ss-join" if self.x.manage.page == "imported" => self.link_to(arg),
            "ss-join" => { let m = &mut self.x.manage; m.join = arg.into(); (m.picking, m.saved) = (None, false); }
            "ss-reset" => if let Some(n) = self.x.manage.now.clone() { self.field(NAME).set(&n.s("name")); self.field(ABOUT).set(&n.s("description")); self.x.manage.join = n.s("join_channel"); self.x.manage.err.clear(); },
            "ss-save" => {
                if !self.unsaved_server() || self.x.manage.saving { return true; }
                let (n, d) = (self.boxes[&NAME].text.trim().to_string(), self.boxes[&ABOUT].text.trim().to_string());
                let m = &mut self.x.manage;
                if n.is_empty() { m.err = "The server needs a name".into(); return true; }
                let was = m.now.clone().unwrap_or_default();
                let mut j = jobj! {};
                for (k, v) in [("name", &n), ("description", &d), ("join_channel", &m.join)] { if was.s(k) != *v { j.set(k, v); } }
                m.saving = true;
                m.err.clear();
                self.api("manage-save", j.to_string(), "PUT", "/api/manage/server".into(), Some(j));
            }
            _ => return false,
        }
        true
    }
    /// To another page, or out: first asks about changes that aren't saved.
    fn manage_go(&mut self, to: &'static str) {
        if self.unsaved_server() {
            self.x.manage.then = to;
            return self.ask(Ask { what: "manage-drop", title: "Discard changes?".into(), text: format!("You have changes on {} that haven’t been saved.", PAGES.iter().find(|p| p.0 == self.x.manage.page).map_or("", |p| p.1)), go: "Discard", danger: true, ..Default::default() }, &[]);
        }
        self.manage_gone(to);
    }
    pub fn manage_dropped(&mut self) { let t = self.x.manage.then; self.dialog = Some(Dialog::Manage); self.manage_gone(t); }
    fn manage_gone(&mut self, to: &'static str) {
        if to.is_empty() { self.x.manage = Manage::default(); self.act(Act::CloseDialog); return; }
        self.x.manage.now = None;
        self.manage_page(to);
    }
    pub fn manage_scroll(&mut self, d: f64) {
        let m = &mut self.x.manage;
        if let Some(l) = &mut m.look { l.picking = None; }
        match &mut m.picking { Some(at) => *at = (*at - d).max(0.0), None => m.scroll = (m.scroll - d).clamp(0.0, m.room) }
        self.dirty = true;
    }

    // ── Drawing it ───────────────────────────────────────────────────────────

    pub fn paint_manage(&mut self, a: Rect) {
        let (w, h) = (760f64.min(a.w - 24.0), 620f64.min(a.h - 32.0));
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - h / 2.0).floor(), w, h);
        self.g.round(b, 12.0, bg1());
        self.hit(b, Act::Do("ss-none", String::new()), Cursor::Arrow, "");
        let side = 190f64.min(w * 0.3);
        self.g.corners(r(b.x, b.y, side, h), [12.0, 0.0, 0.0, 12.0], bg2());
        self.g.border(b, 12.0, 1.0, line());
        self.g.text(&self.name.to_uppercase(), b.x + 20.0, b.y + 20.0, st(11.5, 800).spacing(0.34).max(side - 30.0), muted());
        let mut y = b.y + 44.0;
        let page = self.x.manage.page;
        for (id, label, ic) in PAGES {
            if !self.may_open(id) { continue; }
            let q = r(b.x + 10.0, y, side - 20.0, 34.0);
            let (on, hot) = (page == id, self.hot(q));
            if on || hot { self.g.round(q, 6.0, bg3()); }
            let c = if on { strong() } else if hot { ink() } else { muted() };
            self.g.icon(ic, q.x + 10.0, q.y + 8.0, 18.0, c);
            self.g.textc(label, q.x + 36.0, q.mid().1, st(14.72, if on { 600 } else { 400 }), c);
            if id == "imported" { let n = self.asking(); if n > 0 { let c = r(q.right() - 26.0, q.mid().1 - 8.0, 18.0, 16.0); self.g.round(c, 8.0, RED); self.g.centre(&n.min(99).to_string(), c, st(10.9, 700), WHITE); } }
            self.hit(q, Act::Do("ss-page", id.into()), Cursor::Hand, "");
            y += 36.0;
        }
        let l = self.g.layout(if self.roles.version < 6 { "Updating the server adds more here. The rest is in the owner’s admin panel." } else { "The join key, roles and the rest are in the owner’s admin panel." }, st(11.5, 400).wrap(side - 40.0, 16.0), &[]);
        self.g.draw(&l, b.x + 20.0, b.bottom() - 20.0 - l.h, muted());

        let v = r(b.x + side, b.y + 1.0, w - side - 1.0, h - 2.0);
        self.g.push(v);
        let at = self.x.manage.scroll;
        let p = r(v.x + 28.0, v.y + 24.0 - at, v.w - 56.0, 0.0);
        self.g.text(PAGES.iter().find(|p| p.0 == page).map_or("", |p| p.1), p.x, p.y, st(20.8, 700), strong());
        let end = match page { "overview" => self.manage_overview(p), "channels" => self.manage_channels(p), _ => self.more_page(page, p) };
        let all = end + at - v.y + 24.0;
        self.x.manage.room = (all - v.h).max(0.0);
        self.x.manage.scroll = at.min(self.x.manage.room);
        self.g.pop();
        if all > v.h { let k = (v.h * v.h / all).max(30.0); self.g.round(r(v.right() - 7.0, v.y + (v.h - k) * at / (all - v.h), 5.0, k), 2.5, bg3()); }
        self.tool("close", r(b.right() - 42.0, b.y + 14.0, 28.0, 28.0), 20.0, muted(), Act::Do("ss-close", String::new()), "Close (Esc)");
        if self.x.manage.picking.is_some() { self.manage_joins(v); }
        if self.x.manage.look.as_ref().is_some_and(|l| l.picking.is_some()) { self.paint_picking(a); }
    }
    fn hint(&self, t: &str, x: f64, y: f64, w: f64) -> f64 { let l = self.g.layout(t, st(12.48, 400).wrap(w, 17.5), &[]); self.g.draw(&l, x, y, muted()); l.h }
    /// Every text channel you can see, with its category.
    fn join_choices(&self) -> Vec<(String, String)> {
        if self.x.manage.page == "imported" { return self.link_choices(); }
        let mut v = vec![(String::new(), "First text channel (default)".to_string()), ("off".into(), "Off".into())];
        v.extend(self.rooms.iter().filter(|r| !r.voice).flat_map(|r| r.boards.iter().map(|b| (b.id.clone(), format!("#{} — {}", b.name, r.name)))));
        let j = &self.x.manage.join;
        if !v.iter().any(|c| c.0 == *j) { v.push((j.clone(), "A channel you can’t see".into())); }
        v
    }
    fn manage_overview(&mut self, p: Rect) -> f64 {
        let (x, w) = (p.x, p.w);
        let mut y = p.y + 40.0;
        let Some(now) = self.x.manage.now.clone() else {
            if self.x.manage.err.is_empty() { self.g.text("Loading…", x, y, st(14.0, 400), muted()); } else { let e = self.x.manage.err.clone(); return y + self.red(&e, x, y, w); }
            return y + 30.0;
        };
        // Its pictures.
        self.label("ICON", x, y);
        self.label("BANNER", x + 160.0, y);
        y += 20.0;
        let (domain, name) = (self.domain.clone(), now.s("name"));
        self.server_icon(&domain, &name, r(x, y, 84.0, 84.0), 42.0, 32.0);
        let q = r(x + 160.0, y, w - 160.0, 84.0);
        self.g.round(q, 8.0, bg2());
        let host = crate::net::host_port(&domain);
        if let Some(i) = self.x.banners.remove(&host) {
            self.g.push_round(q, 8.0);
            let k = (q.w / i.1.w).max(q.h / i.1.h);
            self.g.image(&i.1, r(q.mid().0 - i.1.w * k / 2.0, q.mid().1 - i.1.h * k / 2.0, i.1.w * k, i.1.h * k), 0.0, 1.0);
            self.g.pop();
            self.x.banners.insert(host, i);
        } else { self.g.centre("No banner", q, st(13.0, 400), muted()); }
        self.g.border(q, 8.0, 1.0, line());
        y += 92.0;
        for (kind, bx, has) in [("icon", x, now.i("icon_updated_at") > 0), ("banner", x + 160.0, now.i("banner_updated_at") > 0)] {
            let c = r(bx, y, 78.0, 27.0);
            self.button("", c, 12.48, bg3(), ink(), Act::Do("ss-pic", kind.into()));
            self.g.icon("image", c.x + 8.0, c.y + 6.0, 15.0, ink());
            self.g.textc("Change", c.x + 27.0, c.mid().1, st(12.48, 600), ink());
            if has { let d = r(c.right() + 6.0, y, 62.0, 27.0); let hot = self.hot(d); self.g.centre("Remove", d, st(12.48, 600), if hot { RED } else { muted() }); self.hit(d, Act::Do("ss-unpic", kind.into()), Cursor::Hand, ""); }
        }
        y += 35.0;
        y += self.hint("Pictures are cropped to fit from the middle; animated GIF, WebP and APNG are kept as they are. To frame one exactly, use the admin panel.", x, y, w) + 18.0;

        self.label("SERVER NAME", x, y);
        self.input_box(NAME, r(x, y + 19.0, w, 37.0), "");
        y += 72.0;
        self.label("DESCRIPTION", x, y);
        self.area(ABOUT, r(x, y + 19.0, w, 103.0), "What’s this server about?");
        let n = self.boxes[&ABOUT].text.chars().count();
        let most = now.i("max_description_chars");
        let l = self.g.layout(&format!("{n} / {}", if most > 0 { most } else { 300 }), st(11.5, 400), &[]);
        self.g.draw(&l, x + w - l.w, y + 126.0, muted());
        y += 146.0;
        self.label("“JOINED THE SERVER” MESSAGES", x, y);
        let shown = self.join_choices().into_iter().find(|c| c.0 == self.x.manage.join).map(|c| c.1).unwrap_or_default();
        let s = r(x, y + 19.0, w, 37.0);
        let open = self.x.manage.picking.is_some();
        self.g.round(s, 6.0, bg2());
        self.g.border(s, 6.0, 1.0, if open { accent() } else if self.hot(s) { accent_dim() } else { line() });
        self.g.textc(&shown, s.x + 13.0, s.mid().1, st(14.08, 400).max(s.w - 46.0), ink());
        self.g.icon("expand_more", s.right() - 28.0, s.mid().1 - 9.0, 18.0, muted());
        self.hit(s, Act::Do("ss-joins", String::new()), Cursor::Hand, "");
        self.slides.insert("ss-joins", (s, 0.0, 0.0));
        y += 62.0;
        y += self.hint("Where “name joined the server.” appears when someone joins for the first time.", x, y, w) + 14.0;
        let e = self.x.manage.err.clone();
        if !e.is_empty() { y += self.red(&e, x, y, w); }
        let (new, busy) = (self.unsaved_server(), self.x.manage.saving);
        if self.x.manage.saved && !new { self.g.icon("check", x, y + 7.0, 16.0, GREEN); self.g.textc("Saved", x + 20.0, y + 15.0, st(13.6, 400), GREEN); }
        let ok = new && !busy;
        for (t, q, c, act) in [(if busy { "Saving…" } else { "Save changes" }, r(x + w - 116.0, y, 116.0, 30.0), accent(), "ss-save"), ("Reset", r(x + w - 190.0, y, 66.0, 30.0), bg3(), "ss-reset")] {
            if ok { self.button(t, q, 13.6, c, if act == "ss-save" { WHITE } else { ink() }, Act::Do(act, String::new())); } else { self.g.round(q, 6.0, fade(c, 0.45)); self.g.centre(t, q, st(13.6, 600), fade(ink(), 0.45)); }
        }
        y + 30.0
    }
    fn red(&mut self, t: &str, x: f64, y: f64, w: f64) -> f64 { let old = std::mem::replace(&mut self.error, t.into()); let h = self.problem(x, y, w); self.error = old; h }
    /// The channels to choose from, under (or over) their box.
    fn manage_joins(&mut self, v: Rect) {
        let Some((s, ..)) = self.slides.get("ss-joins").copied() else { return };
        let c = self.join_choices();
        let all = c.len() as f64 * 31.0 + 12.0;
        let (under, over) = (v.bottom() - s.bottom() - 12.0, s.y - v.y - 12.0);
        let h = all.min(260.0).min(under.max(over));
        let b = r(s.x, if under >= h { s.bottom() + 4.0 } else { s.y - 4.0 - h }, s.w, h);
        let at = self.x.manage.picking.unwrap_or(0.0).min((all - h).max(0.0));
        self.x.manage.picking = Some(at);
        self.shadow(b, 8.0);
        self.g.round(b, 8.0, line());
        self.g.round(b.grow(-1.0), 7.0, bg2());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.push(b.grow(-2.0));
        for (i, (id, t)) in c.into_iter().enumerate() {
            let q = r(b.x + 6.0, b.y + 6.0 + i as f64 * 31.0 - at, b.w - 12.0, 31.0);
            if q.bottom() < b.y || q.y > b.bottom() { continue; }
            if self.hot(q) { self.g.round(q, 5.0, bg3()); }
            let on = id == self.x.manage.join;
            self.g.textc(&t, q.x + 10.0, q.mid().1, st(13.76, if on { 600 } else { 400 }).max(q.w - 40.0), if on { strong() } else { ink() });
            if on { self.g.icon("check", q.right() - 25.0, q.y + 7.5, 16.0, accent()); }
            self.hit(q, Act::Do("ss-join", id), Cursor::Hand, "");
        }
        self.g.pop();
        if all > h { let k = (h * h / all).max(24.0); self.g.round(r(b.right() - 7.0, b.y + 3.0 + (h - 6.0 - k) * at / (all - h), 4.0, k), 2.0, bg3()); }
    }

    fn manage_channels(&mut self, p: Rect) -> f64 {
        let (x, w) = (p.x, p.w);
        let mut y = p.y + 34.0;
        y += self.hint("Changes show up for everyone straight away. Drag channels in the sidebar to reorder them.", x, y, w) + 12.0;
        let e = self.x.manage.err.clone();
        if !e.is_empty() { y += self.red(&e, x, y, w); }
        let Some(d) = self.x.manage.chans.clone() else { if e.is_empty() { self.g.text("Loading…", x, y, st(14.0, 400), muted()); } return y + 30.0 };
        let c = r(x + w - 142.0, y, 142.0, 30.0);
        self.button("", c, 13.1, accent(), WHITE, Act::Do("manage", "new-room".into()));
        self.g.icon("add", c.x + 10.0, c.y + 7.0, 16.0, WHITE);
        self.g.textc("Create Category", c.x + 30.0, c.mid().1, st(13.1, 600), WHITE);
        y += 42.0;
        let cats = d.get("categories").arr();
        if cats.is_empty() { let b = r(x, y, w, 56.0); self.g.dashed(b, 8.0, 1.0, line()); self.g.centre("No categories yet — create one to add channels.", b, st(12.8, 400), muted()); return y + 56.0; }
        let who = |j: &Json| -> String { let v: Vec<String> = j.get("role_ids").arr().iter().filter_map(|i| d.get("roles").arr().iter().find(|r| r.get("id") == i)).map(|r| r.s("name")).collect(); format!("Private: {}", if v.is_empty() { "only Administrators".into() } else { v.join(", ") }) };
        for cat in cats {
            let voice = cat.s("room_type") == "voice";
            let (chs, hidden) = (cat.get("channels").arr(), cat.i("hidden_channels"));
            let rows = chs.len().max(1) as f64 + if hidden > 0 && !chs.is_empty() { 1.0 } else { 0.0 };
            let b = r(x, y, w, 38.0 + rows * 34.0);
            self.g.round(b, 8.0, line());
            self.g.round(b.grow(-1.0), 7.0, bg1());
            let h = r(x + 1.0, y + 1.0, w - 2.0, 36.0);
            let hot = self.hot(h);
            self.g.corners(h, [7.0, 7.0, 0.0, 0.0], if hot { bg3() } else { bg2() });
            self.g.icon(if voice { "volume_up" } else { "tag" }, h.x + 10.0, h.y + 10.0, 16.0, muted());
            let mut tx = h.x + 32.0;
            tx += self.g.textc(&cat.s("name"), tx, h.mid().1, st(14.72, 700).max(w - 230.0), strong()) + 8.0;
            let l = self.g.layout(if voice { "voice" } else { "text" }, st(10.9, 600), &[]);
            let q = r(tx, h.mid().1 - 8.0, l.w + 14.0, 16.0);
            self.g.round(q, 8.0, bg0());
            self.g.draw(&l, q.x + 7.0, q.mid().1 - l.h / 2.0, muted());
            if cat.b("private") { let k = r(q.right() + 6.0, h.mid().1 - 8.0, 16.0, 16.0); self.g.icon("lock", k.x + 1.0, k.y + 1.0, 14.0, YELLOW); self.hit_tip(k, Act::None, Cursor::Arrow, who(cat)); }
            let id = cat.s("id");
            self.manage_tools(h, hot, &[("delete", "drop-room", "Delete category"), ("edit", "edit-room", "Edit category"), ("add", "new-board", "Create channel")], &id);
            y += 38.0;
            let row = |s: &App, y: f64, t: &str| { s.g.rect(r(x + 1.0, y, w - 2.0, 1.0), line()); s.g.textc(t, x + 29.0, y + 17.0, st(12.8, 400), muted()); };
            if chs.is_empty() { row(self, y, &if hidden > 0 { format!("+ {}, which you can’t see", textfile::plural(hidden as usize, "channel")) } else { "No channels yet".into() }); y += 34.0; }
            for ch in chs {
                let q = r(x + 1.0, y, w - 2.0, 33.0);
                let hot = self.hot(q);
                if hot { self.g.rect(q, bg3()); }
                self.g.rect(r(x + 1.0, y, w - 2.0, 1.0), line());
                let mut tx = q.x + 28.0;
                if voice { self.g.icon("volume_up", tx, q.mid().1 - 7.0, 15.0, muted()); tx += 20.0; } else { tx += self.g.textc("#", tx, q.mid().1, st(14.72, 400), muted()) + 5.0; }
                tx += self.g.textc(&ch.s("name"), tx, q.mid().1, st(14.72, 400).max(w - 190.0), ink()) + 7.0;
                if ch.b("private") { let k = r(tx, q.mid().1 - 8.0, 16.0, 16.0); self.g.icon("lock", k.x + 1.0, k.y + 1.0, 14.0, YELLOW); self.hit_tip(k, Act::None, Cursor::Arrow, who(ch)); }
                self.manage_tools(q, hot, &[("delete", "drop-board", "Delete channel"), ("edit", "edit-board", "Edit channel")], &ch.s("id"));
                y += 34.0;
            }
            if hidden > 0 && !chs.is_empty() { row(self, y, &format!("+ {} you can’t see", textfile::plural(hidden as usize, "channel"))); y += 34.0; }
            y += 10.0;
        }
        y
    }
    fn manage_tools(&mut self, q: Rect, hot: bool, v: &[(&'static str, &'static str, &'static str)], id: &str) {
        let mut x = q.right() - 6.0;
        for (ic, what, tip) in v {
            x -= 25.0;
            let b = r(x, q.mid().1 - 12.0, 24.0, 24.0);
            let on = self.hot(b);
            if on { self.g.round(b, 4.0, bg0()); }
            self.g.icon(ic, b.x + 3.5, b.y + 3.5, 17.0, if on { if *ic == "delete" { RED } else { strong() } } else { fade(muted(), if hot { 1.0 } else { 0.55 }) });
            self.hit(b, Act::Do("manage", format!("{what} {id}")), Cursor::Hand, tip);
        }
    }

    // ── Its version ──────────────────────────────────────────────────────────

    /// What to say of a server's build: icon, colour, title, more.
    pub fn version_said(&self) -> (&'static str, Col, String, String) {
        use crate::official::{check, days, Is};
        let b = self.x.info.get("build");
        if b.s("name") != "chriscord-server" { return ("info", muted(), "Version unknown".into(), "This server doesn’t say which version it runs — it’s either older than version checks or not chriscord-server.".into()); }
        let commit = b.s("commit");
        if commit.is_empty() { return ("info", muted(), format!("chriscord-server {}", b.s("version")), "Built without its git commit, so it can’t be checked.".into()); }
        let changed = b.b("modified");
        let also = if changed { " Built with changes on top of that commit, so it isn’t exactly the official code." } else { "" };
        let n = |n: usize| textfile::plural(n, "update");
        let ok = if changed { ("gpp_maybe", YELLOW) } else { ("verified_user", GREEN) };
        match check(&commit, util::parse_time(b.get("commit_date").str())) {
            Is::Newer => ("info", muted(), "Newer than this app knows".into(), "Its commit is newer than the latest official one this copy of Chriscord knows about. Update Chriscord to check it.".into()),
            Is::Unofficial => ("gpp_maybe", YELLOW, "Not an official build".into(), "Its commit isn’t part of the official chriscord-server history — it may be a fork or someone’s own changes.".into()),
            Is::Current if changed => (ok.0, ok.1, "Official, modified".into(), also.trim().into()),
            Is::Current => (ok.0, ok.1, "Official · up to date".into(), "Running the latest version.".into()),
            Is::Behind(k, d) => ("update", ok.1, format!("Official · {} behind", n(k)), format!("The latest is {} newer.{also}", days(d))),
            Is::Outdated(k, d) => ("warning", YELLOW, "Out of date".into(), format!("Official, but {} and {} behind the latest. Ask the owner to update it.{also}", n(k), days(d))),
        }
    }

    // ── Dragging channels ────────────────────────────────────────────────────

    /// The mouse went down on a category or channel: it may be about to be
    /// dragged, so what a click does waits until it's let go.
    pub fn drag_start(&mut self, act: &Act) -> bool {
        if self.roles.version < 5 || !(self.can(perm::CHANNELS) || self.people.owner == self.me) { return false; }
        let m = self.mouse;
        let Some(s) = self.x.chan_spots.iter().find(|s| s.at.has(m)) else { return false };
        let same = match act { Act::Fold(_) => s.head, Act::Open(b) | Act::Call(b) => *b == s.id, _ => false };
        if !same { return false; }
        self.x.drag = Some(Drag { act: act.clone(), from: m, on: false, room: s.head, id: s.id.clone(), home: s.room.clone(), voice: s.voice, to: None, line: None });
        true
    }
    pub fn drag_to(&mut self) {
        let m = self.mouse;
        let Some(d) = &mut self.x.drag else { return };
        if !d.on { if (m.0 - d.from.0).abs() + (m.1 - d.from.1).abs() < 6.0 { return; } d.on = true; }
        (d.to, d.line) = (None, None);
        self.dirty = true;
        let v = &self.x.chan_spots;
        let Some(last) = v.last() else { return };
        if m.0 < last.at.x - 8.0 || m.0 > last.at.right() + 12.0 { return; }
        let edge = |at: Rect, y: f64| Some((r(at.x, y - 1.0, at.w, 2.0), false));
        if d.room {
            // Over the first other one whose middle's below the mouse.
            let next = v.iter().find(|s| s.head && s.id != d.id && m.1 < s.at.mid().1);
            (d.to, d.line) = (Some((String::new(), next.map(|s| s.id.clone()))), match next { Some(s) => edge(s.at, s.at.y), None => edge(last.at, last.end) });
            return;
        }
        let Some(s) = v.iter().find(|s| m.1 >= s.at.y && m.1 < s.end.max(s.at.bottom())) else { return };
        if s.voice != d.voice || s.id == d.id { return; }
        if s.head { (d.to, d.line) = (Some((s.id.clone(), None)), Some((s.at, true))); return; }
        if m.1 < s.at.mid().1 { (d.to, d.line) = (Some((s.room.clone(), Some(s.id.clone()))), edge(s.at, s.at.y)); return; }
        let next = v.iter().filter(|x| !x.head && x.room == s.room && x.id != d.id).skip_while(|x| x.id != s.id).nth(1).map(|x| x.id.clone());
        (d.to, d.line) = (Some((s.room.clone(), next)), edge(s.at, s.end));
    }
    pub fn drag_end(&mut self) {
        let Some(d) = self.x.drag.take() else { return };
        self.dirty = true;
        if !d.on { return self.act(d.act); }
        let Some((room, before)) = d.to else { return };
        if d.room {
            let old: Vec<String> = self.rooms.iter().map(|r| r.id.clone()).collect();
            let Some(i) = old.iter().position(|r| *r == d.id) else { return };
            let x = self.rooms.remove(i);
            let at = before.and_then(|b| self.rooms.iter().position(|r| r.id == b)).unwrap_or(self.rooms.len());
            self.rooms.insert(at, x);
            let ids: Vec<Json> = self.rooms.iter().map(|r| Json::from(&r.id)).collect();
            if old.iter().ne(self.rooms.iter().map(|r| &r.id)) { self.api("layout", "category", "PUT", "/api/layout/rooms".into(), Some(jobj! { "ids": ids })); }
            return;
        }
        let order = |a: &App| a.rooms.iter().map(|r| (r.id.clone(), r.boards.iter().map(|b| b.id.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
        let was = order(self);
        // Shown there straight away; the server's own list follows.
        let Some(b) = self.rooms.iter_mut().find(|r| r.id == d.home).and_then(|r| r.boards.iter().position(|b| b.id == d.id).map(|i| r.boards.remove(i))) else { return };
        let Some(to) = self.rooms.iter_mut().find(|r| r.id == room) else { return };
        let at = before.as_ref().and_then(|b| to.boards.iter().position(|x| x.id == *b)).unwrap_or(to.boards.len());
        to.boards.insert(at, b);
        let name = to.name.clone();
        if room != d.home { self.folded.remove(&name); }
        if order(self) == was { return; }
        let mut j = jobj! { "room_id": room };
        if let Some(b) = before { j.set("before", b); }
        self.api("layout", "channel", "PUT", format!("/api/layout/boards/{}", util::pct(&d.id)), Some(j));
    }
    /// Where what's dragged would go.
    pub fn paint_drag(&mut self) {
        let Some((b, into)) = self.x.drag.as_ref().filter(|d| d.on).and_then(|d| d.line) else { return };
        if into { self.g.round(b, 4.0, fade(accent(), 0.25)); self.g.border(b, 4.0, 1.0, accent()); } else { self.g.round(b, 1.0, accent()); }
    }
    pub fn dragging(&self, id: &str) -> bool { self.x.drag.as_ref().is_some_and(|d| d.on && d.id == id) }
}

#[cfg(test)]
#[test]
fn pictures() {
    let i = Image::new((0..400 * 100).map(|n| if n % 400 < 200 { 0xffff0000 } else { 0xff0000ff }).collect(), 400, 100);
    let (d, kind) = cover(&i.png(), 256.0, 256.0).unwrap();
    let o = Image::still(&d, 999.0).unwrap();
    assert_eq!((o.w, o.h, kind), (256.0, 256.0, "image/png"));
    assert!(o.px[10] >> 16 & 255 > 200 && o.px[245] & 255 > 200, "its middle's kept");
    assert_eq!(cover(&i.jpeg(90), 990.0, 420.0).unwrap().1, "image/jpeg");
    assert!(cover(b"not a picture", 1.0, 1.0).is_err());
}
