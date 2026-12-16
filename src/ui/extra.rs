//! What the newer parts of the window keep, and small things they share:
//! moving pictures, gliding, pictures by name, what a message shows.

use super::*;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
pub struct Extra {
    // The first screen.
    pub gate: signin::Gate, pub keep: bool, pub waiting: Option<String>, pub stop: Arc<AtomicBool>, pub import: Option<std::path::PathBuf>,
    // The message box's suggestions, and plugins.
    pub conn: conn::Conn, pub stage: stage::Stage, pub cam: camera::Camera, pub share: share::Share, pub play: player::Player, /** Messages whose reactions are all shown. */ pub all_reactions: HashSet<String>,
    pub sug: suggest::Suggest, pub plugins: Vec<Json>, pub panels_at: HashMap<String, (String, Instant)>, pub plugin_at: f64, pub pop_scroll: f64, pub plugin_box: String,
    pub said: Option<plugins::Said>, pub asked: Option<(String, bool, Instant)>,
    pub notices: HashMap<String, Vec<Notice>>,
    /// Pictures that aren't someone's or a file's: plugins', servers', linked.
    pub icons: HashMap<String, Pic>,
    pub res: results::Results,
    /// Servers from when every account here shared a list, and the ones that aren't this one's.
    /// People's pictures for their tiles in a call; and who's left this server, once it's said.
    pub large: HashMap<String, Pic>, pub gone: Option<Result<Json, String>>,
    pub old: Vec<crate::account::Server>, pub old_off: std::collections::HashSet<String>,
    /// The status being written: its emoji, when it ends.
    pub custom: (String, &'static str),
    pub loads: Vec<popups::Loading>, pub loads_at: f64, pub seen_loads: bool,
    pub view: popups::View,
    pub stickers: Vec<Emoji>, pub sticker_pics: HashMap<String, Pic>,
    /// Spoilers you've looked behind.
    pub shown: HashSet<String>,
    /// What's known of people's keys.
    pub who: HashMap<String, Json>,
    pub list: list::Chosen,
    /// The channel you were last in, by server.
    pub last: HashMap<String, String>,
    pub card_scroll: f64, pub nicking: bool,
    /// When each animation started, and when the next frame is due.
    pub playing: HashMap<String, Instant>, pub frame_at: Option<Instant>,
    /// How far is left to scroll, and when it last moved.
    pub glide: (f64, Option<Instant>),
    /// Text picked out in a message: its id, from, to; and whether the mouse is still down.
    pub picked: Option<(String, usize, usize)>, pub picking: bool,
    pub said_custom: Json,
    pub back: Option<Back>,
    /// How wide the server rail is just now.
    pub rail: f64,
    /// What the server says about itself, and servers' banners: when each
    /// was set, and the picture.
    pub info: Json, pub banners: HashMap<String, (i64, Image)>,
    /// The title bar was pressed: when and where, and whether it still is.
    pub title: Option<(Instant, (f64, f64))>, pub titled: bool,
    pub motion: motion::Motion,
    /// Whose pictures are animated; and those playing, when last shown.
    pub lively: HashSet<String>, pub faces: HashMap<String, (Pic, Instant)>,
    pub unpacker: Option<std::sync::mpsc::Sender<(motion::Slot, Vec<u8>, Rect, f64)>>,
    /// The message box.
    pub box_rect: Rect,
}

/// What a click on a stretch of a message's text does.
pub type Spots = Vec<(std::ops::Range<usize>, Act)>;
/// A message's text as it's shown: @names as they're known here, links to
/// messages as where they go, the server's own emoji as gaps.
#[derive(Default)]
pub struct Shown { pub text: String, pub gaps: Vec<(usize, String)>, pub spots: Spots, pub marks: Marks, pub first_link: Option<String> }

/// The window with only its background picture on it, and then with the
/// panels' tints over that too, once those stay put: each drawn once, for
/// this picture, size and shade, and copied for every frame.
pub struct Back { pub key: (u64, i32, i32, u64, Col), pub plain: Vec<u32>, pub tinted: Option<Vec<u32>>, /** The tints this frame, and the last one's. */ pub now: Vec<(Rect, Col)>, pub was: Vec<(Rect, Col)> }

impl App {
    /// Something see-through over the background, with nothing under it.
    pub fn tint(&mut self, a: Rect, c: Col) {
        let Some(b) = &mut self.x.back else { return self.g.rect(a, c) };
        b.now.push((a, c));
        if b.tinted.is_none() { self.g.rect(a, c); }
    }
    /// Puts the background in the window.
    pub fn back_on(&mut self, key: (u64, i32, i32, u64, Col), all: Rect) {
        if self.x.back.as_ref().is_none_or(|b| b.key != key) {
            let Some(i) = &self.backdrop else { return };
            self.g.image(i, all, 0.0, 1.0);
            i.forget(); // (this copy's all that's needed of it)
            self.g.rect(all, self.dim);
            self.g.blur_top(TITLE, 12.0);
            self.x.back = Some(Back { key, plain: self.g.copy(), tinted: None, now: vec![], was: vec![] });
            return;
        }
        let b = self.x.back.as_mut().unwrap();
        if b.tinted.is_none() && !b.now.is_empty() && b.now == b.was {
            self.g.paste(&b.plain);
            for (a, c) in &b.now { self.g.rect(*a, *c); }
            b.tinted = Some(self.g.copy());
        } else { self.g.paste(b.tinted.as_ref().unwrap_or(&b.plain)); }
        b.was = std::mem::take(&mut b.now);
    }
    /// Whether the tints were the ones already there; if not, this frame
    /// has to be drawn again without them.
    pub fn back_right(&mut self) -> bool {
        let Some(b) = &mut self.x.back else { return true };
        if b.tinted.is_none() || b.now == b.was { return true; }
        b.tinted = None;
        b.now.clear();
        false
    }

    // ── Moving pictures ──────────────────────────────────────────────────────

    /// Puts a picture on the right frame: five times round and then still
    /// (an open channel shouldn't keep the computer busy), and again while
    /// the mouse is on it.
    pub fn animate(&mut self, key: &str, i: &Image, hot: bool) {
        let Some(all) = i.length() else { return };
        let t = self.x.playing.entry(key.into()).or_insert_with(Instant::now);
        let mut ms = t.elapsed().as_millis() as u64;
        if ms >= all * 5 { if hot { *t = Instant::now(); ms = 0; } else { i.rewind(); return; } }
        if !self.active { return; } // not in front: it waits
        if let Some((next, behind)) = i.play(ms) { *t = (*t + Duration::from_millis(behind)).min(Instant::now()); self.tick_in(next.max(5)); }
    }
    /// Something on screen will look different in this many ms.
    pub fn tick_in(&mut self, ms: u64) { let at = Instant::now() + Duration::from_millis(ms); if self.x.frame_at.is_none_or(|f| f > at) { self.x.frame_at = Some(at); } }

    /// One of the window's other pictures, by name; `make` fetches it.
    pub fn picture(&mut self, key: &str, a: Rect, q: f64, make: impl FnOnce(&mut App) -> Option<Pic>) -> bool {
        if !self.x.icons.contains_key(key) { let p = make(self).unwrap_or_default(); self.x.icons.insert(key.into(), p); }
        if let Some(Pic::Got(i)) = self.x.icons.get(key) { self.g.image(i, a, q, 1.0); return true; }
        false
    }

    // ── Gliding ──────────────────────────────────────────────────────────────

    /// A notch of the wheel, spread over a few frames.
    pub fn glide(&mut self, d: f64) {
        let (left, at) = self.x.glide;
        self.x.glide = (if left * d < 0.0 { d } else { (left + d).clamp(-3000.0, 3000.0) }, Some(at.unwrap_or_else(|| Instant::now() - Duration::from_millis(16))));
        self.dirty = true;
    }
    pub fn gliding(&self) -> bool { self.x.glide.0 != 0.0 }
    pub fn stop_gliding(&mut self) { self.x.glide = (0.0, None); }
    /// How long until the screen's ready for another frame, in ms. Nothing's
    /// drawn before that: input can come many times faster (a touchpad's).
    pub fn frame_left(&self) -> i32 { self.x.motion.drawn.map_or(0, |t| (self.win.frame_ms() - 1 - t.elapsed().as_millis() as i32).max(0)) }
    /// Moves on by however long it's been. Called for each frame that's drawn.
    pub fn glide_on(&mut self) {
        let (left, Some(at)) = self.x.glide else { return };
        let dt = at.elapsed().as_secs_f64().min(0.1);
        // Most of what's left each moment, however often it's drawn: the
        // same feel at 30 frames a second as at 144.
        let step = left * (1.0 - (-dt / 0.055).exp());
        let (step, left) = if (left - step).abs() < 0.6 { (left, 0.0) } else { (step, left - step) };
        self.x.glide = (left, (left != 0.0).then(Instant::now));
        self.scroll(step);
    }

    // ── What a message says ──────────────────────────────────────────────────

    /// Everyone who can be mentioned.
    fn named(&self) -> impl Iterator<Item = &str> { self.people.list.iter().map(|p| p.user.as_str()).chain([self.me.as_str(), "everyone"]).filter(|n| !n.is_empty()) }

    /// Where someone here is mentioned in a text (the longest name that fits).
    pub fn mentioned(&self, t: &str) -> Vec<std::ops::Range<usize>> {
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        t.match_indices('@').filter(|(i, _)| !word(t[..*i].chars().next_back()) && !t[..*i].ends_with('@')).filter_map(|(i, _)| {
            self.named().filter(|n| { let e = i + 1 + n.len(); t.get(i + 1..e).is_some_and(|x| x.eq_ignore_ascii_case(n)) && !word(t[e..].chars().next()) }).map(|n| i..i + 1 + n.len()).max_by_key(|r| r.end)
        }).collect()
    }
    pub fn shown_text(&self, t: &str) -> Shown {
        let (raw, gaps) = self.with_gaps(t);
        let links = find_links(&raw);
        let mut s = Shown { first_link: links.first().map(|l| l.1.clone()), ..Default::default() };
        // What's put in place of what.
        let mut swap: Vec<(std::ops::Range<usize>, String, Act)> = vec![];
        let here = crate::net::normalise(&self.domain);
        for (at, u) in links {
            let to = u.strip_prefix(&here).and_then(|r| r.strip_prefix("/channels/")).and_then(|r| r.trim_end_matches('/').split_once('/')).and_then(|(b, _)| self.rooms.iter().flat_map(|r| &r.boards).find(|x| x.id == b));
            let words = to.map_or(raw[at.clone()].to_string(), |b| format!("#{} › message", b.name));
            swap.push((at, words, Act::Link(u)));
        }
        if raw.contains('@') {
            for r in self.mentioned(&raw) {
                if swap.iter().any(|s| s.0.contains(&r.start)) { continue; }
                let n = self.named().find(|n| n.eq_ignore_ascii_case(&raw[r.start + 1..r.end])).unwrap_or("").to_string();
                swap.push((r, format!("@{}", self.display(&n)), if n == "everyone" { Act::None } else { Act::Profile(n) }));
            }
            swap.sort_by_key(|s| s.0.start);
        }
        let mut at = 0;
        let mut gaps = gaps.into_iter().peekable();
        let mut plain = |s: &mut Shown, from: usize, to: usize| { while let Some(g) = gaps.next_if(|g| g.0 < to) { s.gaps.push((s.text.len() + g.0 - from, g.1)); } s.text += &raw[from..to]; };
        for (r, words, act) in swap {
            plain(&mut s, at, r.start);
            at = r.end;
            let from = s.text.len();
            let chip = words != raw[r];
            s.text += &words;
            let to = from..s.text.len();
            match act {
                Act::Link(_) if chip => s.marks.extend([(to.clone(), Mark::Color(accent())), (to.clone(), Mark::Back(fade(accent(), 0.15))), (to.clone(), Mark::Bold)]),
                Act::Link(_) => s.marks.push((to.clone(), Mark::Color(accent()))),
                _ => s.marks.extend([(to.clone(), Mark::Color(accent())), (to.clone(), Mark::Back(fade(accent(), 0.22))), (to.clone(), Mark::Bold)]),
            }
            if act != Act::None { s.spots.push((to, act)); }
        }
        // (An @name that isn't changed still needs its marks, above.)
        plain(&mut s, at, raw.len());
        s
    }

    /// A command someone typed for a plugin, coloured as it was in the box.
    pub fn command_marks(&self, t: &str) -> Marks {
        if !t.starts_with('/') { return vec![]; }
        match suggest::command(t, usize::MAX, &self.x.plugins) { Some(c) if c.named && !c.command.is_null() => suggest::paint_marks(&c.marks), _ => vec![] }
    }

    // ── Picking out text ─────────────────────────────────────────────────────

    /// The message text under a point: which message, and where in it.
    pub fn text_at(&self, p: (f64, f64)) -> Option<(String, usize)> { let x = self.links.iter().find(|x| !x.id.is_empty() && x.at.has(p))?; Some((x.id.clone(), x.l.index(p.0 - x.at.x, p.1 - x.at.y, &x.text).0)) }
    pub fn pick_to(&mut self, p: (f64, f64)) {
        let Some((id, from, _)) = self.x.picked.clone() else { return };
        let Some(x) = self.links.iter().find(|x| x.id == id) else { return };
        let i = x.l.index((p.0 - x.at.x).clamp(0.0, x.at.w + 2.0), (p.1 - x.at.y).clamp(0.0, (x.at.h - 1.0).max(0.0)), &x.text).0;
        let i = if p.1 < x.at.y { 0 } else if p.1 > x.at.bottom() { x.text.len() } else { i };
        self.x.picked = Some((id, from, i));
        self.dirty = true;
    }
    pub fn picked_range(&self, id: &str) -> Option<std::ops::Range<usize>> { self.x.picked.as_ref().filter(|p| p.0 == id && p.1 != p.2).map(|p| p.1.min(p.2)..p.1.max(p.2)) }
    /// The text that's picked out, with server emoji by name.
    pub fn picked_text(&self) -> Option<String> {
        let id = &self.x.picked.as_ref()?.0;
        let at = self.picked_range(id)?;
        let s = self.shown_text(&self.msg(id)?.text);
        let mut out = String::new();
        for (i, c) in s.text.char_indices().filter(|c| at.contains(&c.0)) { match s.gaps.iter().find(|g| g.0 == i) { Some(g) => out += &format!(":{}:", self.emoji.iter().find(|e| e.id == g.1).map_or("", |e| &e.name)), None => out.push(c) } }
        Some(out)
    }

    /// When anything here next needs the window drawn again, in ms.
    pub fn extra_wake(&self) -> Option<i32> {
        if self.gliding() || self.x.motion.on { return Some(self.frame_left()); }
        let f = self.x.frame_at.map(|t| t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
        let s = self.x.said.as_ref().filter(|s| s.pending).map(|_| 1000);
        [f, s].into_iter().flatten().min()
    }
    pub fn extra_timers(&mut self) {
        if self.gliding() || self.x.motion.on { self.dirty = true; }
        if self.x.frame_at.is_some_and(|t| t <= Instant::now()) { self.x.frame_at = None; self.dirty = true; }
        // An answer that never came; ones that have been read.
        if self.x.said.as_ref().is_some_and(|s| s.at.elapsed() > Duration::from_secs(if s.pending { 10 } else if s.error { 60 } else { 120 })) { self.x.said = None; self.dirty = true; }
    }
}
