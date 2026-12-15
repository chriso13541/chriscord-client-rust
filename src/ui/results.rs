//! Search: the box in the header with its filters and what it offers, and
//! the panel beside the chat that shows what was found — or what's pinned.

use super::suggest::{paint_marks, Paint_};
use super::*;
use crate::search::{self, Query};

const FULL: usize = 25; // how many each search looks for before it stops
pub const WIDE: f64 = 300.0;

#[derive(Default, PartialEq, Clone, Copy)]
pub enum Mode { #[default] None, Pins, Search }
#[derive(Default, Clone)]
struct Offer { icon: &'static str, user: String, name: String, hint: String, put: String }
#[derive(Default)]
pub struct Results {
    pub mode: Mode, pins: (String, Option<Vec<Msg>>), found: Found, q: Query, channel: String, stopping: bool, waiting: bool,
    pub open: bool, offers: Vec<Offer>, on: Option<usize>, title: &'static str,
    /// Everyone who's written here: name, when last, whether imported; and when that was asked.
    authors: (Vec<(String, i64, bool)>, Option<Instant>),
    pub scroll: f64, most: f64, heights: HashMap<String, f64>,
    /// The box on screen.
    pub at: Rect,
}

impl Results { pub fn all(&self) -> &[Msg] { if self.mode == Mode::Pins { self.pins.1.as_deref().unwrap_or(&[]) } else { &self.found.msgs } } }

/// The search box's colours: each filter's name and value, and what's wrong.
fn colours(t: &str, rooms: &[Room]) -> Marks {
    search::filters(t).into_iter().flat_map(|f| {
        let v = search::unquote(&t[f.value.clone()]);
        let bad = !v.is_empty() && match f.key { "has" => !search::HAS.iter().any(|h| h.0 == v.to_lowercase()), "from" => false, "in" => !rooms.iter().flat_map(|r| &r.boards).any(|b| b.name.eq_ignore_ascii_case(v.trim_start_matches('#'))), _ => search::dates(v).is_none() };
        let mut m = paint_marks(&[(f.name.clone(), Paint_::Plugin)]);
        if !f.value.is_empty() { m.extend(if bad { paint_marks(&[(f.value.clone(), Paint_::Bad)]) } else { vec![(f.value.clone(), Mark::Back(fade(accent(), 0.18)))] }); }
        m
    }).collect()
}
/// The word the caret is in: where it starts and ends, its filter, its value.
fn word_at(t: &str, caret: usize) -> (usize, usize, Option<&'static str>, String) {
    let a = t[..caret].rfind(char::is_whitespace).map_or(0, |i| i + t[i..].chars().next().unwrap().len_utf8());
    let b = t[caret..].find(char::is_whitespace).map_or(t.len(), |i| caret + i);
    let w = &t[a..caret];
    match ["from", "has", "in", "date", "before", "after"].into_iter().find(|k| w.get(..k.len()).is_some_and(|x| x.eq_ignore_ascii_case(k)) && w[k.len()..].starts_with(':')) { Some(k) => (a, b, Some(k), search::unquote(&w[k.len() + 1..]).into()), None => (a, b, None, w.into()) }
}
fn quoted(n: &str) -> String { if n.contains(char::is_whitespace) { format!("\"{n}\"") } else { n.into() } }
fn number(n: i64) -> String { let s = n.to_string(); let mut o = String::new(); for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 && c != '-' { o.push(','); } o.push(c); } o }

impl App {
    // ── The box ──────────────────────────────────────────────────────────────

    /// The search box, ending at `right`; gives where it starts.
    pub fn search_box(&mut self, right: f64, cy: f64, room: f64) -> f64 {
        let on = self.focus == Some(Box_::Search);
        let text = self.boxes[&Box_::Search].text.clone();
        let wide = on || !text.is_empty();
        let w = self.size("search", if wide { 340f64.min(room) } else { 180.0 }, 190.0).min(room.max(180.0));
        let s = r(right - w, cy - 15.0, w, 30.0);
        self.x.res.at = s;
        self.g.round(s, 6.0, bg2());
        self.g.border(s, 6.0, 1.0, if on { accent_dim() } else { line() });
        self.hit(s, Act::Focus(Box_::Search), Cursor::Text, "");
        let caret = self.caret();
        let hint = format!("Search {}", self.name);
        let field = r(s.x + 11.0, s.y, s.w - if text.is_empty() { 42.0 } else { 62.0 }, s.h);
        self.boxes[&Box_::Search].draw(&self.g, field, st(13.6, 400), 0.0, &hint, on, caret);
        self.tool("search", r(s.right() - 30.0, s.y + 3.0, 24.0, 24.0), 16.0, muted(), Act::Do("search", String::new()), "");
        if !text.is_empty() { self.tool("close", r(s.right() - 52.0, s.y + 3.0, 22.0, 24.0), 15.0, muted(), Act::Do("search-clear", String::new()), "Clear the search"); }
        s.x
    }

    /// The box has changed, or its caret's moved.
    pub fn search_typed(&mut self) {
        let (t, caret) = { let f = &self.boxes[&Box_::Search]; (f.text.clone(), f.caret()) };
        let m = colours(&t, &self.rooms);
        self.field(Box_::Search).paint = m;
        let (_, _, key, val) = word_at(&t, caret);
        let low = val.to_lowercase();
        let mut v: Vec<Offer> = vec![];
        let add = |v: &mut Vec<Offer>, icon: &'static str, name: &str, hint: &str, put: String| v.push(Offer { icon, name: name.into(), hint: hint.into(), put, ..Default::default() });
        let mut on = Some(0);
        self.x.res.title = match key {
            None => {
                for (k, ic, h) in [("from", "person", "user"), ("has", "attach_file", "link, image, video, audio or file"), ("in", "tag", "channel"), ("date", "calendar_month", "a day or a range")] { if k.starts_with(&low) { add(&mut v, ic, &format!("{k}:"), h, format!("{k}:")); } }
                if low.is_empty() { on = None; } // with nothing typed there, Enter still searches
                "Search Options"
            }
            Some("from") => {
                if self.x.res.authors.1.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) { self.x.res.authors.1 = Some(Instant::now()); self.api("authors", "", "GET", "/api/search/authors".into(), None); }
                let mut who = self.x.res.authors.0.clone();
                for p in &self.people.list { if !who.iter().any(|w| w.0.eq_ignore_ascii_case(&p.user)) { who.push((p.user.clone(), 0, false)); } }
                who.retain(|w| w.0.to_lowercase().contains(&low));
                // Names that start that way first, then whoever wrote last.
                who.sort_by(|a, b| b.0.to_lowercase().starts_with(&low).cmp(&a.0.to_lowercase().starts_with(&low)).then(b.1.cmp(&a.1)).then(a.0.cmp(&b.0)));
                for (n, last, imported) in who.into_iter().take(10) { v.push(Offer { hint: if imported { "imported".into() } else if last > 0 { format!("last wrote {}", util::short_date(last)) } else { String::new() }, put: format!("from:{} ", quoted(&n)), user: n.clone(), name: n, icon: "" }); }
                "From User"
            }
            Some("has") => { for (k, ic, n) in search::HAS { if k.starts_with(&low) { add(&mut v, ic, n, &format!("has:{k}"), format!("has:{k} ")); } } "Message Contains" }
            Some("in") => { let l = low.trim_start_matches('#'); for b in self.rooms.iter().filter(|r| !r.voice).flat_map(|r| &r.boards).filter(|b| b.name.to_lowercase().contains(l)).take(12) { add(&mut v, "tag", &b.name, "", format!("in:{} ", quoted(&b.name))); } "In Channel" }
            Some(k) => {
                let all = [("today", "Today"), ("yesterday", "Yesterday"), ("week", "Past 7 days"), ("month", "Past 30 days")];
                for (d, n) in &all[..if k == "date" { 4 } else { 2 }] { if d.starts_with(&low) { add(&mut v, "calendar_month", n, &format!("{k}:{d}"), format!("{k}:{d} ")); } }
                if let Some((a, b)) = search::dates(&val).filter(|_| v.is_empty()) { add(&mut v, "calendar_month", &if b - a < 90000 { util::short_date(a) } else { format!("{} – {}", util::short_date(a), util::short_date(b - 43200)) }, "", format!("{k}:{val} ")); }
                if v.is_empty() || low.is_empty() { add(&mut v, "info", "A day or a range", if k == "date" { "2026-09-01..2026-09-30" } else { "2026-09-01" }, String::new()); }
                if low.is_empty() { on = None; }
                match k { "date" => "Date", "before" => "Before", _ => "After" }
            }
        };
        self.x.res.on = on.filter(|_| v.first().is_some_and(|o| !o.put.is_empty()));
        self.x.res.open = !v.is_empty() || key.is_some();
        self.x.res.offers = v;
    }
    pub fn search_pick(&mut self, i: usize) {
        let Some(o) = self.x.res.offers.get(i).cloned().filter(|o| !o.put.is_empty()) else { return };
        let f = self.field(Box_::Search);
        let (a, mut b, _, _) = word_at(&f.text, f.caret());
        if o.put.ends_with(' ') && f.text[b..].starts_with(' ') { b += 1; }
        f.replace(a..b, &o.put);
        self.focus(Some(Box_::Search));
        self.search_typed();
    }
    /// A key in the search box. True if that's dealt with.
    pub fn search_key(&mut self, k: K) -> bool {
        if self.focus != Some(Box_::Search) { return false; }
        self.dirty = true;
        let n = self.x.res.offers.len();
        match k {
            K::Up | K::Down if self.x.res.open && n > 0 => { let up = k == K::Up; self.x.res.on = Some(match self.x.res.on { None => if up { n - 1 } else { 0 }, Some(i) => (i + if up { n - 1 } else { 1 }) % n }); }
            K::Enter | K::Tab if self.x.res.open && self.x.res.on.is_some() => { let i = self.x.res.on.unwrap(); self.search_pick(i); }
            K::Enter => self.run_search(),
            K::Esc => if self.x.res.open { self.x.res.open = false; } else { self.close_results(); self.focus(Some(Box_::Compose)); },
            _ => return false,
        }
        true
    }

    pub fn paint_offers(&mut self, a: Rect) {
        if !self.x.res.open || self.focus != Some(Box_::Search) { return; }
        let at = self.x.res.at;
        let v = self.x.res.offers.clone();
        let w = 320f64.min(a.w - 16.0);
        let b = r(at.right() - w, at.bottom() + 6.0, w, 40.0 + if v.is_empty() { 30.0 } else { v.len() as f64 * 34.0 });
        self.shadow(b, 8.0);
        self.g.round(b, 8.0, bg2());
        self.g.border(b, 8.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.textc(&self.x.res.title.to_uppercase(), b.x + 14.0, b.y + 19.0, st(10.9, 800).spacing(0.33), muted());
        if v.is_empty() { self.g.textc("No matches", b.x + 14.0, b.y + 46.0, st(13.6, 400), muted()); }
        for (i, o) in v.iter().enumerate() {
            let q = r(b.x + 6.0, b.y + 32.0 + 34.0 * i as f64, b.w - 12.0, 33.0);
            let pick = !o.put.is_empty();
            if pick && (self.x.res.on == Some(i) || self.hot(q)) { self.g.round(q, 4.0, bg3()); }
            let cy = q.mid().1;
            if o.user.is_empty() { self.g.icon(o.icon, q.x + 9.0, cy - 9.0, 18.0, muted()); } else { self.avatar(&o.user, q.x + 7.0, cy - 11.0, 22.0, 10.4, 1.0); }
            let n = self.g.textc(&o.name, q.x + 38.0, cy, st(13.76, 700).max(q.w - 60.0), if pick { strong() } else { muted() });
            let h = self.g.layout(&o.hint, st(12.5, 400).max((q.w - n - 60.0).max(1.0)), &[]);
            if q.w - n > 70.0 { self.g.draw(&h, q.right() - h.w - 8.0, cy - h.h / 2.0, muted()); }
            if pick { self.hit(q, Act::Do("search-pick", i.to_string()), Cursor::Hand, ""); }
        }
    }

    // ── Searching ────────────────────────────────────────────────────────────

    pub fn run_search(&mut self) {
        let raw = self.field(Box_::Search).text.trim().to_string();
        self.x.res.open = false;
        if raw.is_empty() { return self.close_results(); }
        let mut q = match search::parse(&raw) { Ok(q) => q, Err(e) => return self.toast(e) };
        let name = q.channel.clone();
        if !name.is_empty() { match self.rooms.iter().flat_map(|r| &r.boards).find(|b| b.name.eq_ignore_ascii_case(&name)) { Some(b) => q.channel = b.id.clone(), None => return self.toast(format!("There’s no channel called #{name}")) } }
        if q == Query::default() { return self.close_results(); }
        if self.offline { return self.toast("Not connected — try again in a moment"); }
        let at = std::mem::take(&mut self.x.res.authors);
        self.x.res = Results { mode: Mode::Search, q: q.clone(), channel: name, waiting: true, authors: at, at: self.x.res.at, found: Found { busy: true, total: -1, ..Default::default() }, ..Default::default() };
        self.send(Cmd::Search { q, want: FULL });
        self.focus(None);
    }
    pub fn got_found(&mut self, mut f: Found) {
        let s = &mut self.x.res;
        if s.mode != Mode::Search || (!s.waiting && f.no != s.found.no) { return; }
        let mut msgs = std::mem::take(&mut s.found.msgs);
        msgs.append(&mut f.msgs);
        if !f.busy { s.stopping = false; }
        let why = f.problem.clone();
        s.found = Found { msgs, ..f };
        s.waiting = false;
        if !why.is_empty() { self.toast(format!("Search failed: {why}")); }
    }
    pub fn got_authors(&mut self, j: &Json) {
        self.x.res.authors.0 = j.get("authors").arr().iter().map(|a| (a.s("username"), util::parse_time(a.get("last_at").str()).unwrap_or(0), a.b("imported"))).collect();
        if self.x.res.open { self.search_typed(); }
    }
    pub fn toggle_pins(&mut self) {
        if self.x.res.mode == Mode::Pins { return self.close_results(); }
        self.close_results();
        self.show_pins();
    }
    fn show_pins(&mut self) { if self.board.is_empty() { return; } (self.x.res.mode, self.x.res.pins) = (Mode::Pins, (self.board.clone(), None)); self.send(Cmd::Pins(self.board.clone())); }
    pub fn got_pins(&mut self, board: String, msgs: Vec<Msg>) { let s = &mut self.x.res; if s.mode == Mode::Pins && s.pins.0 == board { s.pins.1 = Some(msgs); s.heights.clear(); } }
    /// The list of pins follows the channel, and what's pinned there.
    pub fn pins_changed(&mut self) { if self.x.res.mode == Mode::Pins { if self.x.res.pins.0 != self.board { self.x.res.scroll = 0.0; self.show_pins(); } else { self.send(Cmd::Pins(self.board.clone())); } } }
    pub fn close_results(&mut self) {
        if self.x.res.mode == Mode::Search { self.send(Cmd::SearchStop); }
        let at = std::mem::take(&mut self.x.res.authors);
        self.x.res = Results { authors: at, at: self.x.res.at, ..Default::default() };
        let f = self.field(Box_::Search);
        f.take();
        f.paint.clear();
    }
    pub fn results_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "search" => self.run_search(),
            "search-clear" => { self.close_results(); self.focus(Some(Box_::Search)); self.search_typed(); }
            "search-pick" => self.search_pick(arg.parse().unwrap_or(99)),
            "search-more" => { self.x.res.found.busy = true; self.send(Cmd::SearchMore(FULL)); }
            "search-stop" => { self.x.res.stopping = true; self.send(Cmd::SearchStop); }
            "results-close" => self.close_results(),
            "pins" => self.toggle_pins(),
            "jump" => { let (b, id) = arg.split_once('\0').unwrap_or((arg, "")); self.jump(b, id); }
            _ => return false,
        }
        true
    }
    pub fn scroll_results(&mut self, d: f64) { self.x.res.scroll = (self.x.res.scroll - d).clamp(0.0, self.x.res.most); self.dirty = true; }

    /// Goes to a message, wherever it is.
    pub fn jump(&mut self, board: &str, id: &str) {
        if !self.rooms.iter().flat_map(|r| &r.boards).any(|x| x.id == board) { return self.toast("That channel isn't one you can see"); }
        if let Some(r) = self.rooms.iter().find(|r| r.boards.iter().any(|b| b.id == board)).map(|r| r.name.clone()) { self.folded.remove(&r); }
        if board != self.board { self.open(board.into()); }
        if self.chans.get(board).is_some_and(|c| c.loaded && c.msgs.iter().any(|m| m.id == id)) { self.light(id); }
        else { self.send(Cmd::Around { board: board.into(), id: id.into() }); }
        self.dirty = true;
    }

    // ── The panel ────────────────────────────────────────────────────────────

    pub fn results_panel(&mut self, a: Rect) {
        let pane = self.pane();
        self.g.rect(a, pane);
        self.g.rect(r(a.x, a.y, 1.0, a.h), line());
        let mut s = std::mem::take(&mut self.x.res);
        let (x, w) = (a.x + 12.0, a.w - 22.0);
        let mut y = a.y + 12.0;
        if s.mode == Mode::Pins {
            self.g.icon("keep", x, y + 1.0, 18.0, strong());
            self.g.textc("Pinned Messages", x + 24.0, y + 10.0, st(13.4, 700), strong());
            y += 22.0;
        } else {
            let n = s.found.msgs.len();
            let count = if s.found.busy && n == 0 { "Searching".into() } else { format!("{n}{} result{}", if s.found.done { "" } else { "+" }, if n == 1 { "" } else { "s" }) };
            let t = format!("{count} for {}", if s.q.text.is_empty() { "your filters".into() } else { format!("“{}”", s.q.text) });
            let l = self.g.layout(&t, st(12.6, 400).wrap(w - 30.0, 17.0), &[(0..count.len(), Mark::Color(strong())), (0..count.len(), Mark::Bold)]);
            self.g.draw(&l, x, y + 1.0, muted());
            y += l.h + 3.0;
            let mut pills = vec![];
            if !s.q.from.is_empty() { pills.push(format!("from: {}", s.q.from)); }
            pills.extend(s.q.has.iter().map(|h| format!("has: {h}")));
            if !s.channel.is_empty() { pills.push(format!("in: #{}", s.channel)); }
            match (s.q.after, s.q.before) { (Some(a), Some(b)) => pills.push(if b - a < 90000 { util::short_date(a) } else { format!("{} – {}", util::short_date(a), util::short_date(b - 43200)) }), (Some(a), _) => pills.push(format!("from {}", util::short_date(a))), (_, Some(b)) => pills.push(format!("before {}", util::short_date(b))), _ => {} }
            let mut px = x;
            for p in &pills { let l = self.g.layout(p, st(11.5, 400).max(w - 12.0), &[]); if px + l.w + 12.0 > x + w && px > x { px = x; y += 22.0; } let q = r(px, y, l.w + 12.0, 19.0); self.g.round(q, 4.0, fade(accent(), 0.18)); self.g.draw(&l, q.x + 6.0, q.mid().1 - l.h / 2.0, strong()); px += q.w + 4.0; }
            if !pills.is_empty() { y += 24.0; }
        }
        self.tool("close", r(a.right() - 34.0, a.y + 9.0, 24.0, 24.0), 16.0, muted(), Act::Do("results-close", String::new()), "Back to the members");
        y += 8.0;
        self.g.rect(r(x, y, w, 1.0), line());
        let body = r(a.x + 1.0, y + 1.0, a.w - 1.0, a.bottom() - y - 1.0);
        self.g.push(body);
        let msgs: &[Msg] = if s.mode == Mode::Pins { s.pins.1.as_deref().unwrap_or(&[]) } else { &s.found.msgs };
        let mut ry = body.y + 8.0 - s.scroll;
        let top = ry;
        for m in msgs {
            let h = match s.heights.get(&m.id) { Some(h) => *h, None => { let h = self.measured(|a| a.found_row(m, x - 4.0, 0.0, w + 8.0, 0.0)); s.heights.insert(m.id.clone(), h); h } };
            if ry + h > body.y && ry < body.bottom() { self.found_row(m, x - 4.0, ry, w + 8.0, h); }
            ry += h + 2.0;
        }
        let mid = |s: &App, t: &str, y: f64, c: Col| { let l = s.g.layout(t, st(12.2, 400).wrap(w, 17.0), &[]); for b in [&l] { s.g.draw(b, x + (w - b.w) / 2.0, y, c); } l.h };
        if s.mode == Mode::Pins {
            let n = self.board_name();
            if s.pins.1.is_none() { mid(self, "Loading…", ry + 12.0, muted()); }
            else if msgs.is_empty() { self.g.icon("keep", x + w / 2.0 - 18.0, ry + 20.0, 36.0, fade(muted(), 0.6)); mid(self, &format!("No pinned messages exist in #{n} yet."), ry + 66.0, muted()); ry += 100.0; }
        } else {
            let f = &s.found;
            ry += 10.0;
            if msgs.is_empty() && f.done { ry += mid(self, "No messages found.", ry, muted()) + 10.0; }
            let far = { let of = if f.total > 0 { format!(" of {}", number(f.total)) } else { String::new() }; format!("{}{of} message{}{}", number(f.searched as i64), if f.searched == 1 && of.is_empty() { "" } else { "s" }, if f.oldest > 0 { format!(" · back to {}", util::short_date(f.oldest)) } else { String::new() }) };
            let t = if f.busy && s.stopping { "Stopping…".into() } else if f.busy { if f.searched > 0 { format!("Searching… {far}") } else { "Searching…".into() } } else if f.done { format!("That’s everything: {far}") } else { format!("Searched {far}") };
            ry += mid(self, &t, ry, muted()) + 8.0;
            if f.total > 0 && !f.done { let b = r(x + w * 0.1, ry, w * 0.8, 4.0); self.g.round(b, 2.0, bg3()); self.g.round(r(b.x, b.y, (b.w * f.searched as f64 / f.total as f64).clamp(4.0, b.w), 4.0), 2.0, accent()); ry += 14.0; }
            if !f.done { let t = if f.busy { "Stop" } else { "Search older" }; let bw = self.g.layout(t, st(12.8, 600), &[]).w + 30.0; let b = r(x + (w - bw) / 2.0, ry, bw, 30.0); self.g.round(b, 6.0, if self.hot(b) { accent() } else { bg3() }); self.g.border(b, 6.0, 1.0, line()); self.g.centre(t, b, st(12.8, 600), if self.hot(b) { WHITE } else { ink() }); self.hit(b, Act::Do(if f.busy { "search-stop" } else { "search-more" }, String::new()), Cursor::Hand, ""); ry += 40.0; }
        }
        self.g.pop();
        s.most = (ry + 12.0 - top - body.h).max(0.0);
        s.scroll = s.scroll.min(s.most);
        if s.most > 0.0 { let h = (body.h * body.h / (s.most + body.h)).max(30.0); self.g.round(r(a.right() - 6.0, body.y + (body.h - h) * s.scroll / s.most, 5.0, h), 2.5, bg3()); }
        self.x.res = s;
    }

    /// A found message, small; gives its height.
    fn found_row(&mut self, m: &Msg, x: f64, y: f64, w: f64, h: f64) -> f64 {
        let row = r(x, y, w, h);
        if self.hot(row) { self.g.round(row, 6.0, bg3()); }
        self.hit(row, Act::Do("jump", format!("{}\0{}", m.board, m.id)), Cursor::Hand, "");
        let (x, w) = (x + 6.0, w - 12.0);
        let cy = y + 15.0;
        self.avatar(&m.user, x, cy - 9.0, 18.0, 9.9, 1.0);
        let chan = self.rooms.iter().flat_map(|r| &r.boards).find(|b| b.id == m.board).map(|b| format!("#{}", b.name)).unwrap_or_default();
        let today = { let (a, b) = (util::local(m.at), util::local(util::now())); (a.y, a.mon, a.d) == (b.y, b.mon, b.d) };
        let time = self.g.layout(&if today { util::clock_time(m.at) } else { util::short_date(m.at) }, st(10.6, 400), &[]);
        self.g.draw(&time, x + w - time.w, cy - time.h / 2.0, muted());
        let room = w - 24.0 - time.w - 8.0;
        let name = self.display(&m.user);
        let n = self.g.textc(&name, x + 24.0, cy, st(12.5, 600).max(room * 0.62), strong());
        if room - n > 40.0 { let l = self.g.layout(&chan, st(10.6, 400).max(room - n - 16.0), &[]); self.g.round(r(x + 30.0 + n, cy - 8.0, l.w + 10.0, 16.0), 3.0, bg2()); self.g.draw(&l, x + 35.0 + n, cy - l.h / 2.0, muted()); }
        let mut y = y + 28.0;
        let pic = |f: &Att| f.mime.starts_with("image/") && f.mime != "image/svg+xml" && !f.missing;
        let all: Vec<(usize, &Att)> = m.atts.iter().enumerate().filter(|f| pic(f.1)).take(4).collect();
        let cell = if all.len() > 1 { (w - 4.0) / 2.0 } else { w };
        for pair in all.chunks(2) {
            let mut high = 0.0f64;
            for (k, (i, f)) in pair.iter().enumerate() {
                let (iw, ih) = if f.w > 0 && f.h > 0 { (f.w as f64, f.h as f64) } else { (320.0, 200.0) };
                let z = (cell / iw).min(140.0 / ih).min(1.0);
                let b = r(x + (cell + 4.0) * k as f64, y, iw * z, ih * z);
                self.file_picture(&format!("{}#{i}", m.id), f, b, 6.0);
                high = high.max(b.h);
            }
            y += high + 4.0;
        }
        for f in m.atts.iter().filter(|f| !pic(f)) {
            self.g.icon(if f.missing { "error" } else { super::attach::file_icon(&f.name) }, x, y + 1.0, 14.0, muted());
            self.g.textc(&if f.missing { format!("{} (not found)", f.name) } else { f.name.clone() }, x + 18.0, y + 8.0, st(11.5, 400).max(w - 18.0), muted());
            y += 19.0;
        }
        if !m.text.is_empty() {
            let (rest, stick) = self.stickers_in(&m.text);
            let s = self.shown_text(&if rest.is_empty() { stick.iter().map(|s| format!("(sticker: {})", s.0)).collect::<Vec<_>>().join(" ") } else { rest });
            let mut marks = s.marks.clone();
            marks.extend(s.gaps.iter().map(|g| (g.0..g.0 + super::emoji::GAP.len_utf8(), Mark::Gap(1800))));
            let l = self.g.layout(&s.text, st(12.8, 400).wrap(w, 17.3), &marks);
            let most = 17.3 * 12.0;
            if l.h > most { self.g.push(r(x, y, w, most)); }
            self.g.draw(&l, x, y, if matches!(m.state, State::Locked | State::Broken) { muted() } else { ink() });
            for (at, id) in &s.gaps { let c = l.char_at(*at); self.emoji_picture(id, r(x + c.x, y + c.y + (c.h - c.w) / 2.0, c.w, c.w)); }
            if l.h > most { self.g.pop(); }
            y += l.h.min(most);
        }
        y + 7.0 - row.y
    }
}

#[cfg(test)]
#[test]
fn search_words() {
    assert_eq!(word_at("hi from:\"al", 11), (3, 11, Some("from"), "al".into()));
    assert_eq!(word_at("hi there", 5), (3, 8, None, "th".into()));
    assert_eq!(word_at("ine\u{301}", 5), (0, 5, None, "ine\u{301}".into()));
    assert_eq!(word_at("", 0), (0, 0, None, String::new()));
    assert_eq!((number(1234567), number(12), number(123)), ("1,234,567".into(), "12".into(), "123".into()));
    assert_eq!(colours("from:a has:x", &[]).iter().filter(|m| m.1 == Mark::Wrong).map(|m| m.0.clone()).collect::<Vec<_>>(), [11..12]);
}
