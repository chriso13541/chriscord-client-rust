//! PDFs: the first page in the chat, and a viewer for all of it. (Drawn by
//! pdf.rs, in a process of its own.)

use super::textfile::{bytes, plural};
use super::*;
use crate::pdf::{self, Ask, Pdf, Said};

const HEAD: f64 = 40.0;
const THUMB: f64 = 340.0;
const PAGE: Box_ = Box_::S("pdf-page");
const ZOOMS: [f64; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

#[derive(Default)]
enum Card { #[default] Asked, Bad(String), Got { pages: usize, size: u64, full: f64, pic: Image } }
#[derive(Default)]
pub struct Pdfs {
    cards: HashMap<String, (Card, Instant)>,
    /// Open just long enough to draw the first page.
    open: HashMap<String, (Option<Pdf>, u64, Vec<(f64, f64)>)>,
    /// The last few files, so opening one doesn't fetch it again.
    data: VecDeque<(String, Arc<Vec<u8>>)>,
    pub view: View,
}
#[derive(Clone, Copy, PartialEq, Default)]
enum Fit { #[default] Width, Page, Not }
#[derive(Default)]
pub struct View {
    url: String, pub key: String, name: String, size: u64, pdf: Option<Pdf>, bad: Option<String>,
    sizes: Vec<(f64, f64)>, fit: Fit, scale: f64, at: (f64, f64), room: Rect, all: (f64, f64),
    /// What's drawn of each page: all of it, and the part that's on screen if that has to be drawn on its own.
    drawn: HashMap<(usize, bool), (Ask, Image)>, asked: Option<(Ask, bool)>, moved: Option<Instant>, menu: bool, page: usize,
    /// Pages that couldn't be.
    lost: HashSet<usize>,
}

/// "pdf" says a file's one by its name; its kind, if its name doesn't.
pub fn is_pdf(f: &Att) -> bool { !f.spoiler && !f.missing && f.url.starts_with("/api/files/") && (code::ext(&f.name) == "pdf" || f.mime.eq_ignore_ascii_case("application/pdf")) }
fn fine(d: &[u8]) -> bool { d[..d.len().min(1024)].windows(5).any(|w| w == b"%PDF-") }
fn big(n: u64) -> String { format!("Too big to view here ({}) — download it to open.", bytes(n)) }

impl View {
    fn high(&self, i: usize) -> f64 { (self.sizes[i].1 * self.scale).round() }
    /// Where each page goes, without scrolling: its top, and how high and wide it is.
    fn places(&self) -> Vec<(f64, f64, f64)> { let mut y = 18.0; (0..self.sizes.len()).map(|i| { let h = self.high(i); let t = y; y += h + 14.0; (t, h, (self.sizes[i].0 * self.scale).round()) }).collect() }
    fn current(&self) -> usize { let mid = self.at.1 + self.room.h / 3.0; self.places().iter().rposition(|p| p.0 <= mid).unwrap_or(0) }
    fn fitted(&self) -> f64 {
        let (w, h) = self.sizes.get(self.page).copied().unwrap_or((612.0, 792.0));
        let (rw, rh) = ((self.room.w - 40.0).max(50.0), (self.room.h - 32.0).max(50.0));
        match self.fit { Fit::Width => rw / w.max(1.0), Fit::Page => (rw / w.max(1.0)).min(rh / h.max(1.0)), Fit::Not => self.scale }.clamp(0.1, 5.0)
    }
}

impl App {
    /// Opens what's been fetched; what's drawn of it comes as notes.
    fn pdf_open(&self, url: &str, data: Arc<Vec<u8>>, view: bool) -> Pdf {
        let (post, url) = (self.post.clone(), url.to_string());
        Pdf::open(data, move |s| post(Note::Pdf(url.clone(), view, s)))
    }
    pub fn got_pdf(&mut self, url: String, r: Result<(Vec<u8>, u64), String>) {
        let bad = match &r { Err(_) => Some(pdf::OTHER.to_string()), Ok((d, n)) if *n > d.len() as u64 => Some(big(*n)), Ok((d, _)) if !fine(d) => Some(pdf::DAMAGED.into()), _ => None };
        if let Some(b) = bad {
            if self.x.pdfs.view.url == url { self.x.pdfs.view.bad = Some(b.clone()); }
            self.x.pdfs.cards.insert(url.clone(), (Card::Bad(b), Instant::now()));
            return self.resize(&url);
        }
        let (d, n) = r.unwrap();
        let d = Arc::new(d);
        let q = &mut self.x.pdfs.data;
        q.retain(|x| x.0 != url);
        q.push_back((url.clone(), d.clone()));
        while q.len() > 1 && (q.len() > 6 || q.iter().map(|x| x.1.len()).sum::<usize>() > 64 << 20) { q.pop_front(); }
        if matches!(self.x.pdfs.cards.get(&url), Some((Card::Asked, _))) { let p = self.pdf_open(&url, d.clone(), false); self.x.pdfs.open.insert(url.clone(), (Some(p), n, vec![])); }
        if self.x.pdfs.view.url == url && self.x.pdfs.view.pdf.is_none() { let p = self.pdf_open(&url, d, true); let v = &mut self.x.pdfs.view; (v.pdf, v.size) = (Some(p), n); }
    }
    fn fetch_pdf(&mut self, f: &Att) { self.send(Cmd::Peek { id: format!("pdf:{}", f.url), meta: f.clone(), most: pdf::MOST }); }

    pub fn pdf_said(&mut self, url: String, view: bool, s: Said) {
        self.dirty = true;
        if view { return if self.x.pdfs.view.url == url { self.view_said(s) }; }
        let k = self.scale();
        let Some((p, size, pages)) = self.x.pdfs.open.get_mut(&url) else { return };
        let card = match s {
            Said::Open(v) => {
                let (w, h) = v[0];
                let wide = 536.0;
                let scale = wide * k / w.max(1.0);
                // (Only the top of it shows.)
                let tall = (h * scale).min((THUMB - 12.0) * k).max(1.0);
                *pages = v;
                if let Some(p) = p { p.draw(Ask { page: 0, scale, x: 0, y: 0, w: (wide * k).round() as u32, h: tall.round() as u32 }); }
                return;
            }
            Said::Page(a, px) if !px.is_empty() => Card::Got { pages: pages.len(), size: *size, full: pages[0].1 * a.scale / k, pic: Image::new(px, a.w as usize, a.h as usize) },
            Said::Page(..) => Card::Bad(pdf::OTHER.into()),
            Said::Bad(b) => Card::Bad(b.into()),
        };
        self.x.pdfs.open.remove(&url);
        self.x.pdfs.cards.insert(url.clone(), (card, Instant::now()));
        while self.x.pdfs.cards.len() > 40 { let Some(old) = self.x.pdfs.cards.iter().filter(|c| !matches!(c.1.0, Card::Asked)).min_by_key(|c| c.1.1).map(|c| c.0.clone()) else { break }; self.x.pdfs.cards.remove(&old); }
        self.resize(&url);
    }

    pub fn pdfs_again(&mut self) { self.x.pdfs.cards.retain(|_, c| match &c.0 { Card::Asked => false, Card::Bad(b) => b != pdf::OTHER, _ => true }); }

    /// A PDF in a message; gives its height.
    pub fn pdf_card(&mut self, key: &str, f: &Att, x: f64, y: f64, w: f64, on: bool) -> f64 {
        let w = w.min(560.0);
        if on && !self.x.pdfs.cards.contains_key(&f.url) && self.g.clip().w > 0.0 {
            let big = (f.size as u64 > pdf::MOST).then(|| Card::Bad(big(f.size as u64)));
            if big.is_none() { self.fetch_pdf(f); }
            self.x.pdfs.cards.insert(f.url.clone(), (big.unwrap_or_default(), Instant::now()));
        }
        let mut c = self.x.pdfs.cards.remove(&f.url);
        let (body, about) = match c.as_mut() {
            Some((Card::Got { pages, size, full, .. }, t)) => { *t = Instant::now(); ((*full * ((w - 24.0) / 536.0) + 24.0).min(THUMB), format!("{} · {}", plural(*pages, "page"), bytes(*size))) }
            Some((Card::Bad(t), _)) => (self.g.layout(t, st(12.8, 400).wrap(w - 26.0, 19.0), &[]).h + 21.0, String::new()),
            _ => (if f.size > 0 { THUMB } else { 40.0 }, String::new()),
        };
        let h = HEAD + body + 1.0;
        if on {
            let mut bx = self.file_head(f, r(x, y, w, h), &about);
            for (ic, what, tip) in [("download", "tf-save", "Download"), ("open_in_full", "pdf-view", "Open")] { bx -= 25.0; self.tool(ic, r(bx, y + 7.0, 25.0, 25.0), 17.0, muted(), Act::Do(what, key.into()), tip); bx -= 2.0; }
            match &c {
                Some((Card::Got { pic, full, .. }, _)) => {
                    let b = r(x + 1.0, y + HEAD, w - 2.0, body);
                    self.g.corners(b, [0.0, 0.0, 7.0, 7.0], bg2());
                    self.g.push(b);
                    let k = (w - 24.0) / 536.0;
                    let p = r(x + 12.0, b.y + 12.0, w - 24.0, full * k);
                    self.g.round(p.grow(1.0), 2.0, 0x00000040);
                    self.g.rect(p, WHITE);
                    self.g.image(pic, r(p.x, p.y, p.w, pic.h / pic.w * p.w), 0.0, 1.0);
                    if p.bottom() > b.bottom() { self.g.shade(r(b.x, b.bottom() - 40.0, b.w, 40.0), 0.0, fade(bg2(), 0.0), bg2(), true); }
                    self.g.pop();
                    self.hit(b, Act::Do("pdf-view", key.into()), Cursor::Hand, "Open");
                }
                Some((Card::Bad(t), _)) => { let l = self.g.layout(t, st(12.8, 400).wrap(w - 26.0, 19.0), &[]); self.g.draw(&l, x + 13.0, y + HEAD + 10.0, muted()); }
                _ => { self.g.text("Loading…", x + 13.0, y + HEAD + 11.0, st(12.8, 400), muted()); }
            }
        }
        if let Some(c) = c { self.x.pdfs.cards.insert(f.url.clone(), c); }
        h
    }

    // ── The viewer ───────────────────────────────────────────────────────────

    pub fn pdf_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "pdf-view" => {
                let Some(f) = self.att(arg) else { return true };
                let z = self.prefs.get("pdf_zoom").clone();
                let n = match &z { Json::Num(f) => *f, Json::Int(i) => *i as f64, _ => 0.0 };
                let (fit, scale) = if z.str() == "page" { (Fit::Page, 1.0) } else if n > 0.0 { (Fit::Not, n.clamp(0.1, 5.0)) } else { (Fit::Width, 1.0) };
                self.x.pdfs.view = View { url: f.url.clone(), key: arg.into(), name: f.name.clone(), size: f.size.max(0) as u64, fit, scale, ..Default::default() };
                if let Some(d) = self.x.pdfs.data.iter().find(|d| d.0 == f.url).map(|d| d.1.clone()) { self.x.pdfs.view.pdf = Some(self.pdf_open(&f.url, d, true)); } else if f.size as u64 > pdf::MOST { self.x.pdfs.view.bad = Some(big(f.size as u64)); } else { self.fetch_pdf(&f); }
                self.need(PAGE, false, false);
                self.field(PAGE).set("1");
                self.stop_gliding();
                self.dialog = Some(Dialog::Pdf);
                self.focus(None);
            }
            "pdf-in" => self.pdf_zoom(Fit::Not, self.x.pdfs.view.scale * 1.2),
            "pdf-out" => self.pdf_zoom(Fit::Not, self.x.pdfs.view.scale / 1.2),
            "pdf-menu" => { let v = &mut self.x.pdfs.view; v.menu = !v.menu; }
            "pdf-pages" => { self.x.pdfs.view.menu = false; if self.focus == Some(PAGE) { self.pdf_typed(); } self.focus(None); }
            "pdf-zoom" => { self.x.pdfs.view.menu = false; match arg { "width" => self.pdf_zoom(Fit::Width, 1.0), "page" => self.pdf_zoom(Fit::Page, 1.0), n => self.pdf_zoom(Fit::Not, n.parse().unwrap_or(1.0)) } }
            _ => return false,
        }
        true
    }
    /// The viewer's gone: so's what it had open.
    pub fn pdf_closed(&mut self) { if !self.x.pdfs.view.url.is_empty() && !matches!(self.dialog, Some(Dialog::Pdf)) { self.x.pdfs.view = View::default(); } }
    fn pdf_zoom(&mut self, fit: Fit, scale: f64) {
        let v = &mut self.x.pdfs.view;
        if v.sizes.is_empty() { return; }
        // What's a third of the way down stays there.
        let i = v.current();
        let top = v.places()[i].0;
        let part = (v.at.1 + v.room.h / 3.0 - top) / v.high(i).max(1.0);
        let side = (v.at.0 + v.room.w / 2.0) / v.all.0.max(1.0);
        v.page = i;
        (v.fit, v.scale) = (fit, scale.clamp(0.1, 5.0));
        v.scale = v.fitted();
        v.at.1 = v.places()[i].0 + part * v.high(i) - v.room.h / 3.0;
        v.at.0 = side * v.sizes[i].0 * v.scale - v.room.w / 2.0;
        v.moved = Some(Instant::now());
        let z = match fit { Fit::Width => Json::from("width"), Fit::Page => Json::from("page"), Fit::Not => Json::Num((v.scale * 100.0).round() / 100.0) };
        self.prefs.set("pdf_zoom", z);
        self.save_prefs();
        self.dirty = true;
    }
    fn pdf_go(&mut self, i: usize) { let v = &mut self.x.pdfs.view; if let Some(p) = v.places().get(i.min(v.sizes.len().saturating_sub(1))) { v.at.1 = p.0 - 14.0; v.moved = Some(Instant::now()); } self.dirty = true; }
    fn pdf_typed(&mut self) { let n: usize = self.field(PAGE).text.trim().parse().unwrap_or(1); self.pdf_go(n.max(1) - 1); }
    pub fn pdf_scroll(&mut self, d: f64) {
        let (shift, v) = (self.mods.shift, &mut self.x.pdfs.view);
        if shift { v.at.0 -= d; } else { v.at.1 -= d; }
        (v.menu, v.moved) = (false, Some(Instant::now()));
        self.dirty = true;
    }
    pub fn pdf_wheel(&mut self, d: f64) { let s = self.x.pdfs.view.scale; self.pdf_zoom(Fit::Not, if d > 0.0 { s * 1.1 } else { s / 1.1 }); }
    pub fn pdf_key(&mut self, k: K, m: Mods) -> bool {
        let typing = self.focus == Some(PAGE);
        let page = self.x.pdfs.view.current();
        match k {
            K::Esc if self.x.pdfs.view.menu => { self.x.pdfs.view.menu = false; self.dirty = true; }
            K::Esc => self.act(Act::CloseDialog),
            K::Char('+' | '=') if m.ctrl => { self.pdf_do("pdf-in", ""); }
            K::Char('-') if m.ctrl => { self.pdf_do("pdf-out", ""); }
            K::Char('0') if m.ctrl => self.pdf_zoom(Fit::Not, 1.0),
            K::Enter if typing => { self.pdf_typed(); self.focus(None); }
            _ if typing => return false,
            K::PageDown => self.pdf_go(page + 1),
            K::PageUp => self.pdf_go(page.saturating_sub(1)),
            K::Home => self.pdf_go(0),
            K::End => self.pdf_go(usize::MAX),
            K::Up => self.pdf_scroll(60.0),
            K::Down => self.pdf_scroll(-60.0),
            K::Left | K::Right => { let v = &mut self.x.pdfs.view; v.at.0 += if k == K::Left { -60.0 } else { 60.0 }; self.dirty = true; }
            _ => return !m.ctrl,
        }
        true
    }
    fn view_said(&mut self, s: Said) {
        let v = &mut self.x.pdfs.view;
        match s {
            Said::Open(p) => { if v.sizes.is_empty() { v.sizes = p; v.scale = v.fitted(); } }
            Said::Bad(b) => v.bad = Some(b.into()),
            Said::Page(a, px) => {
                let part = v.asked.take().is_some_and(|x| x.1);
                if px.is_empty() { v.lost.insert(a.page); return; }
                v.drawn.insert((a.page, part), (a, Image::new(px, a.w as usize, a.h as usize)));
            }
        }
    }

    pub fn paint_pdf(&mut self, a: Rect) {
        let w = 1100f64.min(a.w - 32.0);
        let b = r(a.x + (a.w - w) / 2.0, a.y + 16.0, w, a.h - 32.0);
        let mut v = std::mem::take(&mut self.x.pdfs.view);
        self.g.round(b, 12.0, line());
        self.g.round(b.grow(-1.0), 11.0, if light() { rgb(0xd6d8dc) } else { rgb(0x3c3f45) });
        self.g.corners(r(b.x + 1.0, b.y + 1.0, b.w - 2.0, 48.0), [11.0, 11.0, 0.0, 0.0], bg2());
        self.g.rect(r(b.x + 1.0, b.y + 49.0, b.w - 2.0, 1.0), line());
        let q = r(b.x + 1.0, b.y + 50.0, b.w - 2.0, b.h - 51.0);
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.hit(q, Act::Do("pdf-pages", String::new()), Cursor::Arrow, "");
        let resized = v.room.w != q.w || v.room.h != q.h;
        v.room = q;
        if resized && v.fit != Fit::Not && !v.sizes.is_empty() { v.page = v.current(); v.scale = v.fitted(); }

        self.g.push_round(r(q.x, q.y - 12.0, q.w, q.h + 12.0), 11.0);
        self.g.push(q);
        let msg = match &v.bad { Some(b) => b.clone(), None if v.sizes.is_empty() => "Opening…".into(), _ => String::new() };
        if msg.is_empty() { self.paint_pages(&mut v, q); } else {
            let l = self.g.layout(&msg, st(14.4, 400).wrap(q.w - 60.0, 21.0), &[]);
            if v.bad.is_some() { self.g.icon("picture_as_pdf", q.mid().0 - 17.0, q.mid().1 - 46.0, 34.0, rgb(0xa0a3a8)); }
            self.g.draw(&l, q.mid().0 - l.w / 2.0, q.mid().1 - l.h / 2.0, if light() { rgb(0x3a3d42) } else { rgb(0xd8dadd) });
        }
        self.g.pop();
        self.g.pop();

        // From the right: close, download; zoom; which page.
        let cy = b.y + 25.0;
        let mut x = b.right() - 13.0;
        for (ic, act, tip) in [("close", Act::CloseDialog, "Close (Esc)"), ("download", Act::Do("tf-save", v.key.clone()), "Download")] { x -= 27.0; self.tool(ic, r(x, cy - 13.5, 27.0, 27.0), 19.0, muted(), act, tip); x -= 2.0; }
        let rule = |s: &App, x: f64| s.g.rect(r(x, cy - 13.0, 1.0, 26.0), line());
        x -= 5.0; rule(self, x); x -= 6.0;
        x -= 27.0; self.tool("zoom_in", r(x, cy - 13.5, 27.0, 27.0), 19.0, muted(), Act::Do("pdf-in", String::new()), "Zoom in (Ctrl +)");
        x -= 110.0;
        let z = r(x, cy - 13.0, 106.0, 26.0);
        self.g.round(z, 6.0, if v.menu || self.hot(z) { accent() } else { line() });
        self.g.round(z.grow(-1.0), 5.0, bg0());
        self.g.textc(&match v.fit { Fit::Width => "Fit to width".into(), Fit::Page => "Fit to height".into(), Fit::Not => format!("{}%", (v.scale * 100.0).round()) }, z.x + 9.0, cy, st(12.8, 400), ink());
        self.g.icon("expand_more", z.right() - 21.0, cy - 8.0, 16.0, muted());
        self.hit_tip(z, Act::Do("pdf-menu", String::new()), Cursor::Hand, if v.menu { String::new() } else { format!("Zoom ({}%)", (v.scale * 100.0).round()) });
        x -= 31.0; self.tool("zoom_out", r(x, cy - 13.5, 27.0, 27.0), 19.0, muted(), Act::Do("pdf-out", String::new()), "Zoom out (Ctrl −)");
        x -= 7.0; rule(self, x); x -= 8.0;
        let t = format!("of {}", if v.sizes.is_empty() { "–".into() } else { v.sizes.len().to_string() });
        let l = self.g.layout(&t, st(12.8, 400), &[]);
        x -= l.w; self.g.draw(&l, x, cy - l.h / 2.0, muted());
        x -= 52.0;
        let now = if v.sizes.is_empty() { 0 } else { v.current() };
        if self.focus != Some(PAGE) { let t = (now + 1).to_string(); if self.boxes[&PAGE].text != t { self.field(PAGE).set(&t); } }
        let p = r(x, cy - 13.0, 46.0, 26.0);
        let on = self.focus == Some(PAGE);
        self.g.round(p, 5.0, if on { accent() } else { line() });
        self.g.round(p.grow(-1.0), 4.0, bg0());
        let caret = self.caret();
        self.boxes[&PAGE].draw(&self.g, r(p.x + 7.0, p.y, p.w - 14.0, p.h), st(12.8, 400), 0.0, "", on, caret);
        self.hit(p, Act::Focus(PAGE), Cursor::Text, "Page");
        let l = self.g.layout("Page", st(12.8, 400), &[]);
        x -= l.w + 6.0; self.g.draw(&l, x, cy - l.h / 2.0, muted());
        self.g.icon("picture_as_pdf", b.x + 19.0, cy - 10.0, 20.0, muted());
        let m = self.g.layout(&bytes(v.size), st(12.48, 400), &[]);
        let n = self.g.textc(&v.name, b.x + 49.0, cy, st(16.0, 700).max((x - b.x - 85.0 - m.w).max(60.0)), strong());
        if b.x + 69.0 + n + m.w < x { self.g.draw(&m, b.x + 59.0 + n, cy - m.h / 2.0, muted()); }

        if v.menu {
            let same = |s: f64| v.fit == Fit::Not && (v.scale - s).abs() < 0.005;
            let mut items = vec![("Fit to width".to_string(), "width".to_string(), v.fit == Fit::Width), ("Fit to height".into(), "page".into(), v.fit == Fit::Page)];
            items.extend(ZOOMS.map(|z| (format!("{}%", z * 100.0), z.to_string(), same(z))));
            let m = r(z.mid().0 - 85.0, z.bottom() + 4.0, 170.0, items.len() as f64 * 30.0 + 17.0);
            self.shadow(m, 8.0);
            self.g.round(m, 8.0, line());
            self.g.round(m.grow(-1.0), 7.0, bg2());
            self.hit(m, Act::None, Cursor::Arrow, "");
            let mut y = m.y + 4.0;
            for (i, (t, what, on)) in items.into_iter().enumerate() {
                if i == 2 { self.g.rect(r(m.x + 6.0, y + 4.0, m.w - 12.0, 1.0), line()); y += 9.0; }
                let b = r(m.x + 4.0, y, m.w - 8.0, 30.0);
                if self.hot(b) { self.g.round(b, 5.0, bg3()); }
                if on { self.g.icon("check", b.x + 8.0, b.y + 7.0, 16.0, accent()); }
                self.g.textc(&t, b.x + 32.0, b.mid().1, st(13.1, 400), ink());
                if what == "1" { let l = self.g.layout("Ctrl 0", st(11.5, 400), &[]); self.g.draw(&l, b.right() - 10.0 - l.w, b.mid().1 - l.h / 2.0, muted()); }
                self.hit(b, Act::Do("pdf-zoom", what), Cursor::Hand, "");
                y += 30.0;
            }
        }
        self.x.pdfs.view = v;
    }

    fn paint_pages(&mut self, v: &mut View, q: Rect) {
        let at = v.places();
        let k = self.scale();
        v.all = (at.iter().map(|p| p.2).fold(0.0, f64::max) + 32.0, at.last().map_or(0.0, |p| p.0 + p.1 + 28.0));
        let most = ((v.all.0 - q.w).max(0.0), (v.all.1 - q.h).max(0.0));
        v.at = (v.at.0.clamp(0.0, most.0), v.at.1.clamp(0.0, most.1));
        let first = at.partition_point(|p| p.0 + p.1 < v.at.1 - 600.0);
        let mut want: Vec<(f64, Ask, bool)> = vec![];
        let still = v.moved.is_none_or(|t| t.elapsed() > Duration::from_millis(120));
        for (i, &(top, h, w)) in at.iter().enumerate().skip(first) {
            if top > v.at.1 + q.h + 600.0 { break; }
            let p = r(q.x + if w + 32.0 > q.w { 16.0 - v.at.0 } else { ((q.w - w) / 2.0).floor() }, q.y + top - v.at.1, w, h);
            // On whole pixels, so it's as sharp as it was drawn.
            let p = r((p.x * k).round() / k, (p.y * k).round() / k, w, h);
            let seen = p.meet(&q);
            let shows = seen.h > 0.0 && p.bottom() > q.y && p.y < q.bottom();
            let far = if shows { 0.0 } else { (p.mid().1 - q.mid().1).abs() };
            // All of it as sharp as there's room for; then the part that shows, if that's not sharp.
            let full = (w * k * h * k).max(1.0);
            let sharp = (pdf::PIXELS / full).sqrt().min(1.0);
            let s = k * sharp;
            let a = Ask { page: i, scale: v.scale * s, x: 0, y: 0, w: ((w * s).round() as u32).clamp(1, 16000), h: ((h * s).round() as u32).clamp(1, 16000) };
            if !v.lost.contains(&i) && v.drawn.get(&(i, false)).is_none_or(|d| d.0 != a) { want.push((far, a, false)); }
            let mut close = None;
            if sharp < 1.0 && shows {
                let c = r(((seen.x - p.x - 100.0).max(0.0) * k).floor(), ((seen.y - p.y - 100.0).max(0.0) * k).floor(), 0.0, 0.0);
                let a = Ask { page: i, scale: v.scale * k, x: c.x as u32, y: c.y as u32, w: ((seen.w + 200.0).min(w) * k).min(w * k - c.x).max(1.0) as u32, h: ((seen.h + 200.0).min(h) * k).min(h * k - c.y).max(1.0) as u32 };
                let have = v.drawn.get(&(i, true)).filter(|d| d.0.scale == a.scale);
                let cover = have.is_some_and(|d| { let o = r(d.0.x as f64, d.0.y as f64, d.0.w as f64, d.0.h as f64); let n = r((seen.x - p.x) * k, (seen.y - p.y) * k, seen.w * k, seen.h * k); o.x <= n.x + 1.0 && o.y <= n.y + 1.0 && o.right() >= n.right() - 2.0 && o.bottom() >= n.bottom() - 2.0 });
                if !cover && !v.lost.contains(&i) { if still { want.push((0.5, a, true)); } else { self.tick_in(125); } }
                close = have.map(|d| d.0);
            }
            if !shows { continue; }
            self.g.round(p.grow(1.0), 1.0, 0x00000050);
            self.g.rect(p, WHITE);
            if let Some((_, i)) = v.drawn.get(&(i, false)) { self.g.quick(i, if i.w == a.w as f64 && sharp == 1.0 { r(p.x, p.y, i.w / k, i.h / k) } else { p }, 0.0, 1.0); }
            if let Some(c) = close { self.g.quick(&v.drawn[&(i, true)].1, r(p.x + c.x as f64 / k, p.y + c.y as f64 / k, c.w as f64 / k, c.h as f64 / k), 0.0, 1.0); }
            if v.lost.contains(&i) { self.g.centre("Couldn’t show this page", p, st(14.0, 400), rgb(0x72767d)); }
        }
        if most.1 > 0.0 { let h = (q.h * q.h / v.all.1).max(30.0); self.g.round(r(q.right() - 9.0, q.y + (q.h - h) * v.at.1 / most.1, 7.0, h), 3.5, 0x00000066); }
        if most.0 > 0.0 { let w = (q.w * q.w / v.all.0).max(30.0); self.g.round(r(q.x + (q.w - w) * v.at.0 / most.0, q.bottom() - 9.0, w, 7.0), 3.5, 0x00000066); }
        // One at a time, the nearest first: whatever's scrolled past isn't waited for.
        if v.asked.is_none() { if let Some((_, a, part)) = want.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)) { if let Some(p) = &v.pdf { p.draw(a); v.asked = Some((a, part)); } } }
        // The rest are let go of.
        let near = |i: usize| at[i].0 + at[i].1 > v.at.1 - q.h - 600.0 && at[i].0 < v.at.1 + q.h * 2.0 + 600.0;
        let px: f64 = v.drawn.values().map(|d| d.1.w * d.1.h).sum();
        if v.drawn.len() > 12 || px > 4.0 * pdf::PIXELS { let shown: Vec<usize> = (0..at.len()).filter(|i| near(*i)).collect(); v.drawn.retain(|k, _| shown.binary_search(&k.0).is_ok()); }
    }
}
