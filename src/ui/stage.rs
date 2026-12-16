//! The call's pictures: cameras and shared screens above the messages, or
//! filling the window's main part (the call view). The Go client's, with the
//! same ways of making one bigger. What's behind each is in call/video.rs.
//!
//! A tile's known by whose it is: "dana" for their camera (or, in the call
//! view, their picture), ">dana" for their screen.

use super::theme::line;
use super::*;
use crate::call::video;

const GAP: f64 = 8.0;
const LIVE: Col = rgb(0xe5383b);
/// Someone whose connection drops while they're sharing is watched again if they're back this soon.
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Screen, Camera, Face }
struct Tile { id: String, user: String, kind: Kind }

#[derive(Default)]
pub struct Stage {
    /** Whose screens you're watching; whose to watch again if they're back by then. */ watch: HashSet<String>, again: HashMap<String, Instant>,
    /** The big ones, in the order they were picked; the only one, if one is. */ focus: Vec<String>, solo: Option<String>,
    /** The call fills the main part of the window; its pictures are folded away; one fills the screen. */ pub view: bool, folded: bool, pub full: Option<String>,
    pics: HashMap<String, Image>,
    /** Where each is, what of it shows and what's behind it: to draw only it again. */ pub spots: Vec<(String, Kind, Rect, Rect, Vec<u32>)>, fresh: HashSet<String>,
    clicked: Option<(String, Instant)>, moved: Option<Instant>, most: (i64, i64), top: f64,
}
impl Stage {
    /// Whether this is a second click on the same thing, quickly.
    pub fn twice(&mut self, what: &str) -> bool {
        let t = self.clicked.take().is_some_and(|c| c.0 == what && c.1.elapsed() < Duration::from_millis(400));
        if !t { self.clicked = Some((what.into(), Instant::now())); }
        t
    }
}
fn of(id: &str) -> video::Of { id.strip_prefix('>').map_or((id.into(), false), |u| (u.into(), true)) }

/// The columns that make `n` 16:9 tiles biggest in `w`×`h`, and how wide that makes them.
fn fit(n: usize, w: f64, h: f64) -> (usize, f64) {
    (1..=n.max(1)).map(|c| { let rows = n.div_ceil(c) as f64; (c, ((w - (c - 1) as f64 * GAP) / c as f64).min((h - (rows - 1.0) * GAP) / rows * 16.0 / 9.0)) }).fold((1, 0.0), |a, b| if b.1 > a.1 { b } else { a })
}
/// Where each tile goes in `a`: `big` of them first, sharing the space above
/// a row or two of the others.
fn places(big: usize, small: usize, a: Rect) -> Vec<Rect> {
    let rows = |n: usize, a: Rect, (c, w): (usize, f64), out: &mut Vec<Rect>| {
        let (w, k) = (w.floor(), n.div_ceil(c));
        let h = (w * 9.0 / 16.0).floor();
        let top = a.y + (a.h - k as f64 * h - (k as f64 - 1.0) * GAP).max(0.0) / 2.0;
        for i in 0..n { let (y, m) = (i / c, c.min(n - i / c * c) as f64); out.push(r((a.x + (a.w - m * w - (m - 1.0) * GAP) / 2.0 + (i % c) as f64 * (w + GAP)).floor(), (top + y as f64 * (h + GAP)).floor(), w, h)); }
    };
    let mut out = vec![];
    if big == 0 || small == 0 { rows(big + small, a, fit(big + small, a.w, a.h), &mut out); return out; }
    let s = fit(small, a.w, (a.h * 0.24).clamp(60.0, 120.0));
    let k = small.div_ceil(s.0) as f64;
    let sh = k * (s.1 * 9.0 / 16.0).floor() + (k - 1.0) * GAP;
    let up = r(a.x, a.y, a.w, (a.h - GAP - sh).max(40.0));
    rows(big, up, fit(big, up.w, up.h), &mut out);
    rows(small, r(a.x, up.bottom() + GAP, a.w, sh), s, &mut out);
    out
}

impl App {
    fn stage_tiles(&self) -> Vec<Tile> {
        let Some(c) = self.call.as_ref().filter(|c| c.domain == self.domain) else { return vec![] };
        let who: Vec<&String> = self.voice.get(&c.board).into_iter().flatten().collect();
        let t = |id: String, u: &String, kind| Tile { id, user: u.clone(), kind };
        let mut v: Vec<Tile> = who.iter().filter(|u| **u != &self.me && self.calls.screens.contains(**u)).map(|u| t(format!(">{u}"), u, Kind::Screen)).collect();
        if self.sharing() && who.contains(&&self.me) { v.insert(0, t(format!(">{}", self.me), &self.me, Kind::Screen)); }
        let only = self.prefs.b("streams_only") && !v.is_empty();
        if !only { for u in who { let cam = if *u == self.me { matches!(self.x.cam.now, camera::Cam::On(_)) } else { self.calls.cameras.contains(u) }; if cam || self.x.stage.view { v.push(t(u.clone(), u, if cam { Kind::Camera } else { Kind::Face })); } } }
        v
    }
    pub fn in_call_here(&self) -> bool { self.call.as_ref().is_some_and(|c| c.domain == self.domain) }

    // ── What's going on in the call ──────────────────────────────────────────

    /// Who's sharing has changed, perhaps.
    pub fn stage_voice(&mut self) {
        if !self.in_call_here() { return; }
        let on = self.calls.screens.clone();
        for u in self.x.stage.watch.clone() { if !on.contains(&u) {
            // Gone because they dropped out, not because they stopped: again when they're back.
            if self.calls.back_soon.values().flatten().any(|b| *b == u) { self.x.stage.again.insert(u.clone(), Instant::now() + AGAIN); }
            self.stage_watch(&u, false, false);
        } }
        let again: Vec<String> = { let s = &mut self.x.stage; s.again.retain(|_, t| *t > Instant::now()); s.again.keys().filter(|u| on.contains(*u)).cloned().collect() };
        for u in again { self.stage_watch(&u, true, false); }
    }
    /// The call's over.
    pub fn stage_over(&mut self) {
        self.stage_full(None);
        self.camera_over();
        self.share_over();
        let s = std::mem::take(&mut self.x.stage);
        self.x.stage.folded = s.folded;
        for (of, _) in video::all() { if !of.0.is_empty() { video::forget(&of); } }
    }
    /// Nothing more will come for one.
    pub fn stage_gone(&mut self, id: &str) { self.x.stage.pics.remove(id); video::forget(&of(id)); }
    /// Your camera's off: its tile goes, or goes back to being your picture.
    pub fn stage_own_gone(&mut self) {
        let me = self.me.clone();
        if self.x.stage.full.as_ref() == Some(&me) { self.stage_full(None); }
        self.x.stage.pics.remove(&me);
        video::forget(&(me, false));
    }
    fn most(&self) -> (i64, i64) { if self.own("share", "override", 0) != 0 { (self.own("share", "res", 720), self.own("share", "fps", 30)) } else { (0, 0) } }
    /// A change to how big streams may be goes for the ones you're watching.
    pub fn stage_limits(&mut self) {
        let m = self.most();
        if m == self.x.stage.most { return; }
        self.x.stage.most = m;
        for who in self.x.stage.watch.clone() { self.send(Cmd::WatchScreen { who, on: true, most: m }); }
    }
    fn stage_watch(&mut self, u: &str, on: bool, focus: bool) {
        let (id, most) = (format!(">{u}"), self.most());
        let s = &mut self.x.stage;
        s.most = most;
        if on { s.watch.insert(u.into()); s.again.remove(u); } else { s.watch.remove(u); s.pics.remove(&id); }
        // One you open gets the big spot, beside any others that have it.
        if on && focus { if s.focus.len() > 1 { s.focus.retain(|f| *f != id); s.focus.push(id.clone()); } else { s.focus = vec![id.clone()]; } } else if !on { s.focus.retain(|f| *f != id); if s.solo.as_ref() == Some(&id) { s.solo = None; } }
        if !on { video::show(&(u.into(), true)).room(0, 0); if self.x.stage.full.as_ref() == Some(&id) { self.stage_full(None); } }
        self.send(Cmd::WatchScreen { who: u.into(), on, most });
        self.dirty = true;
    }
    fn stage_full(&mut self, id: Option<String>) {
        if id == self.x.stage.full { return; }
        self.win.fullscreen(id.is_some());
        self.x.stage.moved = Some(Instant::now());
        self.x.stage.full = id;
        self.dirty = true;
    }

    // ── Pictures as they come ────────────────────────────────────────────────

    pub fn stage_pics(&mut self) {
        if self.camera_pic() { self.dirty = true; }
        let ids: Vec<String> = self.x.stage.spots.iter().map(|s| s.0.clone()).chain(self.x.stage.full.clone()).collect();
        for id in ids { if let Some(p) = video::show(&of(&id)).take() { self.x.stage.pics.insert(id.clone(), Image::new(p.px, p.w, p.h)); self.x.stage.fresh.insert(id); } }
    }
    /// Draws only the tiles with new pictures. False: it takes the whole window.
    pub fn stage_redraw(&mut self) -> bool {
        let fresh = std::mem::take(&mut self.x.stage.fresh);
        if fresh.is_empty() { return true; }
        if self.x.stage.full.is_some() || self.menu.is_some() || self.dialog.is_some() || self.set.is_some() || !self.toasts.is_empty() || self.x.motion.on || self.x.motion.old.is_some() || self.dropping { return false; }
        // (Something over them, like a tip.)
        if self.hits.iter().rev().find(|h| h.at.has(self.mouse)).is_some_and(|h| !h.tip.is_empty()) { return false; }
        let spots = std::mem::take(&mut self.x.stage.spots);
        let hits = self.hits.len();
        for (id, kind, a, clip, under) in spots.iter().filter(|s| fresh.contains(&s.0)) {
            self.g.push(*clip);
            self.g.put(*a, under);
            self.tile(&Tile { id: id.clone(), user: of(id).0, kind: *kind }, *a, false);
            self.g.pop();
        }
        self.hits.truncate(hits);
        self.x.stage.spots = spots;
        self.win.present(&self.g.px.borrow());
        true
    }
    /// Nobody can see the window: nothing's decoded until they can.
    pub fn stage_rest(&mut self) { for (_, s) in video::all() { s.room(0, 0); } }
    /// After everything's drawn: what isn't on screen needn't be decoded.
    pub fn stage_seen(&mut self) {
        if self.call.is_none() { return; }
        let s = &self.x.stage;
        for (of, show) in video::all() { if of.0.is_empty() { continue; } let id = if of.1 { format!(">{}", of.0) } else { of.0 }; if !s.spots.iter().any(|x| x.0 == id) && s.full.as_ref() != Some(&id) { show.room(0, 0); } }
        self.x.stage.fresh.clear();
    }

    // ── Drawing ──────────────────────────────────────────────────────────────

    /// The area above the messages, if there's anything to see (or all of
    /// `a`, in the call view); gives its height.
    pub fn stage(&mut self, a: Rect) -> f64 {
        let mut tiles = self.stage_tiles();
        let s = &mut self.x.stage;
        s.top = a.y;
        if tiles.is_empty() { s.focus.clear(); s.solo = None; return 0.0; }
        if s.solo.as_ref().is_some_and(|o| !tiles.iter().any(|t| t.id == *o && (t.kind == Kind::Camera || t.kind == Kind::Screen && (s.watch.contains(&t.user) || t.user == self.me)))) { s.solo = None; }
        s.focus.retain(|f| tiles.iter().any(|t| t.id == *f));
        let people = tiles.len();
        if let Some(o) = s.solo.clone() { tiles.retain(|t| t.id == o); }
        let (view, folded, solo) = (s.view, s.folded && !s.view, s.solo.is_some());
        // The focused ones first, in the order they were picked.
        let focus = if solo { vec![] } else { s.focus.clone() };
        tiles.sort_by_key(|t| focus.iter().position(|f| *f == t.id).unwrap_or(usize::MAX));
        let want = self.prefs.i("stage_h") as f64;
        let h = if view { a.h } else if folded { 34.0 } else { (if want > 0.0 { want } else { a.h * 0.42 }).clamp(150.0, (a.h * 0.75).max(150.0)) };
        let b = r(a.x, a.y, a.w, h);
        if self.backdrop.is_none() { self.g.rect(b, bg0()); } else { self.g.rect(b, fade(bg0(), 0.5)); }
        if !view { self.g.rect(r(b.x, b.bottom() - 1.0, b.w, 1.0), line()); }
        // Its own line: what this is, who's in it, and the ways to change it.
        let cy = b.y + 18.0;
        self.g.icon("videocam", b.x + 12.0, cy - 8.0, 16.0, muted());
        let t = if solo { "EXPANDED —" } else if self.prefs.b("streams_only") && tiles.iter().all(|t| t.kind == Kind::Screen) { "STREAMS ONLY —" } else if view { "CALL —" } else if tiles.iter().any(|t| t.kind == Kind::Screen) { "VIDEO —" } else { "CAMERAS —" };
        let mut x = b.x + 34.0;
        x += self.g.textc(t, x, cy, st(12.5, 700).spacing(0.4), muted()) + 6.0;
        let mut right = b.right() - 12.0;
        if !view { right -= 26.0; self.tool(if folded { "expand_more" } else { "expand_less" }, r(right, cy - 12.0, 24.0, 24.0), 20.0, muted(), Act::Do("stage-fold", String::new()), if folded { "Show cameras" } else { "Hide cameras" }); }
        right -= 26.0;
        self.tool(if view { "chat_bubble" } else { "grid_view" }, r(right, cy - 12.0, 24.0, 24.0), 18.0, muted(), Act::Do("stage-view", String::new()), if view { "Back to the chat" } else { "Call view — hide the chat" });
        if solo && people > 1 {
            let l = self.g.layout("Show everyone", st(12.0, 700), &[]);
            let q = r(right - l.w - 46.0, cy - 12.0, l.w + 38.0, 24.0);
            let hot = self.hot(q);
            self.g.round(q, 5.0, if hot { accent() } else { bg3() });
            self.g.icon("group", q.x + 9.0, cy - 7.5, 15.0, if hot { WHITE } else { strong() });
            self.g.draw(&l, q.x + 29.0, cy - l.h / 2.0, if hot { WHITE } else { strong() });
            self.hit(q, Act::Do("stage-all", String::new()), Cursor::Hand, "Show everyone in the call again");
            right = q.x;
        }
        let mut names: Vec<String> = vec![];
        for t in &tiles { let n = if t.user == self.me { format!("{} (you)", self.display(&t.user)) } else { self.display(&t.user) }; if !names.contains(&n) { names.push(n); } }
        self.g.textc(&names.join(", "), x, cy, st(12.5, 600).max((right - x - 10.0).max(10.0)), ink());
        if folded { return h; }
        let grid = r(b.x + 12.0, b.y + 34.0, b.w - 24.0, b.h - 48.0);
        let big = tiles.iter().filter(|t| focus.contains(&t.id)).count();
        for (t, at) in tiles.iter().zip(places(big, tiles.len() - big, grid)) {
            if at.w < 20.0 { continue; }
            let clip = self.g.clip().meet(&at);
            if t.kind != Kind::Face { let under = self.g.grab(at); self.x.stage.spots.push((t.id.clone(), t.kind, at, clip, under)); }
            self.tile(t, at, false);
        }
        if !view {
            // Dragging the edge makes them bigger or smaller.
            let e = r(b.x, b.bottom() - 6.0, b.w, 9.0);
            if self.hot(e) || matches!(self.sliding, Some(("stage-h", _))) { self.g.round(r(b.mid().0 - 22.0, b.bottom() - 6.0, 44.0, 3.0), 1.5, line()); }
            self.hit(e, Act::Slide("stage-h", String::new()), Cursor::EdgeY, "");
            self.slides.insert("stage-h", (a, 0.0, 1.0));
        }
        h
    }
    /// The whole screen, when one fills it. False: none does.
    pub fn stage_screen(&mut self, a: Rect) -> bool {
        let Some(id) = self.x.stage.full.clone() else { return false };
        let Some(t) = self.stage_tiles().into_iter().find(|t| t.id == id && t.kind != Kind::Face) else { self.stage_full(None); return false };
        self.tile(&t, a, true);
        true
    }

    fn tile(&mut self, t: &Tile, a: Rect, full: bool) {
        let (q, k) = (if full { 0.0 } else { 8.0 }, self.scale());
        let mine = t.kind == Kind::Screen && t.user == self.me;
        let watched = mine || t.kind != Kind::Screen || self.x.stage.watch.contains(&t.user);
        let hot = self.hot(a);
        let still = full && self.x.stage.moved.is_none_or(|m| m.elapsed() > Duration::from_millis(2500));
        if full && !still { self.tick_in(2510); }
        if !full { self.g.push_round(a, q); }
        self.g.rect(a, 0x000000ff);
        if !full || !still { self.hit(a, Act::Do("tile", t.id.clone()), if full { Cursor::Arrow } else { Cursor::Hand }, ""); } else { self.hit(a, Act::Do("tile", t.id.clone()), Cursor::Hidden, ""); }
        if t.kind == Kind::Face {
            let c = self.profile(&t.user).tint; // (their card's colour: asked for if it isn't known yet)
            self.g.rect(a, c.unwrap_or(avatar_colour(&t.user)));
            self.g.rect(a, if c.is_some() { 0x0000001a } else { 0x00000047 });
            let s = (a.h * 0.42).round();
            self.face(&t.user.clone(), r(a.mid().0 - s / 2.0, a.mid().1 - s / 2.0, s, s), s * 0.42, 1.0, hot);
        } else if !watched {
            self.g.shade(a, 0.0, rgb(0x232a36), rgb(0x0b0d11), true);
            let (cx, cy) = a.mid();
            let small = a.h < 110.0;
            if !small { self.g.icon("screen_share", cx - 15.0, cy - 52.0, 30.0, 0xffffffd9); }
            if a.h > 76.0 { let n = format!("{} is sharing their screen", self.display(&t.user)); let l = self.g.layout(&n, st(13.6, 600).max(a.w - 24.0), &[]); self.g.draw(&l, cx - l.w / 2.0, cy - if small { 26.0 } else { 14.0 }, 0xffffffd9); }
            let b = r(cx - 60.0, cy + if small { -2.0 } else { 12.0 }, 120.0, 30.0);
            self.button("Watch Stream", b, 12.8, accent(), WHITE, Act::Do("tile-watch", t.user.clone()));
        } else if mine && !self.x.share.look {
            video::show(&of(&t.id)).room(0, 0);
        } else if t.user == self.me && t.kind == Kind::Camera && self.own("audio", "selfView", 1) == 0 {
            video::show(&of(&t.id)).room(0, 0);
            let (cx, cy) = a.mid();
            self.g.icon("videocam", cx - 14.0, cy - 34.0, 28.0, 0xffffffa6);
            self.g.centre("Your camera is on", r(a.x, cy - 4.0, a.w, 20.0), st(13.6, 600), 0xffffffbf);
            if a.h > 100.0 { self.g.centre("Your own preview is hidden", r(a.x, cy + 16.0, a.w, 18.0), st(12.0, 400), 0xffffff80); }
        } else {
            let show = video::show(&of(&t.id));
            if self.unseen { show.room(0, 0); } else { show.room((a.w * k).round() as usize, (a.h * k).round() as usize); }
            // Your own stream's drawn less often while you're in another app: a
            // game, more than likely, that the graphics card has enough to do for.
            show.easy(mine && !self.active);
            let bad = show.bad.lock().unwrap().clone();
            match self.x.stage.pics.get(&t.id) {
                _ if !bad.is_empty() => { let l = self.g.layout(&bad, st(13.1, 400).wrap(a.w - 32.0, 18.0), &[]); self.g.draw(&l, a.mid().0 - l.w / 2.0, a.mid().1 - l.h / 2.0, 0xffffffb3); }
                None => self.g.centre("Connecting…", a, st(13.6, 400), 0xffffff99),
                Some(i) => {
                    // Made to fit exactly, unless the tile's only just changed size.
                    let z = (a.w * k / i.w).min(a.h * k / i.h);
                    let (w, h) = (i.w * z / k, i.h * z / k);
                    let b = r(a.x + (a.w - w) / 2.0, a.y + (a.h - h) / 2.0, w, h);
                    if (z - 1.0).abs() < 0.004 { self.g.image(i, r(b.x, b.y, i.w / k, i.h / k), 0.0, 1.0); } else { self.g.quick(i, b, 0.0, 1.0); }
                }
            }
            if t.kind == Kind::Screen && !mine { self.window_note(&t.user, a); }
        }
        if t.kind != Kind::Face && watched && a.w > 180.0 && (!mine || self.x.share.look) && self.own("audio", "videoStats", 0) != 0 { self.tile_stats(t, a); }
        // Fullscreen, it's as a video player has them: along the bottom, with
        // the way out in the corner, for as long as the mouse is moving.
        let mut inside = a;
        if full && !still {
            let h = 110.0f64.min(a.h);
            self.g.shade(r(a.x, a.bottom() - h, a.w, h), 0.0, 0x00000000, 0x000000b3, true);
            let b = r(a.right() - 170.0, a.bottom() - 48.0, 158.0, 36.0);
            let hot = self.hot(b);
            self.g.round(b, 7.0, if hot { 0xffffff40 } else { 0xffffff24 });
            self.g.icon("fullscreen_exit", b.x + 10.0, b.y + 7.0, 22.0, WHITE);
            let l = self.g.layout("Exit fullscreen", st(13.6, 700), &[]);
            self.g.draw(&l, b.x + 40.0, b.mid().1 - l.h / 2.0, WHITE);
            self.hit(b, Act::Do("tile-full", t.id.clone()), Cursor::Hand, "");
            inside = r(a.x, a.y, a.w - 174.0, a.h - 10.0);
        }
        let own = if mine { self.share_tile(a, inside, still) } else { 0.0 };
        // Whose it is.
        let chip = !still;
        if chip {
            let n = if t.user == self.me { format!("{} (you)", self.display(&t.user)) } else { self.display(&t.user) };
            let (m, d) = if t.user == self.me { self.hushed } else { self.calls.mutes.get(&t.user).copied().unwrap_or_default() };
            let (sm, sd) = self.calls.server.get(&t.user).copied().unwrap_or_default();
            let flags: Vec<(&str, Col)> = if t.kind == Kind::Screen { vec![] } else { [(m || d || sm, "mic_off", sm), (d || sd, "headset_off", sd)].iter().filter(|f| f.0).map(|f| (f.1, if f.2 { rgb(0xc77dff) } else { rgb(0xf47373) })).collect() };
            let more = if t.kind == Kind::Screen { 36.0 } else { flags.len() as f64 * 18.0 };
            let l = self.g.layout(&n, st(12.8, 600).max((a.w - 60.0 - more - own).max(20.0)), &[]);
            let c = r(a.x + 8.0, inside.bottom() - 32.0, l.w + 40.0 + more, 24.0);
            self.g.round(c, 4.0, 0x00000099);
            self.avatar(&t.user.clone(), c.x + 8.0, c.y + 3.0, 18.0, 10.0, 1.0);
            self.g.draw(&l, c.x + 32.0, c.mid().1 - l.h / 2.0, WHITE);
            let mut x = c.x + 36.0 + l.w;
            if t.kind == Kind::Screen { let b = r(x + 2.0, c.y + 5.0, 30.0, 14.0); self.g.round(b, 3.0, LIVE); self.g.centre("LIVE", b, st(9.9, 800).spacing(0.3), WHITE); }
            for (i, col) in flags { self.g.icon(i, x, c.y + 4.5, 15.0, col); x += 18.0; }
        }
        if (!mine || self.x.share.look) && t.kind != Kind::Face && watched && (hot && !full || full && !still) { self.tile_tools(t, a, inside, full); }
        let talking = t.kind != Kind::Screen && self.talking.get(&t.user).is_some_and(|s| s.0);
        if !full { self.g.pop(); if talking { self.g.border(a, q, 2.0, GREEN); } }
    }
    fn tile_stats(&mut self, t: &Tile, a: Rect) {
        let s = video::show(&of(&t.id)).stats.lock().unwrap().clone();
        if s.is_empty() { return; }
        let v: Vec<_> = s.lines().map(|l| self.g.layout(l, st(11.0, 500).max(a.w - 30.0), &[])).collect();
        let w = v.iter().fold(0.0, |m: f64, l| m.max(l.w));
        let b = r(a.right() - w - 22.0, a.y + if t.kind == Kind::Screen && t.user == self.me { 40.0 } else { 6.0 }, w + 16.0, v.len() as f64 * 15.0 + 10.0);
        self.g.round(b, 5.0, 0x000000b8);
        for (i, l) in v.iter().enumerate() { self.g.draw(l, b.x + 8.0, b.y + 5.0 + i as f64 * 15.0, 0xccffeeff); }
    }
    /// What can be done with one, shown while it's pointed at.
    fn tile_tools(&mut self, t: &Tile, a: Rect, inside: Rect, full: bool) {
        let solo = self.x.stage.solo.as_ref() == Some(&t.id);
        let mut x = a.x + 8.0;
        let mut one = |s: &mut App, icon: &'static str, words: &str, act: Act, tip: &'static str, red: bool| {
            let l = s.g.layout(words, st(12.8, 700), &[]);
            let b = r(x, a.y + 8.0, if words.is_empty() { 34.0 } else { l.w + 42.0 }, 32.0);
            if b.right() > a.right() - 4.0 { return; }
            let hot = s.hot(b);
            s.g.round(b, 6.0, if hot { if red { rgb(0xc9302c) } else { 0x000000d9 } } else { 0x000000a6 });
            s.g.icon(icon, b.x + 8.0, b.y + 7.0, 18.0, WHITE);
            if !words.is_empty() { s.g.draw(&l, b.x + 32.0, b.mid().1 - l.h / 2.0, WHITE); }
            s.hit(b, act, Cursor::Hand, tip);
            x += b.w + 6.0;
        };
        if !full { one(self, if solo { "fullscreen_exit" } else { "open_in_full" }, "", Act::Do("tile-solo", t.id.clone()), if solo { "Show everyone again" } else { "Expand — show just this, as big as it goes" }, false); }
        if !full { one(self, "fullscreen", "", Act::Do("tile-full", t.id.clone()), "Fullscreen", false); }
        if t.kind != Kind::Screen || t.user == self.me { return; }
        one(self, "stop_screen_share", if a.w > 260.0 { "Stop watching" } else { "" }, Act::Do("tile-unwatch", t.user.clone()), "Stop receiving this stream", true);
        // Its sound has a volume of its own, apart from their voice.
        if a.w < 250.0 || a.h < 90.0 { return; }
        let p = self.prefs.get("people").get(&format!("screen:{}", t.user));
        let (v, off) = (if p.get("volume").is_null() { 100 } else { p.i("volume") }, p.b("muted"));
        let b = r(inside.right() - 138.0, inside.bottom() - 36.0, 130.0, 28.0);
        self.g.round(b, 6.0, 0x000000a6);
        let m = r(b.x + 4.0, b.y + 2.0, 24.0, 24.0);
        self.g.icon(if off || v == 0 { "volume_off" } else { "volume_up" }, m.x + 3.0, m.y + 3.0, 18.0, WHITE);
        self.hit(m, Act::Do("tile-hush", t.user.clone()), Cursor::Hand, if off { "Unmute stream" } else { "Mute stream" });
        let s = r(b.x + 32.0, b.y + 5.0, 90.0, 18.0);
        self.track(s, if off { 0.0 } else { v as f64 / 200.0 });
        self.hit(s.grow(3.0), Act::Slide("tile-loud", t.user.clone()), Cursor::Hand, "");
        self.slides.insert("tile-loud", (s, 0.0, 200.0));
    }
    /// Why a shared window's picture may have stopped.
    fn window_note(&mut self, u: &str, a: Rect) {
        let Some(w) = self.calls.windows.get(u) else { return };
        let min = w == "minimized";
        if !min && w != "background" || a.w < 200.0 { return; }
        let n = self.display(u);
        let t = if min { format!("Paused: {n} minimised the window they’re sharing") } else { format!("{n}’s shared window is out of focus, so the stream may pause") };
        let l = self.g.layout(&t, st(12.0, 600).max(a.w - 60.0), &[]);
        let b = r(a.mid().0 - l.w / 2.0 - 17.0, a.y + 46.0, l.w + 42.0, 26.0);
        let (c, bg) = if min { (rgb(0xffb3b3), 0x1e0a0ad9) } else { (rgb(0xffd27a), 0x141006d1) };
        self.g.round(b, 6.0, bg);
        self.g.icon(if min { "pause" } else { "warning" }, b.x + 10.0, b.y + 5.5, 15.0, c);
        self.g.draw(&l, b.x + 32.0, b.mid().1 - l.h / 2.0, c);
    }
    /// The bar at the top, while the call fills the main part.
    pub fn call_header(&mut self, a: Rect) {
        let cy = a.y + 24.0;
        self.g.rect(r(a.x, a.bottom() - 1.0, a.w, 1.0), line());
        let n = self.call.as_ref().map(|c| c.channel.clone()).unwrap_or_default();
        self.g.icon("volume_up", a.x + 16.0, cy - 10.0, 20.0, muted());
        self.g.textc(&n, a.x + 44.0, cy, st(16.0, 700).max(a.w - 160.0), strong());
        self.call_switch(a.right() - 12.0, cy);
    }
    /// Between the chat and the call; gives where it begins.
    pub fn call_switch(&mut self, right: f64, cy: f64) -> f64 {
        let on = self.x.stage.view;
        let l = self.g.layout(if on { "Chat" } else { "Call" }, st(13.6, 600), &[]);
        let b = r(right - l.w - 38.0, cy - 14.0, l.w + 38.0, 28.0);
        if self.hot(b) { self.g.round(b, 4.0, bg3()); }
        let c = if on { accent() } else { muted() };
        self.g.icon(if on { "chat_bubble" } else { "grid_view" }, b.x + 8.0, cy - 9.0, 18.0, c);
        self.g.draw(&l, b.x + 30.0, cy - l.h / 2.0, c);
        self.hit(b, Act::Do("stage-view", String::new()), Cursor::Hand, if on { "Back to the chat" } else { "Switch to the call view" });
        b.x
    }

    // ── Using it ─────────────────────────────────────────────────────────────

    fn stage_focus(&mut self, id: &str, beside: bool) {
        let f = &mut self.x.stage.focus;
        if beside { if f.iter().any(|x| x == id) { f.retain(|x| x != id); } else { f.push(id.into()); } } else if f.len() == 1 && f[0] == id { f.clear(); } else { *f = vec![id.into()]; }
    }
    pub fn stage_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "tile" => {
                // Twice quickly: fullscreen (and the first click undone).
                let twice = self.x.stage.twice(arg);
                let real = self.stage_tiles().iter().any(|t| t.id == arg && (t.kind == Kind::Camera || t.kind == Kind::Screen && (self.x.stage.watch.contains(&t.user) || t.user == self.me && self.x.share.look)));
                if self.x.stage.full.is_none() { let beside = self.mods.ctrl; self.stage_focus(arg, beside); }
                if twice { if real { let on = self.x.stage.full.is_none(); self.stage_full(on.then(|| arg.into())); } }
            }
            "tile-beside" => self.stage_focus(arg, true),
            "tile-big" => self.stage_focus(arg, false),
            "tile-none" => self.x.stage.focus.clear(),
            "tile-watch" => self.stage_watch(arg, true, true),
            "tile-unwatch" => self.stage_watch(arg, false, false),
            "tile-solo" => { let s = &mut self.x.stage; s.solo = if s.solo.as_deref() == Some(arg) { None } else { s.focus.clear(); Some(arg.into()) }; }
            "tile-full" => { let on = self.x.stage.full.is_none(); self.stage_full(on.then(|| arg.into())); }
            "tile-hush" => { let p = self.prefs.at("people").at(&format!("screen:{arg}")); let on = !p.b("muted"); p.set("muted", on); self.save_prefs(); }
            "stage-all" => self.x.stage.solo = None,
            "stage-fold" => { let s = &mut self.x.stage; s.folded = !s.folded; }
            "stage-view" => { let on = !self.x.stage.view && self.in_call_here(); self.x.stage.view = on; if on { self.focus(None); } else { self.focus(Some(Box_::Compose)); } }
            "streams-only" => { let on = !self.prefs.b("streams_only"); self.prefs.set("streams_only", on); self.save_prefs(); }
            _ => return false,
        }
        true
    }
    pub fn stage_slid(&mut self, what: &str, arg: &str, v: f64) {
        if what == "stage-h" { let h = self.mouse.1 - self.x.stage.top; self.prefs.set("stage_h", h.max(150.0).round() as i64); return; }
        self.prefs.at("people").at(&format!("screen:{arg}")).set("volume", v.round() as i64).set("muted", false);
        self.hear();
    }
    pub fn stage_menu(&self, id: Option<&str>) -> Vec<menu::Item> {
        use menu::{it, line, say};
        let (f, mut v) = (&self.x.stage.focus, vec![]);
        if let Some(id) = id {
            let (what, only) = (if id.starts_with('>') { "stream" } else { "tile" }, f.len() == 1 && f[0] == id);
            v.extend([it(format!("{} this {what}", if only { "Un-focus" } else { "Focus" }), "open_in_full", say("tile-big", id)), it("Focus alongside others", "", say("tile-beside", id)).check(f.iter().any(|x| x == id))]);
            if f.len() > 1 { v.push(it("Un-focus all", "grid_view", say("tile-none", ""))); }
            v.push(line());
        }
        let on = self.prefs.b("streams_only");
        v.push(it("Only show streams", "", say("streams-only", "")).check(on).off(!on && !self.stage_tiles().iter().any(|t| t.kind == Kind::Screen)));
        v
    }
    pub fn stage_moved(&mut self) { if self.x.stage.full.is_some() { let was = self.x.stage.moved.replace(Instant::now()); if was.is_none_or(|t| t.elapsed() > Duration::from_millis(2400)) { self.dirty = true; } } }
    pub fn stage_key(&mut self, k: K) -> bool {
        if self.x.stage.full.is_none() { return false; }
        if k == K::Esc { self.stage_full(None); }
        true
    }
}

#[cfg(test)]
#[test]
fn where_tiles_go() {
    let a = r(0.0, 0.0, 800.0, 400.0);
    assert_eq!((fit(1, 800.0, 400.0).0, fit(2, 800.0, 400.0).0, fit(4, 800.0, 400.0).0), (1, 2, 2));
    for (big, small) in [(0, 1), (0, 2), (0, 5), (1, 0), (1, 3), (2, 6), (3, 12)] {
        let v = places(big, small, a);
        assert_eq!(v.len(), big + small);
        for (i, p) in v.iter().enumerate() {
            assert!(p.x >= 0.0 && p.y >= 0.0 && p.right() <= 800.0 && p.bottom() <= 400.0, "{big}+{small}: {i} at {},{} {}×{}", p.x, p.y, p.w, p.h);
            for q in &v[..i] { let m = p.meet(q); assert!(m.w <= 0.0 || m.h <= 0.0, "{big}+{small}: overlapping"); }
        }
        if big > 0 && small > 0 { assert!(v[0].w > v[big].w); }
    }
}
