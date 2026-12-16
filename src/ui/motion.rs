//! Movement between one look of the window and the next: fades when things
//! open and close, panels that slide, boxes that grow, pictures that fly to
//! where they're going. All of it is worked out from what's on screen
//! before and after, so nothing else has to know about it, and none of it
//! needs a graphics card.

use super::*;
use super::gfx::Image;

/// What's open. A fade starts when any of it changes.
#[derive(Clone, PartialEq, Default)]
struct Scene { screen: String, dialog: String, menu: bool, toasts: usize, panel: String, popover: bool, size: (i32, i32) }

#[derive(Default)]
pub struct Motion {
    was: Scene,
    /// The window as it was, since when, for how long (ms), and how far
    /// down from the top it starts.
     pub old: Option<(Vec<u32>, Instant, f64, f64)>,
    /// The panel on the right that's sliding: where it is (or was), whether
    /// it's coming, and since when.
    slide: Option<(Rect, bool, Instant)>, panel: Rect,
    /// Things easing from one size to another.
    sizes: HashMap<&'static str, (f64, f64, Instant)>,
    /// The viewer's picture on its way out: its name, where from, since when.
    leaving: Option<(String, Rect, Instant)>,
    /// Whether the viewer's picture goes on after the fade.
    over: bool,
    /// Whether something's still moving, and when the last frame began.
    pub on: bool, pub drawn: Option<Instant>,
}
/// Fast, then slowing down.
fn ease(t: f64) -> f64 { 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3) }
fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1000.0 }
fn between(a: Rect, b: Rect, k: f64) -> Rect { let m = |a: f64, b: f64| a + (b - a) * k; r(m(a.x, b.x), m(a.y, b.y), m(a.w, b.w), m(a.h, b.h)) }
fn near(a: Rect, b: Rect) -> bool { [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(a, b)| (a - b).abs() < 0.4) }
const LEAVE: f64 = 190.0;
const SLIDE: f64 = 170.0;
const SHIFT: f64 = 36.0;

/// Whether a picture's kept with the window's others (extra.rs).
pub fn in_icons(key: &str) -> bool { key.starts_with("web:") || key.starts_with("server:") }

impl App {
    /// Whether things move at all (Appearance in settings).
    pub fn smooth(&self) -> bool { self.prefs.get("animations") != &Json::Bool(false) }
    fn scene(&self) -> Scene {
        // Which one of each, by its name: not what's typed or chosen in it.
        let name = |d: &Dialog| match d {
            Dialog::Picture(k) => format!("Picture {k}"), Dialog::Profile(u, ..) => format!("Profile {u}"), Dialog::Plugin(p) => format!("Plugin {p}"),
            Dialog::Add => "Add".into(), Dialog::Forget(_) => "Forget".into(), Dialog::Delete(_) => "Delete".into(), Dialog::Downloads => "Downloads".into(), Dialog::Stickers => "Stickers".into(), Dialog::Custom => "Custom".into(), Dialog::Server => "Server".into(), Dialog::List => "List".into(), Dialog::Invite => "Invite".into(),
            Dialog::Emoji(..) => "Emoji".into(), Dialog::Ask(_) => "Ask".into(), Dialog::Programs => "Programs".into(), Dialog::Gone => "Gone".into(), Dialog::Share => "Share".into(), Dialog::Text => "Text".into(), Dialog::Pdf => "Pdf".into(), Dialog::Manage => "Manage".into(), Dialog::Token { .. } => "Token".into(),
        };
        let chat = self.screen == Screen::Chat && self.set.is_none();
        Scene {
            screen: match &self.set { Some(s) => format!("set {}", s.page), None => match self.screen { Screen::Gate => "gate", Screen::Servers => "servers", Screen::Chat => "chat" }.into() },
            dialog: self.dialog.as_ref().map(name).unwrap_or_default(), menu: self.menu.is_some(), toasts: self.toasts.len(),
            panel: if !chat { String::new() } else { match self.x.res.mode { results::Mode::None => if self.members { "members" } else { "" }, results::Mode::Pins => "pins", _ => "search" }.into() },
            popover: chat && (self.x.res.open && self.focus == Some(Box_::Search) || self.x.sug.open() && self.focus == Some(Box_::Compose)), size: (self.win.pw, self.win.ph),
        }
    }

    /// Before a frame: notices what's changed since the last one, and keeps
    /// that to fade from. (Half-way through another fade, that's the mixture.)
    pub fn motion_start(&mut self) {
        let now = self.scene();
        let was = std::mem::replace(&mut self.x.motion.was, now.clone());
        self.x.motion.on = false;
        self.x.motion.drawn = Some(Instant::now());
        if let Some(k) = was.dialog.strip_prefix("Picture ").filter(|_| now.dialog != was.dialog) { self.view_left(k.into()); }
        if !self.smooth() || was.size != now.size || was.screen.is_empty() { self.x.motion.old = None; self.x.motion.slide = None; self.x.motion.leaving = None; return; }
        // (A picture on its way out has the dark behind it fade by itself.)
        let dialog = was.dialog != now.dialog && self.x.motion.leaving.is_none();
        let panel = was.panel != now.panel && was.screen == now.screen;
        let long = [(was.screen != now.screen, 170.0), (panel, SLIDE), (dialog, 130.0), (was.toasts != now.toasts, 130.0), (was.menu != now.menu || was.popover != now.popover, 90.0)].iter().filter(|x| x.0).map(|x| x.1).fold(0.0, f64::max);
        if long == 0.0 { return; }
        // Panels and suggestions leave the bars above them alone: the search
        // box there is growing or shrinking, not fading.
        let top = if was.screen == now.screen && !dialog && was.menu == now.menu { TITLE + if now.screen == "chat" && was.toasts == now.toasts { 48.0 } else { 0.0 } } else { 0.0 };
        let m = &mut self.x.motion;
        if panel { m.slide = match (was.panel.is_empty(), now.panel.is_empty()) { (true, false) => Some((Rect::default(), true, Instant::now())), (false, true) => Some((m.panel, false, Instant::now())), _ => None }; }
        let top = if m.old.as_ref().is_some_and(|o| ms(o.1) < o.2) { top.min(m.old.as_ref().unwrap().3) } else { top };
        m.old = Some((self.g.px.borrow().clone(), Instant::now(), long, top));
    }
    /// After everything's drawn: what's left of how it was.
    pub fn motion_end(&mut self) {
        let Some((old, at, long, top)) = self.x.motion.old.take() else { return };
        let t = ms(at) / long;
        if t >= 1.0 { return; }
        let slid = self.x.motion.slide.filter(|s| !s.1).map(|(a, _, at)| (a, SHIFT * ease(ms(at) / SLIDE)));
        self.g.blend(&old, ease(t), top, slid);
        self.x.motion.old = Some((old, at, long, top));
        self.x.motion.on = true;
    }
    /// Where the panel on the right is drawn: a little to the side at first.
    pub fn slide(&mut self, a: Rect) -> Rect {
        self.x.motion.panel = a;
        let Some((_, true, at)) = self.x.motion.slide else { return a };
        let t = ms(at) / SLIDE;
        if t >= 1.0 { self.x.motion.slide = None; return a; }
        self.x.motion.on = true;
        r(a.x + SHIFT * (1.0 - ease(t)), a.y, a.w, a.h)
    }
    /// A size on its way to `to`.
    pub fn size(&mut self, what: &'static str, to: f64, long: f64) -> f64 {
        let smooth = self.smooth();
        let (from, goal, at) = *self.x.motion.sizes.entry(what).or_insert((to, to, Instant::now()));
        let v = from + (goal - from) * ease(ms(at) / long);
        if !smooth || (v - to).abs() < 0.5 && goal == to { self.x.motion.sizes.insert(what, (to, to, at)); return to; }
        self.x.motion.on = true;
        if goal != to { self.x.motion.sizes.insert(what, (v, to, Instant::now())); }
        v
    }

    // ── The viewer's picture ─────────────────────────────────────────────────

    /// Where a picture is in the chat, if it's showing.
    pub fn picture_at(&self, key: &str, like: Option<Rect>) -> Option<Rect> {
        self.hits.iter().filter(|h| matches!(&h.act, Act::Picture(k) if k == key)).map(|h| h.at).find(|a| like.is_none_or(|l| (a.w - l.w).abs() < 1.0 && (a.h - l.h).abs() < 1.0))
    }
    /// Whether a picture's open in the viewer.
    pub fn viewing(&self, key: &str) -> bool { matches!(&self.dialog, Some(Dialog::Picture(k)) if k == key) }
    /// Whether a picture's out of its place, being looked at or on its way back.
    pub fn away(&self, key: &str) -> bool { self.x.motion.leaving.as_ref().is_some_and(|l| l.0 == key) || self.smooth() && self.viewing(key) }
    fn view_left(&mut self, key: String) {
        let at = self.x.view.now;
        self.x.motion.leaving = at.filter(|_| self.smooth() && self.dialog.is_none()).map(|a| (key, a, Instant::now()));
        if self.x.motion.leaving.is_none() { self.x.view = Default::default(); tidy(); } else { self.x.motion.old = None; }
    }
    /// One step of the viewer's picture towards where it belongs; gives
    /// where it is now, and whether it's there.
    pub fn view_step(&mut self, v: &mut popups::View) -> (Rect, bool) {
        let to = v.rect;
        let dt = v.stepped.map_or(0.0, |t| ms(t).min(50.0));
        v.stepped = Some(Instant::now());
        let small = r(to.mid().0 - to.w * 0.45, to.mid().1 - to.h * 0.45, to.w * 0.9, to.h * 0.9);
        let at = between(v.now.or(v.from).unwrap_or(small), to, 1.0 - (-dt / 42.0).exp());
        let there = !self.smooth() || v.held() || near(at, to);
        let at = if there { to } else { self.x.motion.on = true; at };
        v.now = Some(at);
        (at, there)
    }
    /// Whether the viewer's picture is to be drawn over the fade: one that
    /// came from the chat is solid all the way.
    pub fn view_later(&mut self, v: &popups::View) -> bool { self.x.motion.over = v.from.is_some() && self.x.motion.old.is_some(); self.x.motion.over }
    pub fn view_over(&mut self) {
        if !std::mem::take(&mut self.x.motion.over) { return; }
        let Some(Dialog::Picture(k)) = &self.dialog else { return };
        let (k, v) = (k.clone(), std::mem::take(&mut self.x.view));
        if let Some(a) = v.now { self.with_small(&k, |s, small| if let Some(i) = v.full.as_ref().or(small) { s.g.quick(i, a, 6.0, 1.0); }); }
        self.x.view = v;
    }
    /// The picture that was being looked at, going back to its place.
    pub fn view_leaving(&mut self, a: Rect) {
        let Some((key, from, at)) = self.x.motion.leaving.take() else { return };
        let t = (ms(at) / LEAVE).min(1.0);
        let v = std::mem::take(&mut self.x.view);
        let k = ease(t);
        self.g.rect(a, (224.0 * (1.0 - k)).round() as u32);
        // Back where it came from, or away if that's gone.
        let home = v.from.and_then(|f| self.picture_at(&key, Some(f)));
        let round = home.map_or(6.0, |h| if key.starts_with("pfp:") { h.w / 2.0 } else { 8.0 });
        let (to, alpha) = home.map_or((r(from.mid().0 - from.w * 0.45, from.mid().1 - from.h * 0.45, from.w * 0.9, from.h * 0.9), 1.0 - k), |h| (h, 1.0));
        let now = between(from, to, k);
        self.with_small(&key, |s, small| if let Some(i) = v.full.as_ref().or(small) { s.g.quick(i, now, 6.0 + (round - 6.0) * k, alpha); });
        // (The last time, it's drawn where it was already left out.)
        if t >= 1.0 { self.dirty = true; drop(v); tidy(); return; }
        self.x.view = v;
        self.x.motion.leaving = Some((key, from, at));
        self.x.motion.on = true;
    }
    /// Does something with the picture as it is in the chat, if that's here.
    pub fn with_small<T>(&mut self, key: &str, f: impl FnOnce(&mut App, Option<&Image>) -> T) -> T {
        let small = if let Some(u) = key.strip_prefix("pfp:") { self.pics.remove(u) } else if in_icons(key) { self.x.icons.remove(key) } else { self.files.remove(key).map(|f| f.0) };
        let o = f(self, match &small { Some(Pic::Got(i)) => Some(i), _ => None });
        if let Some(p) = small { if let Some(u) = key.strip_prefix("pfp:") { self.pics.insert(u.into(), p); } else if in_icons(key) { self.x.icons.insert(key.into(), p); } else { self.files.insert(key.into(), (p, Instant::now())); } }
        o
    }
}

// ── Unpacking ────────────────────────────────────────────────────────────────

/// A picture that's come, and what it's for.
#[derive(Debug)]
pub enum Slot { File(String), View(String), Web(String), Sticker(String), Emoji(String), /** Someone's, kept still; and the same, animated. */ Still(String), Face(String), /** For their tile in a call. */ Large(String), Banner(String), /** A server's: when it was set, and whose. */ Server(String) }

/// Gives memory that's been let go of back to the system. Linux's C library
/// would keep what a big photo needed while it was unpacked, for good.
fn tidy() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" { fn malloc_trim(keep: usize) -> i32; }
        unsafe { malloc_trim(0); }
    }
}

impl App {
    /// Unpacks a picture away from the window, which would stop for it.
    pub fn unpack(&mut self, what: Slot, data: Vec<u8>) {
        let (post, stage, k) = (self.post.clone(), popups::stage(r(0.0, TITLE, self.g.w, self.g.h - TITLE)), self.scale());
        let to = self.x.unpacker.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel::<(Slot, Vec<u8>, Rect, f64)>();
            std::thread::spawn(move || for (what, d, stage, k) in rx {
                let i = match &what {
                    Slot::View(_) => Image::decode(&d, 6000.0).map(|i| { let (w, h) = (i.full.0.max(1) as f64, i.full.1.max(1) as f64); let f = popups::fit(stage, k, w, h) * k; i.nimble().ready(w * f, h * f) }),
                    Slot::Still(_) => Image::still(&d, 160.0),
                    Slot::Large(_) => Image::still(&d, 640.0),
                    Slot::File(_) | Slot::Web(_) => Image::decode(&d, 1400.0).map(Image::nimble),
                    Slot::Banner(_) => Image::decode(&d, 680.0),
                    Slot::Server(_) => Image::decode(&d, 1000.0),
                    Slot::Sticker(_) => Image::decode(&d, 320.0),
                    Slot::Emoji(_) | Slot::Face(_) => Image::decode(&d, 160.0),
                };
                let big = d.len() > 200_000 || i.as_ref().is_some_and(|i| i.full.0 * i.full.1 > 1_000_000);
                drop(d);
                post(Note::Unpacked(what, i));
                if big { tidy(); }
            });
            tx
        });
        let _ = to.send((what, data, stage, k));
    }
    /// Messages with this in them may be another height now.
    fn remeasure(&mut self, t: &str) { for c in self.chans.values_mut() { for m in c.msgs.iter().filter(|m| m.text.contains(t)) { c.heights.remove(&m.id); } } }
    pub fn unpacked(&mut self, what: Slot, i: Option<Image>) {
        let pic = |i: Option<Image>| i.map_or(Pic::Failed, Pic::Got);
        match what {
            Slot::File(id) => { self.files.insert(id.clone(), (pic(i), Instant::now())); if let Some(m) = id.rsplit_once('#') { self.chans.values_mut().for_each(|c| { c.heights.remove(m.0); }); } }
            Slot::View(k) => if self.x.view.key() == k && i.is_some() { self.x.view.full = i; },
            Slot::Web(u) => { self.x.icons.insert(format!("web:{u}"), pic(i)); self.remeasure(&u); }
            Slot::Sticker(id) => { self.remeasure(&id); self.x.sticker_pics.insert(id, pic(i)); }
            Slot::Emoji(id) => { if i.is_none() { self.remeasure(&id); } self.emoji_pics.insert(id, pic(i)); }
            Slot::Still(u) => { self.pics.insert(u, pic(i)); }
            Slot::Face(u) => { self.x.faces.insert(u, (pic(i), Instant::now())); }
            Slot::Large(u) => { self.x.large.insert(u, pic(i)); }
            Slot::Server(n) => self.got_banner(&n, i),
            Slot::Banner(u) => if let Some(p) = self.profiles.get_mut(&u) { p.banner = i; },
        }
    }

    // ── People's pictures ────────────────────────────────────────────────────

    /// Someone's picture has come. An animated one's kept as a still, and
    /// only got ready to play where it's going to.
    pub fn got_face(&mut self, u: String, d: Vec<u8>) {
        let moves = moving::moves(&d);
        if moves && matches!(self.x.faces.get(&u), Some((Pic::Asked, _))) { self.unpack(Slot::Face(u.clone()), d.clone()); } else { self.x.faces.remove(&u); }
        if self.x.large.contains_key(&u) { self.unpack(Slot::Large(u.clone()), d.clone()); }
        if moves { self.x.lively.insert(u.clone()); } else { self.x.lively.remove(&u); }
        self.unpack(Slot::Still(u), d);
    }
    /// Your own, from what's kept here: there may be no server to ask.
    pub fn own_face(&mut self, d: Vec<u8>) {
        let Some(i) = Image::still(&d, 160.0) else { return };
        let me = self.me.clone();
        self.pics.insert(me.clone(), Pic::Got(i));
        self.x.faces.remove(&me);
        if self.x.large.contains_key(&me) { self.unpack(Slot::Large(me.clone()), d.clone()); }
        if moving::moves(&d) { self.x.lively.insert(me.clone()); self.x.faces.insert(me.clone(), (Pic::Asked, Instant::now())); self.unpack(Slot::Face(me), d); } else { self.x.lively.remove(&me); }
    }
    /// Someone's picture, large and never playing: in their tile in a call.
    /// (The usual one's made for a place a quarter the size.)
    pub fn large_face(&mut self, u: &str, a: Rect, font: f64) {
        if let Some(Pic::Got(i)) = self.x.large.get(u) { return self.g.image(i, a, a.w / 2.0, 1.0); }
        if !self.x.large.contains_key(u) && self.screen == Screen::Chat { self.x.large.insert(u.into(), Pic::Asked); self.send(Cmd::Picture(u.into())); }
        self.avatar(u, a.x, a.y, a.w, font, 1.0);
    }
    /// Someone's picture, playing while `on`.
    pub fn face(&mut self, u: &str, a: Rect, font: f64, alpha: f64, on: bool) {
        if !self.x.lively.contains(u) || !on && !self.x.faces.contains_key(u) { return self.avatar(u, a.x, a.y, a.w, font, alpha); }
        match self.x.faces.remove(u) {
            Some((Pic::Got(i), at)) => {
                if on { self.animate(&format!("pfp:{u}"), &i, true); self.g.image(&i, a, a.w / 2.0, alpha); } else { self.avatar(u, a.x, a.y, a.w, font, alpha); }
                self.x.faces.insert(u.into(), (Pic::Got(i), if on { Instant::now() } else { at }));
            }
            p => {
                if p.is_none() && self.screen == Screen::Chat { self.x.faces.insert(u.into(), (Pic::Asked, Instant::now())); self.send(Cmd::Picture(u.into())); } else if let Some(p) = p { self.x.faces.insert(u.into(), p); }
                self.avatar(u, a.x, a.y, a.w, font, alpha);
            }
        }
    }
}
