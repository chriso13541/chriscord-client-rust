//! Files on their way: the tiles above the message box, and the outbox:
//! messages waiting for theirs.
//!
//! A file starts uploading as soon as it's added. Send doesn't wait: the
//! message moves to the bottom of the chat, where only you see it, and is
//! posted once its files are up. It's kept on this computer until then
//! (outbox.rs), so changing servers or closing the app doesn't lose it.

use super::*;
use crate::files::Source;
use crate::outbox::{self, Entry, Is, Outbox, Piece};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub enum Up { Queued, Converting(u8), Sending(u8), Done(Json), Failed(&'static str) }

pub struct File { id: u64, pub name: String, src: Source, pic: Option<Image>, shape: (i64, i64), state: Up, spoiler: bool, stop: Arc<AtomicBool>,
    /// What it was when it was picked, why it isn't up, and whether it's since been changed.
    piece: Piece, err: String, changed: bool }

impl File {
    pub fn id(&self) -> u64 { self.id }
    fn new(id: u64, name: String, src: Source, piece: Piece) -> File { File { id, name, src, pic: None, shape: (0, 0), state: Up::Queued, spoiler: piece.spoiler, stop: Arc::default(), piece, err: String::new(), changed: false } }
    fn done(&self) -> bool { matches!(self.state, Up::Done(_)) }
    fn failed(&self) -> bool { matches!(self.state, Up::Failed(_)) }
}
impl Drop for File { fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); } } // taken out: stop sending it

/// A message you've sent that isn't posted yet. `kept`: it's on disk;
/// `why`: it isn't going to be, as things are; `again`: it's tried once more
/// by itself when the connection's back.
pub struct Waiting { pub tag: u64, id: String, domain: String, pub board: String, content: String, typed: String, reply: Option<(String, String)>, files: Vec<File>, posting: bool, why: String, at: i64, kept: bool, again: bool }
impl Waiting {
    fn shown(&self) -> bool { self.kept || !self.why.is_empty() }
    fn entry(&self) -> Entry { Entry { id: self.id.clone(), board: self.board.clone(), content: self.content.clone(), typed: self.typed.clone(), reply: self.reply.clone().map(|r| r.0).unwrap_or_default(), at: self.at, files: self.files.iter().map(|f| Piece { name: f.name.clone(), spoiler: f.spoiler, ..f.piece.clone() }).collect() } }
}

impl App {
    pub fn add_files(&mut self, paths: Vec<PathBuf>) {
        for p in paths { let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("file".into()); self.add_file(name, Source::File(p)); }
    }

    pub fn add_file(&mut self, name: String, src: Source) {
        if self.screen != Screen::Chat || self.board.is_empty() { return self.toast("Open a channel to attach files"); }
        if self.dialog.is_some() { self.dialog = None; }
        self.next_id += 1;
        let id = self.next_id;
        self.preview(id, &name, &src);
        let mut piece = Piece { name: name.clone(), convert: self.client.b("videoConvert") && crate::files::mime_of(&name).starts_with("video/"), ..Default::default() };
        if let Source::File(p) = &src { (piece.size, piece.at) = outbox::about(p).unwrap_or_default(); piece.path = p.clone(); }
        let f = File::new(id, name, src, piece);
        self.start(&f);
        self.files_up.push(f);
        self.focus(Some(Box_::Compose));
    }
    /// A picture's look and shape, read apart from the window's thread.
    fn preview(&self, id: u64, name: &str, src: &Source) {
        if !crate::files::mime_of(name).starts_with("image/") || name.to_lowercase().ends_with(".svg") { return; }
        let (post, src) = (self.post.clone(), src.clone());
        std::thread::spawn(move || {
            let data = match &src { Source::Bytes(b) => Some(b.to_vec()), Source::File(p) => std::fs::metadata(p).ok().filter(|m| m.is_file() && m.len() < 64 << 20).and_then(|_| std::fs::read(p).ok()) };
            post(Note::Preview(id, data.and_then(|d| Image::still(&d, 480.0))));
        });
    }
    fn start(&self, f: &File) { self.send(Cmd::Upload { id: f.id, name: f.name.clone(), src: f.src.clone(), stop: f.stop.clone() }); }

    fn up(&mut self, id: u64) -> Option<&mut File> { self.files_up.iter_mut().chain(self.waiting.iter_mut().flat_map(|w| &mut w.files)).find(|f| f.id == id) }

    pub fn previewed(&mut self, id: u64, pic: Option<Image>) { if let (Some(f), Some(p)) = (self.up(id), pic) { f.shape = p.full; f.pic = Some(p); } }
    pub fn progress(&mut self, id: u64, p: u8) { if let Some(f) = self.up(id) { f.state = Up::Sending(p); } }
    pub fn converting(&mut self, id: u64, p: u8) { if let Some(f) = self.up(id) { f.state = Up::Converting(p); } }
    pub fn uploaded(&mut self, id: u64, m: Json) { if let Some(f) = self.up(id) { f.state = Up::Done(m); } self.post_ready(); }
    pub fn upload_failed(&mut self, id: u64, short: &'static str, why: String) {
        let Some(f) = self.up(id) else { return };
        (f.state, f.err) = (Up::Failed(short), why.clone());
        if self.waiting.iter().any(|w| w.files.iter().any(|f| f.id == id)) { self.post_ready(); } else { self.toast(why); }
    }
    pub fn retry(&mut self, id: u64) { if let Some(f) = self.up(id) { (f.state, f.err) = (Up::Queued, String::new()); let (n, s, stop) = (f.name.clone(), f.src.clone(), f.stop.clone()); self.send(Cmd::Upload { id, name: n, src: s, stop }); } }
    pub fn spoil(&mut self, id: u64) { if let Some(f) = self.up(id) { f.spoiler = !f.spoiler; } }

    /// Sends what's in the box, files and all.
    pub fn send_box(&mut self) {
        let typed = self.field(Box_::Compose).text.trim().to_string();
        if self.board.is_empty() || (typed.is_empty() && self.files_up.is_empty()) { return; }
        if self.offline { return self.toast("Not connected — your message is still in the box, so try again in a moment"); }
        if self.files_up.iter().any(|f| matches!(f.state, Up::Failed("Too large"))) { return self.toast("Take out the file that's too large first"); }
        self.field(Box_::Compose).take();
        if self.typed.take().is_some() { self.send(Cmd::Typing(false)); }
        if let Some(c) = self.chans.get_mut(&self.board) { c.scroll = 0.0; }
        self.sent_before(&typed);
        self.next_id += 1;
        let mut files = std::mem::take(&mut self.files_up);
        let kept = files.iter().any(|f| !f.done());
        let o = Outbox::of(&self.domain, &self.me);
        if kept {
            // What was pasted is nowhere but here: a copy's kept with the message.
            for f in &mut files { if let (Source::Bytes(b), true) = (&f.src, f.piece.path.as_os_str().is_empty()) { if let Some(p) = o.stash(&f.name, b) { (f.piece.size, f.piece.at) = outbox::about(&p).unwrap_or_default(); (f.piece.path, f.piece.stashed) = (p, true); } } }
        }
        let content = self.tokens(&typed);
        let w = Waiting { tag: self.next_id, id: outbox::new_id(), domain: self.domain.clone(), board: self.board.clone(), content, typed, reply: self.reply.take(), files, posting: false, why: String::new(), at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() as i64), kept, again: false };
        // (One that couldn't be copied has nothing to be sent again from.)
        if kept && w.files.iter().all(|f| !f.piece.path.as_os_str().is_empty()) { if let Err(e) = o.save(&w.entry()) { eprintln!("outbox: couldn't keep it: {e}"); } }
        let again: Vec<u64> = w.files.iter().filter(|f| f.failed()).map(|f| f.id).collect();
        self.waiting.push(w);
        for id in again { self.retry(id); }
        self.post_ready();
    }

    /// Posts what's ready, and says what isn't going to be.
    pub fn post_ready(&mut self) {
        let (mut out, mut said) = (vec![], vec![]);
        for w in &mut self.waiting {
            if w.posting || w.files.iter().any(|f| !f.done() && !f.failed()) { continue; }
            let bad: Vec<&File> = w.files.iter().filter(|f| f.failed()).collect();
            if !bad.is_empty() {
                if !w.why.is_empty() { continue; } // (said already)
                w.again = true;
                said.push((w.domain.clone(), w.board.clone()));
                w.why = if let [f] = bad[..] { if f.err.contains(&f.name) { f.err.clone() } else { format!("{}: {}", f.name, if f.err.is_empty() { "didn’t upload" } else { &f.err }) } } else { format!("{} files didn’t upload", bad.len()) };
                continue;
            }
            if w.domain != self.domain || self.offline { continue; } // (once it's connected there again)
            w.posting = true;
            w.why.clear();
            let files = w.files.iter().filter_map(|f| if let Up::Done(m) = &f.state { Some((m, f)) } else { None }).map(|(m, f)| {
                let mut m = m.clone();
                if f.spoiler { m.set("s", true); }
                if f.shape.0 > 0 { m.set("w", f.shape.0).set("h", f.shape.1); } // so it keeps its space before it's loaded
                m
            }).collect();
            out.push(Cmd::Send { tag: w.tag, board: w.board.clone(), text: w.content.clone(), reply: w.reply.clone().map(|r| r.0).unwrap_or_default(), files });
        }
        for c in out { self.send(c); }
        for (d, b) in said { if d == self.domain && b != self.board { let n = self.name_of_board(&b); self.toast(format!("A message with files couldn’t be sent — open {} to retry it", if n.is_empty() { "its channel".into() } else { format!("#{n}") })); } }
        self.dirty = true;
    }

    /// Posted, or you don't want it sent: forgotten, here and on disk.
    pub fn sent(&mut self, tag: u64) {
        let Some(i) = self.waiting.iter().position(|w| w.tag == tag) else { return };
        let w = self.waiting.remove(i);
        let o = Outbox::of(&w.domain, &self.me);
        if w.kept { o.remove(&w.id); }
        for f in w.files.iter().filter(|f| f.piece.stashed) { o.unstash(&f.piece.path); }
    }
    /// Not posted: back in the box if that's free, or at the bottom of the chat.
    pub fn not_sent(&mut self, tag: u64, why: String) {
        let Some(i) = self.waiting.iter().position(|w| w.tag == tag) else { return };
        let free = self.boxes[&Box_::Compose].text.is_empty() && self.files_up.is_empty() && self.waiting[i].board == self.board && !self.waiting[i].kept;
        if free {
            self.toast(why);
            let mut w = self.waiting.remove(i);
            self.field(Box_::Compose).set(&w.typed);
            (self.files_up, self.reply) = (std::mem::take(&mut w.files), w.reply.take());
            return;
        }
        let (o, w) = (Outbox::of(&self.waiting[i].domain, &self.me), &mut self.waiting[i]);
        (w.posting, w.why, w.again) = (false, format!("Couldn’t send: {why}"), true);
        if !w.kept { w.kept = true; if w.files.iter().all(|f| !f.piece.path.as_os_str().is_empty()) { let _ = o.save(&w.entry()); } }
    }
    pub fn retry_waiting(&mut self, tag: u64) {
        let here = self.domain.clone();
        let Some(w) = self.waiting.iter_mut().find(|w| w.tag == tag && w.domain == here) else { return };
        w.why.clear();
        let mut again = vec![];
        for f in w.files.iter_mut().filter(|f| f.failed()) {
            // Still where it was? (After a restart there's only that to go by.)
            match if let Source::Bytes(_) = f.src { Is::Same } else { outbox::look(&f.piece) } {
                Is::Missing => { f.state = Up::Failed("Not found"); f.err = format!("It’s no longer at {}", f.piece.path.display()); }
                i => { f.changed = matches!(i, Is::Changed); again.push(f.id); }
            }
        }
        for id in again { self.retry(id); }
        self.post_ready();
    }
    /// Connected: what was waiting for that goes, and what wasn't sent the
    /// last time the app was open is shown again.
    pub fn outbox_back(&mut self) {
        let o = Outbox::of(&self.domain, &self.me);
        for e in o.list() {
            if self.waiting.iter().any(|w| w.id == e.id) { continue; }
            let mut files = vec![];
            for p in &e.files {
                self.next_id += 1;
                let mut f = File::new(self.next_id, p.name.clone(), Source::File(p.path.clone()), p.clone());
                f.state = Up::Failed("Not uploaded");
                self.preview(f.id, &f.name, &f.src);
                files.push(f);
            }
            self.next_id += 1;
            let who = self.chans.values().flat_map(|c| &c.msgs).find(|m| m.id == e.reply).map(|m| m.user.clone()).unwrap_or_default();
            self.waiting.push(Waiting { tag: self.next_id, id: e.id, domain: self.domain.clone(), board: e.board, content: e.content, typed: e.typed, reply: (!e.reply.is_empty()).then_some((e.reply, who)), files, posting: false, why: "The app closed before it finished".into(), at: e.at, kept: true, again: false });
        }
        let again: Vec<u64> = self.waiting.iter_mut().filter(|w| w.domain == self.domain && w.again && !w.why.is_empty()).map(|w| { w.again = false; w.tag }).collect();
        for t in again { self.retry_waiting(t); }
        self.post_ready();
    }
    /// Sends the rest of a message without this file.
    pub fn skip_file(&mut self, id: u64) {
        let Some(w) = self.waiting.iter_mut().find(|w| w.files.iter().any(|f| f.id == id)) else { return };
        let o = Outbox::of(&w.domain, &self.me);
        for f in w.files.iter().filter(|f| f.id == id && f.piece.stashed) { o.unstash(&f.piece.path); }
        w.files.retain(|f| f.id != id);
        let (tag, empty) = (w.tag, w.files.is_empty() && w.content.is_empty());
        if empty { return self.sent(tag); }
        let _ = o.save(&w.entry());
        self.retry_waiting(tag);
    }

    // ── On screen ────────────────────────────────────────────────────────────

    /// The messages waiting in this channel, the last thing in the chat;
    /// gives their height.
    pub fn paint_outbox(&mut self, x: f64, y: f64, w: f64, on: bool) -> f64 {
        if !self.waiting.iter().any(|w| w.shown() && w.board == self.board && w.domain == self.domain) { return 0.0; }
        let all = std::mem::take(&mut self.waiting);
        let mut cy = y + 6.0;
        let (board, domain) = (self.board.clone(), self.domain.clone());
        for q in all.iter().filter(|q| q.shown() && q.board == board && q.domain == domain) {
            let bad = !q.why.is_empty();
            let text = if q.typed.is_empty() { &q.content } else { &q.typed };
            let l = self.g.layout(text, st(14.08, 400).wrap(w - 22.0, 21.1), &chat::emoji_marks(text, 14.08));
            let th = if text.is_empty() { 0.0 } else { l.h.min(21.1 * 6.0) + 6.0 };
            // The files in as many columns as fit.
            let per = ((w - 22.0 + 8.0) / 268.0).floor().max(1.0) as usize;
            let rows = q.files.len().div_ceil(per);
            let why = self.g.layout(&q.why, st(12.8, 400).wrap((w - 290.0).max(80.0), 18.0), &[]);
            let head = if bad { why.h.max(26.0) } else { 26.0 };
            let h = 8.0 + head + th + if rows > 0 { rows as f64 * 54.0 } else { 0.0 } + 8.0;
            if on {
                let b = r(x, cy, w, h);
                self.g.round(b, 8.0, fade(bg3(), 0.55));
                if bad { self.g.border(b, 8.0, 1.0, RED); } else { self.g.dashed(b, 8.0, 1.0, line()); }
                let hy = cy + 8.0 + 13.0;
                let idle = !bad && !q.posting && q.files.iter().all(|f| f.done());
                let (ic, t) = if bad { ("error", "Not sent") } else if idle { ("schedule", "Waiting to send") } else if q.posting { ("progress_activity", "Sending…") } else { ("progress_activity", "Sending when your files are up…") };
                self.g.icon(ic, x + 11.0, hy - 7.5, 15.0, if bad { RED } else { muted() });
                let tw = self.g.textc(t, x + 32.0, hy, st(12.8, 600), ink());
                if bad { self.g.draw(&why, x + 38.0 + tw, cy + 8.0 + if why.h > 26.0 { 4.0 } else { 13.0 - why.h / 2.0 }, RED); } else if idle { self.g.textc("Will send once you’re connected to this server again", x + 38.0 + tw, hy, st(12.8, 400).max(w - tw - 130.0), muted()); }
                let busy = !bad && !idle;
                let d = r(x + w - 11.0 - 62.0, cy + 8.0, 62.0, 25.0);
                self.outline(if busy { "Cancel" } else { "Delete" }, "", d, false, Act::DropWaiting(q.tag), if busy { "Stop and don’t send it" } else { "Delete it — it won’t be sent" });
                if bad { self.outline("Retry", "refresh", r(d.x - 6.0 - 72.0, d.y, 72.0, 25.0), true, Act::RetryWaiting(q.tag), ""); }
                let mut y = cy + 8.0 + head;
                if th > 0.0 { self.g.push(r(x, y, w, th)); self.g.draw(&l, x + 11.0, y + 6.0, fade(ink(), 0.85)); self.g.pop(); y += th; }
                for (i, f) in q.files.iter().enumerate() {
                    let fw = ((w - 22.0 + 8.0) / per as f64 - 8.0).min(340.0);
                    let b = r(x + 11.0 + (i % per) as f64 * (fw + 8.0), y + 8.0 + (i / per) as f64 * 54.0, fw, 46.0);
                    self.g.round(b, 6.0, bg2());
                    self.g.border(b, 6.0, 1.0, if f.failed() { RED } else { line() });
                    let p = r(b.x + 6.0, b.y + 6.0, 34.0, 34.0);
                    self.g.round(p, 4.0, bg0());
                    match &f.pic { Some(i) => { let k = (34.0 / i.w).max(34.0 / i.h); self.g.push(p); self.g.image(i, r(p.mid().0 - i.w * k / 2.0, p.mid().1 - i.h * k / 2.0, i.w * k, i.h * k), 0.0, if f.spoiler { 0.15 } else { 1.0 }); self.g.pop(); } None => self.g.icon(file_icon(&f.name), p.x + 7.0, p.y + 7.0, 20.0, muted()) }
                    let skip = bad && f.failed() && (q.files.len() > 1 || !q.content.is_empty());
                    let room = fw - 56.0 - if skip { 26.0 } else { 0.0 };
                    let tag = [(f.spoiler, "Spoiler"), (f.changed, "Changed")].iter().filter(|t| t.0).map(|t| t.1).collect::<Vec<_>>().join(" · ");
                    let tl = self.g.layout(&tag, st(10.6, 600), &[]);
                    let n = self.g.text(&f.name, b.x + 48.0, b.y + 6.0, st(12.5, 600).max(room - if tag.is_empty() { 0.0 } else { tl.w + 8.0 }), ink());
                    self.g.draw(&tl, b.x + 56.0 + n, b.y + 7.5, muted());
                    let (t, pct) = match &f.state { Up::Queued => ("Waiting for the files before it".to_string(), 0), Up::Converting(p) => (format!("Converting {p}%"), *p), Up::Sending(p) => (format!("Uploading {p}%"), *p), Up::Done(_) => ("Uploaded".into(), 100), Up::Failed(s) => (if f.err.is_empty() { s.to_string() } else { f.err.clone() }, 0) };
                    self.g.text(&t, b.x + 48.0, b.y + 23.0, st(11.2, 400).max(room), if f.failed() { RED } else { muted() });
                    if !f.failed() { let t = r(b.x + 48.0, b.bottom() - 6.0, fw - 56.0, 3.0); self.g.round(t, 1.5, bg0()); self.g.round(r(t.x, t.y, t.w * pct as f64 / 100.0, 3.0), 1.5, if f.done() { GREEN } else { accent() }); }
                    if skip { self.small("close", r(b.right() - 28.0, b.y + 11.0, 24.0, 24.0), 16.0, Act::Do("ob-skip", f.id.to_string()), "Send the message without this file"); }
                }
            }
            cy += h + 8.0;
        }
        self.waiting = all;
        cy + 2.0 - y
    }
    fn outline(&mut self, t: &str, icon: &str, b: Rect, lit: bool, act: Act, tip: &'static str) {
        let hot = self.hot(b);
        self.g.round(b, 5.0, if lit { if hot { lighten(accent()) } else { accent() } } else { bg2() });
        if !lit { self.g.border(b, 5.0, 1.0, if hot { muted() } else { line() }); }
        let l = self.g.layout(t, st(12.5, 400), &[]);
        let iw = if icon.is_empty() { 0.0 } else { 18.0 };
        let x = b.mid().0 - (l.w + iw) / 2.0;
        if iw > 0.0 { self.g.icon(icon, x, b.mid().1 - 7.0, 14.0, if lit { WHITE } else { ink() }); }
        self.g.draw(&l, x + iw, b.mid().1 - l.h / 2.0, if lit { WHITE } else { ink() });
        self.hit(b, act, Cursor::Hand, tip);
    }
    fn small(&mut self, icon: &str, b: Rect, size: f64, act: Act, tip: &'static str) {
        let hot = self.hot(b);
        if hot { self.g.round(b, 4.0, bg3()); }
        self.g.icon(icon, b.mid().0 - size / 2.0, b.mid().1 - size / 2.0, size, if hot { ink() } else { muted() });
        self.hit(b, act, Cursor::Hand, tip);
    }

    pub fn tiles_height(&self, w: f64) -> f64 {
        if self.files_up.is_empty() { return 0.0; }
        let per = ((w - 32.0 + 14.0) / 174.0).floor().max(1.0) as usize;
        28.0 + self.files_up.len().div_ceil(per).min(2) as f64 * 173.0 - 14.0
    }

    pub fn paint_tiles(&mut self, a: Rect) {
        self.g.corners(a, [8.0, 8.0, 0.0, 0.0], line());
        self.g.corners(r(a.x + 1.0, a.y + 1.0, a.w - 2.0, a.h - 1.0), [7.0, 7.0, 0.0, 0.0], bg2());
        let per = ((a.w - 32.0 + 14.0) / 174.0).floor().max(1.0) as usize;
        let files = std::mem::take(&mut self.files_up);
        for (i, f) in files.iter().enumerate() {
            if i == per * 2 { break; }
            let t = r(a.x + 16.0 + (i % per) as f64 * 174.0, a.y + 16.0 + (i / per) as f64 * 173.0, 160.0, 159.0);
            self.g.round(t, 8.0, bg3());
            self.g.border(t, 8.0, 1.0, line());
            let p = r(t.x + 9.0, t.y + 9.0, 142.0, 120.0);
            self.g.round(p, 4.0, bg1());
            let wait = !matches!(f.state, Up::Done(_));
            match &f.pic {
                Some(i) => { let k = (p.w / i.w).min(p.h / i.h); let (w, h) = (i.w * k, i.h * k); self.g.image(i, r(p.mid().0 - w / 2.0, p.mid().1 - h / 2.0, w, h), 4.0, if f.spoiler { 0.12 } else if wait { 0.5 } else { 1.0 }); }
                None => self.g.icon(file_icon(&f.name), p.mid().0 - 32.0, p.mid().1 - 32.0, 64.0, fade(accent(), if wait || f.spoiler { 0.5 } else { 1.0 })),
            }
            if f.spoiler { let l = self.g.layout("SPOILER", st(10.4, 600), &[]); let s = r(p.mid().0 - l.w / 2.0 - 8.0, p.mid().1 - 11.0, l.w + 16.0, 22.0); self.g.round(s, 11.0, 0x0000008c); self.g.centre("SPOILER", s, st(10.4, 600), strong()); }
            let more = files.len() - i;
            let (s, bad) = match &f.state { Up::Queued => ("Waiting".to_string(), false), Up::Converting(p) => (format!("Converting {p}%"), false), Up::Sending(p) => (format!("Uploading {p}%"), false), Up::Failed(w) => (if *w == "Upload failed" { "Failed — try again".into() } else { w.to_string() }, true), Up::Done(_) => (String::new(), false) };
            if bad { self.g.border(p.grow(1.0), 5.0, 2.0, RED); }
            if !s.is_empty() { let l = self.g.layout(&s, st(11.2, 400), &[]); self.g.round(r(p.x + 6.0, p.y + 6.0, l.w + 12.0, 19.0), 4.0, 0x000000a6); self.g.draw(&l, p.x + 12.0, p.y + 15.5 - l.h / 2.0, if bad { rgb(0xff9b9b) } else { strong() }); }
            if bad && s != "Too large" { self.hit(p, Act::RetryFile(f.id), Cursor::Hand, "Upload it again"); }
            let last = i + 1 == per * 2 && more > 1;
            self.g.textc(&if last { format!("…and {} more", more - 1) } else { f.name.clone() }, t.x + 9.0, t.bottom() - 15.0, st(12.0, 400).max(142.0), ink());
            for (n, ic, act, tip) in [(0.0, "close", Act::DropFile(f.id), "Take it out"), (1.0, "visibility_off", Act::Spoil(f.id), "Mark as a spoiler")] {
                let (cx, cy) = (t.right() - 4.0 - 30.0 * n, t.y + 4.0);
                let (b, lit) = (r(cx - 12.0, cy - 12.0, 24.0, 24.0), n == 1.0 && f.spoiler);
                self.g.circle(cx, cy, 12.0, if lit { accent() } else { line() });
                self.g.circle(cx, cy, 11.0, if lit { accent() } else { bg2() });
                let c = if lit { strong() } else if !self.hot(b) { muted() } else if n == 0.0 { RED } else { ink() };
                self.g.icon(ic, cx - 7.0, cy - 7.0, 14.0, c);
                self.hit(b, act, Cursor::Hand, tip);
            }
        }
        self.files_up = files;
    }

    pub fn paint_drop(&mut self, a: Rect) {
        self.g.round(a, 8.0, fade(accent(), 0.12));
        self.g.dashed(a, 8.0, 3.0, accent());
        let l = self.g.layout("Drop files to attach", st(22.4, 700), &[]);
        let x = a.mid().0 - (l.w + 36.0) / 2.0;
        self.g.icon("download", x, a.mid().1 - 14.0, 28.0, accent());
        self.g.draw(&l, x + 36.0, a.mid().1 - l.h / 2.0, accent());
    }
}

/// The icon that says best what a file is.
pub fn file_icon(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "picture_as_pdf", "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" => "folder_zip", "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif" | "svg" => "image",
        "mp4" | "webm" | "mov" | "m4v" | "ogv" | "mkv" | "avi" | "wmv" | "flv" => "video_file", "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" => "audio_file",
        "js" | "ts" | "go" | "rs" | "c" | "h" | "cpp" | "hpp" | "py" | "java" | "sh" | "json" | "html" | "css" | "toml" | "yaml" | "yml" | "xml" | "sql" | "lua" => "code",
        "txt" | "md" | "log" | "csv" | "doc" | "docx" | "odt" | "rtf" => "description",
        _ => "draft",
    }
}

/// What a pasted picture is called, as the Go client names them.
pub fn pasted_name(mime: &str) -> String {
    let t = util::now();
    let l = util::local(t);
    format!("pasted-image-{:04}{:02}{:02}-{:02}{:02}{:02}.{}", l.y, l.mon + 1, l.d, l.h, l.min, t.rem_euclid(60), mime.split('/').nth(1).unwrap_or("png").replace("jpeg", "jpg"))
}
