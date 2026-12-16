//! The smaller windows: downloads, a status of your own, stickers, and the
//! picture viewer.

use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// A file being downloaded, or that has been.
pub struct Loading { id: u64, meta: Att, path: PathBuf, state: Load, stop: Arc<AtomicBool> }
impl Loading { fn running(&self) -> bool { matches!(self.state, Load::Place(_) | Load::Got(..)) } }

/// The picture being looked at: how far in, and where (its middle from the
/// window's, in window pixels). `full` is it at its own size, once that's here.
#[derive(Default)]
pub struct View { /** When it was opened, by the click that did. */ opened: Option<Instant>, pub zoom: f64, at: (f64, f64), pub full: Option<Image>, key: String, grab: Option<((f64, f64), (f64, f64))>, moved: bool, fit: f64, pub rect: Rect, /** Where it was in the chat; where it's drawn now, and since when. */ pub from: Option<Rect>, pub now: Option<Rect>, pub stepped: Option<Instant>, who: Option<(String, i64, String)>, meta: Option<Att> }

const WORDS: Box_ = Box_::S("custom");
const UNTIL: [(&str, &str); 6] = [("", "Don’t clear"), ("30", "30 minutes"), ("60", "1 hour"), ("240", "4 hours"), ("today", "Today"), ("week", "This week")];
fn until(v: &str) -> String {
    let now = util::now();
    let l = util::local(now);
    let end = |add: i64| util::rfc3339(util::midnight(l.y as i64, l.mon as i64 + 1, l.d as i64, add + 1) - 1);
    match v { "" => String::new(), "today" => end(0), "week" => end((7 - l.wday as i64) % 7), m => util::rfc3339(now + m.parse::<i64>().unwrap_or(60) * 60) }
}
pub fn size_of(n: i64) -> String { if n >= 1 << 30 { format!("{:.1} GB", n as f64 / (1u64 << 30) as f64) } else if n >= 1 << 20 { format!("{:.1} MB", n as f64 / 1048576.0) } else if n > 0 { format!("{} KB", (n + 1023) / 1024) } else { String::new() } }
/// One that would run if it were opened: shown in its folder instead.
fn risky(p: &Path) -> bool { p.extension().is_some_and(|e| ["exe", "msi", "bat", "cmd", "com", "scr", "ps1", "vbs", "js", "jse", "wsf", "jar", "lnk", "reg", "hta", "pif", "cpl", "app", "command", "pkg", "dmg", "sh", "run", "desktop", "appimage", "deb", "rpm", "py", "html", "htm", "svg"].contains(&e.to_string_lossy().to_lowercase().as_str())) }
fn show_in_folder(p: &Path) -> Result<(), String> {
    #[cfg(windows)]
    { std::process::Command::new("explorer").arg("/select,").arg(p).spawn().map(|_| ()).map_err(|e| e.to_string()) }
    #[cfg(target_os = "macos")]
    { std::process::Command::new("open").arg("-R").arg(p).spawn().map(|_| ()).map_err(|e| e.to_string()) }
    #[cfg(not(any(windows, target_os = "macos")))]
    { util::open_outside(&p.parent().unwrap_or(p).to_string_lossy()) }
}



/// Where pictures go in the viewer, and how big one's shown there at first.
pub fn stage(a: Rect) -> Rect { r(a.x + 16.0, a.y + 64.0, a.w - 32.0, a.h - 80.0) }
pub fn fit(stage: Rect, scale: f64, w: f64, h: f64) -> f64 { (stage.w / w).min(stage.h / h).min(if w.max(h) < 320.0 { 320.0 / w.max(h) } else { (1.0 / scale).max(1.0) }) }

impl View {
    /// Whose all of it hasn't come yet.
    pub fn key(&self) -> &str { if self.full.is_none() { &self.key } else { "" } }
    /// Being dragged: it stays with the mouse.
    pub fn held(&self) -> bool { self.grab.is_some() && self.moved }
}

impl App {
    // ── Downloads ────────────────────────────────────────────────────────────

    pub fn download(&mut self, meta: Att) {
        self.next_id += 1;
        let l = Loading { id: self.next_id, path: meta.name.clone().into(), state: Load::Got(0, meta.size.max(0) as u64), stop: Arc::default(), meta };
        self.send(Cmd::Save { id: l.id, meta: l.meta.clone(), stop: l.stop.clone() });
        self.x.loads.insert(0, l);
        self.x.loads.truncate(50);
    }
    pub fn loaded(&mut self, id: u64, s: Load) {
        let Some(i) = self.x.loads.iter().position(|l| l.id == id) else { return };
        let open = matches!(self.dialog, Some(Dialog::Downloads));
        let l = &mut self.x.loads[i];
        match &s {
            Load::Place(p) => l.path = p.clone(),
            Load::Dropped => { self.x.loads.remove(i); return; }
            Load::Done => { self.x.seen_loads = open; let t = format!("Downloaded {}", l.path.file_name().unwrap_or_default().to_string_lossy()); l.state = s; if !open { self.toast(t); } return; }
            Load::Failed(w) if w != "Cancelled" => { self.x.seen_loads = open; let t = format!("{} didn’t download: {w}", l.meta.name); l.state = s; if !open { self.toast(t); } return; }
            _ => {}
        }
        if !matches!(s, Load::Place(_)) { l.state = s; }
    }
    /// The header's button: a ring for how far, a dot for news.
    pub fn downloads_button(&mut self, b: Rect) {
        let open = matches!(self.dialog, Some(Dialog::Downloads));
        self.x.loads_at = b.right();
        let (mut got, mut all, mut busy) = (0u64, 0u64, false);
        for l in self.x.loads.iter().filter(|l| l.running()) { busy = true; if let Load::Got(n, of) = l.state { got += n; all += of; } }
        self.tool("download", b, 20.0, if open { accent() } else { muted() }, Act::Do("downloads", String::new()), "Downloads");
        let (cx, cy) = b.mid();
        if busy { let k = if all > 0 { got as f64 / all as f64 } else { 0.1 }; self.g.arc(cx, cy, 13.0, 2.5, 0.0, 1.0, bg3()); self.g.arc(cx, cy, 13.0, 2.5, 0.0, k.clamp(0.03, 1.0), accent()); }
        else if !self.x.seen_loads { if let Some(l) = self.x.loads.first() { let c = match &l.state { Load::Done => GREEN, Load::Failed(w) if w != "Cancelled" => RED, _ => return }; self.g.circle(b.right() - 7.0, b.y + 6.0, 5.0, bg0()); self.g.circle(b.right() - 7.0, b.y + 6.0, 3.5, c); } }
    }
    pub fn paint_downloads(&mut self, a: Rect) {
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        self.x.seen_loads = true;
        let w = 380f64.min(a.w - 16.0);
        let n = self.x.loads.len();
        let most = (a.h - 80.0).min(520.0);
        let room = ((most - 54.0) / 58.0).floor().max(1.0) as usize;
        let rows = n.min(room);
        let first = ((self.x.pop_scroll / 58.0) as usize).min(n - rows);
        self.x.pop_scroll = self.x.pop_scroll.min((n - rows) as f64 * 58.0);
        let b = r((self.x.loads_at - w).max(8.0), a.y + 46.0, w, 46.0 + if n == 0 { 88.0 } else { rows as f64 * 58.0 + 8.0 });
        self.shadow(b, 10.0);
        self.g.round(b, 10.0, bg2());
        self.g.border(b, 10.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.textc("Downloads", b.x + 14.0, b.y + 24.0, st(15.0, 700), strong());
        let d = |w: &'static str, a: String| Act::Do(w, a);
        self.tool("close", r(b.right() - 36.0, b.y + 11.0, 26.0, 26.0), 18.0, muted(), Act::CloseDialog, "Close");
        let done = self.x.loads.iter().any(|l| !l.running());
        let c = r(b.right() - 84.0, b.y + 11.0, 44.0, 26.0);
        if done && self.hot(c) { self.g.round(c, 6.0, bg3()); }
        self.g.centre("Clear", c, st(12.5, 400), if done { muted() } else { fade(muted(), 0.35) });
        if done { self.hit(c, d("loads-clear", String::new()), Cursor::Hand, "Take finished downloads off the list (the files stay)"); }
        self.tool("folder_open", r(b.right() - 114.0, b.y + 11.0, 26.0, 26.0), 18.0, muted(), d("loads-folder", String::new()), "Open your downloads folder");
        if n == 0 { self.g.icon("download", b.mid().0 - 15.0, b.y + 54.0, 30.0, fade(muted(), 0.6)); self.g.centre("Files you download show up here.", r(b.x, b.y + 88.0, b.w, 26.0), st(13.4, 400), muted()); return; }
        let loads = std::mem::take(&mut self.x.loads);
        for (i, l) in loads.iter().enumerate().skip(first).take(rows) {
            let q = r(b.x + 6.0, b.y + 46.0 + 58.0 * (i - first) as f64, b.w - 12.0, 56.0);
            let id = l.id.to_string();
            let hot = self.hot(q);
            if hot { self.g.round(q, 8.0, bg3()); }
            let failed = matches!(l.state, Load::Failed(_));
            let done = l.state == Load::Done;
            if done { self.hit(q, d("load-open", id.clone()), Cursor::Hand, if risky(&l.path) { "Show it in its folder" } else { "Open it" }); }
            self.g.icon(if failed { "error" } else { super::attach::file_icon(&l.meta.name) }, q.x + 8.0, q.y + 15.0, 26.0, if failed { RED } else if done { accent() } else { muted() });
            let acts: Vec<(&str, &'static str, &'static str)> = if l.running() { vec![("close", "load-stop", "Cancel")] } else if done { vec![("folder_open", "load-show", "Show in folder"), ("close", "load-drop", "Take off the list")] } else { vec![("refresh", "load-retry", "Try again"), ("close", "load-drop", "Take off the list")] };
            let tw = q.w - 56.0 - 28.0 * acts.len() as f64;
            for (k, (ic, what, tip)) in acts.into_iter().rev().enumerate() { let ic = ["close", "folder_open", "refresh"].into_iter().find(|x| *x == ic).unwrap(); self.tool(ic, r(q.right() - 32.0 - 28.0 * k as f64, q.y + 15.0, 26.0, 26.0), 18.0, if hot { ink() } else { muted() }, d(what, id.clone()), tip); }
            let name = l.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.g.textc(&name, q.x + 44.0, q.y + 17.0, st(14.0, 600).max(tw), if failed { muted() } else { strong() });
            let sub = match &l.state { Load::Place(_) => "Starting…".into(), Load::Got(n, of) if *of > 0 => format!("{} of {}", size_of(*n as i64), size_of(*of as i64)), Load::Got(n, _) => size_of(*n as i64), Load::Done => size_of(l.meta.size), Load::Failed(w) => w.clone(), Load::Dropped => String::new() };
            self.g.textc(&sub, q.x + 44.0, q.y + 34.0, st(12.0, 400).max(tw), if failed { RED } else { muted() });
            if let Load::Got(n, of) = l.state { let t = r(q.x + 44.0, q.y + 46.0, tw, 4.0); self.g.round(t, 2.0, bg0()); if of > 0 && n > 0 { self.g.round(r(t.x, t.y, (t.w * n as f64 / of as f64).clamp(4.0, t.w), 4.0), 2.0, accent()); } }
        }
        self.x.loads = loads;
    }

    // ── A status of your own ─────────────────────────────────────────────────

    /// What you've set, if it hasn't run out.
    pub fn own_status(&mut self) -> Option<(String, String)> {
        if self.x.said_custom.is_null() { self.x.said_custom = crate::prefs::window().get("custom_status").clone(); if self.x.said_custom.is_null() { self.x.said_custom = Json::obj(); } }
        let j = &self.x.said_custom;
        let end = j.s("expires");
        if !end.is_empty() && util::parse_time(&end).is_some_and(|t| t <= util::now()) { return None; }
        Some((j.s("emoji"), j.s("text"))).filter(|x| !x.0.is_empty() || !x.1.is_empty())
    }
    pub fn paint_custom(&mut self, a: Rect) {
        self.need(WORDS, false, false);
        self.field(WORDS).most = 128;
        let w = 420f64.min(a.w * 0.95);
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - 150.0).floor(), w, 300.0);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let (x, w) = (b.x + 30.0, b.w - 60.0);
        self.g.text("Set a custom status", x, b.y + 26.0, st(19.2, 700), strong());
        self.label("STATUS", x, b.y + 66.0);
        let e = r(x, b.y + 86.0, 42.0, 37.0);
        self.g.round(e, 6.0, if self.hot(e) { bg3() } else { bg0() });
        self.g.border(e, 6.0, 1.0, line());
        let em = self.x.custom.0.clone();
        if em.is_empty() { self.g.icon("mood", e.x + 10.0, e.y + 7.5, 22.0, muted()); } else { self.emoji_key(&em, r(e.x + 10.0, e.y + 7.5, 22.0, 22.0)); }
        self.hit(e, Act::Emoji(Some("status".into())), Cursor::Hand, "Pick an emoji");
        self.input_box(WORDS, r(x + 50.0, b.y + 86.0, w - 50.0, 37.0), "What’s happening?");
        self.label("CLEAR AFTER", x, b.y + 140.0);
        let (mut cx, mut cy) = (x, b.y + 160.0);
        for (v, t) in UNTIL {
            let l = self.g.layout(t, st(13.1, 600), &[]);
            let q = r(cx, cy, l.w + 22.0, 28.0);
            let q = if q.right() > x + w { cx = x; cy += 34.0; r(cx, cy, q.w, 28.0) } else { q };
            let on = self.x.custom.1 == v;
            self.g.round(q, 14.0, if on { accent() } else if self.hot(q) { bg3() } else { bg2() });
            self.g.draw(&l, q.x + 11.0, q.mid().1 - l.h / 2.0, if on { WHITE } else { ink() });
            self.hit(q, Act::Do("custom-until", v.into()), Cursor::Hand, "");
            cx += q.w + 6.0;
        }
        let by = b.bottom() - 50.0;
        self.button("Save", r(b.right() - 104.0, by, 74.0, 30.0), 13.6, accent(), WHITE, Act::Do("custom-save", String::new()));
        self.button("Cancel", r(b.right() - 192.0, by, 80.0, 30.0), 13.6, bg3(), ink(), Act::CloseDialog);
        if self.own_status().is_some() { self.link_line("", "Clear status", x + 38.0, by + 15.0, Act::Do("custom-clear", String::new())); }
    }
    fn set_custom(&mut self, text: String, emoji: String, end: String) {
        self.send(Cmd::Custom(text.clone(), emoji.clone(), end.clone()));
        self.x.said_custom = crate::jobj! { "text": text, "emoji": emoji, "expires": end };
    }

    // ── Stickers ─────────────────────────────────────────────────────────────

    pub fn sticker(&mut self, id: &str, a: Rect) -> bool {
        match self.x.sticker_pics.get(id) {
            None => { self.x.sticker_pics.insert(id.into(), Pic::Asked); self.send(Cmd::Sticker(id.into())); true }
            Some(Pic::Asked) => true,
            Some(Pic::Failed) => false,
            Some(Pic::Got(_)) => {
                let Some(Pic::Got(i)) = self.x.sticker_pics.remove(id) else { return false };
                let hot = self.hot(a);
                self.animate(&format!("sticker:{id}"), &i, hot);
                let k = (a.w / i.w).min(a.h / i.h);
                let (w, h) = (i.w * k, i.h * k);
                self.g.image(&i, r(a.mid().0 - w / 2.0, a.mid().1 - h / 2.0, w, h), 0.0, 1.0);
                self.x.sticker_pics.insert(id.into(), Pic::Got(i));
                true
            }
        }
    }
    pub fn paint_stickers(&mut self, all: Rect) {
        self.hit(all, Act::CloseDialog, Cursor::Arrow, "");
        let (w, h) = (424f64.min(all.w - 16.0), 440f64.min(all.h - 90.0));
        let b = r((self.box_at.0 - w).max(all.x + 8.0).floor(), (self.box_at.1 - 8.0 - h).max(all.y + 8.0).floor(), w, h);
        self.shadow(b, 10.0);
        self.g.round(b, 10.0, bg2());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.round(r(b.x + 11.0, b.y + 11.0, b.w - 22.0, 35.0), 6.0, bg1());
        self.input_box(Box_::Find, r(b.x + 11.0, b.y + 11.0, b.w - 22.0, 35.0), "Find a sticker");
        let q = self.boxes[&Box_::Find].text.trim().to_lowercase();
        let v: Vec<Emoji> = self.x.stickers.iter().filter(|s| !s.hidden && s.name.to_lowercase().contains(&q)).cloned().collect();
        let body = r(b.x + 8.0, b.y + 56.0, b.w - 16.0, b.h - 64.0);
        if v.is_empty() {
            self.g.icon("sticker", body.mid().0 - 20.0, body.mid().1 - 40.0, 40.0, fade(muted(), 0.6));
            return self.g.centre(if q.is_empty() { "This server has no stickers yet" } else { "No stickers called that" }, r(body.x, body.mid().1 + 6.0, body.w, 24.0), st(13.6, 400), muted());
        }
        let n = (body.w / 100.0).floor().max(1.0) as usize;
        let cell = body.w / n as f64;
        let most = (v.len().div_ceil(n) as f64 * (cell + 16.0) - body.h).max(0.0);
        self.picker_scroll = self.picker_scroll.min(most);
        self.g.push(body);
        for (i, s) in v.iter().enumerate() {
            let c = r(body.x + cell * (i % n) as f64, body.y + (cell + 16.0) * (i / n) as f64 - self.picker_scroll, cell, cell + 16.0);
            if c.bottom() < body.y || c.y > body.bottom() { continue; }
            if self.hot(c) { self.g.round(c.grow(-2.0), 8.0, bg3()); }
            self.sticker(&s.id, r(c.x + 10.0, c.y + 8.0, cell - 20.0, cell - 20.0));
            let l = self.g.layout(&s.name, st(11.5, 400).max(cell - 12.0), &[]);
            self.g.draw(&l, c.mid().0 - l.w / 2.0, c.bottom() - 21.0, muted());
            self.hit(c, Act::Do("sticker", s.id.clone()), Cursor::Hand, "");
        }
        self.g.pop();
    }

    // ── The picture viewer ───────────────────────────────────────────────────

    /// Opens a picture: what's here already at once, then all of it.
    pub fn view(&mut self, key: &str) {
        let from = if self.smooth() { self.picture_at(key, None) } else { None };
        self.x.view = View { zoom: 1.0, key: key.into(), from, opened: Some(Instant::now()), ..Default::default() };
        // (An animation's all here already, and goes on from where it is.)
        let whole = self.with_small(key, |_, i| i.is_some_and(|i| i.length().is_some()));
        if let Some(u) = key.strip_prefix("pfp:") {
            if !matches!(self.pics.get(u), Some(Pic::Got(_))) { return; }
            self.x.view.who = Some((u.into(), 0, "Profile picture".into()));
            self.send(Cmd::Blob { what: "view", note: key.into(), path: format!("/api/pfp/{}", util::pct(u)) });
        } else if key.starts_with("server:") { // all of it there is
        } else if key.starts_with("web:") { if !matches!(self.x.icons.get(key), Some(Pic::Got(_))) { return; } if !whole { self.send(Cmd::Web(key[4..].into())); } }
        else if let Some((id, i)) = key.rsplit_once('#').and_then(|(id, i)| Some((id.to_string(), i.parse::<usize>().ok()?))) {
            let m = self.find_msg(&id).cloned();
            if let Some((m, f)) = m.and_then(|m| { let f = m.atts.get(i)?.clone(); Some((m, f)) }) {
                self.x.view.who = Some((m.user, m.at, f.name.clone()));
                if !whole { self.send(Cmd::File { id: format!("view:{key}"), meta: f.clone() }); }
                self.x.view.meta = Some(f);
            }
        }
        self.dialog = Some(Dialog::Picture(key.into()));
        self.focus(None);
    }
    /// A message, wherever it's on screen: the channel, what was found, the pins.
    pub fn find_msg(&self, id: &str) -> Option<&Msg> { self.msg(id).or_else(|| self.x.res.all().iter().find(|m| m.id == id)) }
    /// Just opened: the rest of a double click, or the wheel still turning,
    /// isn't asking to zoom (or to close it again).
    pub fn view_fresh(&self) -> bool { self.x.view.opened.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) }
    pub fn view_zoom(&mut self, by: f64, about: (f64, f64)) {
        let v = &mut self.x.view;
        let z = (v.zoom * by).clamp(1.0, (8.0f64).max(8.0 / v.fit.max(0.01)));
        // What's under the mouse stays under it.
        let k = z / v.zoom;
        let (cx, cy) = (v.rect.mid().0 - v.at.0, v.rect.mid().1 - v.at.1);
        v.at = ((v.at.0 - (about.0 - cx)) * k + (about.0 - cx), (v.at.1 - (about.1 - cy)) * k + (about.1 - cy));
        v.zoom = z;
        self.dirty = true;
    }
    pub fn view_drag(&mut self, p: (f64, f64), start: bool) -> bool {
        let v = &mut self.x.view;
        if start { if !v.rect.has(p) { return false; } v.grab = Some((p, v.at)); v.moved = false; return true; }
        let Some((from, at)) = v.grab else { return false };
        if (p.0 - from.0).abs() + (p.1 - from.1).abs() > 4.0 { v.moved = true; }
        if v.zoom > 1.0 && v.moved { v.at = (at.0 + p.0 - from.0, at.1 + p.1 - from.1); self.dirty = true; }
        true
    }
    /// The mouse let go: a click that went nowhere zooms, in or back out.
    pub fn view_up(&mut self) {
        if self.x.view.grab.take().is_none() || self.x.view.moved { return; }
        if self.x.view.zoom > 1.0 { (self.x.view.zoom, self.x.view.at) = (1.0, (0.0, 0.0)); } else { let by = (1.0 / self.x.view.fit.max(0.01)).max(2.5); let m = self.mouse; self.view_zoom(by, m); }
        self.dirty = true;
    }
    pub fn paint_view(&mut self, key: &str, a: Rect) {
        let mut v = std::mem::take(&mut self.x.view);
        self.with_small(key, |s, part| s.paint_viewer(key, a, &mut v, part));
        self.x.view = v;
    }
    fn paint_viewer(&mut self, key: &str, a: Rect, v: &mut View, part: Option<&Image>) {
        let full = v.full.take();
        if let Some(i) = full.as_ref().or(part) {
            let stage = stage(a);
            // Its own size, or as big as fits; the window's pixels, not the screen's.
            let (fw, fh) = (i.full.0.max(1) as f64, i.full.1.max(1) as f64);
            let fit = fit(stage, self.scale(), fw, fh);
            v.fit = fit;
            let (w, h) = (fw * fit * v.zoom, fh * fit * v.zoom);
            let (mx, my) = (((w - a.w) / 2.0).max(0.0) + if v.zoom > 1.0 { 40.0 } else { 0.0 }, ((h - a.h) / 2.0).max(0.0) + if v.zoom > 1.0 { 40.0 } else { 0.0 });
            v.at = (v.at.0.clamp(-mx, mx), v.at.1.clamp(-my, my));
            v.rect = r(stage.mid().0 - w / 2.0 + v.at.0, stage.mid().1 - h / 2.0 + v.at.1, w, h);
            if full.is_some() { self.animate(&format!("view:{key}"), i, true); } else { self.animate(key, i, true); }
            let (at, there) = self.view_step(v);
            let q = if v.zoom > 1.0 { 0.0 } else { 6.0 };
            if self.view_later(v) { } else if there { self.g.image(i, at, q, 1.0); } else { self.g.quick(i, at, q, 1.0); }
            self.hit(v.rect, Act::None, Cursor::Hand, "");
        } else { self.g.centre("Loading…", a, st(14.0, 400), muted()); }
        v.full = full;
        if let Some((u, at, name)) = v.who.clone() {
            let d = self.display(&u);
            let sub = if at > 0 { format!("{}  ·  {name}", util::short_date(at)) } else { name };
            let (l1, l2) = (self.g.layout(&d, st(14.4, 600).max(a.w * 0.4), &[]), self.g.layout(&sub, st(12.0, 400).max(a.w * 0.4), &[]));
            let b = r(a.x + 16.0, a.y + 12.0, l1.w.max(l2.w) + 64.0, 46.0);
            self.g.round(b, 10.0, 0x141518d9);
            self.g.border(b, 10.0, 1.0, line());
            if let (true, Some(i)) = (key.starts_with("pfp:"), part) { self.g.image(i, r(b.x + 6.0, b.y + 6.0, 34.0, 34.0), 17.0, 1.0); } else { self.avatar(&u, b.x + 6.0, b.y + 6.0, 34.0, 13.6, 1.0); }
            self.g.draw(&l1, b.x + 50.0, b.y + 6.0, strong());
            self.g.draw(&l2, b.x + 50.0, b.y + 25.0, muted());
            self.hit(b, Act::None, Cursor::Arrow, "");
        }
        let mut bs = vec![("close", Act::CloseDialog, "Close")];
        if v.meta.is_some() { bs.push(("download", Act::Do("view-save", String::new()), "Save")); }
        if v.full.is_some() || part.is_some_and(|i| i.length().is_some()) { bs.push(("content_copy", Act::Do("view-copy", String::new()), "Copy")); }
        if let Some(u) = key.strip_prefix("web:") { bs.push(("open_in_new", Act::Link(u.into()), "Open the link")); }
        bs.extend([("zoom_in", Act::Do("view-in", String::new()), "Zoom in"), ("zoom_out", Act::Do("view-out", String::new()), "Zoom out")]);
        let b = r(a.right() - 16.0 - bs.len() as f64 * 36.0 - 8.0, a.y + 12.0, bs.len() as f64 * 36.0 + 8.0, 42.0);
        self.g.round(b, 10.0, 0x141518d9);
        self.g.border(b, 10.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        for (i, (ic, act, tip)) in bs.into_iter().enumerate() { self.tool(ic, r(b.right() - 40.0 - 36.0 * i as f64, b.y + 4.0, 34.0, 34.0), 22.0, ink(), act, tip); }
    }

    pub fn popup_do(&mut self, what: &str, arg: &str) -> bool {
        let id: u64 = arg.parse().unwrap_or(0);
        let err = |s: &mut App, r: Result<(), String>| if let Err(e) = r { s.toast(e) };
        match what {
            "rail" => { let on = !self.rail_hidden(); self.prefs.set("rail_hidden", on); self.save_prefs(); }
            "gone" => { self.x.pop_scroll = 0.0; self.x.gone = None; self.dialog = Some(Dialog::Gone); self.api("departed", "", "GET", "/api/departed".into(), None); }
            "leave" => self.ask_leave(),
            "server-card" => { self.x.card_scroll = 0.0; self.dialog = Some(Dialog::Server); self.focus(None); }
            "downloads" => { self.x.pop_scroll = 0.0; self.dialog = if matches!(self.dialog, Some(Dialog::Downloads)) { None } else { Some(Dialog::Downloads) }; }
            "loads-clear" => self.x.loads.retain(|l| l.running()),
            "loads-folder" => { let d = crate::prefs::downloads().0; let x = util::open_outside(&d.to_string_lossy()); err(self, x); }
            "load-stop" => if let Some(l) = self.x.loads.iter().find(|l| l.id == id) { l.stop.store(true, Ordering::Relaxed); },
            "load-drop" => self.x.loads.retain(|l| l.id != id),
            "load-retry" => if let Some(i) = self.x.loads.iter().position(|l| l.id == id) { let l = self.x.loads.remove(i); self.download(l.meta); },
            "load-show" | "load-open" => if let Some(p) = self.x.loads.iter().find(|l| l.id == id).map(|l| l.path.clone()) {
                if !p.exists() { self.toast("That file isn’t there any more"); return true; }
                let x = if what == "load-show" || risky(&p) { show_in_folder(&p) } else { util::open_outside(&p.to_string_lossy()) };
                err(self, x);
            },
            "custom" => { let (e, t) = self.own_status().unwrap_or_default(); self.need(WORDS, false, false); self.field(WORDS).set(&t); self.x.custom = (e, ""); self.dialog = Some(Dialog::Custom); self.focus(Some(WORDS)); }
            "custom-until" => self.x.custom.1 = UNTIL.iter().find(|u| u.0 == arg).map_or("", |u| u.0),
            "custom-save" => { let t = self.field(WORDS).text.trim().to_string(); let (e, u) = self.x.custom.clone(); self.set_custom(t, e, until(u)); self.act(Act::CloseDialog); }
            "custom-clear" => { self.set_custom(String::new(), String::new(), String::new()); if matches!(self.dialog, Some(Dialog::Custom)) { self.act(Act::CloseDialog); } }
            "stickers" => { self.field(Box_::Find).take(); self.picker_scroll = 0.0; self.dialog = Some(Dialog::Stickers); self.focus(Some(Box_::Find)); }
            "sticker" => if let Some(s) = self.x.stickers.iter().find(|s| s.id == arg).cloned() {
                if self.offline { self.toast("Not connected — try again in a moment"); return true; }
                let reply = self.reply.take().map(|r| r.0).unwrap_or_default();
                self.next_id += 1;
                self.send(Cmd::Send { tag: self.next_id, board: self.board.clone(), text: format!("<s:{}:{}>", s.name, s.id), reply, files: vec![] });
                if !self.mods.shift { self.act(Act::CloseDialog); }
            },
            "view-save" => if let Some(m) = self.x.view.meta.clone() { self.download(m); },
            "view-copy" => if let Some(i) = self.x.view.full.take() { self.win.copy_picture(&i); self.x.view.full = Some(i); self.toast("Image copied"); } else if let Some(Dialog::Picture(k)) = &self.dialog { let k = k.clone(); self.with_small(&k, |s, i| if let Some(i) = i { s.win.copy_picture(i); }); self.toast("Image copied"); },
            "view-in" | "view-out" => { let v = self.x.view.rect; let a = r(0.0, TITLE, self.g.w, self.g.h - TITLE).mid(); let _ = v; self.view_zoom(if what == "view-in" { 1.5 } else { 1.0 / 1.5 }, a); }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
#[test]
fn small_things() {
    assert_eq!((size_of(0), size_of(10), size_of(5 << 20), size_of(3 << 30)), (String::new(), "1 KB".into(), "5.0 MB".into(), "3.0 GB".into()));
    assert!(risky(Path::new("a.EXE")) && risky(Path::new("x/y.desktop")) && !risky(Path::new("a.png")) && !risky(Path::new("sh")));
    assert!(until("").is_empty() && util::parse_time(&until("30")).unwrap() > util::now() && util::parse_time(&until("week")).unwrap() >= util::parse_time(&until("today")).unwrap());
}
