//! The rest of Server Settings: the server's look (Manage Server), what its
//! files take up and the upload limit, and whose the messages brought over
//! from Discord are. The last two are for the owner's own account, the one
//! with the crown. What each does is the admin panel's.

use super::*;
use settings::{Pen, Settings};

const LIMIT: Box_ = Box_::S("ss-limit");
const FIND: Box_ = Box_::S("ss-find");
const LOOK: [&str; 4] = ["base", "accent", "blur", "dim"];
/// What the bar's parts are coloured.
const PURPLE: Col = 0xb07cd8ff;
const REST: Col = 0x4f545cff;

/// A background picture as the server takes it: at most 1920 × 1080.
pub fn backdrop(d: &[u8]) -> Result<(Vec<u8>, &'static str), String> {
    let i = Image::still(d, 4096.0).ok_or("that file isn’t a readable image")?;
    let k = (1920.0 / i.w).min(1080.0 / i.h).min(1.0);
    let o = i.cut(r(0.0, 0.0, i.w, i.h), i.w * k, i.h * k).jpeg(85);
    if o.is_empty() { Err("that picture couldn’t be read".into()) } else if o.len() > MOST { Err("the picture has to be 8 MB or smaller".into()) } else { Ok((o, "image/jpeg")) }
}
/// "812 B", "4.20 MB", "31.5 GB", "120 GB".
fn size(b: f64) -> String {
    if b < 1024.0 { return format!("{b} B"); }
    let (mut b, mut u) = (b / 1024.0, 0);
    while b >= 1024.0 && u < 3 { b /= 1024.0; u += 1; }
    format!("{b:.*} {}", if b >= 100.0 { 0 } else if b >= 10.0 { 1 } else { 2 }, ["KB", "MB", "GB", "TB"][u])
}
fn many(n: i64, what: &str) -> String { textfile::plural(n.max(0) as usize, what) }
fn path(a: &Json) -> String { format!("{}/{}", util::pct(&a.s("source")), util::pct(&a.s("id"))) }

impl App {
    /// Whether a page of Server Settings is there for you, on this server.
    pub(super) fn may_open(&self, page: &str) -> bool {
        match page {
            "overview" => self.can(perm::SERVER),
            "channels" => self.can(perm::CHANNELS),
            "imported" => self.roles.version >= 6 && self.owns_server(),
            _ => self.roles.version >= 6 && self.can(perm::SERVER),
        }
    }
    fn owns_server(&self) -> bool { !self.me.is_empty() && self.people.owner == self.me }
    pub(super) fn unsaved_look(&self) -> bool { let m = &self.x.manage; m.look.as_ref().zip(m.theme.as_ref()).is_some_and(|(l, t)| LOOK.iter().any(|k| l.look.get(k) != t.get(k))) }
    /// The limit typed, in MB.
    fn limit(&self) -> Option<i64> { self.boxes.get(&LIMIT).and_then(|b| b.text.trim().parse().ok()).filter(|n| *n >= 0) }
    pub(super) fn unsaved_limit(&self) -> bool { self.owns_server() && self.x.manage.stored.as_ref().is_some_and(|s| self.boxes.get(&LIMIT).is_some_and(|b| b.text.trim() != s.i("max_upload_mb").to_string())) }
    /// How many are waiting to be told a person from Discord is them.
    pub(super) fn asking(&self) -> usize { self.x.manage.people.as_ref().map_or(0, |p| p.get("authors").arr().iter().filter(|a| a.s("claimed_by").is_empty()).map(|a| a.get("requests").arr().len()).sum()) }

    pub(super) fn more_answer(&mut self, what: &str, note: &str, got: Result<Json, String>) {
        let (page, sent) = note.split_once(' ').unwrap_or((note, ""));
        let here = self.x.manage.page == page;
        let j = match got {
            Ok(j) => j,
            Err(e) => { if here { self.x.manage.saving = false; self.x.manage.err = e; } return; }
        };
        if what == "manage-save" {
            if !here { return; }
            let m = &mut self.x.manage;
            (m.saving, m.saved) = (false, true);
            m.err.clear();
            // (What was sent; anything changed since is still to be saved.)
            let sent = Json::parse(sent).unwrap_or_default();
            if page == "look" { if let Some(t) = &mut m.theme { for k in LOOK { t.set(k, sent.get(k).clone()); } } } else if let Some(s) = &mut m.stored { s.set("max_upload_mb", sent.get("max_upload_mb").clone()); }
            return;
        }
        if here { self.x.manage.err.clear(); }
        match page {
            "look" if here => {
                let keep = self.unsaved_look();
                let m = &mut self.x.manage;
                if !keep {
                    let s = m.look.get_or_insert_with(|| Box::new(Settings::new("", &Json::obj())));
                    for k in LOOK { s.look.set(k, j.get(k).clone()); }
                }
                m.theme = Some(j);
                self.manage_bg();
            }
            "storage" if here => {
                let keep = self.unsaved_limit();
                self.need(LIMIT, false, false);
                let n = j.i("max_upload_mb").to_string();
                self.x.manage.stored = Some(j);
                if !keep { let f = self.field(LIMIT); f.most = 5; f.set(&n); }
            }
            "imported" => { self.need(FIND, false, false); self.x.manage.people = Some(j); }
            _ => {}
        }
    }
    /// The server's picture is here (or gone): the preview shows it.
    pub fn manage_bg(&mut self) {
        let Some(on) = self.x.manage.theme.as_ref().map(|t| t.i("bg_updated_at") > 0) else { return };
        let pic = self.server_pic.as_ref().filter(|_| on).map(|d| format!("data:image/x;base64,{}", util::b64(d)));
        if let Some(l) = &mut self.x.manage.look { l.look.set("image", pic.unwrap_or_default()); }
        self.dirty = true;
    }

    pub(super) fn more_do(&mut self, what: &str, arg: &str) {
        match what {
            "sm-revert" => { let m = &mut self.x.manage; m.err.clear(); if let Some((l, t)) = m.look.as_mut().zip(m.theme.as_ref()) { for k in LOOK { l.look.set(k, t.get(k).clone()); } } }
            "sm-default" => if let Some(l) = &mut self.x.manage.look { l.look.set("base", Json::Null).set("accent", Json::Null).set("blur", 30i64).set("dim", 40i64); },
            "sm-save" => {
                if self.x.manage.saving || !self.unsaved_look() { return; }
                let mut j = Json::obj();
                let m = &mut self.x.manage;
                (m.saving, m.saved) = (true, false);
                if let Some(l) = &m.look { for k in LOOK { j.set(k, l.look.get(k).clone()); } }
                self.api("manage-save", format!("look {j}"), "PUT", "/api/manage/theme".into(), Some(j));
            }
            "sm-again" => { self.x.manage.stored = None; self.manage_load(); }
            "sm-mb" => self.field(LIMIT).set(arg),
            "sm-limit" => {
                if self.x.manage.saving || !self.unsaved_limit() { return; }
                let most = self.x.manage.stored.as_ref().map_or(4096, |s| s.i("most_upload_mb"));
                let m = self.limit().filter(|n| *n <= most);
                let x = &mut self.x.manage;
                let Some(n) = m else { x.err = format!("The upload limit is 1 to {most} MB, or 0 for unlimited"); return };
                x.err.clear();
                (x.saving, x.saved) = (true, false);
                let j = jobj! { "max_upload_mb": n };
                self.api("manage-save", format!("storage {j}"), "PUT", "/api/manage/uploads".into(), Some(j));
            }
            "sm-link" => { let m = &mut self.x.manage; let open = m.picking.is_some() && m.linking == arg; m.linking = arg.into(); m.picking = (!open).then_some(0.0); self.focus(None); }
            "sm-yes" => { let (p, u) = arg.split_once('\0').unwrap_or((arg, "")); let say = self.linked(p, u); self.api("manage-linked", say, "POST", format!("/api/manage/imported/{p}/link"), Some(jobj! { "username": u })); }
            "sm-no" => { let (p, k) = arg.split_once('\0').unwrap_or((arg, "")); self.api("manage-linked", "", "DELETE", format!("/api/manage/imported/{p}/requests/{}", util::pct(k)), None); }
            "sm-unlink" => { let n = self.imported(arg).s("name"); self.ask(Ask { what: "manage-unlink", arg: arg.into(), title: format!("Unlink {n}?"), text: "Their messages go back to showing as an imported member.".into(), go: "Unlink", danger: true, ..Default::default() }, &[]); }
            _ => {}
        }
    }
    fn imported(&self, p: &str) -> Json { self.x.manage.people.as_ref().and_then(|j| j.get("authors").arr().iter().find(|a| path(a) == p)).cloned().unwrap_or_default() }
    fn linked(&self, p: &str, u: &str) -> String { let a = self.imported(p); format!("{}’s {} now show as {u}’s.", a.s("name"), many(a.i("messages"), "message")) }
    /// Everyone here they could be.
    pub(super) fn link_choices(&self) -> Vec<(String, String)> {
        let by = self.x.manage.people.as_ref().map(|p| p.s("import_account")).unwrap_or_default();
        let mut v: Vec<_> = self.people.list.iter().filter(|p| !p.bot && p.user != by && !self.x.plugins.iter().any(|x| x.s("username") == p.user)).map(|p| (p.user.clone(), if p.nick.is_empty() || p.nick == p.user { p.user.clone() } else { format!("{} ({})", p.nick, p.user) })).collect();
        v.sort_by_key(|p| p.1.to_lowercase());
        v
    }
    pub(super) fn link_to(&mut self, u: &str) {
        let p = std::mem::take(&mut self.x.manage.linking);
        self.x.manage.picking = None;
        let a = self.imported(&p);
        let say = self.linked(&p, u);
        let n = a.i("messages");
        let what = match n { 0 => "Anything brought over for them".into(), 1 => "The 1 message".into(), n => format!("All {n}") };
        self.ask(Ask { what: "manage-link", arg: jobj! { "path": p, "user": u, "say": say }, title: format!("Give {}’s messages to {u}?", a.s("name")), text: format!("{what} will show as {u}’s, and {u} will be able to edit and delete them. You can unlink it again."), go: "Link", ..Default::default() }, &[]);
    }

    // ── Drawing it ───────────────────────────────────────────────────────────

    pub(super) fn more_page(&mut self, page: &str, at: Rect) -> f64 {
        let mut p = Pen { x: at.x, y: at.y + 34.0, w: at.w };
        match page { "look" => self.look_page(&mut p), "storage" => self.storage_page(&mut p), _ => self.imported_page(&mut p) }
        p.y
    }
    fn wait_or_red(&mut self, p: &mut Pen, here: bool) -> bool {
        let e = self.x.manage.err.clone();
        if !e.is_empty() { p.y += self.red(&e, p.x, p.y, p.w); } else if !here { self.g.text("Loading…", p.x, p.y, st(14.0, 400), muted()); p.y += 30.0; }
        !here
    }
    /// "Saved", and a button to do it; gives where it starts.
    fn save_line(&mut self, p: &mut Pen, new: bool, act: &'static str) {
        let busy = self.x.manage.saving;
        let w = self.main_button(p.x, p.y, if busy { "Saving…" } else { "Save changes" }, Act::Do(act, String::new()), new && !busy, accent());
        p.x += w + 10.0;
        if self.x.manage.saved && !new { self.g.icon("check", p.x + 2.0, p.y + 8.0, 16.0, GREEN); self.g.textc("Saved", p.x + 22.0, p.y + 16.0, st(13.6, 400), GREEN); }
    }

    fn look_page(&mut self, p: &mut Pen) {
        self.say(p, "The server’s own look. Members see it while they’re here, unless they’ve chosen their own in Settings › Appearance.");
        p.y += 16.0;
        let here = self.x.manage.look.is_some();
        if self.wait_or_red(p, here) { return; }
        let look = self.x.manage.look.as_ref().unwrap().look.clone();
        let b = r(p.x, p.y, 480f64.min(p.w), 250.0);
        self.paint_preview(b, &look);
        p.y += b.h + 20.0;
        self.look_colours(p, &look);
        self.tag(p, "Background Image");
        let has = self.x.manage.theme.as_ref().is_some_and(|t| t.i("bg_updated_at") > 0);
        let w = self.grey(p.x, p.y, "Choose Image", "", Act::Do("ss-pic", "background".into()), true);
        self.grey(p.x + w + 8.0, p.y, "Remove Image", "", Act::Do("ss-unpic", "background".into()), has);
        p.y += 44.0;
        self.say(p, "A picture goes up as soon as you choose it. Colors, blur and darken wait for Save.");
        p.y += 14.0;
        if has {
            for (k, t, most, id) in [("blur", "Blur", 100.0, "look-blur"), ("dim", "Darken", 90.0, "look-dim")] { self.tag(p, t); let n = look.i(k); self.slider(p, id, n as f64, 0.0, most, &format!("{n}%")); p.y += 6.0; }
        }
        p.y += 6.0;
        let new = self.unsaved_look();
        let x = p.x;
        self.save_line(p, new, "sm-save");
        // (On the right, so "Saved" has room.)
        let mut rx = x + p.w;
        for (t, act, on, w) in [("Reset to default", "sm-default", true, 138.0), ("Revert", "sm-revert", new, 80.0)] {
            rx -= w;
            let q = r(rx, p.y, w, 31.0);
            if on { self.button(t, q, 13.6, bg3(), ink(), Act::Do(act, String::new())); } else { self.g.round(q, 6.0, fade(bg3(), 0.45)); self.g.centre(t, q, st(13.6, 600), fade(ink(), 0.45)); }
            rx -= 8.0;
        }
        (p.x, p.y) = (x, p.y + 31.0);
    }

    fn storage_page(&mut self, p: &mut Pen) {
        self.say(p, "What the server’s files take up, and how big a file members can send.");
        p.y += 16.0;
        let d = self.x.manage.stored.clone();
        if self.wait_or_red(p, d.is_some()) { return; }
        let d = d.unwrap();
        let get = |k: &str| d.get(k).i("bytes") as f64;
        let total = d.i("total") as f64;
        let disk = Some(d.get("disk")).filter(|d| !d.is_null()).map(|d| (d.i("total") as f64, d.i("free") as f64));
        let mut parts = vec![("Uploaded files", get("uploads"), many(d.get("uploads").i("files"), "file"), accent()), ("Profile pictures, banners & bios", get("profiles"), many(d.get("profiles").i("files"), "file"), GREEN), ("Server icon, banner & theme", get("assets"), many(d.get("assets").i("files"), "file"), YELLOW), ("Message database", get("database"), "messages, members, roles…".into(), PURPLE)];
        if let Some((all, free)) = disk { parts.push(("Everything else on the disk", (all - free - total).max(0.0), String::new(), REST)); }
        let w = self.g.text(&size(total), p.x, p.y, st(20.8, 700), strong());
        self.g.text("used by Chriscord", p.x + w + 8.0, p.y + 7.0, st(13.6, 400), muted());
        self.tool("refresh", r(p.x + p.w - 28.0, p.y, 28.0, 28.0), 18.0, muted(), Act::Do("sm-again", String::new()), "Work it out again");
        p.y += 36.0;
        let bar = r(p.x, p.y, p.w, 14.0);
        self.g.round(bar, 7.0, bg3());
        self.g.push_round(bar, 7.0);
        let scale = disk.map_or(total, |d| d.0).max(1.0);
        let mut x = bar.x;
        // (Anything there is gets at least a sliver.)
        for (_, b, _, c) in &parts { let w = if *b > 0.0 { (bar.w * b / scale).max(4.0) } else { 0.0 }; self.g.rect(r(x, bar.y, w, bar.h), *c); x += w; }
        self.g.pop();
        p.y += 26.0;
        for (t, b, n, c) in &parts {
            self.g.round(r(p.x, p.y + 5.0, 10.0, 10.0), 3.0, *c);
            self.g.textc(t, p.x + 20.0, p.y + 10.0, st(14.08, 400), ink());
            let l = self.g.layout(&size(*b), st(14.08, 600), &[]);
            self.g.draw(&l, p.x + p.w - l.w, p.y + 10.0 - l.h / 2.0, strong());
            let l = self.g.layout(n, st(12.8, 400), &[]);
            self.g.draw(&l, p.x + p.w - 90.0 - l.w, p.y + 10.0 - l.h / 2.0, muted());
            p.y += 26.0;
        }
        if let Some((all, free)) = disk {
            p.y += 6.0;
            self.say(p, &format!("{} free of {} on this disk.", size(free), size(all)));
            if all > 0.0 && free / all < 0.1 { p.y += 6.0; self.words(p, "The disk is over 90% full — uploads may start failing.", 13.6, RED); }
        }
        self.sub(p, "Upload Limit");
        let now = d.i("max_upload_mb");
        if !self.owns_server() {
            self.words(p, &if now == 0 { "Files can be any size.".into() } else { format!("Files can be up to {now} MB each.") }, 14.08, ink());
            p.y += 4.0;
            return self.say(p, "Only the server’s owner can change it.");
        }
        self.tag(p, "Biggest file, in MB");
        self.input_box(LIMIT, r(p.x, p.y, 110.0, 37.0), "");
        let typed = self.limit();
        let mut x = p.x + 120.0;
        for (mb, t) in [(25, "25 MB"), (100, "100 MB"), (500, "500 MB"), (2048, "2 GB"), (0, "Unlimited")] {
            let w = self.g.layout(t, st(12.48, 600), &[]).w + 18.0;
            let q = r(x, p.y + 5.0, w, 27.0);
            self.button(t, q, 12.48, if typed == Some(mb) { accent() } else { bg3() }, if typed == Some(mb) { WHITE } else { ink() }, Act::Do("sm-mb", mb.to_string()));
            x += w + 6.0;
        }
        p.y += 45.0;
        self.say(p, "For each file; 0 means unlimited. Keep an eye on the free space above.");
        p.y += 14.0;
        let (x, new) = (p.x, self.unsaved_limit());
        self.save_line(p, new, "sm-limit");
        (p.x, p.y) = (x, p.y + 31.0);
    }

    fn imported_page(&mut self, p: &mut Pen) {
        self.say(p, "People whose messages came over from Discord. Until someone’s linked to them, their messages show under the name here. A member who clicks one of those names and picks “This is me” shows up here for you to approve.");
        p.y += 16.0;
        let d = self.x.manage.people.clone();
        if self.wait_or_red(p, d.is_some()) { return; }
        let d = d.unwrap();
        let mut v: Vec<&Json> = d.get("authors").arr().iter().collect();
        if v.is_empty() {
            let b = r(p.x, p.y, p.w, 56.0);
            self.g.dashed(b, 8.0, 1.0, line());
            self.g.centre("Nothing’s been brought over yet. chriscord-import does that.", b, st(12.8, 400), muted());
            p.y += 56.0;
            return;
        }
        // Whoever's being asked about first.
        let waits = |a: &Json| a.s("claimed_by").is_empty() && !a.get("requests").arr().is_empty();
        v.sort_by_key(|a| !waits(a));
        if v.len() > 6 {
            self.input_box(FIND, r(p.x, p.y, p.w, 37.0), "Find someone");
            p.y += 47.0;
            let f = self.boxes[&FIND].text.trim().to_lowercase();
            if !f.is_empty() { v.retain(|a| ["name", "handle", "placeholder", "claimed_by"].iter().any(|k| a.s(k).to_lowercase().contains(&f))); }
            if v.is_empty() { self.say(p, "Nobody by that name."); }
        }
        let view = self.g.clip();
        for a in v {
            let (by, id) = (a.s("claimed_by"), path(a));
            let asks: &[Json] = if by.is_empty() { a.get("requests").arr() } else { &[] };
            let b = r(p.x, p.y, p.w, 54.0 + asks.len() as f64 * 38.0);
            p.y += b.h + 8.0;
            let open = self.x.manage.picking.is_some() && self.x.manage.linking == id;
            // (There can be hundreds: only what's seen is drawn.)
            if !open && (b.bottom() < view.y || b.y > view.bottom()) { continue; }
            self.g.round(b, 8.0, line());
            self.g.round(b.grow(-1.0), 7.0, bg2());
            let shown = if by.is_empty() { a.s("placeholder") } else { by.clone() };
            self.avatar(&shown, b.x + 11.0, b.y + 10.0, 34.0, 14.0, 1.0);
            let right = if by.is_empty() { 168.0 } else { 76.0 };
            let w = b.w - 56.0 - right - 22.0;
            self.g.text(&a.s("name"), b.x + 56.0, b.y + 9.0, st(14.4, 600).max(w), strong());
            let n = many(a.i("messages"), "message");
            let more = if !by.is_empty() { format!("{n} · linked to {by}") } else { [Some(format!("@{}", a.s("handle"))).filter(|_| !a.s("handle").is_empty() && a.s("handle") != a.s("name")), Some(n), Some(format!("shown as {shown}")).filter(|_| shown != a.s("name"))].into_iter().flatten().collect::<Vec<_>>().join(" · ") };
            self.g.text(&more, b.x + 56.0, b.y + 29.0, st(12.48, 400).max(w), muted());
            let q = r(b.right() - right - 11.0, b.y + 11.0, right, 32.0);
            if by.is_empty() {
                self.g.round(q, 6.0, bg1());
                self.g.border(q, 6.0, 1.0, if open { accent() } else if self.hot(q) { accent_dim() } else { line() });
                self.g.textc("Link to a member…", q.x + 11.0, q.mid().1, st(13.1, 400), ink());
                self.g.icon("expand_more", q.right() - 25.0, q.mid().1 - 9.0, 18.0, muted());
                self.hit(q, Act::Do("sm-link", id.clone()), Cursor::Hand, "");
                if open { self.slides.insert("ss-joins", (q, 0.0, 0.0)); }
            } else { self.button("Unlink", q, 13.1, bg3(), ink(), Act::Do("sm-unlink", id.clone())); }
            for (i, k) in asks.iter().enumerate() {
                let y = b.y + 54.0 + i as f64 * 38.0;
                self.g.rect(r(b.x + 1.0, y, b.w - 2.0, 1.0), line());
                let u = k.s("username");
                let w = self.g.textc(&u, b.x + 14.0, y + 19.0, st(13.6, 600).max(180.0), strong());
                self.g.textc("says it’s them", b.x + 20.0 + w, y + 19.0, st(12.8, 400), muted());
                self.button("Decline", r(b.right() - 77.0, y + 6.0, 66.0, 27.0), 12.48, bg3(), ink(), Act::Do("sm-no", format!("{id}\0{}", k.s("public_key"))));
                self.button("Approve", r(b.right() - 149.0, y + 6.0, 66.0, 27.0), 12.48, accent(), WHITE, Act::Do("sm-yes", format!("{id}\0{u}")));
            }
        }
        let by = d.s("import_account");
        if !by.is_empty() { p.y += 6.0; self.say(p, &format!("The importer signed in as the member “{by}”. It holds the imported channels’ keys until it has passed them on, so keep it until everyone who should can read the history — then you can kick it.")); }
    }
}

#[cfg(test)]
#[test]
fn bits() {
    assert_eq!([812.0, 1024.0, 4404019.0, 31.5 * 1073741824.0, 5e15].map(size), ["812 B", "1.00 KB", "4.20 MB", "31.5 GB", "4547 TB"]);
    let i = Image::new(vec![0xff3366cc; 3000 * 1000], 3000, 1000);
    let (d, kind) = backdrop(&i.png()).unwrap();
    let o = Image::still(&d, 4000.0).unwrap();
    assert_eq!((o.w, o.h, kind), (1920.0, 640.0, "image/jpeg"));
    let i = Image::new(vec![0xff3366cc; 100], 10, 10);
    assert_eq!(Image::still(&backdrop(&i.png()).unwrap().0, 99.0).unwrap().w, 10.0, "never bigger");
}
