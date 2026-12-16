//! Sharing your screen, in the window: what to share, the button that starts
//! and stops it, and your own stream's tile. The sharing itself is src/share/.

use super::menu::{head, it, line as divider, say, Item};
use super::*;
use crate::share::{self, Info, Source, State, Want};

#[derive(Clone, PartialEq, Default)]
pub enum Live { #[default] Off, Starting, On(Info) }
#[derive(Default)]
pub struct Share {
    pub now: Live, pub want: Option<Want>, /** You see it yourself as well. */ pub look: bool, /** Its sound's going out. */ sound: bool, /** Where the shared window is. */ at: &'static str,
    pub viewers: Vec<String>, listed: bool,
    // The picker.
    tab: bool, all: Option<Result<Vec<(Source, Option<Image>)>, String>>, pick: String, tall: f64,
}
const SIZES: [(i64, &str); 5] = [(0, "Source"), (1440, "1440p"), (1080, "1080p"), (720, "720p"), (480, "480p")];
const RATES: [i64; 4] = [5, 15, 30, 60];
fn size_name(h: i64) -> &'static str { SIZES.iter().find(|s| s.0 == h).map_or("Source", |s| s.1) }

impl App {
    pub fn sharing(&self) -> bool { matches!(self.x.share.now, Live::On(_)) }
    fn share_size(&self) -> (i64, i64) { (self.own("share", "sendRes", 1080), self.own("share", "sendFps", 30)) }

    // ── Starting and stopping ────────────────────────────────────────────────

    pub fn share_toggle(&mut self) { if self.x.share.now != Live::Off { self.share_stop(); } else { self.share_open(); } }
    fn share_open(&mut self) {
        let Some(c) = &self.call else { return self.toast("Join a voice channel to share your screen") };
        if c.stage != Stage::On { return self.toast("The call isn’t connected yet"); }
        if self.in_call_here() && !self.can(menu::perm::VIDEO) { return self.toast("You don’t have permission to share your screen on this server"); }
        share::choosing();
        self.x.pop_scroll = 0.0;
        self.x.share.pick = self.x.share.want.as_ref().filter(|_| self.sharing()).map(|w| w.id.clone()).unwrap_or_default();
        self.x.share.all = None;
        self.dialog = Some(Dialog::Share);
        self.focus(None);
        self.share_look();
    }
    fn share_look(&self) {
        let post = self.post.clone();
        std::thread::spawn(move || post(Note::Sources(match share::unavailable() { Some(e) => Err(e), None => share::list() })));
    }
    pub fn share_found(&mut self, r: Result<Vec<Source>, String>) {
        let s = &mut self.x.share;
        let r = r.map(|v| v.into_iter().map(|mut s| { let i = s.look.take().map(|(p, w, h)| Image::new(p, w, h)); (s, i) }).collect::<Vec<_>>());
        // With one thing to pick, it's picked.
        if let Ok(v) = &r { if !v.iter().any(|x| x.0.id == s.pick) { s.pick = if v.len() == 1 { v[0].0.id.clone() } else { String::new() }; } }
        s.all = Some(r);
    }
    fn share_go(&mut self, id: &str, name: String, window: bool) {
        let (h, fps) = self.share_size();
        let w = Want { id: id.into(), name, window, height: h.max(0) as usize, fps: fps.clamp(1, 120) as u32, encoder: self.prefs.get("audio").s("camEncoder"), sound: self.own("share", "sound", 1) != 0, resume: self.own("share", "resume", 1) != 0 };
        if !self.sharing() { self.x.share.now = Live::Starting; }
        self.x.share.want = Some(w.clone());
        (self.x.share.sound, self.x.share.at) = (false, "focused");
        self.send(Cmd::Share(Some(w)));
        self.dirty = true;
    }
    pub fn share_stop(&mut self) { self.send(Cmd::Share(None)); self.share_ended(); }
    fn share_ended(&mut self) {
        let on = self.sharing();
        self.share_over();
        if on { self.sound("webcam_stop"); }
        let id = format!(">{}", self.me);
        if self.x.stage.full.as_ref() == Some(&id) { self.stage_do("tile-full", &id); }
        self.stage_gone(&id);
        self.dirty = true;
    }
    /// The call's over, and this with it.
    pub fn share_over(&mut self) { let s = &mut self.x.share; (s.now, s.want, s.sound, s.listed) = (Live::Off, None, false, false); s.viewers.clear(); }
    pub fn share_said(&mut self, s: State) {
        if self.x.share.now == Live::Off { return; }
        match s {
            State::On(i) => { if !self.sharing() { self.sound("webcam_start"); } self.x.share.now = Live::On(i); }
            State::Off(why) => { self.share_ended(); if !why.is_empty() { self.toast(format!("Your stream stopped: {why}")); } }
            State::Sound(Ok(on)) => self.x.share.sound = on,
            State::Sound(Err(e)) => { self.x.share.sound = false; self.toast(format!("Sharing without sound: {e}")); }
            State::Window(w) => { if w == "minimized" && self.x.share.at != w { self.toast("Your shared window is minimised, so your stream is paused on its last picture. Bring it back up to go on."); } self.x.share.at = w; }
            State::Notice(t) => self.toast(t),
        }
        self.dirty = true;
    }
    pub fn share_viewers(&mut self, v: Vec<String>) { self.x.share.viewers = v; self.dirty = true; }
    /// The same thing, at another size or rate.
    fn share_again(&mut self) { if let Some(w) = self.x.share.want.clone() { self.share_go(&w.id, w.name, w.window); } }

    /// What's wrong with where the shared window is.
    fn share_warn(&self) -> Option<(&'static str, &'static str, bool)> {
        if !self.sharing() { return None; }
        match self.x.share.at {
            "background" => Some(("Window out of focus", "some apps only keep your stream moving while they’re in front", false)),
            "minimized" => Some(("Window minimised", "your stream is paused on its last picture", true)),
            _ => None,
        }
    }
    pub fn share_button(&mut self, b: Rect, on: bool) {
        let (live, hot, warn) = (self.x.share.now != Live::Off, on && self.hot(b), self.share_warn());
        let c = match warn { Some((_, _, true)) => RED, Some(_) => YELLOW, None if live => GREEN, _ => ink() };
        self.g.round(b, 8.0, bg3());
        if live { self.g.round(b, 8.0, fade(c, 0.22)); }
        if hot { self.g.round(b, 8.0, fade(WHITE, 0.07)); }
        self.g.icon(if live { "stop_screen_share" } else { "screen_share" }, b.mid().0 - 10.0, b.mid().1 - 10.0, 20.0, if on { c } else { fade(c, 0.4) });
        if on { let t = match (&self.x.share.now, warn) { (_, Some((a, b, _))) => format!("{a}: {b}"), (Live::Off, _) => "Share your screen".into(), (Live::Starting, _) => "Starting your stream…".into(), _ => "Stop sharing (right-click for more)".into() }; self.hits.push(Hit { at: self.g.clip().meet(&b), act: say("share", ""), cursor: Cursor::Hand, tip: t.into() }); }
    }
    pub fn share_menu(&self) -> Vec<Item> {
        if !self.sharing() { return vec![it("Share Your Screen", "screen_share", say("share-open", ""))]; }
        let w = self.x.share.want.clone().unwrap_or_default();
        let mut v = vec![it("Change Stream", "screen_share", say("share-open", "")), it("Stop Streaming", "stop_screen_share", say("share", "")), divider(), it("Stream Audio", "", say("share-sound", "")).check(w.sound), divider(), head("Resolution")];
        v.extend(SIZES.map(|(h, n)| it(n, "", say("share-res", h.to_string())).check(w.height as i64 == h)));
        v.extend([divider(), head("Frame rate")]);
        v.extend(RATES.map(|f| it(format!("{f} fps"), "", say("share-fps", f.to_string())).check(w.fps as i64 == f)));
        v
    }
    /// The picker's two lists.
    fn share_list(&self, what: &str) -> Option<Vec<Item>> {
        let (h, f) = self.share_size();
        Some(match what { "sp-res" => SIZES.iter().map(|s| it(s.1, if s.0 == h { "check" } else { "" }, say("sp-res", s.0.to_string()))).collect(), "sp-fps" => RATES.iter().map(|x| it(format!("{x} fps"), if *x == f { "check" } else { "" }, say("sp-fps", x.to_string()))).collect(), _ => return None })
    }
    fn share_set(&mut self, k: &str, v: i64) { self.prefs.at("share").set(k, v); self.save_prefs(); }
    pub fn share_do(&mut self, what: &str, arg: &str) -> bool {
        let n = arg.parse::<i64>().unwrap_or(0);
        match what {
            "share" => self.share_toggle(),
            "list" => { let Some(v) = self.share_list(arg) else { return false }; let h = self.hits.iter().find(|h| h.act == say("list", arg)).map_or(r(0.0, 0.0, 0.0, 0.0), |h| h.at); self.show_menu(v, (h.x, h.bottom() + 4.0)); }
            "share-open" => self.share_open(),
            "share-res" => { self.share_set("sendRes", n); self.share_again(); }
            "share-fps" => { self.share_set("sendFps", n); self.share_again(); }
            "share-sound" => if let Some(w) = &mut self.x.share.want { w.sound = !w.sound; let on = w.sound; self.send(Cmd::ShareSound(on)); self.share_set("sound", on as i64); },
            "share-look" => {
                self.x.share.look = !self.x.share.look;
                let id = format!(">{}", self.me);
                if !self.x.share.look { if self.x.stage.full.as_ref() == Some(&id) { self.stage_do("tile-full", &id); } self.stage_gone(&id); }
            }
            "share-who" => self.x.share.listed = !self.x.share.listed,
            "sp-res" => self.share_set("sendRes", n),
            "sp-fps" => self.share_set("sendFps", n),
            "sp-sound" => { let on = self.own("share", "sound", 1) == 0; self.share_set("sound", on as i64); }
            "sp-tab" => { self.x.share.tab = arg == "1"; self.x.pop_scroll = 0.0; }
            "sp-again" => { self.x.share.all = None; share::choosing(); self.share_look(); }
            "sp-pick" => {
                // Twice quickly: that's it.
                if self.x.share.pick == arg && self.x.stage.twice(&format!("sp {arg}")) { return self.share_do("sp-go", ""); }
                self.x.share.pick = arg.into();
            }
            "sp-go" => {
                let Some((id, name, window)) = self.x.share.all.as_ref().and_then(|r| r.as_ref().ok()).and_then(|v| v.iter().find(|s| s.0.id == self.x.share.pick)).map(|s| (s.0.id.clone(), s.0.name.clone(), s.0.window)) else { return true };
                self.act(Act::CloseDialog);
                self.share_go(&id, name, window);
            }
            _ => return false,
        }
        self.dirty = true;
        true
    }

    // ── What to share ────────────────────────────────────────────────────────

    pub fn paint_share(&mut self, a: Rect) {
        let w = 760f64.min(a.w * 0.95);
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - 290.0).max(a.y + 6.0).floor(), w, 580f64.min(a.h - 12.0));
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, theme::line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let (x, w) = (b.x + 26.0, b.w - 52.0);
        self.g.text("Share your screen", x, b.y + 24.0, st(19.2, 700), strong());
        let both = share::windows();
        let tab = self.x.share.tab && both;
        let (mut tx, ty) = (x, b.y + 60.0);
        for (i, n) in ["Screens", "Applications"].iter().enumerate().take(1 + both as usize) {
            let on = tab == (i == 1);
            let l = self.g.layout(n, st(13.6, 600), &[]);
            let q = r(tx, ty, l.w + 28.0, 32.0);
            if on || self.hot(q) { self.g.round(q, 6.0, if on { bg3() } else { fade(bg3(), 0.5) }); }
            self.g.draw(&l, q.x + 14.0, q.mid().1 - l.h / 2.0, if on { strong() } else { muted() });
            self.hit(q, say("sp-tab", i.to_string()), Cursor::Hand, "");
            tx += q.w + 6.0;
        }
        self.tool("refresh", r(b.right() - 58.0, ty, 32.0, 32.0), 20.0, muted(), say("sp-again", ""), "Look again");
        let q = r(x, ty + 42.0, w, b.bottom() - ty - 42.0 - 148.0);
        self.g.push(q);
        let all = self.x.share.all.take();
        let none = |t: &str, s: &mut App| { let l = s.g.layout(t, st(14.0, 400).wrap(q.w - 80.0, 20.0), &[]); s.g.draw(&l, q.mid().0 - l.w / 2.0, q.mid().1 - l.h / 2.0, muted()); };
        match &all {
            None => none("Looking for screens and windows…", self),
            Some(Err(e)) => none(e, self),
            Some(Ok(v)) => {
                let v: Vec<_> = v.iter().filter(|s| s.0.window == tab).collect();
                if v.is_empty() { none(if tab { "No application windows to share. Open the one you want, then look again." } else { "No screens found." }, self); }
                let n = ((q.w + 10.0) / 220.0).floor().max(1.0);
                let cw = ((q.w - (n - 1.0) * 10.0) / n).floor();
                let ch = ((cw - 16.0) * 9.0 / 16.0).floor() + 58.0;
                self.x.share.tall = (v.len() as f64 / n).ceil() * (ch + 10.0);
                self.x.pop_scroll = self.x.pop_scroll.min((self.x.share.tall - q.h).max(0.0));
                for (i, (s, pic)) in v.into_iter().enumerate() {
                    let c = r(q.x + (i as f64 % n) * (cw + 10.0), q.y + (i as f64 / n).floor() * (ch + 10.0) - self.x.pop_scroll, cw, ch);
                    if c.bottom() < q.y || c.y > q.bottom() { continue; }
                    let on = self.x.share.pick == s.id;
                    self.g.round(c, 8.0, if self.hot(c) { bg3() } else { bg0() });
                    if on { self.g.border(c, 8.0, 2.0, accent()); }
                    let t = r(c.x + 8.0, c.y + 8.0, c.w - 16.0, c.h - 58.0);
                    self.g.round(t, 5.0, 0x000000ff);
                    match pic { Some(p) => { let z = (t.w / p.w).min(t.h / p.h); let (pw, ph) = (p.w * z, p.h * z); self.g.image(p, r(t.mid().0 - pw / 2.0, t.mid().1 - ph / 2.0, pw, ph), 3.0, 1.0); } None => self.g.icon("screen_share", t.mid().0 - 17.0, t.mid().1 - 17.0, 34.0, fade(muted(), 0.6)) }
                    let about = if s.window { [s.app.as_str(), s.note.as_str()].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" · ") } else if s.w == 0 { s.app.clone() } else { format!("{}×{}{}", s.w, s.h, if s.main { " · Main screen" } else { "" }) };
                    self.g.textc(&s.name, c.x + 10.0, c.bottom() - 32.0, st(13.6, 700).max(c.w - 20.0), strong());
                    self.g.textc(&about, c.x + 10.0, c.bottom() - 14.0, st(12.0, 400).max(c.w - 20.0), muted());
                    self.hit(c, say("sp-pick", s.id.clone()), Cursor::Hand, "");
                }
            }
        }
        let ready = matches!(&all, Some(Ok(v)) if v.iter().any(|s| s.0.id == self.x.share.pick));
        let window = match &all { Some(Ok(v)) => v.iter().find(|s| s.0.id == self.x.share.pick).map_or(tab, |s| s.0.window), _ => tab };
        self.x.share.all = all;
        self.g.pop();
        // How.
        let (h, f) = self.share_size();
        let y = b.bottom() - 136.0;
        for (i, (t, what, v)) in [("RESOLUTION", "sp-res", size_name(h).to_string()), ("FRAME RATE", "sp-fps", format!("{f} fps"))].into_iter().enumerate() {
            let x = x + i as f64 * 164.0;
            self.g.text(t, x, y, st(11.8, 700).spacing(0.25), muted());
            self.choice(r(x, y + 18.0, 150.0, 34.0), &v, what, true);
        }
        let t = format!("{}{}", if f >= 60 { "60 fps is smooth for games and video, and takes more upload. " } else if f <= 15 { "Fine for slides and documents. " } else { "" }, if h == 0 { "Source sends it at its full size." } else { "Scaled down if it’s bigger, never up." });
        let l = self.g.layout(&t, st(12.2, 400).wrap((w - 344.0).max(80.0), 17.0), &[]);
        self.g.draw(&l, x + 344.0, y + 35.0 - l.h / 2.0, muted());
        let on = self.own("share", "sound", 1) != 0;
        let by = b.bottom() - 56.0;
        self.tick(x, by + 6.0, 130.0, "Share sound", on, false, say("sp-sound", ""));
        let l = self.g.layout(share::sound_note(window), st(12.0, 400).wrap((w - 340.0).max(80.0), 16.0), &[]);
        self.g.draw(&l, x + 122.0, by + 16.0 - l.h / 2.0, muted());
        self.button("Cancel", r(b.right() - 222.0, by, 88.0, 34.0), 13.6, bg3(), ink(), Act::CloseDialog);
        let go = r(b.right() - 126.0, by, 100.0, 34.0);
        let n = if self.sharing() { "Switch" } else { "Go Live" };
        if ready { self.button(n, go, 13.6, accent(), WHITE, say("sp-go", "")); } else { self.g.round(go, 6.0, fade(accent(), 0.4)); self.g.centre(n, go, st(13.6, 600), fade(WHITE, 0.6)); }
    }

    // ── Your own stream's tile ───────────────────────────────────────────────

    /// Its controls: in the middle, or in the corner once there's a picture.
    /// Gives how much of the bottom edge they take.
    pub fn share_tile(&mut self, a: Rect, inside: Rect, still: bool) -> f64 {
        let (Live::On(i), Some(w)) = (self.x.share.now.clone(), self.x.share.want.clone()) else { return 0.0 };
        let (look, small, mut taken) = (self.x.share.look, a.h < 130.0, 0.0);
        let name = if w.window { w.name.clone() } else if w.name == "Screen or window" || w.name == "Your screen" { "your screen".into() } else { w.name.clone() };
        let all = [(if look { "Hide preview" } else { "Show preview" }, if look { "visibility_off" } else { "visibility" }, "share-look"), ("Change", "screen_share", "share-open"), ("Stop sharing", "stop_screen_share", "share")];
        let wide = |t: &str| t.len() as f64 * 7.2 + 22.0;
        let room = all.iter().map(|b| wide(b.0)).sum::<f64>() + 12.0;
        if look {
            if still { return 0.0; }
            // (Pictures of them where there's no room for words beside the name.)
            let words = a.w > room + 190.0;
            taken = if words { room } else { 102.0 } + 8.0;
            let mut x = inside.right() - taken;
            for (t, icon, what) in all {
                let b = r(x, inside.bottom() - 36.0, if words { wide(t) } else { 30.0 }, 28.0);
                let hot = self.hot(b);
                self.g.round(b, 6.0, match (what, hot) { ("share", true) => rgb(0xe04038), ("share", _) => rgb(0xc9302c), (_, true) => 0x000000d1, _ => 0x00000099 });
                if words { self.g.centre(t, b, st(12.8, 700), WHITE); } else { self.g.icon(icon, b.x + 6.5, b.y + 5.5, 17.0, WHITE); }
                self.hit(b, say(what, ""), Cursor::Hand, if words { "" } else { t });
                x += b.w + 6.0;
            }
        } else {
            self.g.shade(a, 0.0, rgb(0x232a36), rgb(0x0b0d11), true);
            let cx = a.mid().0;
            let mut y = a.mid().1 - if small { 22.0 } else { 52.0 };
            if !small { self.g.icon("screen_share", cx - 14.0, y, 28.0, 0xffffffd9); y += 36.0; }
            let mid = |s: &mut App, t: &str, z: f64, weight: i32, c: Col, y: f64| { let l = s.g.layout(t, st(z, weight).max(a.w - 24.0), &[]); s.g.draw(&l, cx - l.w / 2.0, y, c); };
            mid(self, &format!("You’re sharing {name}"), 13.8, 600, 0xffffffe6, y);
            y += 20.0;
            if a.w > 250.0 && !small { mid(self, &format!("{}×{} · {} fps · {}", i.w, i.h, i.fps, if self.x.share.sound { "with sound" } else { "no sound" }), 12.0, 400, 0xffffff99, y); y += 20.0; }
            let n = if a.w > room + 16.0 { 0 } else { 2 };
            let mut x = cx - if n == 0 { room } else { wide(all[2].0) } / 2.0;
            for (t, _, what) in &all[n..] { let b = r(x, y + 4.0, wide(t), 28.0); self.button(t, b, 12.8, if *what == "share" { rgb(0xc9302c) } else { 0x00000080 }, WHITE, say(what, "")); x += b.w + 6.0; }
        }
        // Who's watching.
        let v = self.x.share.viewers.clone();
        let l = self.g.layout(&v.len().to_string(), st(12.8, 700), &[]);
        let c = r(a.right() - l.w - 46.0, a.y + 8.0, l.w + 38.0, 26.0);
        self.g.round(c, 13.0, if self.hot(c) { 0x000000d9 } else { 0x000000a6 });
        let col = if v.is_empty() { 0xffffff80 } else { WHITE };
        self.g.icon("visibility", c.x + 9.0, c.y + 5.0, 16.0, col);
        self.g.draw(&l, c.x + 29.0, c.mid().1 - l.h / 2.0, col);
        self.hit(c, say("share-who", ""), Cursor::Hand, if v.is_empty() { "Nobody is watching yet" } else { "Who’s watching" });
        if self.x.share.listed && !v.is_empty() {
            let h = (v.len() as f64 * 26.0 + 12.0).min(a.h - 50.0);
            let q = r(a.right() - 188.0, a.y + 40.0, 180.0, h);
            self.g.round(q, 8.0, 0x111318f2);
            self.g.push(q);
            for (i, u) in v.iter().enumerate() { let y = q.y + 6.0 + i as f64 * 26.0; self.avatar(u, q.x + 8.0, y + 3.0, 20.0, 10.0, 1.0); let n = self.display(u); self.g.textc(&n, q.x + 36.0, y + 13.0, st(13.0, 600).max(q.w - 44.0), WHITE); }
            self.g.pop();
        }
        if let Some((t, more, bad)) = self.share_warn().filter(|_| a.w > 200.0) {
            let l = self.g.layout(&if a.w > 420.0 { format!("{t}: {more}") } else { t.to_string() }, st(12.0, 600).max(a.w - 150.0), &[]);
            let b = r(a.x + 8.0, a.y + 8.0, l.w + 42.0, 26.0);
            let (c, bg) = if bad { (rgb(0xffb3b3), 0x1e0a0ad9) } else { (rgb(0xffd27a), 0x141006d1) };
            self.g.round(b, 6.0, bg);
            self.g.icon("warning", b.x + 10.0, b.y + 5.5, 15.0, c);
            self.g.draw(&l, b.x + 32.0, b.mid().1 - l.h / 2.0, c);
        }
        taken
    }
}
