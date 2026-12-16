//! Your camera in the window: the button that turns it on, and its part of
//! Settings › Voice & Video. Opening and sending it is call/camera.rs.

use super::menu::{it, say, Item};
use super::settings::Pen;
use super::*;
use crate::call::{camera::{self, Info, Mode, State, Want}, video};

#[derive(Clone, PartialEq, Default)]
pub enum Cam { #[default] Off, Starting, On(Info) }
#[derive(Default)]
pub struct Camera {
    pub now: Cam, /** In settings, only for you; and its picture. */ look: Cam, pub pic: Option<Image>,
    /** What either was last started with. */ with: Option<Want>,
    /** Settings: the camera that'd be used, its sizes, and what could encode it: (id, name, why not). */ can: Option<(String, Result<Vec<Mode>, String>)>, encoders: Vec<(&'static str, String, String)>,
}
pub type Known = (String, Result<Vec<Mode>, String>, Vec<(&'static str, String, String)>);

fn size_name(w: usize, h: usize) -> String {
    let n = match h { 2160 => "4K", 1440 => "1440p", 1080 => "1080p", 720 => "720p", 480 => "480p", 360 => "360p", 240 => "240p", _ => "" };
    if n.is_empty() || w * 10 <= h * 17 { format!("{w}×{h}") } else { format!("{w}×{h} ({n})") }
}

impl App {
    fn camera_want(&self) -> Want {
        let a = self.prefs.get("audio");
        Want { id: a.s("camera"), size: a.s("camSize").split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or_default(), fps: a.i("camFps").clamp(0, 240) as u32, encoder: a.s("camEncoder"), again: false }
    }
    pub fn camera_toggle(&mut self) {
        if self.x.cam.now != Cam::Off { self.camera_off(true); return; }
        let Some(c) = &self.call else { return self.toast("Join a voice channel to turn on your camera") };
        if c.stage != Stage::On { return self.toast("The call isn’t connected yet"); }
        if self.in_call_here() && !self.can(menu::perm::VIDEO) { return self.toast("You don’t have permission to use video on this server"); }
        self.camera_start();
    }
    fn camera_start(&mut self) {
        self.camera_look(false);
        let w = self.camera_want();
        self.x.cam.with = Some(w.clone());
        self.x.cam.now = Cam::Starting;
        self.send(Cmd::Camera(Some(w)));
        self.dirty = true;
    }
    fn camera_off(&mut self, say: bool) {
        let on = matches!(std::mem::take(&mut self.x.cam.now), Cam::On(_));
        if say { self.send(Cmd::Camera(None)); }
        if on { self.sound("webcam_stop"); }
        self.stage_own_gone();
        self.dirty = true;
    }
    /// The call's over, and the camera with it.
    pub fn camera_over(&mut self) { self.x.cam.now = Cam::Off; }
    pub fn camera_said(&mut self, s: State) {
        match s {
            State::On(i) => { if self.x.cam.now == Cam::Off { return; } if !matches!(self.x.cam.now, Cam::On(_)) { self.sound("webcam_start"); } self.x.cam.now = Cam::On(i); }
            State::Off(why) => { if self.x.cam.now == Cam::Off { return; } self.camera_off(false); if !why.is_empty() { self.toast(why); } }
        }
    }
    /// A setting's changed: one that's on goes over to it.
    pub fn camera_changed(&mut self) {
        let w = self.camera_want();
        if self.x.cam.with.as_ref().is_none_or(|o| *o == w) { return; }
        if self.x.cam.now != Cam::Off { self.x.cam.with = Some(w.clone()); self.send(Cmd::Camera(Some(w))); } else if self.x.cam.look != Cam::Off { self.camera_look(true); }
    }
    pub fn camera_button(&mut self, b: Rect, on: bool) {
        let (cam, hot) = (self.x.cam.now != Cam::Off, on && self.hot(b));
        self.g.round(b, 8.0, bg3());
        if cam { self.g.round(b, 8.0, fade(GREEN, 0.22)); }
        if hot { self.g.round(b, 8.0, fade(WHITE, 0.07)); }
        let c = if cam { GREEN } else { ink() };
        self.g.icon(if cam { "videocam" } else { "videocam_off" }, b.mid().0 - 10.0, b.mid().1 - 10.0, 20.0, if on { c } else { fade(c, 0.4) });
        if on { self.hit(b, say("camera", ""), Cursor::Hand, match self.x.cam.now { Cam::Off => "Turn on camera", Cam::Starting => "Starting camera…", _ => "Turn off camera" }); }
    }

    // ── Settings ─────────────────────────────────────────────────────────────

    /// Finds out what the camera can do (and the encoders, which takes a moment).
    pub fn camera_ask(&mut self, again: bool) {
        self.x.cam.can = None;
        let (id, post) = (self.camera_want().id, self.post.clone());
        std::thread::spawn(move || {
            let all = camera::list();
            let Some(c) = all.iter().find(|c| c.0 == id).or(all.first()) else { return post(Note::Camera((String::new(), Ok(vec![]), vec![]))) };
            let m = camera::modes(&c.0, again);
            post(Note::Camera((c.0.clone(), m.clone(), vec![])));
            post(Note::Camera((c.0.clone(), m, camera::encoders())));
        });
    }
    pub fn camera_known(&mut self, k: Known) { self.x.cam.can = Some((k.0, k.1)); if !k.2.is_empty() { self.x.cam.encoders = k.2; } }
    pub fn camera_looked(&mut self, s: State) {
        if self.x.cam.look == Cam::Off { return; }
        match s { State::On(i) => self.x.cam.look = Cam::On(i), State::Off(why) => { self.x.cam.look = Cam::Off; self.x.cam.pic = None; if !why.is_empty() { self.toast(why); } } }
    }
    pub fn camera_look(&mut self, on: bool) {
        if on {
            if self.x.cam.now != Cam::Off { return self.toast("Your camera’s already on in the call: your own tile shows what everyone sees"); }
            let w = self.camera_want();
            self.x.cam.with = Some(w.clone());
            self.x.cam.look = Cam::Starting;
            self.send(Cmd::CameraLook(Some(w)));
        } else if self.x.cam.look != Cam::Off {
            self.x.cam.look = Cam::Off;
            self.send(Cmd::CameraLook(None));
        }
        self.x.cam.pic = None;
        self.dirty = true;
    }
    /// It goes off when you leave the page.
    pub fn camera_timers(&mut self) { if self.x.cam.look != Cam::Off && self.set.as_ref().is_none_or(|s| s.page != "voice") { self.camera_look(false); } }
    /// A picture for settings; whether there's a new one.
    pub fn camera_pic(&mut self) -> bool {
        if self.x.cam.look == Cam::Off { return false; }
        let Some(p) = video::show(&(String::new(), false)).take() else { return false };
        self.x.cam.pic = Some(Image::new(p.px, p.w, p.h));
        true
    }
    fn camera_mode(&self) -> Option<(Mode, u32)> { let w = self.camera_want(); camera::choose(self.x.cam.can.as_ref()?.1.as_ref().ok()?, w.size, w.fps) }

    pub fn camera_page(&mut self, p: &mut Pen) {
        self.sub(p, "Video");
        self.tag(p, "Camera");
        let d = self.device("camera", 2);
        self.choice(r(p.x, p.y, p.w, 37.0), &d, "camera", true);
        p.y += 55.0;
        let (m, w) = (self.camera_mode(), ((p.w - 12.0) * 2.0 / 3.0).floor());
        let mut q = Pen { x: p.x + w + 12.0, w: p.w - w - 12.0, ..*p };
        self.tag(&mut q, "Frame rate");
        self.tag(p, "Resolution");
        self.choice(r(p.x, p.y, w, 37.0), &m.as_ref().map_or("…".into(), |m| size_name(m.0.w, m.0.h)), "cam-size", m.is_some());
        self.choice(r(q.x, p.y, q.w, 37.0), &m.as_ref().map_or("…".into(), |m| format!("{} fps", m.1)), "cam-fps", m.is_some());
        p.y += 45.0;
        let t = match &self.x.cam.can {
            None => "Asking the camera what it can do…".into(),
            Some((id, _)) if id.is_empty() => "Plug in a camera, then press Re-check.".into(),
            Some((_, Err(e))) => e.clone(),
            Some((_, Ok(v))) => format!("{} size{} supported by this camera. Nothing else is ever asked of it.", v.len(), if v.len() == 1 { "" } else { "s" }),
        };
        self.say(p, &t);
        p.y += 12.0;
        // What it sees.
        let b = r(p.x, p.y, p.w.min(420.0), (p.w.min(420.0) * 9.0 / 16.0).round());
        let (on, k) = (self.x.cam.look != Cam::Off, self.scale());
        self.g.round(b, 8.0, bg0());
        self.g.push_round(b, 8.0);
        if on { video::show(&(String::new(), false)).room((b.w * k).round() as usize, (b.h * k).round() as usize); }
        match &self.x.cam.pic {
            Some(i) if on => { self.g.rect(b, 0x000000ff); let (w, h) = (i.w / k, i.h / k); self.g.image(i, r(b.x + (b.w - w) / 2.0, b.y + (b.h - h) / 2.0, w, h), 0.0, 1.0); }
            _ => { self.g.icon("videocam", b.mid().0 - 16.0, b.mid().1 - 26.0, 32.0, muted()); self.g.centre(if on { "Starting…" } else { "Camera preview" }, r(b.x, b.mid().1 + 8.0, b.w, 18.0), st(13.1, 400), muted()); }
        }
        self.g.pop();
        self.g.border(b, 8.0, 1.0, theme::line());
        p.y += b.h + 10.0;
        let w = self.grey(p.x, p.y, if on { "Stop Preview" } else { "Test Camera" }, if on { "videocam_off" } else { "videocam" }, say("cam-look", ""), true);
        self.grey(p.x + w + 8.0, p.y, "Re-check", "refresh", say("cam-again", ""), true);
        p.y += 50.0;
        self.tag(p, "Encoder");
        let e = self.camera_want().encoder;
        let n = self.x.cam.encoders.iter().find(|x| x.0 == e).or(self.x.cam.encoders.first()).map_or("…".into(), |x| x.1.clone());
        self.choice(r(p.x, p.y, p.w, 37.0), &n, "cam-enc", !self.x.cam.encoders.is_empty());
        p.y += 50.0;
        let on = self.own("audio", "selfView", 1) != 0;
        self.check(p, "Show my own camera in calls", on, "v-selfView");
        p.y += 5.0;
        let on = self.own("audio", "videoStats", 0) != 0;
        self.check(p, "Show video stats on camera tiles", on, "v-videoStats");
        p.y += 5.0;
        self.say(p, "Turn your camera on during a call with the button under the channel’s name, or a keybind. You see yourself as in a mirror; everyone else sees you the right way round.");
    }
    /// The choices in one of its lists.
    pub fn camera_list(&self, what: &str) -> Option<Vec<Item>> {
        let pick = |k: &str, v: String, n: String, on: bool| it(n, if on { "check" } else { "" }, say("cam-set", format!("{k}\0{v}")));
        let now = self.camera_mode();
        Some(match what {
            "cam-size" => self.x.cam.can.as_ref()?.1.as_ref().ok()?.iter().map(|m| pick("camSize", format!("{}x{}", m.w, m.h), size_name(m.w, m.h), now.as_ref().is_some_and(|n| (n.0.w, n.0.h) == (m.w, m.h)))).collect(),
            "cam-fps" => { let n = now?; camera::rates(n.0.fps).into_iter().map(|f| pick("camFps", f.to_string(), format!("{f} fps"), f == n.1)).collect() }
            "cam-enc" => { let e = self.camera_want().encoder; self.x.cam.encoders.iter().map(|x| pick("camEncoder", x.0.into(), if x.2.is_empty() { x.1.clone() } else { format!("{}: {}", x.1, x.2) }, x.0 == e || e.is_empty() && x.0 == "auto").off(!x.2.is_empty())).collect() }
            _ => return None,
        })
    }
    pub fn camera_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "camera" => self.camera_toggle(),
            "cam-look" => { let on = self.x.cam.look == Cam::Off; self.camera_look(on); }
            "cam-again" => { self.camera_ask(true); self.devices_again(); }
            "cam-set" => { let (k, v) = arg.split_once('\0').unwrap_or_default(); let k = k.to_string(); if k == "camFps" { self.own_set("audio", &k, v.parse::<i64>().unwrap_or(30)); } else { self.own_set("audio", &k, v); } }
            _ => return false,
        }
        true
    }
}
