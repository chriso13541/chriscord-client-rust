//! Small things you do all day: text picked out over several messages, what
//! you've sent before, long pastes, panels made wider, servers put in order,
//! and a server shown as you left it.

use super::*;
use std::ops::Range;

/// A place in a text that can be picked out: which text, and where in it.
pub type Place = (String, usize);

/// A server as it was when you left it, for coming back to.
pub struct View { rooms: Vec<Room>, folded: HashSet<String>, board: String, chans: HashMap<String, Chan>, unread: HashMap<String, usize>, people: People, emoji: Vec<Emoji>, emoji_pics: HashMap<String, Pic>, stickers: Vec<Emoji>, sticker_pics: HashMap<String, Pic>, pics: HashMap<String, Pic>, lively: HashSet<String>, files: HashMap<String, (Pic, Instant)>, icons: HashMap<String, Pic>, info: Json, theme: Json, pic: Option<Arc<Vec<u8>>>, roles: menu::Roles, when: Instant }

/// A server being dragged to another place in the list (or on the rail).
pub struct Carry { pub domain: String, rail: bool, from: (f64, f64), off: f64, pub on: bool, /** The order as it'd be. */ pub order: Vec<String> }

/// What you've sent on this server; which of it's in the box, and what was there before.
#[derive(Default)]
pub struct Sent { key: String, list: Vec<String>, at: Option<(usize, String)> }
const SENT: usize = 50;
/// A paste longer than this is offered as a file.
const LONG: usize = 500;
/// How narrow and wide each panel goes, and what it is to start with.
pub const PANELS: [(&str, f64, f64, f64); 3] = [("rail", 44.0, 84.0, 56.0), ("side", 220.0, 520.0, 330.0), ("members", 160.0, 420.0, 200.0)];
/// The chat always keeps this much.
const CHAT: f64 = 360.0;
/// How many servers' views are kept, and how many of a channel's messages.
const VIEWS: usize = 8;
const KEPT: usize = 150;

impl App {
    // ── Picking out text ─────────────────────────────────────────────────────

    /// The place nearest a point, in whichever text that's on or beside.
    pub fn near(&self, p: (f64, f64)) -> Option<Place> {
        let mut best: Option<(&chat::Links, f64)> = None;
        for x in self.links.iter().filter(|x| !x.id.is_empty()) { let d = if p.1 < x.at.y { x.at.y - p.1 } else if p.1 > x.at.bottom() { p.1 - x.at.bottom() } else { 0.0 }; if best.is_none_or(|b| d < b.1) { best = Some((x, d)); } }
        let x = best?.0;
        let i = if p.1 < x.at.y { 0 } else if p.1 > x.at.bottom() { x.text.len() } else { x.l.index((p.0 - x.at.x).max(0.0), (p.1 - x.at.y).clamp(0.0, (x.at.h - 1.0).max(0.0)), &x.text).0 };
        Some((x.id.clone(), i))
    }
    pub fn pick_to(&mut self, p: (f64, f64)) {
        let (Some((from, _)), Some(to)) = (self.x.picked.clone(), self.near(p)) else { return };
        self.x.picked = Some((from, to));
        self.dirty = true;
    }
    /// Works out what's picked out, in the order things are on screen.
    pub fn pick_order(&mut self, place: impl Fn(&str) -> Option<usize>) {
        self.x.pick_span = self.x.picked.as_ref().and_then(|(a, b)| { let (a, b) = ((place(&a.0)?, a.1), (place(&b.0)?, b.1)); Some((a.min(b), a.max(b))) });
    }
    /// How much of the `n`th text is, if any.
    pub fn picked_in(&self, n: usize, len: usize) -> Option<Range<usize>> {
        let (a, b) = self.x.pick_span?;
        if n < a.0 || n > b.0 { return None; }
        let r = (if n == a.0 { a.1.min(len) } else { 0 })..(if n == b.0 { b.1.min(len) } else { len });
        (r.start < r.end).then_some(r)
    }
    /// The text that's picked out, with server emoji by name; a line or more for each message.
    pub fn picked_text(&self) -> Option<String> {
        if matches!(self.dialog, Some(Dialog::Text)) { return self.viewer_picked(); }
        let c = self.chans.get(&self.board)?;
        let place = |p: &Place| Some((c.msgs.iter().position(|m| m.id == p.0)?, p.1));
        let (a, b) = { let (a, b) = self.x.picked.as_ref()?; let (a, b) = (place(a)?, place(b)?); (a.min(b), a.max(b)) };
        let mut out: Vec<String> = vec![];
        for (n, m) in c.msgs.iter().enumerate().take(b.0 + 1).skip(a.0).filter(|m| !m.1.text.is_empty() && !m.1.system()) {
            let s = self.shown_text(&self.stickers_in(&m.text).0);
            let at = (if n == a.0 { a.1 } else { 0 })..(if n == b.0 { b.1 } else { usize::MAX });
            let mut t = String::new();
            for (i, c) in s.text.char_indices().filter(|c| at.contains(&c.0)) { match s.gaps.iter().find(|g| g.0 == i) { Some(g) => t += &format!(":{}:", self.emoji.iter().find(|e| e.id == g.1).map_or("", |e| &e.name)), None => t.push(c) } }
            if !t.is_empty() { out.push(t); }
        }
        Some(out.join("\n")).filter(|t| !t.is_empty())
    }
    /// Held past the top or bottom while picking: the rest comes into view.
    pub fn pick_tick(&mut self) {
        if !self.x.picking { return; }
        let (a, y) = (self.x.pick_area, self.mouse.1);
        let d = if y < a.y { a.y - y } else if y > a.bottom() { a.bottom() - y } else { return };
        let d = (d * 0.35).clamp(-40.0, 40.0);
        if matches!(self.dialog, Some(Dialog::Text)) { self.text_scroll_by(d); } else if let Some(c) = self.chans.get_mut(&self.board) { c.hold = None; c.scroll = (c.scroll + d).max(0.0); }
        let m = (self.mouse.0, y.clamp(a.y + 1.0, a.bottom() - 1.0));
        self.pick_to(m);
        self.tick_in(16);
    }

    // ── What you've sent ─────────────────────────────────────────────────────

    fn sent_path(&self) -> std::path::PathBuf { crate::prefs::account_dir(&self.slug).join("sent.json") }
    fn sent_load(&mut self) {
        let key = crate::net::host_port(&self.domain);
        if self.x.sent.key == key { return; }
        let j = std::fs::read_to_string(self.sent_path()).ok().and_then(|s| Json::parse(&s)).unwrap_or(Json::obj());
        self.x.sent = Sent { list: j.get(&key).arr().iter().map(|t| t.str().to_string()).filter(|t| !t.is_empty()).collect(), key, at: None };
    }
    pub fn sent_before(&mut self, t: &str) {
        if t.is_empty() || self.slug.is_empty() || self.domain.is_empty() { return; }
        self.sent_load();
        let s = &mut self.x.sent;
        s.at = None;
        if s.list.last().is_some_and(|l| l == t) { return; } // the same again isn't another
        s.list.push(t.into());
        if s.list.len() > SENT { s.list.remove(0); }
        let p = self.sent_path();
        let mut j = std::fs::read_to_string(&p).ok().and_then(|s| Json::parse(&s)).filter(|j| matches!(j, Json::Obj(_))).unwrap_or(Json::obj());
        j.set(&self.x.sent.key, self.x.sent.list.iter().map(Json::from).collect::<Vec<_>>());
        let _ = util::write_atomic(&p, j.to_string().as_bytes());
    }
    /// Up on the first line goes back through it, Down on the last forward;
    /// past the newest is what you were writing.
    pub fn sent_key(&mut self, k: K, m: Mods) -> bool {
        if self.focus != Some(Box_::Compose) || !matches!(k, K::Up | K::Down) || m.ctrl || m.shift || m.alt || self.dialog.is_some() { return false; }
        let f = &self.boxes[&Box_::Compose];
        if f.selected() { return false; }
        let (text, at) = (f.text.clone(), f.caret());
        self.sent_load();
        let s = &mut self.x.sent;
        let next = if k == K::Up {
            if text[..at].contains('\n') || s.list.is_empty() { return false; }
            let (i, draft) = s.at.take().unwrap_or((s.list.len(), text));
            (i.saturating_sub(1), draft)
        } else {
            if s.at.is_none() || text[at..].contains('\n') { return false; }
            let (i, draft) = s.at.take().unwrap();
            (i + 1, draft)
        };
        let t = s.list.get(next.0).cloned();
        let shown = t.clone().unwrap_or(next.1.clone());
        s.at = t.map(|_| next);
        self.field(Box_::Compose).set(&shown);
        self.x.sug = Default::default();
        self.last_key = Instant::now();
        self.dirty = true;
        true
    }
    pub fn sent_edited(&mut self) { self.x.sent.at = None; }

    // ── Long pastes ──────────────────────────────────────────────────────────

    /// It's pasted as usual; a long one is offered as a file instead.
    pub fn pasted(&mut self, t: &str, at: usize) {
        let t = t.replace("\r\n", "\n").replace('\r', "\n");
        if t.chars().count() > LONG { self.x.paste = Some((t, at)); }
    }
    pub fn paste_check(&mut self) { if self.x.paste.as_ref().is_some_and(|p| !self.boxes[&Box_::Compose].text.contains(&p.0)) { self.x.paste = None; } }
    /// The offer, above `bottom`; gives its height.
    pub fn paint_paste(&mut self, x: f64, bottom: f64, w: f64) -> f64 {
        let Some((t, _)) = &self.x.paste else { return 0.0 };
        let n = textfile::commas(t.chars().count());
        let b = r(x, bottom - 42.0, w, 36.0);
        self.g.round(b, 8.0, bg2());
        self.g.border(b, 8.0, 1.0, line());
        let cy = b.mid().1;
        self.g.icon("description", b.x + 12.0, cy - 9.0, 18.0, muted());
        let t = format!("That’s a long paste ({n} characters).");
        let s = t.find(&n).unwrap_or(0);
        let l = self.g.layout(&t, st(13.1, 400).max(b.w - 220.0), &[(s..s + n.len(), Mark::Bold), (s..s + n.len(), Mark::Color(strong()))]);
        self.g.draw(&l, b.x + 38.0, cy - l.h / 2.0, muted());
        self.button("Send as a .txt file", r(b.right() - 38.0 - 132.0, cy - 12.5, 132.0, 25.0), 12.48, accent(), WHITE, Act::Do("paste-file", String::new()));
        self.tool("close", r(b.right() - 32.0, cy - 12.0, 24.0, 24.0), 16.0, muted(), Act::Do("paste-keep", String::new()), "Keep it as a message");
        42.0
    }
    fn paste_file(&mut self) {
        let Some((t, at)) = self.x.paste.take() else { return };
        // Out of the box again, wherever it's got to; what else was typed stays.
        let v = self.boxes[&Box_::Compose].text.clone();
        let from = if v.get(at..).is_some_and(|r| r.starts_with(&t)) { Some(at) } else { v.find(&t) };
        if let Some(i) = from { self.field(Box_::Compose).replace(i..i + t.len(), ""); if self.boxes[&Box_::Compose].text.trim().is_empty() { self.field(Box_::Compose).take(); } self.typed_in(Box_::Compose); }
        self.add_file("message.txt".into(), crate::files::Source::Bytes(Arc::new(t.into_bytes())));
    }

    // ── Panels ───────────────────────────────────────────────────────────────

    /// How wide a panel is: as it was made, if the chat still has its room.
    pub fn panel(&self, name: &str) -> f64 {
        let p = PANELS.iter().find(|p| p.0 == name).unwrap();
        let w = self.prefs.get("panels").i(name) as f64;
        (if w > 0.0 { w } else { p.3 }).clamp(p.1, p.2)
    }
    /// The same three, squeezed to fit a window this wide.
    pub fn panels(&self, all: f64, rail: f64, members: bool) -> (f64, f64) {
        let (side, mem) = (self.panel("side"), if members { self.panel("members") } else { 0.0 });
        let over = (rail + side + mem + CHAT - all).max(0.0);
        let s = (side - over).max(PANELS[1].1.min(side)).min((all * 0.45).max(120.0));
        let over = (rail + s + mem + CHAT - all).max(0.0);
        (s.floor(), (mem - over).max(if members { PANELS[2].1 } else { 0.0 }).floor())
    }
    /// The edge of one, to drag (twice quickly: back to how it was).
    pub fn edge(&mut self, name: &'static str, x: f64, a: Rect) {
        let b = r(x - 3.0, a.y, 6.0, a.h);
        if self.x.sizing.as_ref().is_some_and(|s| s.0 == name) || self.hot(b) && self.x.sizing.is_none() && self.x.carry.is_none() && !self.x.picking { self.g.rect(r(x - 1.0, a.y, 2.0, a.h), accent()); }
        self.hit(b, Act::Do("panel", name.into()), Cursor::EdgeX, "");
    }
    fn panel_set(&mut self, name: &str, w: f64) {
        let p = PANELS.iter().find(|p| p.0 == name).unwrap();
        let rail = if self.rail_hidden() { chat::STRIP } else { self.panel("rail") };
        let others: f64 = [("rail", rail), ("side", self.panel("side")), ("members", if self.members { self.panel("members") } else { 0.0 })].iter().filter(|o| o.0 != name).map(|o| o.1).sum();
        let w = w.min(self.g.w - others - CHAT).clamp(p.1, p.2).round();
        self.prefs.at("panels").set(name, w as i64);
        self.dirty = true;
    }
    /// The mouse moved: a panel's edge, or a server, may be going with it.
    pub fn dragged(&mut self) -> bool {
        let m = self.mouse;
        if let Some((name, x, w)) = self.x.sizing { self.panel_set(name, if name == "members" { w + x - m.0 } else { w + m.0 - x }); return true; }
        let Some(c) = &mut self.x.carry else { return false };
        if !c.on { if (m.0 - c.from.0).abs() < 5.0 && (m.1 - c.from.1).abs() < 5.0 { return true; } c.on = true; self.win.set_cursor(Cursor::Arrow); }
        // Before the first whose middle is below the dragged one's.
        let spots: Vec<(String, Rect)> = self.hits.iter().filter_map(|h| if let Act::Server(i) = h.act { Some((self.servers.get(i)?.domain.clone(), h.at)) } else { None }).collect();
        let c = self.x.carry.as_mut().unwrap();
        let size = spots.iter().map(|s| s.1.h).fold(0.0, f64::max);
        let mid = m.1 - c.off + size / 2.0;
        // (The places themselves stay put, whatever's in them.)
        let mut tops: Vec<f64> = spots.iter().map(|s| s.1.mid().1).collect();
        tops.sort_by(f64::total_cmp);
        let at = tops.iter().position(|t| mid < *t + (tops.get(1).zip(tops.first()).map_or(size, |(b, a)| b - a)) / 2.0).unwrap_or(tops.len().saturating_sub(1));
        let first = c.order.iter().position(|d| spots.iter().any(|s| s.0 == *d)).unwrap_or(0);
        let Some(i) = c.order.iter().position(|d| *d == c.domain) else { return true };
        let d = c.order.remove(i);
        c.order.insert((first + at).min(c.order.len()), d);
        self.dirty = true;
        true
    }
    pub fn carry(&mut self, domain: &str, top: f64, rail: bool) { let m = self.mouse; self.x.carry = Some(Carry { domain: domain.into(), rail, from: m, off: m.1 - top, on: false, order: self.servers.iter().map(|s| s.domain.clone()).collect() }); }
    /// Let go: the panel's width is kept, the servers' order is, or it was only a click.
    pub fn dropped(&mut self) {
        if self.x.sizing.take().is_some() { self.save_prefs(); self.dirty = true; }
        let Some(c) = self.x.carry.take() else { return };
        self.dirty = true;
        if !c.on { if c.rail { if let Some(i) = self.servers.iter().position(|s| s.domain == c.domain) { self.act(Act::Join(i)); } } return; }
        if c.order.iter().ne(self.servers.iter().map(|s| &s.domain)) {
            self.servers.sort_by_key(|s| c.order.iter().position(|d| *d == s.domain).unwrap_or(usize::MAX));
            self.send(Cmd::OrderServers(c.order));
        }
    }
    /// The servers in the order they're shown in, each with its place in the list.
    pub fn in_order(&self) -> Vec<(usize, Server)> {
        let mut v: Vec<(usize, Server)> = self.servers.iter().cloned().enumerate().collect();
        if let Some(c) = self.x.carry.as_ref().filter(|c| c.on) { v.sort_by_key(|s| c.order.iter().position(|d| *d == s.1.domain).unwrap_or(usize::MAX)); }
        v
    }
    /// Where a server in a list is drawn, whose place is at `y`: with the
    /// mouse while it's dragged, and gliding to a new place otherwise.
    pub fn slot(&mut self, key: &str, y: f64, rail: bool) -> (f64, bool) {
        if let Some(c) = self.x.carry.as_ref().filter(|c| c.on && c.rail == rail && c.domain == key) { let y = self.mouse.1 - c.off; self.x.slots.insert((rail, key.into()), (y, Instant::now())); return (y, true); }
        let (old, t) = self.x.slots.get(&(rail, key.to_string())).copied().unwrap_or((y, Instant::now()));
        let dt = t.elapsed().as_secs_f64() * 1000.0;
        // (Not drawn for a while: it was never somewhere else.)
        let v = if !self.smooth() || dt > 400.0 || (old - y).abs() < 0.5 { y } else { self.x.motion.on = true; y + (old - y) * (-dt.min(50.0) / 55.0).exp() };
        self.x.slots.insert((rail, key.into()), (v, Instant::now()));
        (v, false)
    }

    // ── Servers as you left them ─────────────────────────────────────────────

    pub fn view_save(&mut self) {
        if self.domain.is_empty() || self.rooms.is_empty() { return; }
        let mut chans = std::mem::take(&mut self.chans);
        chans.retain(|_, c| c.loaded && !c.old && !c.msgs.is_empty());
        for c in chans.values_mut() { if c.msgs.len() > KEPT { c.msgs.drain(..c.msgs.len() - KEPT); c.start = false; } c.coming.clear(); (c.older, c.newer, c.hold, c.kept, c.scroll) = (false, false, None, None, 0.0); }
        let mut files = std::mem::take(&mut self.files);
        let size = |p: &Pic| if let Pic::Got(i) = p { i.px.len() * 4 } else { 0 };
        files.retain(|_, f| matches!(f.0, Pic::Got(_)));
        if files.values().map(|f| size(&f.0)).sum::<usize>() > 96 << 20 { files.clear(); }
        fn got(m: &mut HashMap<String, Pic>) -> HashMap<String, Pic> { let mut m = std::mem::take(m); m.retain(|_, p| matches!(p, Pic::Got(_))); m }
        let mut icons = got(&mut self.x.icons);
        self.x.icons = icons.extract_if(|k, _| k.starts_with("server:")).collect();
        let v = View { rooms: std::mem::take(&mut self.rooms), folded: self.folded.clone(), board: self.board.clone(), chans, unread: std::mem::take(&mut self.unread), people: std::mem::take(&mut self.people), emoji: std::mem::take(&mut self.emoji), emoji_pics: got(&mut self.emoji_pics), stickers: std::mem::take(&mut self.x.stickers), sticker_pics: got(&mut self.x.sticker_pics), pics: got(&mut self.pics), lively: self.x.lively.clone(), files, icons, info: std::mem::take(&mut self.x.info), theme: self.server_theme.clone(), pic: self.server_pic.clone(), roles: std::mem::take(&mut self.roles), when: Instant::now() };
        self.x.views.insert(crate::net::host_port(&self.domain), v);
        // The pictures of only the last few, and no more servers than this.
        let mut order: Vec<(Instant, String)> = self.x.views.iter().map(|v| (v.1.when, v.0.clone())).collect();
        order.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, k) in order.iter().skip(3) { if let Some(v) = self.x.views.get_mut(k) { v.files.clear(); } }
        for (_, k) in order.iter().skip(VIEWS) { self.x.views.remove(k); }
    }
    /// A removed server: nothing of it's kept.
    pub fn view_forget(&mut self, domain: &str) { self.x.views.remove(&crate::net::host_port(domain)); }
    /// Puts a server back as it was, to be brought up to date from there.
    pub fn view_back(&mut self) {
        let Some(v) = self.x.views.remove(&crate::net::host_port(&self.domain)) else { return };
        (self.rooms, self.folded, self.board, self.chans, self.unread, self.people, self.emoji, self.emoji_pics, self.pics, self.files) = (v.rooms, v.folded, v.board, v.chans, v.unread, v.people, v.emoji, v.emoji_pics, v.pics, v.files);
        (self.x.stickers, self.x.sticker_pics, self.x.lively, self.x.info, self.server_theme, self.server_pic, self.roles) = (v.stickers, v.sticker_pics, v.lively, v.info, v.theme, v.pic, v.roles);
        self.x.icons.extend(v.icons);
        let t = Instant::now();
        self.files.values_mut().for_each(|f| f.1 = t);
        self.dress();
        let b = self.board.clone();
        if !b.is_empty() { self.open(b); }
    }

    pub fn everyday_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "panel" => {
                let p = PANELS.iter().find(|p| p.0 == arg).unwrap();
                // Twice quickly: as it was to begin with.
                if self.x.edge_at.as_ref().is_some_and(|e| e.0 == p.0 && e.1.elapsed() < Duration::from_millis(400)) { self.prefs.at("panels").remove(p.0); self.x.edge_at = None; self.save_prefs(); return true; }
                self.x.edge_at = Some((p.0, Instant::now()));
                let w = match p.0 { "side" => self.x.widths.0, "members" => self.x.widths.1, n => self.panel(n) };
                self.x.sizing = Some((p.0, self.mouse.0, w));
            }
            "paste-file" => self.paste_file(),
            "paste-keep" => { self.x.paste = None; self.focus(Some(Box_::Compose)); }
            "ob-skip" => self.skip_file(arg.parse().unwrap_or(0)),
            _ => return false,
        }
        true
    }

    // ── Spoilers ─────────────────────────────────────────────────────────────

    /// Spoilers you've looked behind, for good: by server and file, as the
    /// Go client has them.
    pub fn spoiler_key(&self, url: &str) -> String { format!("{}|{url}", crate::net::host_port(&self.domain)) }
    pub fn spoilers_load() -> HashSet<String> { std::fs::read_to_string(spoilers()).ok().and_then(|s| Json::parse(&s)).map(|j| j.arr().iter().map(|k| k.str().to_string()).collect()).unwrap_or_default() }
    pub fn reveal(&mut self, url: &str) {
        let k = self.spoiler_key(url);
        if !self.x.shown.insert(k.clone()) { return; }
        // (The file keeps them in order, for the oldest to go first.)
        let mut v: Vec<String> = std::fs::read_to_string(spoilers()).ok().and_then(|s| Json::parse(&s)).map(|j| j.arr().iter().map(|k| k.str().to_string()).collect()).unwrap_or_default();
        v.retain(|x| *x != k);
        v.push(k);
        let n = v.len().saturating_sub(5000);
        let _ = util::write_atomic(&spoilers(), Json::Arr(v[n..].iter().map(Json::from).collect()).to_string().as_bytes());
    }
}
fn spoilers() -> std::path::PathBuf { util::config_dir().join("chriscord_rust_spoilers.json") }

// ── The window between runs, and the tray ────────────────────────────────────

/// How it opens: at sign-in, minimised or in the tray if that's been asked.
/// The second says the tray's icon is wanted at all.
pub fn starting() -> (win::Start, bool) {
    let w = crate::prefs::window();
    let tray = w.b("minimize_to_tray");
    (if !w.b("start_minimized") || !crate::once::at_sign_in() { win::Start::Shown } else if tray && !cfg!(target_os = "macos") { win::Start::Hidden } else { win::Start::Minimised }, tray)
}
/// Where the window was last; or the Go client's, the first time.
pub fn was_at(own: &Json) -> Option<win::Place> {
    let read = |j: &Json| {
        let n = |k: &str| j.i(k) as i32;
        let (w, h) = (n("right").checked_sub(n("left"))?, n("bottom").checked_sub(n("top"))?);
        ((200..20_000).contains(&w) && (200..20_000).contains(&h)).then(|| win::Place { x: n("left"), y: n("top"), w: w as u32, h: h as u32, max: j.b("maximized") })
    };
    read(own.get("placement")).or_else(|| read(crate::prefs::window().get("placement")))
}

impl App {
    pub fn tray_start(&mut self, on: bool) {
        let post = self.post.clone();
        tray::start(Arc::new(move |s| post(Note::Tray(s))));
        #[cfg(unix)]
        { let post = self.post.clone(); crate::once::listen(move || post(Note::Tray(tray::Said::Open))); }
        if on { tray::show(true); }
        if self.win.hidden && !self.win.can_hide() { self.win.reveal(); self.win.minimise(); }
        self.unseen = self.win.hidden;
    }
    /// Whether closing the window leaves it running.
    pub fn to_tray(&self) -> bool { tray::there() && self.win.can_hide() && crate::prefs::window().b("minimize_to_tray") }
    pub fn tray_said(&mut self, s: tray::Said) {
        match s { tray::Said::Open => self.show_window(), tray::Said::Quit => self.quit(), tray::Said::Changed => {} }
    }
    /// To the tray. Out of a call the server's signed off from, so you show
    /// as offline; the window coming back connects again.
    pub fn hide(&mut self) {
        self.keep_place();
        self.menu = None;
        self.win.hide();
        if self.screen == Screen::Chat && self.call.is_none() {
            let key = self.servers.iter().find(|s| s.domain == self.domain).map(|s| s.key.clone()).unwrap_or_default();
            self.x.signed_off = Some((self.domain.clone(), key));
            self.send(Cmd::Disconnect);
        }
    }
    pub fn show_window(&mut self) {
        self.win.reveal();
        self.x.lost = None;
        if let Some((domain, key)) = self.x.signed_off.take().filter(|_| self.screen == Screen::Servers && self.joining.is_empty()) {
            self.joining = domain.clone();
            self.send(Cmd::Connect { domain, key });
        }
    }
    /// Ends it, whatever closing the window does: for the tray's Quit, and
    /// anything that has to start it again. Says goodbye first, so the server
    /// doesn't wait for us.
    pub fn quit(&mut self) -> ! {
        self.keep_place();
        tray::remove();
        if self.call.is_some() { self.send(Cmd::Leave); }
        self.send(Cmd::Disconnect);
        std::thread::sleep(Duration::from_millis(if self.screen == Screen::Chat || self.call.is_some() { 120 } else { 0 }));
        std::process::exit(0)
    }
    pub fn tray_tick(&mut self) {
        if self.win.moved && self.x.kept_at.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) { self.keep_place(); }
        // Hidden, and nothing to open it with (the panel may still be
        // starting, or starting again): on the taskbar, if that lasts.
        if !self.win.hidden || tray::there() { self.x.lost = None; return; }
        if self.x.lost.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(20) { self.show_window(); self.win.minimise(); }
    }
    fn keep_place(&mut self) {
        self.x.kept_at = Some(Instant::now());
        let Some(p) = self.win.placed() else { return };
        let j = crate::jobj! { "left": p.x as i64, "top": p.y as i64, "right": p.x as i64 + p.w as i64, "bottom": p.y as i64 + p.h as i64, "maximized": p.max };
        if *self.prefs.get("placement") == j { return; }
        self.prefs.set("placement", j);
        let _ = util::write_atomic(&prefs_path(), self.prefs.pretty().as_bytes());
    }
}

#[cfg(test)]
#[test]
fn places() {
    let j = |s: &str| Json::parse(s).unwrap();
    let p = was_at(&j(r#"{"placement":{"left":-1900,"top":40,"right":-700,"bottom":840,"maximized":true}}"#)).unwrap();
    assert_eq!(p, win::Place { x: -1900, y: 40, w: 1200, h: 800, max: true });
}
