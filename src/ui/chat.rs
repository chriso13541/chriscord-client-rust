//! The chat screen: servers, channels, messages, members.

use super::*;
use std::ops::Range;
use std::rc::Rc;

/// A message's text on screen, for finding the link under the mouse.
pub struct Links { at: Rect, l: Rc<Layout>, text: String, links: Vec<(Range<usize>, String)> }

const RAIL: f64 = 56.0;
const SIDE: f64 = 330.0;
const MEMBERS: f64 = 200.0;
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
    pub fn link_at(&self, p: (f64, f64)) -> Option<String> {
        let x = self.links.iter().find(|x| x.at.has(p))?;
        let (i, on) = x.l.index(p.0 - x.at.x, p.1 - x.at.y, &x.text);
        x.links.iter().find(|l| on && l.0.contains(&i)).map(|l| l.1.clone())
    }

    pub fn chat(&mut self, a: Rect) {
        if self.backdrop.is_some() { self.g.rect(r(a.x, a.y, RAIL, a.h), fade(bg0(), 0.45)); }
        self.rail(r(a.x, a.y, RAIL, a.h));
        let side = SIDE.min((a.w * 0.3).floor());
        self.sidebar(r(a.x + RAIL, a.y, side, a.h));
        let main = r(a.x + RAIL + side, a.y, a.w - RAIL - side, a.h);
        if self.backdrop.is_some() { let c = fade(bg0(), 0.45); self.g.rect(r(main.x, main.y, main.w - if self.members && main.w > 560.0 { MEMBERS } else { 0.0 }, main.h), c); if self.members && main.w > 560.0 { self.g.rect(r(main.right() - MEMBERS, main.y, MEMBERS, 48.0), c); } }
        self.header(r(main.x, main.y, main.w, 48.0));
        let mw = if self.members && main.w > 560.0 { MEMBERS } else { 0.0 };
        let mut y = main.y + 48.0;
        if self.offline { y += self.strip(r(main.x, y, main.w - mw, 30.0), "Connection lost — reconnecting…", YELLOW); }
        if !self.warning.is_empty() { let w = self.warning.clone(); y += self.strip(r(main.x, y, main.w - mw, 30.0), &w, RED); }
        let col = r(main.x, y, main.w - mw, main.bottom() - y);
        let input = self.composer(col);
        self.messages(r(col.x, col.y, col.w, col.h - input));
        if self.dropping && !self.board.is_empty() { self.paint_drop(col.grow(-2.0)); }
        if mw > 0.0 { self.member_list(r(main.right() - mw, main.y + 48.0, mw, main.h - 48.0)); }
    }

    fn strip(&mut self, a: Rect, t: &str, c: Col) -> f64 {
        let l = self.g.layout(t, st(13.0, 600).wrap(a.w - 60.0, 18.0), &[]);
        let a = r(a.x, a.y, a.w, l.h + 12.0);
        self.g.rect(a, fade(c, 0.14));
        self.g.icon("warning", a.x + 16.0, a.y + 7.0, 16.0, c);
        self.g.draw(&l, a.x + 40.0, a.y + 6.0, c);
        a.h
    }

    fn rail(&mut self, a: Rect) {
        self.g.rect(r(a.right() - 1.0, a.y, 1.0, a.h), line());
        let mut y = a.y + 12.0;
        for (i, s) in self.servers.clone().iter().enumerate() {
            let b = r(a.x + 7.5, y, 40.0, 40.0);
            let (on, hot) = (s.domain == self.domain, self.hot(b));
            let h = if on { 32.0 } else if hot { 16.0 } else { 0.0 };
            if h > 0.0 { self.g.corners(r(a.x, b.mid().1 - h / 2.0, 4.0, h), [0.0, 4.0, 4.0, 0.0], strong()); }
            self.server_icon(&s.name, b, if on || hot { 12.0 } else { 20.0 }, 16.0);
            if self.joining == s.domain { self.g.round(b, 12.0, 0x0e1117aa); }
            self.hit(b, Act::Join(i), Cursor::Hand, "");
            y += 48.0;
            if y > a.bottom() - 70.0 { break; }
        }
        self.g.round(r(a.x + 13.75, y, 27.5, 2.0), 1.0, line());
        let b = r(a.x + 7.5, y + 10.0, 40.0, 40.0);
        let hot = self.hot(b);
        self.g.round(b, if hot { 12.0 } else { 20.0 }, if hot { GREEN } else { bg2() });
        self.g.icon("add", b.x + 12.0, b.y + 12.0, 16.0, if hot { strong() } else { GREEN });
        self.hit(b, Act::AddServer, Cursor::Hand, "Add a server");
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
        self.g.rect(a, pane);
        self.g.rect(r(a.right() - 1.0, a.y, 1.0, a.h), line());
        self.g.rect(r(a.x, a.y + 48.0, a.w - 1.0, 1.0), line());
        let name = self.name.clone();
        self.g.textc(&name, a.x + 16.0, a.y + 25.0, st(16.8, 800).max(a.w - 70.0), strong());
        self.tool("close", r(a.right() - 43.0, a.y + 14.0, 26.0, 22.0), 18.0, muted(), Act::ServerList, "Server list");

        let dock = r(a.x + 8.0, a.bottom() - 65.0, a.w - 17.0, 57.0);
        self.g.push(r(a.x, a.y + 49.0, a.w - 1.0, dock.y - a.y - 57.0));
        let mut y = a.y + 57.0;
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
            self.hit(h, Act::Fold(room.name.clone()), Cursor::Hand, "");
            y += 26.0;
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
                for u in self.voice.get(&b.id).cloned().unwrap_or_default() {
                    self.avatar(&u, w.x + 44.0, y + 2.0, 20.0, 10.0, 1.0);
                    let d = self.display(&u);
                    let o = r(w.x + 38.0, y, w.w - 44.0, 24.0);
                    if self.hot(o) { self.g.round(o, 4.0, bg3()); self.avatar(&u, w.x + 44.0, y + 2.0, 20.0, 10.0, 1.0); }
                    self.g.textc(&d, w.x + 72.0, y + 12.0, st(13.6, 400).max(w.w - 90.0), muted());
                    self.hit(o, Act::Voice(u.clone()), Cursor::Hand, "");
                    y += 25.0;
                }
            }
        }
        self.rooms = rooms;
        self.g.pop();

        self.g.round(dock, 10.0, bg2());
        self.g.border(dock, 10.0, 1.0, line());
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
        self.g.text(match s { "online" => "Online", "idle" => "Away", "invisible" => "Invisible", _ => "Offline" }, dock.x + 52.0, dock.y + 31.0, st(11.84, 400), muted());
        self.hit(p, Act::Status, Cursor::Hand, "Set your status");
        for (i, (ic, what)) in [("settings", "Settings"), ("headphones", "Voice"), ("mic", "Voice")].into_iter().enumerate() { self.tool(ic, r(dock.right() - 77.0 - 32.0 * i as f64, dock.y + 14.5, 28.0, 28.0), 20.0, muted(), if i == 0 { Act::Settings("profile") } else { Act::Soon(what) }, if i == 0 { "Settings" } else { "" }); }
        self.g.icon("verified_user", dock.right() - 41.0, dock.y + 21.0, 15.0, if self.warning.is_empty() { GREEN } else { RED });
        self.g.circle(dock.right() - 17.0, dock.y + 28.5, 4.0, if self.offline { RED } else { GREEN });
    }

    fn header(&mut self, a: Rect) {
        self.g.rect(r(a.x, a.bottom() - 1.0, a.w, 1.0), line());
        let name = self.board_name();
        let cy = a.y + 24.0;
        let w = self.g.textc("# ", a.x + 16.0, cy, st(16.0, 400), muted());
        self.g.textc(&name, a.x + 16.0 + w, cy, st(16.0, 700).max(a.w - if a.w < 420.0 { 40.0 } else if a.w < 640.0 { 360.0 } else { 480.0 }), strong());
        if a.w < 420.0 { return; }
        let s = r(a.right() - 196.0, a.y + 9.0, 180.0, 30.0);
        self.g.round(s, 6.0, bg2());
        self.g.border(s, 6.0, 1.0, line());
        let t = format!("Search {}", self.name);
        self.g.textc(&t, s.x + 11.0, cy, st(13.6, 400).max(136.0), muted());
        self.g.icon("search", s.right() - 26.0, s.y + 7.0, 16.0, muted());
        self.hit(s, Act::Soon("Search"), Cursor::Hand, "");
        let c = if self.members { accent() } else { muted() };
        let l = self.g.layout("Members", st(13.6, 600), &[]);
        let b = r(s.x - 24.0 - l.w - 22.0, a.y + 9.5, l.w + 38.0, 28.0);
        if self.hot(b) { self.g.round(b, 4.0, bg3()); }
        self.g.icon("group", b.x + 8.0, cy - 9.0, 18.0, c);
        self.g.draw(&l, b.x + 30.0, cy - l.h / 2.0, c);
        self.hit(b, Act::Members, Cursor::Hand, "");
        if a.w < 640.0 { return; }
        for (i, (ic, what)) in [("download", "The downloads list"), ("keep", "The pinned messages list"), ("notifications", "Notification settings")].into_iter().enumerate() { self.tool(ic, r(b.x - 12.0 - 32.0 - 42.0 * i as f64, a.y + 9.5, 32.0, 28.0), 20.0, muted(), Act::Soon(what), ""); }
    }

    fn board_name(&self) -> String { self.rooms.iter().flat_map(|r| &r.boards).find(|b| b.id == self.board).map(|b| b.name.clone()).unwrap_or_default() }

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
        total += self.paint_waiting(b.x, a.bottom() - total, b.w);
        self.box_at = (b.right(), b.y);
        if tiles > 0.0 { let k = if focus { accent_dim() } else { line() }; self.g.corners(b, [0.0, 0.0, 8.0, 8.0], k); self.g.corners(b.grow(-1.0), [0.0, 0.0, 7.0, 7.0], bg3()); }
        else { self.g.round(b, 8.0, bg3()); self.g.border(b, 8.0, 1.0, if focus { accent_dim() } else { line() }); }
        self.hit(b, Act::Focus(Box_::Compose), Cursor::Text, "");
        let cy = b.mid().1;
        self.tool("add", r(b.x + 13.0, cy - 15.0, 26.0, 30.0), 22.0, muted(), Act::Attach, "Attach files (or drag and drop)");
        let hint = format!("Message  #{}", self.board_name());
        let caret = self.caret();
        self.boxes[&Box_::Compose].draw(&self.g, r(b.x + 47.0, b.y + (h - th) / 2.0, tw, th), style, 22.32, &hint, focus, caret);
        self.tool("sticker", r(b.right() - 111.0, cy - 16.0, 28.0, 32.0), 24.0, muted(), Act::Soon("Stickers"), "");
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
        // Heights first (kept from before where nothing changed), then only
        // what's in view is drawn.
        let mut rows: Vec<(f64, bool, bool)> = Vec::with_capacity(c.msgs.len()); // height, grouped, new day
        let mut total = 16.0 + 32.0;
        for i in 0..c.msgs.len() {
            let (m, prev) = (&c.msgs[i], i.checked_sub(1).map(|i| &c.msgs[i]));
            let day = prev.is_none_or(|p| !same_day(p.at, m.at));
            let g = !day && grouped(prev, m);
            let editing = self.editing.as_deref() == Some(&m.id);
            let h = match c.heights.get(&m.id) {
                Some(&(hw, hg, h)) if hw == w && hg == g && !editing => h,
                _ => { let h = self.paint_msg(m, g, x, 0.0, w, false); if !editing { c.heights.insert(m.id.clone(), (w, g, h)); } h }
            };
            total += h + if day { 39.0 } else { 0.0 };
            rows.push((h, g, day));
        }
        total += 16.0;
        let most = (total - a.h).max(0.0);
        c.scroll = c.scroll.min(most);
        c.most = most;
        if c.scroll > most - 400.0 && !c.start && !c.older && !self.offline { if let Some(m) = c.msgs.first() { c.older = true; self.send(Cmd::Older { board: self.board.clone(), before: m.id.clone() }); } }
        // Pulled past the end: held a moment, then back.
        let pull = { let t = self.stretch.1.elapsed().as_secs_f64() - 0.11; self.stretch.0 * if t <= 0.0 { 1.0 } else { (1.0 - t / 0.38).clamp(0.0, 1.0).powi(3) } };
        let mut y = pull + if total < a.h { a.y } else { a.bottom() - total + c.scroll };
        y += 16.0;
        let top = if c.start { "— Beginning of the channel —" } else { "Loading older messages…" };
        if y + 32.0 > a.y { self.g.centre(top, r(x, y, w, 32.0), st(13.6, 400).italic(), muted()); }
        y += 32.0;
        for (m, (h, g, day)) in c.msgs.iter().zip(rows) {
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
            if y + h > a.y && y < a.bottom() { self.paint_msg(m, g, x, y, w, true); }
            y += h;
        }
        if total > a.h {
            let th = (a.h * a.h / total).max(30.0);
            self.g.round(r(a.right() - 6.0, a.y + (a.h - th) * (1.0 - c.scroll / most), 6.0, th), 3.0, bg3());
        }
        if c.scroll > 300.0 {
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
        if m.kind == "join" {
            if on {
                // One of a few lines, picked by the message's id so everyone sees the same.
                let n = self.display(&m.user);
                let i = m.id.encode_utf16().map(|c| c as usize).sum::<usize>() % 5;
                let t = [format!("{n} joined the server."), format!("Welcome, {n}! Say hi."), format!("{n} just showed up."), format!("Everyone welcome {n}!"), format!("{n} hopped into the server.")][i].clone();
                let s = t.find(&n).unwrap_or(0);
                let l = self.g.layout(&t, st(14.72, 400).max(bw - 70.0), &[(s..s + n.len(), Mark::Bold), (s..s + n.len(), Mark::Color(strong()))]);
                self.g.icon("arrow_forward", x + 17.0, y + 6.0, 18.0, GREEN);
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
                self.avatar(&m.user, x + 8.0, cy + 2.0, 36.0, 13.6, 1.0);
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
            let (text, gaps) = self.with_gaps(&m.text);
            let big = m.state != State::Locked && emoji_only(&text);
            let dim = matches!(m.state, State::Locked | State::Broken);
            let links = if big || dim { vec![] } else { find_links(&text) };
            let mut marks: Marks = links.iter().map(|l| (l.0.clone(), Mark::Color(accent()))).collect();
            let hover = on.then(|| self.hover.first().cloned()).flatten();
            if let (true, Some(Act::Link(u))) = (hot, &hover) { marks.extend(links.iter().filter(|l| l.1 == *u).map(|l| (l.0.clone(), Mark::Underline))); }
            if text.contains('@') {
                for p in self.people.list.iter().map(|p| p.user.as_str()).chain(["everyone"]) { for at in mentions(&text, p) { marks.push((at.clone(), Mark::Color(rgb(0xc9d3ff)))); marks.push((at, Mark::Back(rgb(0x2b3350)))); } }
            }
            if !big { marks.extend(emoji_marks(&text, 14.4)); }
            marks.extend(gaps.iter().map(|g| (g.0..g.0 + super::emoji::GAP.len_utf8(), Mark::Gap(if big { 8000 } else { 2600 }))));
            let s = if big { st(79.2 / super::emoji::EM, 400).wrap(bw, 92.0) } else { st(14.4, 400).wrap(bw, BODY) };
            let l = self.g.layout(&text, if dim { s.italic() } else { s }, &marks);
            if on {
                self.g.draw(&l, bx, cy, if dim { muted() } else if m.state == State::Forged { rgb(0xf47373) } else { ink() });
                if !links.is_empty() { let at = r(bx, cy, l.w, l.h).meet(&self.g.clip()); if at.h > 0.0 { self.links.push(Links { at: r(bx, cy, l.w, l.h), l: l.clone(), text: text.clone(), links }); } }
            }
            if on {
                for (at, id) in &gaps {
                    let c = l.char_at(*at);
                    let q = c.w - if big { 2.0 } else { 1.5 };
                    self.emoji_picture(id, r(bx + c.x + (c.w - q) / 2.0, cy + c.y + (c.h - q) / 2.0, q, q));
                }
            }
            cy += l.h;
        }
        if !m.reactions.is_empty() {
            cy += 4.0;
            let mut rx = bx;
            for (e, n, who) in &m.reactions {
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
                    self.hit(b, Act::React(m.id.clone(), e.clone()), Cursor::Hand, "");
                }
                rx += b.w + 4.0;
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

    fn attachment(&mut self, m: &Msg, i: usize, f: &Att, x: f64, y: f64, w: f64, on: bool) -> f64 {
        let key = format!("{}#{i}", m.id);
        let picture = f.mime.starts_with("image/") && f.mime != "image/svg+xml" && !f.missing && !f.spoiler && f.size < 24 << 20;
        if picture && !matches!(self.files.get(&key), Some((Pic::Failed, _))) {
            // Its shape comes with the message, so nothing jumps when it loads.
            let (iw, ih) = match self.files.get(&key) { Some((Pic::Got(p), _)) if f.w == 0 => (p.w, p.h), _ if f.w > 0 && f.h > 0 => (f.w as f64, f.h as f64), _ => (320.0, 200.0) };
            let k = (520f64.min(w) / iw).min(350.0 / ih).min(1.0);
            let a = r(x, y, iw * k, ih * k);
            if on {
                if !self.files.contains_key(&key) { self.files.insert(key.clone(), (Pic::Asked, Instant::now())); self.send(Cmd::File { id: key.clone(), meta: f.clone(), save: false }); }
                let e = self.files.get_mut(&key).unwrap();
                e.1 = Instant::now();
                if let Pic::Got(p) = &e.0 { self.g.image(p, a, 8.0, 1.0); self.hit(a, Act::Picture(key), Cursor::Hand, ""); } else { self.g.round(a, 8.0, bg2()); self.g.centre("Loading…", a, st(12.5, 400), muted()); }
            }
            return a.h;
        }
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
        38.0
    }

    /// Scrolls to a message that's loaded, and lights it up.
    pub fn go_to(&mut self, id: &str) {
        let Some(c) = self.chans.get_mut(&self.board) else { return };
        let Some(i) = c.msgs.iter().position(|m| m.id == id) else { return self.toast("That message is further back — scroll up to load it") };
        let below: f64 = c.msgs[i + 1..].iter().map(|m| c.heights.get(&m.id).map_or(40.0, |h| h.2)).sum();
        c.scroll = (below - 200.0).max(0.0);
        self.flash = Some((id.into(), Instant::now()));
    }

    // ── Members ──────────────────────────────────────────────────────────────

    fn member_list(&mut self, a: Rect) {
        let pane = self.pane();
        self.g.rect(a, pane);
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
                    self.avatar(&x.user, row.x + 6.0, row.y + 5.0, 24.0, 11.2, if on { 1.0 } else { 0.5 });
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
