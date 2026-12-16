//! A text box: what's in it, the caret and selection, and the usual keys.

use super::gfx::*;
use super::win::{Mods, K};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Default)]
pub struct Field { pub text: String, cur: usize, anchor: usize, pub secret: bool, pub multi: bool, /** Misspelled words. */ pub wrong: Vec<std::ops::Range<usize>>, /** How parts of it are coloured (a command, a search's filters). */ pub paint: Marks, /** At most this many characters (0: any). */ pub most: usize, scroll: Cell<f64>, drawn: Cell<(f64, f64)>, layout: std::cell::RefCell<Option<Rc<Layout>>> }

pub enum Did { Nothing, Moved, Changed, Copy(String), Cut(String), Paste }

impl Field {
    pub fn new(secret: bool, multi: bool) -> Field { Field { secret, multi, ..Default::default() } }
    pub fn set(&mut self, t: &str) { self.text = t.into(); self.cur = t.len(); self.anchor = self.cur; }
    pub fn take(&mut self) -> String { (self.cur, self.anchor) = (0, 0); self.paint.clear(); std::mem::take(&mut self.text) }
    /// The character before the caret.
    pub fn before(&self) -> Option<char> { self.text[..self.sel().start].chars().next_back() }
    pub fn selected(&self) -> bool { self.cur != self.anchor }
    pub fn caret(&self) -> usize { self.cur }
    /// Where what's typed next goes.
    pub fn start(&self) -> usize { self.sel().start }
    /// The place in the text at a point.
    pub fn at(&self, p: (f64, f64)) -> usize { let Some(l) = self.layout.borrow().clone() else { return 0 }; let (x, y) = self.drawn.get(); l.index(p.0 - x, if self.multi { p.1 - y } else { l.h / 2.0 }, &self.shown()).0.min(self.text.len()) }
    pub fn replace(&mut self, r: std::ops::Range<usize>, t: &str) { if self.text.get(r.clone()).is_some() { self.text.replace_range(r.clone(), t); self.cur = r.start + t.len(); self.anchor = self.cur; } }
    fn sel(&self) -> std::ops::Range<usize> { self.cur.min(self.anchor)..self.cur.max(self.anchor) }
    pub fn insert(&mut self, t: &str) {
        let t = t.replace("\r\n", "\n").replace('\r', "\n");
        let t = if self.multi { t } else { t.replace('\n', " ") };
        let s = self.sel();
        let t = if self.most > 0 { let room = self.most.saturating_sub(self.text.chars().count() - self.text[s.clone()].chars().count()); t.chars().take(room).collect() } else { t };
        self.text.replace_range(s.clone(), &t);
        self.cur = s.start + t.len();
        self.anchor = self.cur;
    }
    // One step left or right: a character with everything joined to it
    // (accents, emoji made of several), or a word with ctrl.
    fn step(&self, from: usize, right: bool, word: bool) -> usize {
        let joins = |c: char| matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{300}'..='\u{36f}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}');
        let mut i = from;
        let next = |i: usize| if right { self.text[i..].chars().next() } else { self.text[..i].chars().next_back() };
        let go = |i: usize, c: char| if right { i + c.len_utf8() } else { i - c.len_utf8() };
        if word {
            for want in [false, true] { while let Some(c) = next(i).filter(|c| c.is_alphanumeric() == want) { i = go(i, c); } }
            return i;
        }
        if let Some(c) = next(i) { i = go(i, c); }
        loop {
            let (a, b) = (self.text[..i].chars().next_back(), self.text[i..].chars().next());
            match (a, b) { (Some(a), Some(b)) if joins(b) || a == '\u{200d}' => i = go(i, if right { b } else { a }), _ => return i }
        }
    }
    pub fn key(&mut self, k: K, m: Mods) -> Did {
        let had = self.sel();
        let moved = |f: &mut Field, to: usize| { f.cur = to; if !m.shift { f.anchor = to; } Did::Moved };
        match k {
            K::Left if !had.is_empty() && !m.shift => moved(self, had.start),
            K::Right if !had.is_empty() && !m.shift => moved(self, had.end),
            K::Left | K::Right => { let to = self.step(self.cur, k == K::Right, m.ctrl); moved(self, to) }
            K::Home if m.ctrl || !self.multi => moved(self, 0),
            K::End if m.ctrl || !self.multi => moved(self, self.text.len()),
            K::Home => { let to = self.text[..self.cur].rfind('\n').map_or(0, |i| i + 1); moved(self, to) }
            K::End => { let to = self.text[self.cur..].find('\n').map_or(self.text.len(), |i| self.cur + i); moved(self, to) }
            K::Up | K::Down if self.multi => {
                let Some(l) = self.layout.borrow().clone() else { return Did::Nothing };
                let (x, y, h) = l.caret(self.cur);
                let y = if k == K::Up { y - h / 2.0 } else { y + h * 1.5 };
                let to = if y < 0.0 { 0 } else if y > l.h { self.text.len() } else { l.index(x, y, &self.text).0 };
                moved(self, to)
            }
            K::Back | K::Del => {
                if had.is_empty() { self.anchor = self.step(self.cur, k == K::Del, m.ctrl); }
                let changed = !self.sel().is_empty();
                self.insert("");
                if changed { Did::Changed } else { Did::Nothing }
            }
            K::Enter if self.multi => { self.insert("\n"); Did::Changed }
            K::Char('a') if m.ctrl => { self.anchor = 0; self.cur = self.text.len(); Did::Moved }
            K::Char('c' | 'x') if m.ctrl => {
                if had.is_empty() || self.secret { return Did::Nothing; }
                let t = self.text[had].to_string();
                if k == K::Char('x') { self.insert(""); Did::Cut(t) } else { Did::Copy(t) }
            }
            K::Char('v') if m.ctrl => Did::Paste,
            _ => Did::Nothing,
        }
    }
    fn shown(&self) -> String { if self.secret { "•".repeat(self.text.chars().count()) } else { self.text.clone() } }
    fn to_shown(&self, i: usize) -> usize { if self.secret { self.text[..i].chars().count() * '•'.len_utf8() } else { i } }

    /// How tall the text is at a width, for a box that grows with it.
    pub fn height(&self, g: &Gfx, w: f64, s: Style, line: f64) -> f64 { let t = self.shown(); g.layout(&t, s.wrap(w, line), &super::chat::emoji_marks(&t, s.size)).h }

    /// Draws the text in `a` (text area only, no box), scrolled so the caret shows.
    pub fn draw(&self, g: &Gfx, a: Rect, s: Style, line: f64, hint: &str, focus: bool, caret: bool) {
        let t = self.shown();
        let sel = self.to_shown(self.sel().start)..self.to_shown(self.sel().end);
        let mut marks = if self.multi { super::chat::emoji_marks(&t, s.size) } else { vec![] };
        for r in self.wrong.iter().filter(|r| t.get((*r).clone()).is_some()) { marks.push((r.clone(), Mark::Wrong)); marks.push((r.clone(), Mark::Line(super::RED))); }
        marks.extend(self.paint.iter().filter(|m| t.get(m.0.clone()).is_some()).cloned());
        if focus && !sel.is_empty() { marks.push((sel, Mark::Back(rgb(0x4e5d94)))); }
        let s = if self.multi { s.wrap(a.w, line) } else { s };
        let l = g.layout(&t, s, &marks);
        let (cx, cy, ch) = l.caret(self.to_shown(self.cur));
        let mut sc = self.scroll.get();
        let (pos, size, all) = if self.multi { (cy, a.h - ch, l.h - a.h) } else { (cx, a.w - 2.0, l.w + 2.0 - a.w) };
        sc = sc.min(pos).max(pos - size).min(all.max(0.0)).max(0.0);
        self.scroll.set(sc);
        let (x, y) = if self.multi { (a.x, a.y - sc) } else { (a.x - sc, a.y + (a.h - l.h) / 2.0) };
        g.push(r(a.x - 1.0, a.y, a.w + 2.0, a.h));
        if t.is_empty() { let h = g.layout(hint, st(s.size, 400).max(a.w), &[]); g.draw(&h, a.x, if self.multi { a.y + (line - h.h) / 2.0 } else { a.y + (a.h - h.h) / 2.0 }, rgb(0x72767d)); }
        g.draw(&l, x, y, rgb(0xffffff));
        if focus && caret { let (h, top) = if self.multi { (s.size * 1.25, (ch - s.size * 1.25) / 2.0) } else { (ch, 0.0) }; g.rect(r(x + cx, y + cy + top, 1.0, h), rgb(0xffffff)); }
        g.pop();
        self.drawn.set((x, y));
        *self.layout.borrow_mut() = Some(l);
    }
    /// The mouse pressed (or dragging) at a point.
    pub fn click(&mut self, p: (f64, f64), drag: bool) {
        let Some(l) = self.layout.borrow().clone() else { return };
        let (x, y) = self.drawn.get();
        let t = self.shown();
        let i = l.index(p.0 - x, if self.multi { p.1 - y } else { l.h / 2.0 }, &t).0;
        self.cur = if self.secret { self.text.char_indices().nth(i / '•'.len_utf8()).map_or(self.text.len(), |c| c.0) } else { i };
        if !drag { self.anchor = self.cur; }
    }
}

#[cfg(test)]
#[test]
fn editing() {
    let mut f = Field::new(false, true);
    f.insert("hi 👩‍💻 there");
    let m = Mods::default();
    for _ in 0..6 { f.key(K::Left, m); }
    f.key(K::Back, m); // the whole joined emoji, not a piece of it
    assert_eq!(f.text, "hi  there");
    f.key(K::End, m);
    f.key(K::Back, Mods { ctrl: true, ..m });
    assert_eq!(f.text, "hi  ");
    f.key(K::Char('a'), Mods { ctrl: true, ..m });
    f.insert("x\r\ny");
    assert_eq!(f.take(), "x\ny");
}
