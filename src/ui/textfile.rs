//! Text and code files in the chat (their first lines, to expand or open),
//! the viewer for the whole of one, and Markdown set as it's meant to look.

use super::code::{self, Block, Item, Line, Words};
use super::*;
use std::ops::Range;
use std::rc::Rc;

/// Only this much of a file is fetched.
pub const MOST: u64 = 256 << 10;
/// And this many lines of it drawn in the chat.
const SHOWN: usize = 2000;
const HEAD: f64 = 40.0;
const FEW: usize = 9;

/// A text file, as far as it's been fetched.
pub struct Doc { pub text: String, /** There's more of it than this. */ pub part: bool, pub size: u64, ext: String, lines: Vec<Line>, blocks: Vec<Block> }
#[derive(Default)]
pub enum Got { #[default] Asked, Failed, Doc(Rc<Doc>) }
#[derive(Default)]
pub struct Texts {
    got: HashMap<String, (Got, Instant)>,
    /// The ones that are expanded, and how far each is scrolled.
    open: HashMap<String, (f64, f64)>,
    /// Where expanded ones are on screen, and how far each can go.
    spots: Vec<(String, Rect, (f64, f64))>,
    /// Where each line's top is, wrapped at some width.
    tops: HashMap<(String, u32, u32), Rc<Vec<f32>>>,
    set: HashMap<(String, u32), Rc<Vec<Put>>>,
    /// The viewer: which file, what it's called, how far it's scrolled, and whether lines wrap.
    pub view: View,
}
#[derive(Default)]
pub struct View { pub url: String, pub key: String, pub name: String, at: (f64, f64), most: (f64, f64), wrap: bool, page: f64 }

/// Something of a Markdown file, in its place.
enum Put { Text { at: Rect, text: String, marks: Marks, style: Style, col: Col, spots: extra::Spots }, Fill(Rect, Col, f64), Tick(Rect, bool), Name(String, f64) }

impl Doc {
    /// What's in a file, or None if it isn't text.
    pub fn read(name: &str, d: &[u8], size: u64) -> Option<Doc> {
        if d[..d.len().min(8192)].contains(&0) { return None; }
        let part = size > d.len() as u64;
        let t = String::from_utf8_lossy(d);
        let t = if part { t.trim_end_matches('\u{fffd}') } else { &t }; // (a character cut in half at the end)
        let t = t.strip_prefix('\u{feff}').unwrap_or(t).replace("\r\n", "\n").replace('\r', "\n");
        let ext = code::ext(name);
        Some(Doc { lines: code::lines(&t, &ext), blocks: if code::is_md(&ext) { code::markdown(&t) } else { vec![] }, text: t, part, size, ext })
    }
    fn count(&self) -> usize { if self.text.is_empty() { 0 } else { self.lines.last().map_or(0, |l| l.no + 1) } }
    fn md(&self) -> bool { code::is_md(&self.ext) }
}

pub fn bytes(n: u64) -> String { if n >= 1 << 20 { format!("{:.1} MB", n as f64 / 1048576.0) } else if n >= 1024 { format!("{} KB", (n + 512) / 1024) } else { format!("{n} bytes") } }
pub fn commas(n: usize) -> String { let s = n.to_string(); s.bytes().enumerate().flat_map(|(i, b)| ((i > 0 && (s.len() - i) % 3 == 0).then_some(',')).into_iter().chain([b as char])).collect() }
pub fn plural(n: usize, what: &str) -> String { format!("{} {what}{}", commas(n), if n == 1 { "" } else { "s" }) }

impl App {
    /// Whether a file's shown as text here.
    pub fn shows_text(f: &Att) -> bool { !f.spoiler && !f.missing && f.url.starts_with("/api/files/") && code::is_text(&f.name, &f.mime) }
    /// Markdown as it's meant to look, rather than its text: whichever was last picked.
    fn md_on(&self) -> bool { self.prefs.b("md_preview") }

    fn doc(&mut self, f: &Att) -> Option<Option<Rc<Doc>>> {
        if !self.x.texts.got.contains_key(&f.url) {
            if self.g.clip().w <= 0.0 { return None; }
            self.x.texts.got.insert(f.url.clone(), (Got::Asked, Instant::now()));
            self.send(Cmd::Peek { id: format!("text:{}", f.url), meta: f.clone(), most: MOST });
        }
        match self.x.texts.got.get_mut(&f.url) { Some((Got::Doc(d), t)) => { *t = Instant::now(); Some(Some(d.clone())) } Some((Got::Failed, _)) => Some(None), _ => None }
    }
    pub fn got_text(&mut self, url: String, name: String, r: Result<(Vec<u8>, u64), String>) {
        // Read apart from the window: there can be thousands of lines to colour.
        let post = self.post.clone();
        std::thread::spawn(move || { let d = r.ok().and_then(|(d, n)| Doc::read(&name, &d, n)); post(Note::Text(url, d)) });
    }
    pub fn read_text(&mut self, url: String, d: Option<Doc>) {
        let t = &mut self.x.texts;
        t.got.insert(url.clone(), (d.map_or(Got::Failed, |d| Got::Doc(Rc::new(d))), Instant::now()));
        while t.got.len() > 60 {
            let Some(old) = t.got.iter().filter(|g| !matches!(g.1.0, Got::Asked)).min_by_key(|g| g.1.1).map(|g| g.0.clone()) else { break };
            t.got.remove(&old); t.tops.retain(|k, _| k.0 != old); t.set.retain(|k, _| k.0 != old);
        }
        self.resize(&url);
    }
    /// Messages with this file are another height now.
    pub fn resize(&mut self, url: &str) { for c in self.chans.values_mut() { for m in c.msgs.iter().filter(|m| m.atts.iter().any(|a| a.url == url)) { c.heights.remove(&m.id); } } self.dirty = true; }
    /// Connected again: files that couldn't be fetched may be now.
    pub fn files_again(&mut self) {
        let gone: Vec<String> = self.x.texts.got.iter().filter(|g| matches!(g.1.0, Got::Failed | Got::Asked)).map(|g| g.0.clone()).collect();
        for u in gone { self.x.texts.got.remove(&u); self.resize(&u); }
        self.pdfs_again();
    }
    pub fn forget_sizes(&mut self) { self.x.texts.tops.clear(); self.x.texts.set.clear(); }

    /// The bar at the top of a file that's shown in the chat; gives where its buttons go.
    pub fn file_head(&mut self, f: &Att, a: Rect, about: &str) -> f64 {
        self.g.round(a, 8.0, line());
        self.g.round(a.grow(-1.0), 7.0, bg0());
        self.g.corners(r(a.x + 1.0, a.y + 1.0, a.w - 2.0, HEAD - 2.0), [7.0, 7.0, 0.0, 0.0], bg3());
        self.g.rect(r(a.x + 1.0, a.y + HEAD - 1.0, a.w - 2.0, 1.0), line());
        let cy = a.y + HEAD / 2.0;
        self.g.icon(attach::file_icon(&f.name), a.x + 13.0, cy - 9.0, 18.0, muted());
        // (The name first; the rest if there's room for it.)
        let (m, room) = (self.g.layout(about, st(11.84, 400), &[]), a.w - 39.0 - if code::is_md(&code::ext(&f.name)) { 125.0 } else { 98.0 });
        let full = self.g.layout(&f.name, st(13.6, 600), &[]).w;
        let both = full.min(160.0) + m.w + 8.0 <= room;
        let n = self.g.textc(&f.name, a.x + 39.0, cy, st(13.6, 600).max(room - if both { m.w + 8.0 } else { 0.0 }), strong());
        if both { self.g.draw(&m, a.x + 47.0 + n, cy - m.h / 2.0, muted()); }
        a.right() - 9.0
    }

    /// A text file in a message; gives its height.
    pub fn text_card(&mut self, key: &str, f: &Att, x: f64, y: f64, w: f64, on: bool) -> Option<f64> {
        let w = w.min(560.0);
        let doc = match if on { self.doc(f) } else { match self.x.texts.got.get(&f.url) { Some((Got::Doc(d), _)) => Some(Some(d.clone())), Some((Got::Failed, _)) => Some(None), _ => None } } { Some(None) => return None, d => d.flatten() };
        let Some(d) = doc else {
            // Its room, kept: most are longer than what's shown of them.
            let h = HEAD + if f.size > 600 { 189.0 + 28.0 } else { 40.0 };
            if on { self.file_head(f, r(x, y, w, h), ""); self.g.text("Loading…", x + 13.0, y + HEAD + 11.0, st(12.8, 400), muted()); }
            return Some(h);
        };
        let md = d.md() && self.md_on();
        let wrap = code::is_plain(&d.ext);
        let n = d.lines.len().min(SHOWN);
        let full = if md { self.set_md(&f.url, &d, w - 34.0).1 + 22.0 } else { self.tops(&f.url, &d.lines[..n], w - 2.0, 12.8, wrap).last().copied().unwrap_or(0.0) as f64 + 16.0 };
        let cut = FEW as f64 * 19.2 + 16.0;
        let short = if md { full <= cut + 4.0 } else { n <= FEW };
        let open = !short && self.x.texts.open.contains_key(&f.url);
        let body = if short { full } else if open { full.min(440.0) } else { cut };
        let h = HEAD + body + 1.0 + if short { 0.0 } else { 28.0 };
        if !on { return Some(h); }

        let about = format!("{} · {}", bytes(d.size), if d.part { plural(d.count(), "line").replacen(' ', "+ ", 1) } else { plural(d.count(), "line") });
        let mut bx = self.file_head(f, r(x, y, w, h), &about);
        let mut tools = vec![("download", "tf-save", "Download"), ("open_in_full", "tf-view", "View whole file"), ("content_copy", "tf-copy", "Copy")];
        if d.md() { tools.push((if md { "code" } else { "visibility" }, "tf-md", if md { "Show the markdown source" } else { "Show it rendered" })); }
        for (ic, what, tip) in tools { bx -= 25.0; self.tool(ic, r(bx, y + 7.0, 25.0, 25.0), 17.0, if what == "tf-md" && md { accent() } else { muted() }, Act::Do(what, key.into()), tip); bx -= 2.0; }

        let b = r(x + 1.0, y + HEAD, w - 2.0, body);
        let at = if open { self.x.texts.open[&f.url] } else { (0.0, 0.0) };
        self.g.push(b);
        let wide = if md { self.paint_md(&f.url, &d, r(b.x + 16.0, b.y + 10.0 - at.1, b.w - 32.0, full), false); b.w } else { self.paint_code(&f.url, &d.lines[..n], b, at, 12.8, wrap, false) };
        if open {
            let most = ((wide - b.w).max(0.0), (full - body).max(0.0));
            let at = (at.0.min(most.0), at.1.min(most.1));
            self.x.texts.open.insert(f.url.clone(), at);
            self.x.texts.spots.push((f.url.clone(), b.meet(&self.g.clip()), most));
            self.bars(b, at, most);
        } else if !short { self.g.shade(r(b.x, b.bottom() - 40.0, b.w, 40.0), 0.0, fade(bg0(), 0.0), bg0(), true); }
        self.g.pop();
        if !short {
            let m = r(x + 1.0, b.bottom(), w - 2.0, 28.0);
            let hot = self.hot(m);
            self.g.corners(m, [0.0, 0.0, 7.0, 7.0], bg3());
            self.g.rect(r(m.x, m.y, m.w, 1.0), line());
            let t = if open { "Collapse".to_string() } else if md { "Expand".into() } else { format!("Expand — {}", about.split(" · ").nth(1).unwrap_or("")) };
            self.g.centre(&t, m, st(12.16, 600), if hot { ink() } else { muted() });
            self.hit(m, Act::Do("tf-more", f.url.clone()), Cursor::Hand, "");
        }
        Some(h)
    }
    fn bars(&mut self, b: Rect, at: (f64, f64), most: (f64, f64)) {
        if most.1 > 0.0 { let h = (b.h * b.h / (most.1 + b.h)).max(30.0); self.g.round(r(b.right() - 8.0, b.y + (b.h - h) * at.1 / most.1, 6.0, h), 3.0, line()); }
        if most.0 > 0.0 { let w = (b.w * b.w / (most.0 + b.w)).max(30.0); self.g.round(r(b.x + (b.w - w) * at.0 / most.0, b.bottom() - 8.0, w, 6.0), 3.0, line()); }
    }

    // ── Code ─────────────────────────────────────────────────────────────────

    /// How far down each line starts (and the last one ends).
    fn tops(&mut self, url: &str, l: &[Line], w: f64, size: f64, wrap: bool) -> Rc<Vec<f32>> {
        let key = (url.to_string(), if wrap { w as u32 } else { 0 }, (size * 100.0) as u32 + l.len() as u32 * 10000);
        if let Some(t) = self.x.texts.tops.get(&key) { return t.clone(); }
        if self.x.texts.tops.len() > 200 { self.x.texts.tops.clear(); }
        let (high, room) = (size * 1.5, w - size * 3.2 - 16.0);
        let mut y = 0.0;
        let mut v = vec![0.0];
        for l in l {
            // (Only the long ones need setting to know.)
            let rows = if !wrap || l.text.is_ascii() && l.text.len() as f64 * size * 0.6 <= room { high } else { self.g.layout(&l.text, st(size, 400).wrap(room, high), &[(0..l.text.len(), Mark::Mono)]).h };
            y += rows;
            v.push(y as f32);
        }
        let v = Rc::new(v);
        self.x.texts.tops.insert(key, v.clone());
        v
    }
    /// Lines of code with their numbers, the ones in view; gives how wide they are.
    fn paint_code(&mut self, url: &str, l: &[Line], b: Rect, at: (f64, f64), size: f64, wrap: bool, pick: bool) -> f64 {
        let tops = self.tops(url, l, b.w, size, wrap);
        let (high, gut) = (size * 1.5, size * 3.2);
        let y0 = b.y + 8.0 - at.1;
        let first = tops.partition_point(|t| y0 + (*t as f64) < b.y - high).saturating_sub(1);
        let mut wide = 0.0;
        for (i, l) in l.iter().enumerate().skip(first) {
            let y = y0 + tops[i] as f64;
            if y > b.bottom() { break; }
            let mut marks: Marks = vec![(0..l.text.len(), Mark::Mono)];
            for (r, k) in &l.marks { marks.push((r.clone(), Mark::Color(k.colour()))); if *k == code::Kind::Note { marks.push((r.clone(), Mark::Slant)); } }
            if pick { if let Some(p) = self.picked_in(i, l.text.len()) { marks.push((p, Mark::Back(fade(accent(), 0.45)))); } }
            let s = if wrap { st(size, 400).wrap(b.w - gut - 16.0, high) } else { Style { line: high, ..st(size, 400) } };
            let t = self.g.layout(&l.text, s, &marks);
            let x = b.x + gut + 4.0 - at.0;
            self.g.draw(&t, x, y, ink());
            let n = self.g.layout(&if l.at == 0 { (l.no + 1).to_string() } else { String::new() }, Style { line: high, ..st(size, 400) }, &[(0..9, Mark::Mono)]);
            if at.0 > 0.0 { self.g.rect(r(b.x, y, gut + 2.0, tops[i + 1] as f64 - tops[i] as f64), bg0()); }
            self.g.draw(&n, b.x + gut - 12.0 - n.w, y, fade(muted(), 0.55));
            if pick { self.links.push(chat::Links { id: format!("{i}"), at: r(x, y, (b.right() - x).max(t.w), t.h.max(high)), l: t.clone(), text: l.text.clone(), spots: vec![] }); }
            wide = f64::max(wide, t.w);
        }
        // (As wide as the widest, whichever's in view.)
        if wrap { b.w } else { let n = l.iter().map(|l| l.text.chars().count()).max().unwrap_or(0) as f64 * size * 0.6; wide.max(n) + gut + 16.0 }
    }

    // ── Markdown ─────────────────────────────────────────────────────────────

    /// A Markdown file set at a width; and how tall it comes out.
    fn set_md(&mut self, url: &str, d: &Doc, w: f64) -> (Rc<Vec<Put>>, f64) {
        let key = (url.to_string(), w as u32);
        if !self.x.texts.set.contains_key(&key) {
            if self.x.texts.set.len() > 60 { self.x.texts.set.clear(); }
            let mut v = vec![];
            let h = Setter { g: &self.g, put: &mut v }.blocks(&d.blocks, 0.0, 0.0, w, ink(), 0);
            v.push(Put::Name(String::new(), h));
            self.x.texts.set.insert(key.clone(), Rc::new(v));
        }
        let v = self.x.texts.set[&key].clone();
        let h = match v.last() { Some(Put::Name(_, h)) => *h, _ => 0.0 };
        (v, h)
    }
    fn paint_md(&mut self, url: &str, d: &Doc, a: Rect, pick: bool) {
        let (v, _) = self.set_md(url, d, a.w);
        let see = self.g.clip();
        let hover = self.hover.first().cloned();
        for (i, p) in v.iter().enumerate() {
            let place = |q: &Rect| r(a.x + q.x, a.y + q.y, q.w, q.h);
            match p {
                Put::Fill(q, c, round) => self.g.round(place(q), *round, *c),
                Put::Tick(q, on) => { let q = place(q); self.g.border(q, 3.0, 1.0, muted()); if *on { self.g.icon("check", q.x, q.y, q.w, ink()); } }
                Put::Name(..) => {}
                Put::Text { at, text, marks, style, col, spots } => {
                    let q = place(at);
                    if q.bottom() < see.y || q.y > see.bottom() { continue; }
                    let mut m = marks.clone();
                    if let Some(h) = &hover { for (r, act) in spots { if act == h { m.push((r.clone(), Mark::Underline)); } } }
                    if pick { if let Some(p) = self.picked_in(i, text.len()) { m.push((p, Mark::Back(fade(accent(), 0.45)))); } }
                    let l = self.g.layout(text, *style, &m);
                    self.g.draw(&l, q.x, q.y, *col);
                    if pick || !spots.is_empty() { self.links.push(chat::Links { id: if pick { format!("{i}") } else { String::new() }, at: q, l, text: text.clone(), spots: spots.clone() }); }
                }
            }
        }
    }

    // ── The viewer ───────────────────────────────────────────────────────────

    pub fn open_text(&mut self, key: &str) {
        let Some(f) = self.att(key) else { return };
        if matches!(self.x.texts.got.get(&f.url), Some((Got::Failed, _))) { return self.toast("Couldn’t read that file as text"); }
        self.x.texts.view = View { wrap: code::is_plain(&code::ext(&f.name)), url: f.url, key: key.into(), name: f.name, ..Default::default() };
        self.x.picked = None;
        self.dialog = Some(Dialog::Text);
        self.focus(None);
    }
    /// An attachment by its message and which of that message's it is.
    pub fn att(&self, key: &str) -> Option<Att> { let (id, i) = key.rsplit_once('#')?; self.msg(id)?.atts.get(i.parse::<usize>().ok()?).cloned() }

    pub fn paint_text(&mut self, a: Rect) {
        let mut v = std::mem::take(&mut self.x.texts.view);
        let d = match self.x.texts.got.get(&v.url) { Some((Got::Doc(d), _)) => Some(Some(d.clone())), Some((Got::Failed, _)) => Some(None), None => { if let Some(f) = self.att(&v.key) { self.doc(&f); } None } _ => None };
        let w = 1100f64.min(a.w - 32.0);
        let md = d.iter().flatten().any(|d| d.md()) && self.md_on();
        let full = match &d {
            Some(Some(d)) if md => self.set_md(&v.url, d, w - 46.0).1 + 34.0,
            Some(Some(d)) => self.tops(&v.url, &d.lines, w - 2.0, 13.44, v.wrap).last().copied().unwrap_or(0.0) as f64 + 16.0,
            _ => 120.0,
        };
        let h = (full.max(120.0) + 54.0 + 1.0).min(a.h - 32.0);
        let b = r(a.x + (a.w - w) / 2.0, a.y + (a.h - h) / 2.0, w, h);
        self.g.round(b, 12.0, line());
        self.g.round(b.grow(-1.0), 11.0, bg0());
        self.g.corners(r(b.x + 1.0, b.y + 1.0, b.w - 2.0, 52.0), [11.0, 11.0, 0.0, 0.0], bg2());
        self.g.rect(r(b.x + 1.0, b.y + 53.0, b.w - 2.0, 1.0), line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let cy = b.y + 27.0;
        self.g.icon(attach::file_icon(&v.name), b.x + 19.0, cy - 10.0, 20.0, muted());
        let size = d.iter().flatten().map(|d| bytes(d.size)).next().unwrap_or_default();
        let n = self.g.textc(&v.name, b.x + 49.0, cy, st(16.0, 700).max(b.w - 330.0), strong());
        self.g.textc(&size, b.x + 59.0 + n, cy, st(12.48, 400), muted());
        let mut tools = vec![("close", Act::CloseDialog, "Close (Esc)", false), ("download", Act::Do("tf-save", v.key.clone()), "Download", false), ("content_copy", Act::Do("tf-copy", v.key.clone()), "Copy", false)];
        if !md { tools.push(("description", Act::Do("tv-wrap", String::new()), "Wrap long lines", v.wrap)); }
        if d.iter().flatten().any(|d| d.md()) { tools.push((if md { "code" } else { "visibility" }, Act::Do("tf-md", v.key.clone()), if md { "Show the markdown source" } else { "Show it rendered" }, md)); }
        let mut x = b.right() - 13.0;
        for (ic, act, tip, lit) in tools { x -= 27.0; self.tool(ic, r(x, cy - 13.5, 27.0, 27.0), 19.0, if lit { accent() } else { muted() }, act, tip); x -= 4.0; }

        let q = r(b.x + 1.0, b.y + 54.0, b.w - 2.0, b.h - 55.0);
        self.g.push_round(r(q.x, q.y - 12.0, q.w, q.h + 12.0), 11.0);
        self.g.push(q);
        v.page = q.h;
        match &d {
            None => self.g.centre("Loading…", q, st(14.4, 400), muted()),
            Some(None) => self.g.centre("Couldn’t read that file as text", q, st(14.4, 400), muted()),
            Some(Some(d)) => {
                v.most.1 = (full - q.h).max(0.0);
                v.at = (v.at.0.min(v.most.0), v.at.1.min(v.most.1));
                self.hit(q, Act::Do("tv-text", String::new()), Cursor::Arrow, "");
                self.x.pick_area = q;
                let last = if md { self.set_md(&v.url, d, w - 46.0).0.len() } else { d.lines.len() };
                self.pick_order(|id| id.parse::<usize>().ok().filter(|i| *i < last));
                let wide = if md { self.paint_md(&v.url, d, r(q.x + 22.0, q.y + 14.0 - v.at.1, w - 46.0, full), true); q.w } else { self.paint_code(&v.url, &d.lines, q, v.at, 13.44, v.wrap, true) };
                v.most.0 = (wide - q.w).max(0.0);
                self.bars(q, v.at, v.most);
            }
        }
        self.g.pop();
        self.g.pop();
        self.x.texts.view = v;
    }

    /// What's picked out in the viewer, as it is in the file.
    pub fn viewer_picked(&self) -> Option<String> {
        let v = &self.x.texts.view;
        let Some((Got::Doc(d), _)) = self.x.texts.got.get(&v.url) else { return None };
        let (a, b) = self.x.pick_span.filter(|s| s.0 != s.1)?;
        if d.md() && self.md_on() {
            let set = self.x.texts.set.iter().find(|s| s.0.0 == v.url)?.1;
            let t: Vec<&str> = set.iter().enumerate().take(b.0 + 1).skip(a.0).filter_map(|(i, p)| if let Put::Text { text, .. } = p { text.get(if i == a.0 { a.1 } else { 0 }..if i == b.0 { b.1 } else { text.len() }) } else { None }).collect();
            return Some(t.join("\n"));
        }
        // (A tab's shown as spaces, and copied as the tab it is.)
        let orig = |l: &str, at: usize| -> usize { let (mut n, mut col) = (0, 0); for (i, c) in l.char_indices() { if n >= at { return i; } if c == '\t' { let k = 4 - col % 4; n += k; col += k; } else { n += c.len_utf8(); col += 1; } } l.len() };
        // (And one that's folded is still one line.)
        let (x, y) = (d.lines.get(a.0)?, d.lines.get(b.0)?);
        let (x, y) = ((x.no, x.at + a.1), (y.no, y.at + b.1.min(y.text.len())));
        let t: Vec<&str> = d.text.split('\n').enumerate().take(y.0 + 1).skip(x.0).map(|(i, l)| { let from = if i == x.0 { orig(l, x.1) } else { 0 }; let to = if i == y.0 { orig(l, y.1) } else { l.len() }; &l[from..to.max(from)] }).collect();
        Some(t.join("\n"))
    }
    pub fn viewer_all(&mut self) {
        let v = &self.x.texts.view;
        let Some((Got::Doc(d), _)) = self.x.texts.got.get(&v.url) else { return };
        let end = if d.md() && self.md_on() { self.x.texts.set.iter().find(|s| s.0.0 == v.url).map_or(0, |s| s.1.len()) } else { d.lines.len() };
        self.x.picked = Some((("0".into(), 0), ((end.max(1) - 1).to_string(), usize::MAX)));
        self.dirty = true;
    }
    pub fn text_scroll_by(&mut self, d: f64) { let v = &mut self.x.texts.view; if self.mods.shift { v.at.0 = (v.at.0 - d).clamp(0.0, v.most.0); } else { v.at.1 = (v.at.1 - d).clamp(0.0, v.most.1); } self.dirty = true; }
    /// Scrolls an expanded file the mouse is on; false at its end, or if there's none.
    pub fn scroll_card(&mut self, d: f64) -> bool {
        let m = self.mouse;
        let Some((url, _, most)) = self.x.texts.spots.iter().find(|s| s.1.has(m)).cloned() else { return false };
        let shift = self.mods.shift;
        let Some(at) = self.x.texts.open.get_mut(&url) else { return false };
        let was = *at;
        if shift { at.0 = (at.0 - d).clamp(0.0, most.0); } else { at.1 = (at.1 - d).clamp(0.0, most.1); }
        self.dirty = true;
        *at != was
    }
    pub fn cards_start(&mut self) { self.x.texts.spots.clear(); }

    pub fn text_key(&mut self, k: K, m: Mods) -> bool {
        let page = self.x.texts.view.page;
        match k {
            K::Esc => self.act(Act::CloseDialog),
            K::Char('a') if m.ctrl => self.viewer_all(),
            K::Char('c') if m.ctrl => if let Some(t) = self.viewer_picked() { self.win.copy(&t); },
            K::Home | K::End => { let v = &mut self.x.texts.view; v.at.1 = if k == K::Home { 0.0 } else { v.most.1 }; self.dirty = true; }
            K::PageUp => self.text_scroll_by(page * 0.9),
            K::PageDown => self.text_scroll_by(-page * 0.9),
            K::Up => self.text_scroll_by(40.0),
            K::Down => self.text_scroll_by(-40.0),
            _ => return !m.ctrl,
        }
        true
    }
    pub fn text_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "tf-more" => { if self.x.texts.open.remove(arg).is_none() { self.x.texts.open.insert(arg.into(), (0.0, 0.0)); } self.resize(arg); }
            "tf-md" => {
                let on = !self.md_on();
                self.prefs.set("md_preview", on);
                self.save_prefs();
                self.x.texts.view.at = (0.0, 0.0);
                self.x.picked = None;
                let all: Vec<String> = self.x.texts.got.iter().filter(|g| matches!(&g.1.0, Got::Doc(d) if d.md())).map(|g| g.0.clone()).collect();
                for u in all { self.resize(&u); }
            }
            "tf-copy" => {
                let url = self.att(arg).map_or(self.x.texts.view.url.clone(), |f| f.url);
                if let Some((Got::Doc(d), _)) = self.x.texts.got.get(&url) { let d = d.clone(); self.win.copy(&d.text); self.toast(if d.part { "Copied the part that’s shown" } else { "Copied" }); }
            }
            "tf-view" => self.open_text(arg),
            "tf-save" => if let Some(f) = self.att(arg) { self.download(f); },
            "tv-wrap" => { let v = &mut self.x.texts.view; v.wrap = !v.wrap; v.at.0 = 0.0; }
            "tv-text" => {}
            "tv-go" => {
                // A link to a heading in the same file.
                let u = self.x.texts.view.url.clone();
                let want = code::slug(&arg.replace("%20", " "));
                let y = self.x.texts.set.iter().filter(|s| s.0.0 == u).flat_map(|s| s.1.iter()).find_map(|p| if let Put::Name(n, y) = p { (*n == want && !n.is_empty()).then_some(*y) } else { None });
                if let (Some(y), Some(Dialog::Text)) = (y, &self.dialog) { self.x.texts.view.at.1 = y; }
            }
            _ => return false,
        }
        true
    }
}

// ── Setting Markdown ─────────────────────────────────────────────────────────

/// The page's words, and one line of them.
const EM: f64 = 14.4;
const TALL: f64 = EM * 1.55;
struct Setter<'a> { g: &'a Gfx, put: &'a mut Vec<Put> }
impl Setter<'_> {
    fn words(&mut self, t: &Words, x: f64, y: f64, w: f64, size: f64, weight: i32, tall: f64, col: Col) -> f64 {
        if t.text.is_empty() { return 0.0; }
        let (text, marks, spots) = looks(t, size);
        let style = st(size, weight).wrap(w, tall);
        let l = self.g.layout(&text, style, &marks);
        self.put.push(Put::Text { at: r(x, y, w, l.h), text, marks, style, col, spots });
        l.h
    }
    fn blocks(&mut self, b: &[Block], x: f64, y: f64, w: f64, col: Col, deep: usize) -> f64 {
        let w = w.max(40.0);
        let (mut at, mut under) = (y, 0.0);
        for (i, b) in b.iter().enumerate() {
            let size = |n: u8| EM * [1.55, 1.3, 1.12, 1.0, 0.92, 0.88][n as usize - 1];
            // The room above and below each; between two, whichever's more.
            let (over, below) = match b { Block::Head(n, ..) => (size(*n) * 1.1, size(*n) * 0.45), Block::Para(_) if deep > 0 => (0.0, 0.0), Block::Para(_) => (7.9, 7.9), Block::Rule => (EM, EM), Block::List(_) if deep > 0 => (2.9, 2.9), Block::List(_) => (7.2, 7.2), _ => (8.6, 8.6) };
            if i > 0 { at += f64::max(under, over); }
            under = below;
            at += match b {
                Block::Para(t) => self.words(t, x, at, w, EM, 400, TALL, col),
                Block::Head(n, t, name) => {
                    self.put.push(Put::Name(name.clone(), at));
                    let z = size(*n);
                    let h = self.words(t, x, at, w, z, 700, z * 1.25, if *n == 6 { muted() } else { strong() });
                    if *n > 2 { h } else { let h = h + z * if *n == 1 { 0.25 } else { 0.2 }; self.put.push(Put::Fill(r(x, at + h, w, 1.0), line(), 0.0)); h + 1.0 }
                }
                Block::Rule => { self.put.push(Put::Fill(r(x, at, w, 1.0), line(), 0.0)); 1.0 }
                Block::Code(l) => {
                    let (size, tall) = (13.12, 13.12 * 1.45);
                    let n = self.put.len();
                    self.put.push(Put::Fill(Rect::default(), bg3(), 6.0));
                    let mut y = at + 10.0;
                    for l in l {
                        let mut marks: Marks = vec![(0..l.text.len(), Mark::Mono)];
                        for (r, k) in &l.marks { marks.push((r.clone(), Mark::Color(k.colour()))); if *k == code::Kind::Note { marks.push((r.clone(), Mark::Slant)); } }
                        let style = st(size, 400).wrap(w - 24.0, tall);
                        let h = self.g.layout(&l.text, style, &marks).h;
                        self.put.push(Put::Text { at: r(x + 12.0, y, w - 24.0, h), text: l.text.clone(), marks, style, col: ink(), spots: vec![] });
                        y += h;
                    }
                    self.put[n] = Put::Fill(r(x, at, w, y + 10.0 - at), bg3(), 6.0);
                    y + 10.0 - at
                }
                Block::Quote(q) => { let h = self.blocks(q, x + 15.0, at + 1.5, w - 15.0, muted(), 0) + 3.0; self.put.push(Put::Fill(r(x, at, 3.0, h), line(), 0.0)); h }
                Block::List(v) => {
                    let mut y = at;
                    for (i, (item, b)) in v.iter().enumerate() {
                        if i > 0 { y += 2.9; }
                        let inner = x + 23.0;
                        match item {
                            Item::Box(on) => self.put.push(Put::Tick(r(x + 3.0, y + TALL / 2.0 - 7.0, 14.0, 14.0), *on)),
                            i => {
                                let t = match i { Item::Number(n) => format!("{n}."), _ => ["•", "◦", "▪"][(deep).min(2)].into() };
                                let style = st(EM, 400).wrap(60.0, TALL);
                                let l = self.g.layout(&t, style, &[]);
                                self.put.push(Put::Text { at: r(inner - 6.0 - l.w, y, l.w, l.h), text: t, marks: vec![], style, col, spots: vec![] });
                            }
                        }
                        y += self.blocks(b, inner, y, w - 23.0, col, deep + 1).max(TALL);
                    }
                    y - at
                }
                Block::Table(rows, side) => self.table(rows, side, x, at, w),
            };
        }
        at - y
    }
    fn table(&mut self, rows: &[Vec<Words>], side: &[u8], x: f64, y: f64, w: f64) -> f64 {
        let size = EM * 0.95;
        let want: Vec<f64> = (0..side.len()).map(|c| rows.iter().enumerate().map(|(i, r)| { let (t, m, _) = looks(&r[c], size); self.g.layout(&t, st(size, if i == 0 { 700 } else { 400 }), &m).w }).fold(0.0, f64::max) + 23.0).collect();
        let all: f64 = want.iter().sum();
        // Too wide: the wide columns give way, the narrow ones don't.
        let cols: Vec<f64> = if all <= w { want } else { let fair = w / want.len() as f64; let small: f64 = want.iter().filter(|c| **c <= fair).sum(); let big: f64 = want.iter().filter(|c| **c > fair).sum(); want.iter().map(|c| if *c <= fair { *c } else { (c / big * (w - small)).max(40.0) }).collect() };
        let wide: f64 = cols.iter().sum();
        let mut at = y;
        for (i, row) in rows.iter().enumerate() {
            let n = self.put.len();
            if i == 0 { self.put.push(Put::Fill(Rect::default(), bg3(), 0.0)); }
            let (mut cx, mut tall) = (x, EM * 1.5);
            for (c, t) in row.iter().enumerate() {
                let inner = cols[c] - 21.0;
                let (tx, marks, _) = looks(t, size);
                let lw = self.g.layout(&tx, st(size, if i == 0 { 700 } else { 400 }).wrap(inner, size * 1.5), &marks).w;
                let dx = match side[c] { b'r' => inner - lw, b'c' => (inner - lw) / 2.0, _ => 0.0 }.max(0.0);
                tall = f64::max(tall, self.words(t, cx + 10.5 + dx, at + 5.0, inner - dx + 1.0, size, if i == 0 { 700 } else { 400 }, size * 1.5, if i == 0 { strong() } else { ink() }));
                cx += cols[c];
            }
            if i == 0 { self.put[n] = Put::Fill(r(x, at, wide, tall + 10.0), bg3(), 0.0); }
            self.put.push(Put::Fill(r(x, at, wide, 1.0), line(), 0.0));
            at += tall + 10.0;
        }
        self.put.push(Put::Fill(r(x, at, wide + 1.0, 1.0), line(), 0.0));
        let mut cx = x;
        for c in [0.0].into_iter().chain(cols) { cx += c; self.put.push(Put::Fill(r(cx, y, 1.0, at - y), line(), 0.0)); }
        at - y + 1.0
    }
}
fn looks(t: &Words, size: f64) -> (String, Marks, extra::Spots) {
    let (mut m, mut spots) = (vec![], vec![]);
    for (r, k) in &t.looks {
        let r: Range<usize> = r.clone();
        if k.bold { m.push((r.clone(), Mark::Bold)); }
        if k.slant { m.push((r.clone(), Mark::Slant)); }
        if k.gone { m.push((r.clone(), Mark::Gone)); }
        if k.code || k.pic { m.push((r.clone(), Mark::Back(bg3()))); m.push((r.clone(), Mark::Size((size * if k.code { 88.0 } else { 80.0 }) as u32))); }
        if k.code { m.push((r.clone(), Mark::Mono)); }
        if k.pic { m.push((r.clone(), Mark::Color(muted()))); }
        if let Some(u) = &k.link { m.push((r.clone(), Mark::Color(accent()))); spots.push((r, match u.strip_prefix('#') { Some(n) => Act::Do("tv-go", n.into()), None => Act::Link(u.clone()) })); }
    }
    m.extend(chat::emoji_marks(&t.text, size));
    (t.text.clone(), m, spots)
}

#[cfg(test)]
#[test]
fn reading() {
    let d = Doc::read("a.md", "\u{feff}# Hi\r\nthere\n".as_bytes(), 14).unwrap();
    assert_eq!((d.text.as_str(), d.count(), d.blocks.len(), d.part), ("# Hi\nthere\n", 2, 2, false));
    assert_eq!(Doc::read("a.txt", &"é".as_bytes()[..1], 2).unwrap().text, "");
    assert!(Doc::read("a.txt", b"a\0b", 3).is_none());
    assert_eq!((Doc::read("a", b"", 0).unwrap().count(), plural(1234567, "line"), plural(1, "page")), (0, "1,234,567 lines".into(), "1 page".into()));
}
