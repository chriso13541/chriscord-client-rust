//! The chat screen: servers, channels, messages, members.

use super::*;
use std::ops::Range;
use std::rc::Rc;

/// A text on screen, for finding what's under the mouse in it, and for
/// picking out words (`id` is the message it's from, or "").
pub struct Links { pub id: String, pub at: Rect, pub l: Rc<Layout>, pub text: String, pub spots: extra::Spots }

/// What's left of the rail when it's put away.
pub const STRIP: f64 = 14.0;
const BODY: f64 = 21.6; // a line of message text

/// Web links in a message: not the punctuation that ends a sentence, nor a
/// closing bracket that was opened before the link.
pub fn find_links(t: &str) -> Vec<(Range<usize>, String)> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(i) = t[from..].find("http").map(|i| i + from) {
        let rest = &t[i..];
        let Some(head) = ["https://", "http://"].into_iter().find(|h| rest.starts_with(h)) else { from = i + 4; continue };
        let mut u = &rest[..rest.find(|c: char| c.is_whitespace() || "<>\"".contains(c)).unwrap_or(rest.len())];
        while let Some(c) = u.chars().next_back() {
            let open = match c { ')' => '(', ']' => '[', '}' => '{', '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' => ' ', _ => break };
            if open != ' ' && u.matches(open).count() >= u.matches(c).count() { break; }
            u = &u[..u.len() - c.len_utf8()];
        }
        from = i + u.len().max(4);
        if u.len() > head.len() { out.push((i..i + u.len(), u.to_string())); }
    }
    out
}

fn is_emoji(c: char) -> bool { matches!(c as u32, 0x200d | 0xfe0f | 0x20e3 | 0x2190..=0x21ff | 0x2300..=0x23ff | 0x25a0..=0x27bf | 0x2900..=0x297f | 0x2b00..=0x2bff | 0x1f000..=0x1faff | 0xe0020..=0xe007f) }
/// One to three emoji (a server's own count, as gaps) and nothing else.
fn emoji_only(t: &str) -> bool {
    let (mut n, mut joined, mut flag) = (0, false, false);
    for c in t.chars().filter(|c| !c.is_whitespace()) {
        let part = matches!(c as u32, 0xfe0f | 0x20e3 | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f);
        if c != super::emoji::GAP && !is_emoji(c) { return false; }
        let half = matches!(c as u32, 0x1f1e6..=0x1f1ff);
        if !(part || joined || c == '\u{200d}' || (half && flag)) { n += 1; }
        flag = half && !flag;
        joined = c == '\u{200d}';
    }
    (1..=3).contains(&n)
}

/// Draws the emoji in a text at the size the Go client's pictures of them
/// have: 1.7 times the words' size, hanging 0.45 below the line.
pub fn emoji_marks(t: &str, size: f64) -> Marks {
    let big = |c: char| c as u32 >= 0x1f000;
    let mut at: Vec<Range<usize>> = vec![];
    if t.is_ascii() { return vec![]; }
    let mut cs = t.char_indices().peekable();
    while let Some((i, c)) = cs.next() {
        let next = cs.peek().map(|n| n.1);
        if !big(c) && !(is_emoji(c) && next == Some('\u{fe0f}')) && !matches!(c as u32, 0x200d | 0xfe0f) { continue; }
        let end = i + c.len_utf8();
        match at.last_mut() { Some(r) if r.end == i => r.end = end, _ if matches!(c as u32, 0x200d | 0xfe0f) => {} _ => at.push(i..end) }
    }
    let font = size * 1.7 / super::emoji::EM;
    let marks = [Mark::Size((font * 100.0) as u32), Mark::Rise(((font * 275.0 / 1024.0 - size * 0.45) * 100.0) as i32), Mark::Apart((size * 10.0) as i32), Mark::Upright];
    at.into_iter().flat_map(|r| marks.clone().map(|m| (r.clone(), m))).collect()
}

/// Where `@name` is said in a text (as a word of its own).
fn mentions(t: &str, name: &str) -> Vec<Range<usize>> {
    if name.is_empty() { return vec![]; }
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    t.match_indices('@').filter_map(|(i, _)| {
        let end = i + 1 + name.len();
        (t.get(i + 1..end)?.eq_ignore_ascii_case(name) && !word(t[..i].chars().next_back()) && !word(t[end..].chars().next())).then_some(i..end)
    }).collect()
}

fn grouped(prev: Option<&Msg>, m: &Msg) -> bool {
    prev.is_some_and(|p| p.user == m.user && !m.pinned && m.reply_to.is_empty() && m.kind.is_empty() && p.kind.is_empty() && !m.unverified && !p.unverified && p.state != State::Forged && m.state != State::Forged && (0..420).contains(&(m.at - p.at)))
}
fn same_day(a: i64, b: i64) -> bool { let (a, b) = (util::local(a), util::local(b)); (a.y, a.mon, a.d) == (b.y, b.mon, b.d) }

impl App {
    pub fn pings(&self, m: &Msg) -> bool { !mentions(&m.text, &self.me).is_empty() || !mentions(&m.text, "everyone").is_empty() || m.reply.as_ref().is_some_and(|r| r.user == self.me) }
    pub fn spots(&mut self, id: String, at: Rect, l: Rc<Layout>, text: &str, spots: extra::Spots) { let seen = at.meet(&self.g.clip()); if seen.h > 0.0 && seen.w > 0.0 { self.links.push(Links { id, at, l, text: text.into(), spots }); } }
    /// What a click on the words under a point does.
    pub fn link_at(&self, p: (f64, f64)) -> Option<Act> {
        if self.menu.is_some() { return None; }
        let x = self.links.iter().find(|x| x.at.has(p))?;
        let (i, on) = x.l.index(p.0 - x.at.x, p.1 - x.at.y, &x.text);
        x.spots.iter().find(|l| on && l.0.contains(&i)).map(|l| l.1.clone())
    }

    pub fn chat(&mut self, a: Rect) {
        // The rail and the channels slide; what's beside them is where it'll
        // end up straight away, so its messages are only set once.
        let end = if self.rail_hidden() { STRIP } else { self.panel("rail") };
        let rail = if self.x.sizing.is_some() { end } else { self.size("rail", end, 200.0).round() };
        self.x.rail = rail;
        let found = self.x.res.mode != results::Mode::None;
        let (side, mem) = self.panels(a.w, end, self.members && !found);
        let left = r(a.x + rail, a.y, side, a.h);
        self.sidebar(left);
        if self.backdrop.is_some() { self.tint(r(a.x, a.y, rail, a.h), fade(bg0(), 0.45)); }
        self.rail(r(a.x, a.y, rail, a.h));
        self.g.push(r(left.right(), a.y, a.right() - left.right(), a.h));
        let main = r(a.x + end + side, a.y, a.w - end - side, a.h);
        if self.backdrop.is_some() && main.x > left.right() { self.tint(r(left.right(), a.y, main.x - left.right(), a.h), fade(bg0(), 0.45)); }
        if rail == end && rail > STRIP { self.edge("rail", left.x, left); }
        self.edge("side", left.right(), left);
        if !self.in_call_here() { self.x.stage.view = false; }
        if self.x.stage.view {
            if self.backdrop.is_some() { let c = fade(bg0(), 0.45); self.tint(main, c); }
            self.call_header(r(main.x, main.y, main.w, 48.0));
            self.stage(r(main.x, main.y + 48.0, main.w, main.h - 48.0));
            self.g.pop();
            return;
        }
        let mw = if found { results::WIDE.min(main.w * 0.6) } else if self.members && main.w > 480.0 { mem } else { 0.0 };
        self.x.widths = (side, if found { self.x.widths.1 } else { mw });
        if self.backdrop.is_some() { let c = fade(bg0(), 0.45); self.tint(r(main.x, main.y, main.w - mw, main.h), c); if mw > 0.0 { self.tint(r(main.right() - mw, main.y, mw, 48.0), c); } }
        self.header(r(main.x, main.y, main.w, 48.0));
        let mut y = main.y + 48.0;
        if self.offline { y += self.strip(r(main.x, y, main.w - mw, 30.0), "Connection lost — reconnecting…", YELLOW); }
        if !self.warning.is_empty() { let w = self.warning.clone(); let h = self.strip(r(main.x, y, main.w - mw, 30.0), &w, RED); self.hit(r(main.x, y, main.w - mw, h), Act::Do("list-open", String::new()), Cursor::Hand, "Open the member list"); y += h; }
        y += self.list_strip(r(main.x, y, main.w - mw, 30.0));
        y += self.stage(r(main.x, y, main.w - mw, main.bottom() - y));
        let col = r(main.x, y, main.w - mw, main.bottom() - y);
        let input = self.composer(col);
        self.messages(r(col.x, col.y, col.w, col.h - input));
        if self.dropping && !self.board.is_empty() { self.paint_drop(col.grow(-2.0)); }
        if mw > 0.0 { let b = self.slide(r(main.right() - mw, main.y + 48.0, mw, main.h - 48.0)); if found { self.results_panel(b) } else { self.member_list(b); self.edge("members", b.x, r(b.x, main.y + 48.0, b.w, b.h)); } }
        self.g.pop();
        self.paint_suggest(self.x.box_rect);
        self.paint_offers(main);
    }

    pub fn strip(&mut self, a: Rect, t: &str, c: Col) -> f64 {
        let l = self.g.layout(t, st(13.0, 600).wrap(a.w - 60.0, 18.0), &[]);
        let a = r(a.x, a.y, a.w, l.h + 12.0);
        self.g.rect(a, fade(c, 0.14));
        self.g.icon("warning", a.x + 16.0, a.y + 7.0, 16.0, c);
        self.g.draw(&l, a.x + 40.0, a.y + 6.0, c);
        a.h
    }

    pub fn rail_hidden(&self) -> bool { self.prefs.b("rail_hidden") }
    fn rail(&mut self, a: Rect) {
        if a.w <= STRIP {
            // A strip, and a small ledge with an arrow: one shape, all of it a button.
            let hot = self.hot(a) || self.hot(r(a.x, a.y, 30.0, 30.0));
            let l = r(a.x, a.y, 30.0, 30.0);
            self.g.corners(l, [0.0, 0.0, 10.0, 0.0], line());
            self.g.corners(r(l.x, l.y, 29.0, 29.0), [0.0, 0.0, 9.0, 0.0], bg0());
            self.g.rect(r(a.right() - 1.0, l.bottom(), 1.0, a.h - 30.0), line());
            self.g.rect(r(a.x, l.bottom() - 1.0, a.w - 1.0, 1.0), bg0());
            self.g.icon("chevron_right", l.x + 10.0, l.y + 7.0, 15.0, if hot { strong() } else { muted() });
            for b in [a, l] { self.hit(b, Act::Do("rail", String::new()), Cursor::Hand, "Show the server list"); }
            return;
        }
        self.g.rect(r(a.right() - 1.0, a.y, 1.0, a.h), line());
        self.g.push(r(a.x, a.y, a.w - 1.0, a.h));
        let w = self.panel("rail").max(if self.x.sizing.is_some() { 0.0 } else { a.w });
        self.rail_items(r(a.right() - w, a.y, w, a.h));
        self.g.pop();
    }
    fn rail_items(&mut self, a: Rect) {
        self.tool("chevron_left", r(a.x + 6.0, a.y + 6.0, a.w - 13.0, 24.0), 18.0, muted(), Act::Do("rail", String::new()), "Hide the server list");
        let mut y = a.y + 36.0;
        let mid = a.x + ((a.w - 41.0) / 2.0).round();
        let mut held = None;
        for (i, s) in self.in_order() {
            let at = r(mid, y, 40.0, 40.0);
            self.hit(r(a.x, y - 4.0, a.w - 4.0, 48.0), Act::Server(i), Cursor::Hand, "");
            let (top, carried) = self.slot(&s.domain, y, true);
            if carried { self.g.dashed(at, 12.0, 2.0, accent()); held = Some(s); y += 48.0; continue; }
            let b = r(mid, top, 40.0, 40.0);
            let (on, hot) = (s.domain == self.domain, self.hot(b) && self.x.carry.is_none());
            let h = if on { 32.0 } else if hot { 16.0 } else { 0.0 };
            if h > 0.0 { self.g.corners(r(a.x, b.mid().1 - h / 2.0, 4.0, h), [0.0, 4.0, 4.0, 0.0], strong()); }
            self.server_icon(&s.domain, &s.name, b, if on || hot { 12.0 } else { 20.0 }, 16.0);
            if self.joining == s.domain { self.g.round(b, 12.0, 0x0e1117aa); }
            if self.call.as_ref().is_some_and(|c| c.domain == s.domain) { let (cx, cy) = (b.right() - 3.0, b.bottom() - 3.0); self.g.circle(cx, cy, 10.0, bg0()); self.g.circle(cx, cy, 8.0, GREEN); self.g.icon("volume_up", cx - 5.5, cy - 5.5, 11.0, WHITE); }
            y += 48.0;
            if y > a.bottom() - 70.0 { break; }
        }
        self.g.round(r(mid + 6.25, y, 27.5, 2.0), 1.0, line());
        let b = r(mid, y + 10.0, 40.0, 40.0);
        let hot = self.hot(b);
        self.g.round(b, if hot { 12.0 } else { 20.0 }, if hot { GREEN } else { bg2() });
        self.g.icon("add", b.x + 12.0, b.y + 12.0, 16.0, if hot { strong() } else { GREEN });
        self.hit(b, Act::AddServer, Cursor::Hand, "Add a server");
        if let Some(s) = held { let top = self.slot(&s.domain, 0.0, true).0; let b = r(mid, top, 40.0, 40.0); self.shadow(b, 12.0); self.server_icon(&s.domain, &s.name, b, 12.0, 16.0); }
    }

    /// A small round-cornered icon button.
    pub fn tool(&mut self, icon: &str, b: Rect, size: f64, c: Col, act: Act, tip: &'static str) {
        let hot = self.hot(b);
        if hot { self.g.round(b, 4.0, bg3()); }
        self.g.icon(icon, b.mid().0 - size / 2.0, b.mid().1 - size / 2.0, size, if hot && c == muted() { ink() } else { c });
        self.hit(b, act, Cursor::Hand, tip);
    }

    fn sidebar(&mut self, a: Rect) {
        let pane = self.pane();
        self.tint(a, pane);
        self.g.rect(r(a.right() - 1.0, a.y, 1.0, a.h), line());
        let top = self.sidebar_top(a);
        let bar = self.bar_height();
        let whole = r(a.x + 8.0, a.bottom() - 65.0 - bar, a.w - 17.0, 57.0 + bar);
        let dock = r(whole.x, a.bottom() - 65.0, whole.w, 57.0);
        let seen = r(a.x, a.y + top + 1.0, a.w - 1.0, whole.y - a.y - top - 9.0);
        self.g.push(seen);
        self.x.side.0 = self.x.side.0.clamp(0.0, self.x.side.1);
        let mut y = a.y + top + 9.0 - self.x.side.0;
        let begin = y;
        self.x.chan_spots.clear();
        let rooms = std::mem::take(&mut self.rooms);
        for (i, room) in rooms.iter().enumerate() {
            if i > 0 { y += 16.0; }
            let h = r(a.x + 4.0, y, a.w - 9.0, 25.0);
            let hot = self.hot(h);
            if hot { self.g.round(h, 4.0, bg3()); }
            let open = !self.folded.contains(&room.name);
            let c = if hot { ink() } else { muted() };
            self.g.icon(if open { "expand_more" } else { "chevron_right" }, h.x + 12.0, h.y + 6.5, 14.0, c);
            let mut x = h.x + 30.0;
            if room.voice { self.g.icon("volume_up", x, h.y + 5.0, 16.0, c); x += 20.0; }
            self.g.textc(&room.name.to_uppercase(), x, h.y + 13.5, st(12.64, 700).spacing(0.76).max(h.right() - x - 8.0), c);
            if self.dragging(&room.id) { self.g.rect(h, fade(bg1(), 0.6)); }
            self.hit(h, Act::Fold(room.name.clone()), Cursor::Hand, "");
            y += 26.0;
            self.x.chan_spots.push(manage::Spot { id: room.id.clone(), room: room.id.clone(), head: true, voice: room.voice, at: h, end: h.bottom() });
            for b in &room.boards {
                let on = b.id == self.board;
                let unread = self.unread.get(&b.id).copied();
                if !open && !on && unread.is_none() { continue; }
                let w = r(a.x + 4.0, y, a.w - 9.0, 29.0);
                let hot = self.hot(w);
                if on || hot { self.g.round(w, 4.0, bg3()); }
                let c = if on || unread.is_some() { strong() } else if hot { ink() } else { muted() };
                if unread.is_some() && !on { self.g.circle(w.x + 18.0, w.mid().1, 3.0, strong()); }
                let x = if room.voice { self.g.icon("volume_up", w.x + 22.0, w.y + 6.5, 16.0, c); w.x + 44.0 } else { w.x + 24.0 + self.g.textc("#", w.x + 24.0, w.mid().1, st(15.84, 700), c) + 6.0 };
                let tw = self.g.textc(&b.name, x, w.mid().1, st(15.84, if on { 600 } else { 400 }).max(w.right() - x - 40.0), c);
                if b.private { self.g.icon("lock", x + tw + 2.0, w.y + 4.5, 19.8, muted()); }
                if let Some(n) = unread.filter(|n| *n > 0) { let t = n.to_string(); let l = self.g.layout(&t, st(10.56, 800), &[]); let bw = (l.w + 8.0).max(16.0); let p = r(w.right() - 8.0 - bw, w.mid().1 - 8.0, bw, 16.0); self.g.round(p, 8.0, RED); self.g.centre(&t, p, st(10.56, 800), strong()); }
                self.hit(w, if room.voice { Act::Call(b.id.clone()) } else { Act::Open(b.id.clone()) }, Cursor::Hand, "");
                y += 30.0;
                if self.dragging(&b.id) { self.g.rect(w, fade(bg1(), 0.6)); }
                if room.voice { y = self.occupants(&b.id, w, y); }
                self.x.chan_spots.push(manage::Spot { id: b.id.clone(), room: room.id.clone(), head: false, voice: room.voice, at: w, end: y });
            }
        }
        self.rooms = rooms;
        self.paint_drag();
        let all = y - begin + 12.0;
        self.x.side.1 = (all - seen.h).max(0.0);
        if self.x.side.1 > 0.0 { let k = (seen.h * seen.h / all).max(30.0); self.g.round(r(seen.right() - 5.0, seen.y + (seen.h - k) * (self.x.side.0 / self.x.side.1).min(1.0), 4.0, k), 2.0, bg3()); }
        self.g.pop();

        self.g.round(whole, 10.0, bg2());
        self.g.border(whole, 10.0, 1.0, line());
        if bar > 1.0 { self.call_bar(r(whole.x, whole.y, whole.w, bar)); }
        let me = self.me.clone();
        let p = r(dock.x + 9.0, dock.y + 9.0, dock.w - 150.0, 39.0);
        let hot = self.hot(p);
        if hot { self.g.round(p, 6.0, bg3()); }
        self.avatar(&me, dock.x + 12.0, dock.y + 12.5, 32.0, 15.0, 1.0);
        let (dx, dy, back) = (dock.x + 40.0, dock.y + 40.5, if hot { bg3() } else { bg2() });
        self.g.circle(dx, dy, 7.0, back);
        let s = if self.offline { "offline" } else { self.status };
        self.presence(s, dx, dy, 5.0, back);
        let name = self.display(&me);
        self.g.text(&name, dock.x + 52.0, dock.y + 12.0, st(15.04, 600).max(p.w - 50.0), strong());
        let said = self.own_status().map(|(e, t)| format!("{} {t}", if e.starts_with("c:") { "" } else { &e }).trim().to_string()).filter(|t| !t.is_empty() && s != "offline");
        self.g.text(said.as_deref().unwrap_or(match s { "online" => "Online", "idle" => "Away", "invisible" => "Invisible", _ => "Offline" }), dock.x + 52.0, dock.y + 31.0, st(11.84, 400).max(p.w - 50.0), muted());
        self.hit(p, Act::Status, Cursor::Hand, "Your profile and status");
        self.tool("settings", r(dock.right() - 77.0, dock.y + 14.5, 28.0, 28.0), 20.0, muted(), Act::Settings("profile"), "Settings");
        self.call_buttons(dock.right() - 109.0, dock.y + 14.5);
        self.conn_button(dock);
    }

    fn header(&mut self, a: Rect) {
        self.g.rect(r(a.x, a.bottom() - 1.0, a.w, 1.0), line());
        let name = self.board_name();
        let cy = a.y + 24.0;
        if a.w < 420.0 { let w = self.g.textc("# ", a.x + 16.0, cy, st(16.0, 400), muted()); self.g.textc(&name, a.x + 16.0 + w, cy, st(16.0, 700).max(a.w - 40.0), strong()); return; }
        // From the right: search, members, plugins, downloads, pins, the bell.
        let mut x = self.search_box(a.right() - 16.0, cy, a.w - 130.0) - 8.0;
        let room = |x: f64| x - a.x > 190.0;
        if room(x) {
            let c = if self.members && self.x.res.mode == results::Mode::None { accent() } else { muted() };
            let l = self.g.layout("Members", st(13.6, 600), &[]);
            let b = r(x - l.w - 38.0, a.y + 9.5, l.w + 38.0, 28.0);
            if self.hot(b) { self.g.round(b, 4.0, bg3()); }
            self.g.icon("group", b.x + 8.0, cy - 9.0, 18.0, c);
            self.g.draw(&l, b.x + 30.0, cy - l.h / 2.0, c);
            self.hit(b, Act::Members, Cursor::Hand, "");
            x = b.x - 40.0;
        }
        if self.in_call_here() && room(x - 40.0) { x = self.call_switch(x + 32.0, cy) - 40.0; }
        if room(x - 40.0) { let l = self.plugin_bar(x + 32.0, cy); if l < x + 32.0 { x = l - 36.0; } }
        if room(x) { self.downloads_button(r(x, a.y + 9.5, 32.0, 28.0)); x -= 36.0; }
        if room(x) { let on = self.x.res.mode == results::Mode::Pins; self.tool("keep", r(x, a.y + 9.5, 32.0, 28.0), 20.0, if on { accent() } else { muted() }, Act::Do("pins", String::new()), "Pinned messages"); x -= 36.0; }
        if room(x) { let off = self.hushed(); self.tool(if off { "notifications_off" } else { "notifications" }, r(x, a.y + 9.5, 32.0, 28.0), 20.0, if off { RED } else { muted() }, Act::Do("hush-mentions", String::new()), if off { "@mention sounds are muted on this server — click to unmute" } else { "Mute @mention sounds on this server" }); x -= 4.0; }
        let w = self.g.textc("# ", a.x + 16.0, cy, st(16.0, 400), muted());
        self.g.textc(&name, a.x + 16.0 + w, cy, st(16.0, 700).max((x - a.x - 24.0 - w).max(20.0)), strong());
    }
    /// Whether mentions are silent on this server.
    pub fn hushed(&self) -> bool { self.prefs.get("mentions_muted").b(&crate::net::host_port(&self.domain)) }

    pub fn board_name(&self) -> String { self.name_of_board(&self.board) }
    pub fn name_of_board(&self, id: &str) -> String { self.rooms.iter().flat_map(|r| &r.boards).find(|b| b.id == id).map(|b| b.name.clone()).unwrap_or_default() }

    /// The message box at the bottom of `a`; gives the height it takes.
    fn composer(&mut self, a: Rect) -> f64 {
        let w = a.w - 40.0;
        let style = st(14.88, 400);
        let tw = w - 173.0;
        let th = self.boxes[&Box_::Compose].height(&self.g, tw, style, 22.32).min(22.32 * 8.0);
        let h = th + 28.0;
        let b = r(a.x + 20.0, a.bottom() - 16.0 - h, w, h);
        let mut total = h + 16.0;
        let tiles = self.tiles_height(b.w);
        if tiles > 0.0 { self.paint_tiles(r(b.x, b.y - tiles, b.w, tiles)); total += tiles; }
        let up = b.y - tiles;
        if let Some((_, u)) = self.reply.clone() {
            let q = r(b.x, up - 30.0, b.w, if tiles > 0.0 { 30.0 } else { 42.0 });
            self.g.corners(q, [8.0, 8.0, 0.0, 0.0], line());
            self.g.corners(r(q.x + 1.0, q.y + 1.0, q.w - 2.0, q.h), [7.0, 7.0, 0.0, 0.0], bg1());
            self.g.icon("reply", q.x + 12.0, q.y + 8.0, 16.0, muted());
            let n = self.display(&u);
            let l = self.g.layout(&format!("Replying to {n}"), st(13.6, 400).max(q.w - 80.0), &[(12..12 + n.len(), Mark::Bold), (12..12 + n.len(), Mark::Color(strong()))]);
            self.g.draw(&l, q.x + 36.0, q.y + 16.0 - l.h / 2.0, muted());
            self.tool("close", r(q.right() - 30.0, q.y + 6.0, 20.0, 20.0), 16.0, muted(), Act::NoReply, "");
            total += 30.0;
        }
        let focus = self.focus == Some(Box_::Compose);
        total += self.paint_paste(b.x, a.bottom() - total, b.w);
        self.box_at = (b.right(), b.y);
        self.x.box_rect = b;
        // A plugin's answer, just for you.
        if let Some(said) = self.x.said.take() { if !said.panel { let n = suggest::title(&self.plugin(&said.plugin)); let h = self.measured(|s| s.paint_said(&said, &n, b.x, 0.0, b.w, true)); self.paint_said(&said, &n, b.x, a.bottom() - total - h - 6.0, b.w, true); total += h + 6.0; } self.x.said = Some(said); }
        if tiles > 0.0 { let k = if focus { accent_dim() } else { line() }; self.g.corners(b, [0.0, 0.0, 8.0, 8.0], k); self.g.corners(b.grow(-1.0), [0.0, 0.0, 7.0, 7.0], bg3()); }
        else { self.g.round(b, 8.0, bg3()); self.g.border(b, 8.0, 1.0, if focus { accent_dim() } else { line() }); }
        self.hit(b, Act::Focus(Box_::Compose), Cursor::Text, "");
        let cy = b.mid().1;
        self.tool("add", r(b.x + 13.0, cy - 15.0, 26.0, 30.0), 22.0, muted(), Act::Attach, "Attach files (or drag and drop)");
        let hint = format!("Message  #{}", self.board_name());
        let caret = self.caret();
        self.boxes[&Box_::Compose].draw(&self.g, r(b.x + 47.0, b.y + (h - th) / 2.0, tw, th), style, 22.32, &hint, focus, caret);
        let st_ = matches!(self.dialog, Some(Dialog::Stickers));
        self.tool("sticker", r(b.right() - 111.0, cy - 16.0, 28.0, 32.0), 24.0, if st_ { rgb(0xfaa61a) } else { muted() }, Act::Do("stickers", String::new()), "Stickers");
        let picking = matches!(self.dialog, Some(Dialog::Emoji(None, _)));
        self.tool("mood", r(b.right() - 75.0, cy - 16.0, 28.0, 32.0), 24.0, if picking { rgb(0xfaa61a) } else { muted() }, Act::Emoji(None), "Emoji");
        let some = !self.boxes[&Box_::Compose].text.trim().is_empty() || !self.files_up.is_empty();
        self.tool("send", r(b.right() - 39.0, cy - 15.0, 26.0, 30.0), 22.0, if some { accent() } else { muted() }, Act::Send, "");
        total
    }

    // ── Messages ─────────────────────────────────────────────────────────────

    fn messages(&mut self, a: Rect) {
        let board = self.board.clone();
        let Some(mut c) = self.chans.remove(&board) else { return };
        self.g.push(a);
        if !c.loaded { self.g.centre(if board.is_empty() { "No channels here yet" } else { "Loading…" }, a, st(13.6, 400).italic(), muted()); }
        else { self.paint_messages(a, &mut c); }
        self.g.pop();
        self.chans.insert(board, c);
    }

    fn paint_messages(&mut self, a: Rect, c: &mut Chan) {
        let (x, w) = (a.x + 20.0, a.w - 40.0);
        // Older ones go in a few each frame: setting a whole page of them
        // at once would stop the scrolling that asked for it.
        if !c.coming.is_empty() {
            let t = Instant::now();
            while let Some(m) = c.coming.pop() {
                let h = self.paint_msg(&m, c.coming.last().is_some_and(|p| same_day(p.at, m.at) && grouped(Some(p), &m)), x, 0.0, w, false);
                c.heights.insert(m.id.clone(), (w, c.coming.last().is_some_and(|p| same_day(p.at, m.at) && grouped(Some(p), &m)), h));
                c.msgs.insert(0, m);
                if t.elapsed() > Duration::from_millis(4) { break; }
            }
            if c.coming.is_empty() { (c.older, c.start) = (false, c.first); } else { self.tick_in(1); }
        }
        let place: HashMap<String, usize> = if self.x.picked.is_some() { c.msgs.iter().enumerate().map(|(i, m)| (m.id.clone(), i)).collect() } else { HashMap::new() };
        self.pick_order(|id| place.get(id).copied());
        self.x.pick_area = a;
        self.cards_start();
        // Heights first (kept from before where nothing changed), then only
        // what's in view is drawn.
        let mut rows: Vec<(f64, bool, bool)> = Vec::with_capacity(c.msgs.len()); // height, grouped, new day
        let mut total = 16.0 + 32.0;
        let notes = self.x.notices.get(&self.board).cloned().unwrap_or_default();
        let after = |i: usize, c: &Chan| -> Vec<Notice> { let (from, to) = (c.msgs[i].at, c.msgs.get(i + 1).map_or(i64::MAX, |m| m.at)); if c.old { return vec![]; } notes.iter().filter(|n| (n.at >= from || i == 0) && n.at < to).cloned().collect() };
        for i in 0..c.msgs.len() {
            let (m, prev) = (&c.msgs[i], i.checked_sub(1).map(|i| &c.msgs[i]));
            let day = prev.is_none_or(|p| !same_day(p.at, m.at));
            let g = !day && grouped(prev, m);
            let editing = self.editing.as_deref() == Some(&m.id);
            let h = match c.heights.get(&m.id) {
                Some(&(hw, hg, h)) if hw == w && hg == g && !editing => h,
                _ => { let h = self.paint_msg(m, g, x, 0.0, w, false); if !editing { c.heights.insert(m.id.clone(), (w, g, h)); } h }
            };
            let h = if notes.is_empty() { h } else { let v = after(i, c); if v.is_empty() { h } else { h + self.measured(|s| s.paint_notices(&v, x, 0.0, w)) } };
            total += h + if day { 39.0 } else { 0.0 };
            rows.push((h, g, day));
        }
        let out = self.paint_outbox(x + 56.0, 0.0, w - 64.0, false);
        total += out + 16.0;
        let most = (total - a.h).max(0.0);
        // Newer messages put in below what was being read; then a message
        // that's been jumped to, kept in the middle while things load.
        let below = |id: &str| c.msgs.iter().position(|m| m.id == id).map(|i| (rows[i + 1..].iter().map(|r| r.0 + if r.2 { 39.0 } else { 0.0 }).sum::<f64>(), rows[i].0));
        if let Some(id) = c.kept.take() { if let Some((b, _)) = below(&id) { c.scroll += b; } }
        if let Some((id, t)) = &c.hold { if let Some((b, h)) = below(id) { c.scroll = (b + 16.0 + h / 2.0 - a.h / 2.0).max(0.0); } if t.elapsed() > Duration::from_millis(1500) { c.hold = None; } }
        c.scroll = c.scroll.min(most);
        c.most = most;
        if c.old && c.scroll < 300.0 && !c.newer && !self.offline && c.hold.is_none() { if let Some(m) = c.msgs.last() { c.newer = true; self.send(Cmd::Around { board: self.board.clone(), id: m.id.clone() }); } }
        if c.scroll > most - 3000.0 && !c.start && !c.older && !self.offline { if let Some(m) = c.msgs.first() { c.older = true; self.send(Cmd::Older { board: self.board.clone(), before: m.id.clone() }); } }
        // Pulled past the end: held a moment, then back.
        let pull = { let t = self.stretch.1.elapsed().as_secs_f64() - 0.11; self.stretch.0 * if t <= 0.0 { 1.0 } else { (1.0 - t / 0.38).clamp(0.0, 1.0).powi(3) } };
        let mut y = pull + if total < a.h { a.y } else { a.bottom() - total + c.scroll };
        y += 16.0;
        let top = if c.start { "— Beginning of the channel —" } else { "Loading older messages…" };
        if y + 32.0 > a.y { self.g.centre(top, r(x, y, w, 32.0), st(13.6, 400).italic(), muted()); }
        y += 32.0;
        for (i, (m, (h, g, day))) in c.msgs.iter().zip(rows).enumerate() {
            if day {
                if y + 39.0 > a.y && y < a.bottom() {
                    let l = self.g.layout(&util::long_date(m.at), st(12.0, 600), &[]);
                    let (cx, cy) = (x + w / 2.0, y + 23.5);
                    self.g.draw(&l, cx - l.w / 2.0, cy - l.h / 2.0, muted());
                    self.g.rect(r(x, cy.floor(), w / 2.0 - l.w / 2.0 - 12.0, 1.0), line());
                    self.g.rect(r(cx + l.w / 2.0 + 12.0, cy.floor(), w / 2.0 - l.w / 2.0 - 12.0, 1.0), line());
                }
                y += 39.0;
            }
            if y + h > a.y && y < a.bottom() {
                self.x.pick_n = Some(i);
                self.paint_msg(m, g, x, y, w, true);
                if !notes.is_empty() { let v = after(i, c); if !v.is_empty() { let mh = c.heights.get(&m.id).map_or(h, |h| h.2); self.paint_notices(&v, x, y + mh, w); } }
            }
            y += h;
        }
        self.x.pick_n = None;
        if out > 0.0 && y < a.bottom() { self.paint_outbox(x + 56.0, y, w - 64.0, true); }
        if total > a.h {
            let th = (a.h * a.h / total).max(30.0);
            self.g.round(r(a.right() - 6.0, a.y + (a.h - th) * (1.0 - c.scroll / most), 6.0, th), 3.0, bg3());
        }
        if c.old {
            // Not the newest part: a way back to it.
            let t = if c.missed > 0 { format!("You’re looking at older messages — {} new since", c.missed) } else { "You’re looking at older messages".into() };
            let (l, j) = (self.g.layout(&t, st(13.1, 600), &[]), self.g.layout("Jump to present", st(13.1, 700), &[]));
            let bw = (l.w + j.w + 66.0).min(a.w - 24.0);
            let b = r(a.mid().0 - bw / 2.0, a.bottom() - 42.0, bw, 34.0);
            self.shadow(b, 17.0);
            self.g.round(b, 17.0, if self.hot(b) { lighten(accent()) } else { accent() });
            self.g.push(b);
            self.g.draw(&l, b.x + 16.0, b.mid().1 - l.h / 2.0, WHITE);
            self.g.pop();
            self.g.draw(&j, b.right() - j.w - 36.0, b.mid().1 - j.h / 2.0, WHITE);
            self.g.icon("arrow_downward", b.right() - 30.0, b.y + 9.0, 16.0, WHITE);
            self.hit(b, Act::Bottom, Cursor::Hand, "");
        } else if c.scroll > 300.0 {
            let b = r(a.right() - 60.0, a.bottom() - 46.0, 36.0, 36.0);
            self.g.round(b, 18.0, bg3());
            self.g.border(b, 18.0, 1.0, line());
            self.g.icon("arrow_downward", b.x + 9.0, b.y + 9.0, 18.0, ink());
            self.hit(b, Act::Bottom, Cursor::Hand, "Jump to the newest");
        }
    }

    /// Draws a message (or, with `on` false, only works out its height).
    fn paint_msg(&mut self, m: &Msg, grouped: bool, x: f64, y: f64, w: f64, on: bool) -> f64 {
        let (bx, bw) = (x + 56.0, w - 64.0);
        if m.system() {
            if on {
                // One of a few lines, picked by the message's id so everyone sees the same.
                let n = self.display(&m.user);
                let i = m.id.encode_utf16().map(|c| c as usize).sum::<usize>() % 5;
                let left = m.kind == "leave";
                let t = if left { [format!("{n} left the server."), format!("{n} has left."), format!("{n} headed out."), format!("{n} said goodbye."), format!("{n} left. See you around!")] }
                    else { [format!("{n} joined the server."), format!("Welcome, {n}! Say hi."), format!("{n} just showed up."), format!("Everyone welcome {n}!"), format!("{n} hopped into the server.")] }[i].clone();
                let s = t.find(&n).unwrap_or(0);
                let l = self.g.layout(&t, st(14.72, 400).max(bw - 70.0), &[(s..s + n.len(), Mark::Bold), (s..s + n.len(), Mark::Color(strong()))]);
                self.g.icon(if left { "logout" } else { "arrow_forward" }, x + 17.0, y + 6.0, 18.0, if left { RED } else { GREEN });
                self.g.draw(&l, bx, y + 15.0 - l.h / 2.0, muted());
                self.g.textc(&util::clock_time(m.at), bx + l.w + 8.0, y + 15.5, st(11.52, 400), muted());
            }
            return 30.0;
        }
        let editing = self.editing.as_deref() == Some(&m.id);
        let row_h = if on { self.paint_msg(m, grouped, x, y, w, false) } else { 0.0 };
        let row = r(x, y, w, row_h);
        let hot = on && self.hot(row) && self.dialog.is_none();
        if on {
            if self.pings(m) && m.user != self.me { self.g.round(row, 4.0, fade(YELLOW, if hot { 0.12 } else { 0.08 })); self.g.rect(r(x, y, 2.0, row_h), YELLOW); }
            else if self.flash.as_ref().is_some_and(|f| f.0 == m.id) { self.g.round(row, 4.0, fade(accent(), 0.18)); }
            else if hot { self.g.round(row, 4.0, 0xffffff06); }
            self.hit(row, Act::Row(m.id.clone()), Cursor::Arrow, "");
        }
        let mut cy = y + if grouped { 0.0 } else { 4.0 };
        if !m.reply_to.is_empty() {
            if on {
                let rp = m.reply.clone().unwrap_or(Reply { deleted: true, ..Default::default() });
                self.g.hook(x + 26.0, cy + 8.0, 23.0, 11.0, line());
                let mut tx = bx;
                let t = if rp.deleted { "Original message was deleted".to_string() } else {
                    self.avatar(&rp.user, bx, cy, 16.0, 8.0, 1.0);
                    let n = self.display(&rp.user);
                    tx += 22.0 + self.g.textc(&n, bx + 22.0, cy + 8.0, st(13.12, 600), ink()) + 6.0;
                    if rp.text.is_empty() { "Click to see attachment".into() } else { self.plain(&rp.text).replace('\n', " ") }
                };
                let s = st(13.12, 400).max(bx + bw - tx);
                self.g.textc(&t, tx, cy + 8.0, if rp.deleted || rp.text.is_empty() { s.italic() } else { s }, muted());
                if !rp.deleted { self.hit(r(bx, cy, bw, 16.0), Act::Goto(rp.id), Cursor::Hand, ""); }
            }
            cy += 18.0;
        }
        let head = cy;
        if grouped {
            if hot { let t = util::clock_time(m.at); self.g.centre(&t, r(x + 4.0, cy + 2.0, 44.0, 21.6), st(10.0, 400), muted()); }
            cy += 2.0;
        } else {
            if on {
                let f = r(x + 8.0, cy + 2.0, 36.0, 36.0); let hot = self.hot(f); self.face(&m.user, f, 13.6, 1.0, hot);
                let mut tx = bx;
                if m.pinned { self.g.icon("keep", tx, cy + 1.0, 15.0, muted()); tx += 19.0; }
                let name = self.display(&m.user);
                let l = self.g.layout(&name, st(14.4, 700).max(bw * 0.6), &[]);
                self.g.draw(&l, tx, cy, strong());
                for b in [r(x + 8.0, cy + 2.0, 36.0, 36.0), r(tx, cy, l.w, 19.0)] { self.hit(b, Act::Profile(m.user.clone()), Cursor::Hand, ""); }
                let base = cy + l.base;
                tx += l.w + 8.0;
                if !m.author_kind.is_empty() { let k = self.g.layout(&m.author_kind.to_uppercase(), st(10.0, 700), &[]); self.g.round(r(tx - 2.0, cy + 1.5, k.w + 8.0, 14.0), 3.0, accent_dim()); self.g.draw(&k, tx + 2.0, base - k.base - 0.5, strong()); tx += k.w + 14.0; }
                let time = self.g.layout(&util::clock_time(m.at), st(11.52, 400), &[]);
                self.g.draw(&time, tx, base - time.base, muted());
                tx += time.w + 8.0;
                if m.unverified { self.g.icon("gpp_maybe", tx, cy + 2.0, 14.0, YELLOW); self.hit(r(tx, cy, 16.0, 18.0), Act::Row(m.id.clone()), Cursor::Arrow, "Not signed by them — anyone who can read this channel could have written it"); tx += 20.0; }
                if m.edited { let l = self.g.layout("(edited)", st(10.88, 400).italic(), &[]); self.g.draw(&l, tx, base - l.base, muted()); }
            }
            cy += 19.0;
        }

        // Attachments go above the text, which reads as their caption.
        for (i, f) in m.atts.iter().enumerate() {
            cy += 6.0;
            cy += self.attachment(m, i, f, bx, cy, bw, on);
        }
        if !m.atts.is_empty() && !m.text.is_empty() { cy += 6.0; }
        if editing {
            let th = self.boxes[&Box_::Edit].height(&self.g, bw - 22.0, st(14.4, 400), BODY).min(BODY * 10.0);
            if on {
                let b = r(bx, cy + 4.0, bw, th + 18.0);
                self.g.round(b, 6.0, bg3());
                self.g.border(b, 6.0, 1.0, accent());
                let (f, c) = (self.focus == Some(Box_::Edit), self.caret());
                self.boxes[&Box_::Edit].draw(&self.g, r(b.x + 11.0, b.y + 9.0, b.w - 22.0, th), st(14.4, 400), BODY, "", f, c);
                self.hit(b, Act::Focus(Box_::Edit), Cursor::Text, "");
                self.button("Save", r(bx, b.bottom() + 6.0, 52.0, 24.0), 12.48, accent(), WHITE, Act::EditSave);
                self.button("Cancel", r(bx + 58.0, b.bottom() + 6.0, 62.0, 24.0), 12.48, bg3(), ink(), Act::EditCancel);
            }
            cy += th + 58.0;
        } else if !m.text.is_empty() {
            let (rest, stickers) = self.stickers_in(&m.text);
            if !rest.is_empty() { cy += self.paint_words(m, &rest, bx, cy, bw, on); }
            for (name, id) in &stickers {
                let b = r(bx, cy + 4.0, 160.0, 160.0);
                if matches!(self.x.sticker_pics.get(id), Some(Pic::Failed)) {
                    let l = self.g.layout(&format!("{name} (sticker not here any more)"), st(13.6, 400).max(bw - 50.0), &[]);
                    if on { let q = r(bx, cy + 4.0, l.w + 44.0, 34.0); self.g.dashed(q, 8.0, 1.0, line()); self.g.icon("sticker", q.x + 11.0, q.y + 8.0, 18.0, muted()); self.g.draw(&l, q.x + 34.0, q.mid().1 - l.h / 2.0, muted()); }
                    cy += 42.0;
                } else { if on { self.sticker(id, b); } cy += 168.0; }
            }
            if matches!(m.state, State::Plain | State::Ok) { cy += self.link_card(m, bx, cy, bw, on); }
        }
        if !m.reactions.is_empty() {
            cy += 4.0;
            let mut rx = bx;
            // Past a couple of rows' worth, the rest wait behind "+N".
            const MOST: usize = 14;
            let (all, open) = (m.reactions.len(), self.x.all_reactions.contains(&m.id));
            let shown = if open || all <= MOST { all } else { MOST - 1 };
            for (e, n, who) in &m.reactions[..shown] {
                let mine = who.contains(&self.me);
                let own = e.strip_prefix("c:");
                let (le, ln) = (self.g.layout(if own.is_some() { "" } else { e }, st(18.0 / super::emoji::EM, 400), &[]), self.g.layout(&n.to_string(), st(12.8, 600), &[]));
                let ew = if own.is_some() { 18.0 } else { le.w };
                let b = r(rx, cy, ew + ln.w + 20.0, 26.0);
                if b.right() > bx + bw && rx > bx { rx = bx; cy += 30.0; }
                let b = r(rx, cy, b.w, 26.0);
                if on {
                    self.g.round(b, 8.0, if mine { fade(accent(), 0.18) } else { bg3() });
                    if mine || self.hot(b) { self.g.border(b, 8.0, 1.0, if mine { accent() } else { line() }); }
                    if let Some(id) = own { self.emoji_picture(id, r(b.x + 8.0, b.y + 4.0, 18.0, 18.0)); } else { self.g.draw(&le, b.x + 8.0, b.mid().1 - le.h / 2.0, ink()); }
                    self.g.draw(&ln, b.x + 12.0 + ew, b.mid().1 - ln.h / 2.0, if mine { strong() } else { ink() });
                    if self.hot(b) { let t = self.who_reacted(e, *n, who); self.hit_tip(b, Act::React(m.id.clone(), e.clone()), Cursor::Hand, t); } else { self.hit(b, Act::React(m.id.clone(), e.clone()), Cursor::Hand, ""); }
                }
                rx += b.w + 4.0;
            }
            if all > MOST {
                let l = self.g.layout(&if open { "Show less".to_string() } else { format!("+{}", all - shown) }, st(12.8, 600), &[]);
                if rx + l.w + 16.0 > bx + bw && rx > bx { rx = bx; cy += 30.0; }
                let b = r(rx, cy, l.w + 16.0, 26.0);
                if on {
                    self.g.round(b, 8.0, bg3());
                    if self.hot(b) { self.g.border(b, 8.0, 1.0, line()); }
                    self.g.draw(&l, b.x + 8.0, b.mid().1 - l.h / 2.0, muted());
                    self.hit_tip(b, Act::Do("reactions", m.id.clone()), Cursor::Hand, if open { "Collapse reactions".into() } else { format!("{} more reactions", all - shown) });
                }
            }
            cy += 26.0;
        }
        let h = (cy - y + 4.0).max(if grouped { 4.0 } else { head - y + 42.0 });
        if hot && !editing {
            let mut tools = vec![("reply", Act::Reply(m.id.clone()), "Reply"), ("add_reaction", Act::Emoji(Some(m.id.clone())), "Add a reaction"), ("more_horiz", Act::Do("more", m.id.clone()), "More")];
            if m.user == self.me && m.state != State::Locked { tools.push(("edit", Act::Edit(m.id.clone()), "Edit")); tools.push(("delete", Act::Delete(m.id.clone()), "Delete")); }
            let mut bx = x + w - 8.0;
            for (ic, act, tip) in tools.into_iter().rev() {
                bx -= 34.0;
                let b = r(bx, y + 2.0, 32.0, 26.0);
                self.g.round(b, 4.0, if self.hot(b) { bg2() } else { bg3() });
                self.g.border(b, 4.0, 1.0, line());
                self.g.icon(ic, b.x + 7.0, b.y + 4.0, 18.0, if self.hot(b) { ink() } else { muted() });
                self.hit(b, act, Cursor::Hand, tip);
            }
        }
        h
    }

    /// "You, Dana and faye reacted with :tada:".
    fn who_reacted(&self, e: &str, n: i64, who: &[String]) -> String {
        let mine = who.contains(&self.me).then(|| "You".to_string());
        let mut names: Vec<String> = mine.into_iter().chain(who.iter().filter(|u| **u != self.me).map(|u| self.display(u))).collect();
        // (Ones brought over from Discord are only a number.)
        let more = n - who.len() as i64;
        if more > 0 { names.push(format!("{more} {} on Discord", if more == 1 { "person" } else { "people" })); }
        format!("{} reacted with {}", list_names(&names), self.emoji_said(e))
    }

    fn attachment(&mut self, m: &Msg, i: usize, f: &Att, x: f64, y: f64, w: f64, on: bool) -> f64 {
        let key = format!("{}#{i}", m.id);
        let picture = f.mime.starts_with("image/") && f.mime != "image/svg+xml" && !f.missing && f.size < 24 << 20;
        if picture && !matches!(self.files.get(&key), Some((Pic::Failed, _))) {
            // Its shape comes with the message, so nothing jumps when it loads.
            let (iw, ih) = match self.files.get(&key) { Some((Pic::Got(p), _)) if f.w == 0 => (p.w, p.h), _ if f.w > 0 && f.h > 0 => (f.w as f64, f.h as f64), _ => (320.0, 200.0) };
            let k = (520f64.min(w) / iw).min(350.0 / ih).min(1.0);
            let a = r(x, y, iw * k, ih * k);
            if on { self.file_picture(&key, f, a, 8.0); }
            return a.h;
        }
        if let Some(h) = self.media(&key, f, x, y, w, on) { return h; }
        // (Not under the message's own buttons, which come up over its top right.)
        let card = (w - if m.user == self.me { 176.0 } else { 108.0 }).max(280.0).min(w);
        if pdfview::is_pdf(f) { return self.pdf_card(&key, f, x, y, card, on); }
        if App::shows_text(f) { if let Some(h) = self.text_card(&key, f, x, y, card, on) { return h; } }
        let size = if f.missing { "not found".into() } else if f.size >= 1 << 20 { format!("{:.1} MB", f.size as f64 / 1048576.0) } else if f.size > 0 { format!("{} KB", (f.size + 1023) / 1024) } else { String::new() };
        let size = if f.spoiler { format!("spoiler · {size}") } else { size };
        let (ln, ls) = (self.g.layout(&f.name, st(13.6, 600).max(w - 160.0), &[]), self.g.layout(&size, st(12.0, 400), &[]));
        let a = r(x, y, ln.w + ls.w + 84.0, 38.0);
        if on {
            let hot = self.hot(a) && !f.missing;
            self.g.round(a, 8.0, bg3());
            self.g.border(a, 8.0, 1.0, if hot { accent() } else { line() });
            self.g.icon(super::attach::file_icon(&f.name), a.x + 12.0, a.y + 9.0, 20.0, muted());
            self.g.draw(&ln, a.x + 40.0, a.mid().1 - ln.h / 2.0, if f.missing { muted() } else { strong() });
            self.g.draw(&ls, a.x + 48.0 + ln.w, a.mid().1 - ls.h / 2.0, muted());
            if !f.missing { self.g.icon("download", a.right() - 28.0, a.y + 11.0, 16.0, muted()); self.hit(a, Act::Save(m.id.clone(), i), Cursor::Hand, "Download"); }
        }
        // It would play here, but for one thing.
        if super::player::kind(f).is_some() { if on { self.g.text("Install FFmpeg on this computer to play it here", x + 2.0, y + 44.0, st(12.0, 400).max(w), muted()); } return 60.0; }
        38.0
    }

    /// What's over something marked a spoiler, until it's clicked.
    pub fn cover(&mut self, url: &str, a: Rect, q: f64) {
        let hot = self.hot(a);
        self.g.round(a, q, bg2());
        self.g.shades(a, q, &[fade(accent(), 0.10), fade(accent(), 0.28), fade(accent(), 0.06)], true);
        let l = self.g.layout("SPOILER", st(12.5, 700).spacing(0.5), &[]);
        let b = r(a.mid().0 - l.w / 2.0 - 14.0, a.mid().1 - 16.0, l.w + 28.0, 32.0);
        self.g.round(b, 16.0, if hot { 0x000000cc } else { 0x0000008c });
        self.g.draw(&l, b.x + 14.0, b.mid().1 - l.h / 2.0, WHITE);
        self.hit(a, Act::Do("reveal", url.into()), Cursor::Hand, "Show it");
    }
    /// An attached picture: its place until it's here, or its cover if it's a spoiler.
    pub fn file_picture(&mut self, key: &str, f: &Att, a: Rect, q: f64) {
        if f.spoiler && !self.x.shown.contains(&self.spoiler_key(&f.url)) { return self.cover(&f.url, a, q); }
        if !self.files.contains_key(key) { if self.g.clip().w <= 0.0 { return; } self.files.insert(key.into(), (Pic::Asked, Instant::now())); self.send(Cmd::File { id: key.into(), meta: f.clone() }); }
        let (p, _) = self.files.remove(key).unwrap();
        match &p {
            Pic::Got(i) => { let hot = self.hot(a) || self.viewing(key); self.animate(key, i, hot); if !self.away(key) { self.g.image(i, a, q, 1.0); } self.hit(a, Act::Picture(key.into()), Cursor::Hand, ""); }
            p => { self.g.round(a, q, bg2()); self.g.centre(if matches!(p, Pic::Failed) { "Couldn’t load it" } else { "Loading…" }, a, st(12.5, 400), muted()); }
        }
        self.files.insert(key.into(), (p, Instant::now()));
    }

    /// A message's words; gives their height.
    fn paint_words(&mut self, m: &Msg, t: &str, x: f64, y: f64, w: f64, on: bool) -> f64 {
        let s = self.shown_text(t);
        let big = m.state != State::Locked && emoji_only(&s.text);
        let dim = matches!(m.state, State::Locked | State::Broken);
        let mut marks = if big || dim { vec![] } else { s.marks };
        if !big && !dim { marks.extend(self.command_marks(&s.text)); }
        if on && !dim { if let Some(h) = self.hover.first() { for (at, act) in &s.spots { if act == h { marks.push((at.clone(), if matches!(act, Act::Link(_)) { Mark::Underline } else { Mark::Back(accent()) })); if !matches!(act, Act::Link(_)) { marks.push((at.clone(), Mark::Color(WHITE))); } } } } }
        if !big { marks.extend(emoji_marks(&s.text, 14.4)); }
        marks.extend(s.gaps.iter().map(|g| (g.0..g.0 + super::emoji::GAP.len_utf8(), Mark::Gap(if big { 8000 } else { 2600 }))));
        if on { if let Some(at) = self.x.pick_n.and_then(|n| self.picked_in(n, s.text.len())) { if s.text.get(at.clone()).is_some() { marks.push((at, Mark::Back(rgb(0x4e5d94)))); } } }
        let k = if big { st(79.2 / super::emoji::EM, 400).wrap(w, 92.0) } else { st(14.4, 400).wrap(w, BODY) };
        let l = self.g.layout(&s.text, if dim { k.italic() } else { k }, &marks);
        if on {
            self.g.draw(&l, x, y, if dim { muted() } else if m.state == State::Forged { rgb(0xf47373) } else { ink() });
            for (at, id) in &s.gaps {
                let c = l.char_at(*at);
                let q = c.w - if big { 2.0 } else { 1.5 };
                self.emoji_picture(id, r(x + c.x + (c.w - q) / 2.0, y + c.y + (c.h - q) / 2.0, q, q));
            }
            self.spots(m.id.clone(), r(x, y, l.w, l.h), l.clone(), &s.text, if dim { vec![] } else { s.spots });
        }
        l.h
    }

    /// What's behind a message's first link: the picture itself if it's one,
    /// or the card the sender's app made.
    fn link_card(&mut self, m: &Msg, x: f64, y: f64, w: f64, on: bool) -> f64 {
        if !m.text.contains("http") { return 0.0; }
        let Some(url) = find_links(&m.text).into_iter().next().map(|l| l.1) else { return 0.0 };
        let path = url.split(['?', '#']).next().unwrap_or("").to_lowercase();
        let card = m.preview.as_ref().filter(|p| p.url == url);
        if [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"].iter().any(|e| path.ends_with(e)) || card.is_some_and(|p| p.kind == "image") {
            let key = format!("web:{url}");
            return match self.x.icons.get(&key) {
                Some(Pic::Failed) => 0.0, // the link's still there
                Some(Pic::Got(i)) => {
                    let k = (520f64.min(w) / i.full.0 as f64).min(350.0 / i.full.1 as f64).min(1.0);
                    let a = r(x, y + 8.0, i.full.0 as f64 * k, i.full.1 as f64 * k);
                    if on { if let Some(Pic::Got(i)) = self.x.icons.remove(&key) { let hot = self.hot(a) || self.viewing(&key); self.animate(&key, &i, hot); if !self.away(&key) { self.g.image(&i, a, 8.0, 1.0); } self.hit(a, Act::Picture(key.clone()), Cursor::Hand, ""); self.x.icons.insert(key, Pic::Got(i)); } }
                    a.h + 8.0
                }
                _ => { if on { let a = r(x, y + 8.0, 320.0, 200.0); self.g.round(a, 8.0, bg2()); self.g.centre("Loading…", a, st(12.5, 400), muted()); if !self.x.icons.contains_key(&key) { self.x.icons.insert(key, Pic::Asked); self.send(Cmd::Web(url)); } } 208.0 }
            };
        }
        let Some(p) = card.filter(|p| !p.title.is_empty() || !p.desc.is_empty() || p.image.is_some()).cloned() else { return 0.0 };
        let host = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#', ':']).next().unwrap_or("").trim_start_matches("www.").to_lowercase();
        let video = ["youtube.com", "youtu.be", "vimeo.com", "twitch.tv"].iter().any(|h| host == *h || host.ends_with(&format!(".{h}")));
        let cw = 432f64.min(w);
        let (tx, tw) = (x + 18.0, cw - 34.0);
        let key = format!("card:{}", m.id);
        if let Some(d) = &p.image { if !self.x.icons.contains_key(&key) { let i = Image::decode(d, 900.0).map_or(Pic::Failed, Pic::Got); self.x.icons.insert(key.clone(), i); } }
        let pic = match self.x.icons.get(&key) { Some(Pic::Got(i)) => { let k = (tw / i.w).min(300.0 / i.h).min(1.0); Some((i.w * k, i.h * k)) } _ => None };
        let site = (!p.site.is_empty()).then(|| self.g.layout(&p.site, st(12.0, 400).max(tw), &[]));
        let hot = on && self.hover.first() == Some(&Act::Link(url.clone()));
        let title = (!p.title.is_empty()).then(|| self.g.layout(&p.title, st(15.2, 600).wrap(tw, 19.8), &if hot { vec![(0..p.title.len(), Mark::Underline)] } else { vec![] }));
        let desc = (!p.desc.is_empty() && !video).then(|| { let t: String = p.desc.chars().take(400).collect(); self.g.layout(&t, st(13.1, 400).wrap(tw, 18.4), &[]) });
        let dh = desc.as_ref().map_or(0.0, |l| l.h.min(18.4 * 5.0));
        let h = 10.0 + site.as_ref().map_or(0.0, |l| l.h + 2.0) + title.as_ref().map_or(0.0, |l| l.h + 6.0) + if dh > 0.0 { dh + 6.0 } else { 0.0 } + pic.map_or(0.0, |p| p.1 + 12.0) + 16.0;
        if on {
            let a = r(x, y + 8.0, cw, h);
            self.g.round(a, 6.0, bg2());
            self.g.border(a, 6.0, 1.0, if hot { mix(accent(), line(), 0.55) } else { line() });
            self.g.corners(r(a.x, a.y, 4.0, a.h), [4.0, 0.0, 0.0, 4.0], accent());
            self.hit(a, Act::Link(url), Cursor::Hand, "");
            let mut cy = a.y + 10.0;
            if let Some(l) = &site { self.g.draw(l, tx, cy + 2.0, muted()); cy += l.h + 2.0; }
            if let Some(l) = &title { self.g.draw(l, tx, cy + 6.0, accent()); cy += l.h + 6.0; }
            if let Some(l) = &desc { self.g.push(r(tx, cy + 6.0, tw, dh)); self.g.draw(l, tx, cy + 6.0, fade(ink(), 0.85)); self.g.pop(); cy += dh + 6.0; }
            if let (Some((pw, ph)), Some(Pic::Got(i))) = (pic, self.x.icons.get(&key)) {
                let b = r(tx, cy + 12.0, pw, ph);
                self.g.image(i, b, 6.0, 1.0);
                if video { let (px, py) = b.mid(); self.g.circle(px, py, 28.0, if hot { 0x000000bf } else { 0x00000099 }); self.g.icon("play_arrow", px - 15.0, py - 15.0, 30.0, WHITE); }
            }
        }
        h + 8.0
    }

    /// Things plugins said to the whole channel; gives their height.
    fn paint_notices(&mut self, v: &[Notice], x: f64, y: f64, w: f64) -> f64 {
        let mut cy = y;
        for n in v {
            let p = self.plugin(&n.plugin);
            if p.b("blocked") { continue; }
            let l = self.g.layout(&n.text, st(14.0, 400).wrap(w - 64.0, 20.0), &[]);
            self.plugin_icon(&p, r(x + 16.0, cy + 5.0, 20.0, 20.0));
            let t = self.g.textc(&suggest::title(&p), x + 56.0, cy + 14.0, st(13.1, 700), strong());
            let b = self.badge("PLUGIN", x + 64.0 + t, cy + 14.0);
            self.g.textc(&util::clock_time(n.at), x + 72.0 + t + b, cy + 14.5, st(11.5, 400), muted());
            self.g.draw(&l, x + 56.0, cy + 25.0, ink());
            cy += l.h + 33.0;
        }
        cy - y
    }

    /// Scrolls to a message and lights it up, loading that part if it's further back.
    pub fn go_to(&mut self, id: &str) { let b = self.board.clone(); self.jump(&b, id); }
    /// Puts a message that's loaded in the middle, lit up.
    pub fn light(&mut self, id: &str) {
        let b = self.board.clone();
        if let Some(c) = self.chans.get_mut(&b) { c.hold = Some((id.into(), Instant::now())); }
        self.stop_gliding();
        self.flash = Some((id.into(), Instant::now()));
    }

    // ── Members ──────────────────────────────────────────────────────────────

    fn member_list(&mut self, a: Rect) {
        let pane = self.pane();
        self.tint(a, pane);
        self.g.rect(r(a.x, a.y, 1.0, a.h), line());
        self.g.push(a);
        let p = std::mem::take(&mut self.people);
        let mut y = a.y + 12.0;
        for on in [true, false] {
            let who: Vec<&Person> = p.list.iter().filter(|x| x.online == on).collect();
            if !on { y += 12.0; }
            self.g.textc(&format!("{} — {}", if on { "ONLINE" } else { "OFFLINE" }, who.len()), a.x + 17.0, y + 15.0, st(11.52, 700).spacing(0.69), muted());
            y += 26.0;
            for x in who {
                let row = r(a.x + 11.0, y, a.w - 21.0, 34.0);
                if row.bottom() > a.y && row.y < a.bottom() {
                    let hot = self.hot(row);
                    if hot { self.g.round(row, 4.0, bg3()); }
                    self.hit(row, Act::Member(x.user.clone()), Cursor::Hand, "");
                    let hot = self.hot(row); self.face(&x.user, r(row.x + 6.0, row.y + 5.0, 24.0, 24.0), 11.2, if on { 1.0 } else { 0.5 }, hot);
                    let n = if x.nick.is_empty() { &x.user } else { &x.nick };
                    let c = fade(ink(), if on { 1.0 } else { 0.6 });
                    let cy = if x.line.is_empty() || !on { row.mid().1 } else { self.g.textc(&x.line, row.x + 38.0, row.y + 25.5, st(11.52, 400).max(row.w - 64.0), muted()); row.y + 11.5 };
                    let w = self.g.textc(n, row.x + 38.0, cy, st(14.08, 400).max(row.w - 80.0), c);
                    if x.user == p.owner { self.g.icon("crown", row.x + 42.0 + w, cy - 7.5, 14.0, YELLOW); } else if x.bot { self.g.icon("smart_toy", row.x + 42.0 + w, cy - 7.0, 14.0, muted()); }
                    let (dx, dy) = (row.right() - 11.0, row.mid().1);
                    if on && self.typing.contains_key(&x.user) {
                        let t = self.typing[&x.user].elapsed().as_millis() as f64 / 250.0;
                        let b = r(dx - 13.0, dy - 5.0, 18.0, 10.0);
                        self.g.round(b, 5.0, GREEN);
                        for i in 0..3 { self.g.circle(b.x + 5.0 + 4.0 * i as f64, dy, 1.5, fade(strong(), if (t as i64 % 4) == i { 1.0 } else { 0.45 })); }
                    } else { self.presence(if !on { "offline" } else if x.idle { "idle" } else { "online" }, dx, dy, 5.0, if hot { bg3() } else { bg1() }); }
                }
                y += 34.0;
            }
        }
        self.people = p;
        self.g.pop();
    }
}

#[cfg(test)]
#[test]
fn reading_messages() {
    let l = |t: &str| find_links(t).into_iter().map(|x| x.1).collect::<Vec<_>>();
    assert_eq!(l("see https://a.b/c_(d), and (http://x.y). http:// httpx"), ["https://a.b/c_(d)", "http://x.y"]);
    assert_eq!(mentions("hi @Chris! not me@chris or @christine", "chris").len(), 1);
    assert!(emoji_only("🎉 🦀") && emoji_only("👩‍💻🇺🇸❤️") && !emoji_only("ok 🎉") && !emoji_only("1") && !emoji_only("🎉🎉🎉🎉") && !emoji_only(""));
    assert_eq!(emoji_marks("a ❤️ b 👩‍💻🦀!", 2.0).iter().step_by(4).map(|m| m.0.clone()).collect::<Vec<_>>(), [2..8, 11..26]);
}

/// "a", "a and b", "a, b and c", "a, b, c and 4 others".
fn list_names(n: &[String]) -> String {
    match n {
        [] => "Someone".into(), [a] => a.clone(),
        _ if n.len() <= 3 => format!("{} and {}", n[..n.len() - 1].join(", "), n[n.len() - 1]),
        _ => format!("{} and {} other{}", n[..3].join(", "), n.len() - 3, if n.len() == 4 { "" } else { "s" }),
    }
}
#[cfg(test)]
#[test]
fn names_in_a_row() {
    let n = |k: usize| list_names(&["a", "b", "c", "d", "e"][..k].iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!([n(1), n(2), n(3), n(4), n(5)], ["a", "a and b", "a, b and c", "a, b, c and 1 other", "a, b, c and 2 others"]);
}
