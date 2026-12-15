//! Files on their way: the tiles above the message box, and messages
//! waiting for theirs.
//!
//! A file starts uploading as soon as it's added. Send doesn't wait: the
//! message moves to the waiting list and is posted once its files are up.

use super::*;
use crate::files::Source;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub enum Up { Queued, Converting(u8), Sending(u8), Done(Json), Failed(&'static str) }

pub struct File { id: u64, pub name: String, src: Source, pic: Option<Image>, shape: (i64, i64), state: Up, spoiler: bool, stop: Arc<AtomicBool> }

impl File { pub fn id(&self) -> u64 { self.id } }
impl Drop for File { fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); } } // taken out: stop sending it

/// A message you've sent that isn't posted yet.
pub struct Waiting { pub tag: u64, pub board: String, typed: String, reply: Option<(String, String)>, files: Vec<File>, posting: bool, why: String }

impl App {
    pub fn add_files(&mut self, paths: Vec<PathBuf>) {
        for p in paths { let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("file".into()); self.add_file(name, Source::File(p)); }
    }

    pub fn add_file(&mut self, name: String, src: Source) {
        if self.screen != Screen::Chat || self.board.is_empty() { return self.toast("Open a channel to attach files"); }
        if self.dialog.is_some() { self.dialog = None; }
        self.next_id += 1;
        let id = self.next_id;
        if crate::files::mime_of(&name).starts_with("image/") && !name.to_lowercase().ends_with(".svg") {
            // Its picture and shape, read apart from the window's thread.
            let (post, src) = (self.post.clone(), src.clone());
            std::thread::spawn(move || {
                let data = match &src { Source::Bytes(b) => Some(b.to_vec()), Source::File(p) => std::fs::metadata(p).ok().filter(|m| m.is_file() && m.len() < 64 << 20).and_then(|_| std::fs::read(p).ok()) };
                post(Note::Preview(id, data.and_then(|d| Image::decode(&d, 480.0))));
            });
        }
        let f = File { id, name, src, pic: None, shape: (0, 0), state: Up::Queued, spoiler: false, stop: Arc::default() };
        self.start(&f);
        self.files_up.push(f);
        self.focus(Some(Box_::Compose));
    }
    fn start(&self, f: &File) { self.send(Cmd::Upload { id: f.id, name: f.name.clone(), src: f.src.clone(), stop: f.stop.clone() }); }

    fn up(&mut self, id: u64) -> Option<&mut File> { self.files_up.iter_mut().chain(self.waiting.iter_mut().flat_map(|w| &mut w.files)).find(|f| f.id == id) }

    pub fn previewed(&mut self, id: u64, pic: Option<Image>) { if let (Some(f), Some(p)) = (self.up(id), pic) { f.shape = p.full; f.pic = Some(p); } }
    pub fn progress(&mut self, id: u64, p: u8) { if let Some(f) = self.up(id) { f.state = Up::Sending(p); } }
    pub fn converting(&mut self, id: u64, p: u8) { if let Some(f) = self.up(id) { f.state = Up::Converting(p); } }
    pub fn uploaded(&mut self, id: u64, m: Json) { if let Some(f) = self.up(id) { f.state = Up::Done(m); } self.post_ready(); }
    pub fn upload_failed(&mut self, id: u64, short: &'static str, why: String) {
        let Some(f) = self.up(id) else { return };
        f.state = Up::Failed(short);
        match self.waiting.iter_mut().find(|w| w.files.iter().any(|f| f.id == id)) { Some(w) => w.why = why, None => self.toast(why) }
    }
    pub fn retry(&mut self, id: u64) { if let Some(f) = self.up(id) { f.state = Up::Queued; let (n, s, stop) = (f.name.clone(), f.src.clone(), f.stop.clone()); self.send(Cmd::Upload { id, name: n, src: s, stop }); } }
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
        self.next_id += 1;
        let files = std::mem::take(&mut self.files_up);
        let why = if files.iter().any(|f| matches!(f.state, Up::Failed(_))) { "A file didn't upload".into() } else { String::new() };
        self.waiting.push(Waiting { tag: self.next_id, board: self.board.clone(), typed, reply: self.reply.take(), files, posting: false, why });
        self.post_ready();
    }

    fn post_ready(&mut self) {
        let mut out = vec![];
        for w in &mut self.waiting {
            if w.posting || !w.files.iter().all(|f| matches!(f.state, Up::Done(_))) { continue; }
            w.posting = true;
            w.why.clear();
            let files = w.files.iter().filter_map(|f| if let Up::Done(m) = &f.state { Some((m, f)) } else { None }).map(|(m, f)| {
                let mut m = m.clone();
                if f.spoiler { m.set("s", true); }
                if f.shape.0 > 0 { m.set("w", f.shape.0).set("h", f.shape.1); } // so it keeps its space before it's loaded
                m
            }).collect();
            out.push((w.tag, w.board.clone(), w.typed.clone(), w.reply.clone().map(|r| r.0).unwrap_or_default(), files));
        }
        for (tag, board, typed, reply, files) in out { let text = self.tokens(&typed); self.send(Cmd::Send { tag, board, text, reply, files }); }
    }

    pub fn sent(&mut self, tag: u64) { self.waiting.retain(|w| w.tag != tag); }
    /// Not posted: back in the box if that's free, so nothing is lost.
    pub fn not_sent(&mut self, tag: u64, why: String) {
        let Some(i) = self.waiting.iter().position(|w| w.tag == tag) else { return };
        let free = self.boxes[&Box_::Compose].text.is_empty() && self.files_up.is_empty() && self.waiting[i].board == self.board;
        self.toast(why.clone());
        if !free { (self.waiting[i].why, self.waiting[i].posting) = (why, false); return; }
        let w = self.waiting.remove(i);
        self.field(Box_::Compose).set(&w.typed);
        (self.files_up, self.reply) = (w.files, w.reply);
    }
    pub fn retry_waiting(&mut self, tag: u64) {
        let Some(w) = self.waiting.iter_mut().find(|w| w.tag == tag) else { return };
        w.why.clear();
        let again: Vec<u64> = w.files.iter().filter(|f| matches!(f.state, Up::Failed(_))).map(|f| f.id).collect();
        for id in again { self.retry(id); }
        self.post_ready();
    }

    // ── On screen ────────────────────────────────────────────────────────────

    /// The messages waiting on files in this channel, above the message box;
    /// gives the room they take.
    pub fn paint_waiting(&mut self, x: f64, bottom: f64, w: f64) -> f64 {
        let mut rows = vec![];
        for q in self.waiting.iter().filter(|q| q.board == self.board && (!q.files.is_empty() || !q.why.is_empty())) {
            let pct = |f: &File| match f.state { Up::Done(_) => 100, Up::Sending(p) => p as usize, _ => 0 };
            let all = q.files.iter().map(pct).sum::<usize>() / q.files.len().max(1);
            let what = match q.files.as_slice() { [] => String::new(), [f] => f.name.clone(), f => format!("{} files", f.len()) };
            let what = match (q.typed.lines().next().unwrap_or(""), what) { ("", f) => f, (t, f) if f.is_empty() => t.into(), (t, f) => format!("{t}  ·  {f}") };
            rows.push((q.tag, what, all, q.why.clone()));
        }
        let mut y = bottom;
        for (tag, what, pct, why) in rows.into_iter().rev() {
            let b = r(x, y - 40.0, w, 34.0);
            let bad = !why.is_empty();
            self.g.round(b, 8.0, bg2());
            self.g.border(b, 8.0, 1.0, if bad { RED } else { line() });
            if !bad { self.g.round(r(b.x + 1.0, b.bottom() - 3.0, (b.w - 2.0) * pct as f64 / 100.0, 2.0), 1.0, accent()); }
            self.g.icon(if bad { "error" } else { "arrow_forward" }, b.x + 10.0, b.y + 9.0, 16.0, if bad { RED } else { muted() });
            let t = if bad { format!("Not sent: {why}") } else { format!("Sending — {pct}%") };
            let l = self.g.layout(&t, st(12.5, 600).max(w * 0.5), &[]);
            self.g.draw(&l, b.x + 34.0, b.mid().1 - l.h / 2.0, if bad { RED } else { ink() });
            self.g.textc(&what, b.x + 46.0 + l.w, b.mid().1, st(12.5, 400).max(w - l.w - 150.0), muted());
            self.small("close", r(b.right() - 32.0, b.y + 5.0, 24.0, 24.0), 16.0, Act::DropWaiting(tag), "Don't send it");
            if bad { self.small("refresh", r(b.right() - 60.0, b.y + 5.0, 24.0, 24.0), 16.0, Act::RetryWaiting(tag), "Try again"); }
            y -= 40.0;
        }
        bottom - y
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
