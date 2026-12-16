//! Calls in the window: the bar at the bottom of the channel list, who's in
//! each channel and who's talking, and the keys that work from anywhere.

use super::*;
use super::menu::{head, it, line as divider, perm, say};
use crate::call::audio;
use std::sync::atomic::Ordering::Relaxed;

/// What a moderator's done, rather than the person themselves.
const PURPLE: Col = rgb(0xc77dff);

/// Keys held down anywhere, for the keybinds.
#[derive(Default)]
pub struct Binds { on: Vec<bool>, /** When the microphone shuts after push to talk. */ shut: Option<Instant>, watch: Option<Arc<Mutex<(Vec<String>, bool)>>>, /** Hearing yourself, in settings. */ pub test: bool, devices: Option<(String, String)> }

impl App {
    /// The channel of a call you're in on another device.
    /// Whether the call's on the server that's on screen.
    fn call_here(&self) -> bool { self.screen == Screen::Chat && self.call.as_ref().is_some_and(|c| c.domain == self.domain) }
    fn elsewhere(&self) -> Option<String> { if self.call.is_some() { return None; } self.voice.iter().find(|b| b.1.contains(&self.me)).map(|b| b.0.clone()) }
    fn grows(&self) -> bool { self.client.get("ringStyle").str() == "grow" }

    /// How far a ring's come in, from 0 to 1.
    fn ring(&mut self, u: &str, on: bool) -> f64 {
        let full = on as i64 as f64;
        let Some(at) = self.talking.get(u).map(|t| t.1).filter(|_| self.smooth() && self.client.get("ringStyle").str() != "instant") else { return full };
        let k = at.elapsed().as_secs_f64() / if self.grows() { 0.14 } else { 0.28 };
        if k >= 1.0 { return full; }
        self.x.motion.on = true;
        if on { k } else { 1.0 - k }
    }
    /// Everyone in a voice channel; gives where the next thing goes.
    pub fn occupants(&mut self, board: &str, w: Rect, mut y: f64) -> f64 {
        let back = self.calls.back_soon.get(board).cloned().unwrap_or_default();
        let mut all: Vec<String> = self.voice.get(board).into_iter().flatten().chain(&back).cloned().collect();
        all.sort_by_key(|u| u.to_lowercase());
        all.dedup();
        for u in all {
            let gone = back.contains(&u);
            let o = r(w.x + 38.0, y, w.w - 44.0, 24.0);
            if self.hot(o) { self.g.round(o, 4.0, bg3()); }
            let (cx, cy) = (w.x + 54.0, y + 12.0);
            // The ring: there and gone at once, faded, or as big as they're loud.
            let on = !gone && self.talking.get(&u).is_some_and(|t| t.0);
            let k = self.ring(&u, on);
            if k > 0.01 {
                let q = if self.grows() { 10.0 + k * (2.0 + 3.0 * audio::loudness(if u == self.me { "" } else { &u })) } else { 12.0 };
                self.g.circle(cx, cy, q, fade(GREEN, if self.grows() { 1.0 } else { k }));
                if !self.grows() { self.g.circle(cx, cy, 10.5, if self.hot(o) { bg3() } else { bg1() }); }
            }
            self.avatar(&u, cx - 10.0, y + 2.0, 20.0, 10.0, if gone { 0.5 } else { 1.0 });
            // How they are, from the right.
            let (muted_, deaf) = if u == self.me && self.call_here() { self.hushed } else { self.calls.mutes.get(&u).copied().unwrap_or_default() };
            let (smuted, sdeaf) = self.calls.server.get(&u).copied().unwrap_or_default();
            let mut x = w.right() - 24.0;
            for (is, icon, c) in [(deaf || sdeaf, "headset_off", if sdeaf { PURPLE } else { RED }), (muted_ || smuted, "mic_off", if smuted { PURPLE } else { RED }), (self.prefs.get("people").get(&u).b("muted"), "volume_off", RED)] {
                if is { self.g.icon(icon, x, y + 4.0, 16.0, if gone { fade(c, 0.5) } else { c }); x -= 18.0; }
            }
            if self.calls.cameras.contains(&u) { self.g.icon("videocam", x, y + 4.0, 16.0, muted()); x -= 18.0; }
            if self.calls.screens.contains(&u) { let b = r(x - 12.0, y + 6.0, 28.0, 13.0); self.g.round(b, 3.0, rgb(0xe5383b)); self.g.centre("LIVE", b, st(8.8, 800).spacing(0.3), WHITE); x -= 32.0; }
            let d = self.display(&u);
            self.g.textc(&d, w.x + 72.0, cy, st(13.6, 400).max(x + 12.0 - w.x - 72.0), if gone { fade(RED, 0.7) } else { muted() });
            self.hit(o, Act::Voice(u.clone()), Cursor::Hand, if gone { "Lost their connection — they may be back in a moment" } else { "" });
            y += 25.0;
        }
        y
    }

    /// How much taller a call makes the box at the bottom.
    pub fn bar_height(&mut self) -> f64 { let h = if self.call.is_some() { 96.0 } else if self.elsewhere().is_some() { 52.0 } else { 0.0 }; self.size("callbar", h, 180.0) }
    pub fn call_bar(&mut self, b: Rect) {
        let away = self.elsewhere();
        let Some((board, stage)) = self.call.as_ref().map(|c| (c.board.clone(), c.stage)).or(away.clone().map(|b| (b, Stage::On))) else { return };
        let (c, t) = match stage { _ if away.is_some() => (muted(), "On another device"), Stage::On => (GREEN, "Voice Connected"), Stage::Joining => (YELLOW, "Connecting…"), Stage::Back => (RED, "Reconnecting…") };
        self.g.push(b);
        self.g.rect(r(b.x + 1.0, b.bottom() - 1.0, b.w - 2.0, 1.0), line());
        let right = b.right() - if away.is_some() { 88.0 } else { 76.0 };
        let p = r(b.x + 5.0, b.y + 5.0, right - b.x - 9.0, 42.0);
        let hot = self.hot(p) && away.is_none();
        if hot { self.g.round(p, 6.0, bg3()); }
        self.g.icon(if away.is_some() { "devices" } else { "volume_up" }, b.x + 13.0, b.y + 15.0, 21.0, c);
        self.g.text(t, b.x + 44.0, b.y + 9.0, st(14.4, 700).max(right - b.x - 50.0), c);
        // On another server than the one on screen: which, and back to it.
        let there = self.call.as_ref().filter(|_| !self.call_here()).map(|c| (c.channel.clone(), c.server.clone(), c.domain.clone()));
        let name = there.as_ref().map_or_else(|| self.name_of_board(&board), |t| format!("{} · {}", t.0, t.1));
        self.g.text(&name, b.x + 44.0, b.y + 28.0, st(11.84, 400).max(right - b.x - 50.0), if hot { ink() } else { muted() });
        if away.is_some() {
            self.button("Join here", r(right, b.y + 12.0, 78.0, 28.0), 12.8, accent(), strong(), Act::Call(board));
        } else {
            let back = there.and_then(|t| self.servers.iter().position(|s| s.domain == t.2));
            match back { Some(i) => self.hit(p, Act::Join(i), Cursor::Hand, "Back to the call's server"), None => self.hit(p, Act::Do("call-who", String::new()), Cursor::Hand, "Who you're talking to, and the call's code") }
            let on = self.own("audio", "noiseSuppression", 1) != 0;
            self.tool("graphic_eq", r(right, b.y + 12.0, 28.0, 28.0), 20.0, if on { GREEN } else { muted() }, Act::Do("call-noise", String::new()), if on { "Noise suppression is on" } else { "Noise suppression is off" });
            let q = r(right + 33.0, b.y + 12.0, 28.0, 28.0);
            let c = if self.hot(q) { RED } else { muted() };
            self.tool("call_end", q, 20.0, c, Act::Do("call-end", String::new()), "Disconnect");
            let w = (b.w - 24.0) / 2.0;
            self.camera_button(r(b.x + 8.0, b.y + 52.0, w, 36.0), stage == Stage::On);
            self.share_button(r(b.x + 16.0 + w, b.y + 52.0, w, 36.0), stage == Stage::On);
        }
        self.g.pop();
    }
    /// The microphone and headphones beside your name; from the right.
    pub fn call_buttons(&mut self, x: f64, y: f64) {
        let (m, d) = self.hushed;
        let (sm, sd) = self.calls.server.get(&self.me).copied().unwrap_or_default();
        let c = |server: bool, own: bool| if server { PURPLE } else if own { RED } else { muted() };
        self.tool(if d || sd { "headset_off" } else { "headphones" }, r(x, y, 28.0, 28.0), 20.0, c(sd, d), Act::Do("deafen", String::new()), if sd { "A moderator deafened you" } else if d { "Undeafen" } else { "Deafen" });
        self.tool(if m || sm { "mic_off" } else { "mic" }, r(x - 32.0, y, 28.0, 28.0), 20.0, c(sm, m), Act::Do("mute", String::new()), if sm { "A moderator muted you" } else if m { "Unmute" } else { "Mute" });
    }

    /// Clicking a voice channel: into it, or out of the one you're in.
    pub fn call_click(&mut self, board: String) {
        if self.call_here() && self.call.as_ref().is_some_and(|c| c.board == board) { self.call_do("call-end"); return; }
        if !self.can(perm::CONNECT) { return self.toast("You don't have permission to join voice channels on this server"); }
        if self.offline { return self.toast("Not connected"); }
        self.hear();
        self.call = Some(Now { board: board.clone(), channel: self.name_of_board(&board), domain: self.domain.clone(), server: self.name.clone(), stage: Stage::Joining, code: String::new(), with: vec![] }); // (at once, not when it's answered)
        self.send(Cmd::Join(board));
    }
    fn set_hush(&mut self, m: bool, d: bool, what: &'static str) {
        self.hushed = (m, d);
        // (At once: the engine may be busy reaching another server.)
        audio::MUTED.store(m, Relaxed);
        audio::DEAF.store(d, Relaxed);
        self.send(Cmd::Mute(m, d));
        if self.call.is_some() { self.sound(what); }
        self.dirty = true;
    }
    pub fn call_do(&mut self, what: &str) -> bool {
        let (m, d) = self.hushed;
        match what {
            "mute" => self.set_hush(!m, d, if m { "unmute" } else { "mute" }),
            // Deafening mutes as well, and undeafening unmutes.
            "deafen" => self.set_hush(!d, !d, if d { "undeafen" } else { "deafen" }),
            "call-end" => { audio::GONE.store(true, Relaxed); self.send(Cmd::Leave); }
            "call-noise" => { let on = self.own("audio", "noiseSuppression", 1) != 0; self.prefs.at("audio").set("noiseSuppression", !on); self.save_prefs(); }
            "conn" => self.conn_open(),
            "call-who" => if let Some(c) = self.call.clone() {
                let mut v = vec![head("End-to-end encrypted")];
                for (u, w) in &c.with {
                    let (t, icon) = match w { With::Ok => ("", "verified_user"), With::Waiting => (" — swapping keys…", "schedule"), With::Cant => (" — app too old to hear", "warning"), With::Changed => (" — their key changed!", "warning"), With::Unapproved => (" — not on the member list", "warning"), With::PlayOnly => (" — can’t hear you", "volume_up") };
                    v.push(it(format!("{}{t}", self.display(u)), icon, Act::Profile(u.clone())));
                }
                if c.with.is_empty() { v.push(head("Nobody else is here yet")); } else { v.extend([divider(), head("Code: same for everyone"), it(c.code.clone(), "content_copy", say("copy", c.code.clone()))]); }
                let m = self.mouse;
                self.show_menu(v, (m.0, m.1 - 30.0));
            },
            "mic-test" => { self.keys.test = !self.keys.test; self.hear(); self.send(Cmd::MicTest(self.keys.test)); }
            _ => return false,
        }
        self.dirty = true;
        true
    }

    /// Gives the call the settings as they are now.
    pub fn hear(&mut self) {
        audio::configure(&self.prefs);
        self.camera_changed();
        let a = self.prefs.get("audio");
        let d = Some((a.s("mic"), a.s("speaker")));
        if self.keys.devices != d { self.keys.devices = d.clone(); let (m, s) = d.unwrap(); self.send(Cmd::Devices(m, s)); }
        self.watch_keys();
    }

    // ── Keybinds ─────────────────────────────────────────────────────────────

    fn watch_keys(&mut self) {
        let want: Vec<String> = self.prefs.get("keybinds").arr().iter().flat_map(|b| std::iter::once(b.s("key")).chain(b.get("mods").arr().iter().flat_map(|m| settings::mod_keys(m.str())))).filter(|k| !k.is_empty()).collect();
        if want.is_empty() && self.keys.watch.is_none() { return; }
        let busy = self.call.is_some();
        match &self.keys.watch {
            Some(w) => *w.lock().unwrap() = (want, busy),
            None => { let w = Arc::new(Mutex::new((want, busy))); self.keys.watch = Some(w.clone()); let post = self.post.clone(); super::keys::watch(w, move |k| post(Note::Keys(k))); }
        }
    }
    /// The bound keys that are down have changed.
    pub fn keys_held(&mut self, held: HashSet<String>) {
        let binds = self.prefs.get("keybinds").arr().to_vec();
        let recording = self.set.as_ref().is_some_and(|s| s.rec.is_some());
        let was = std::mem::take(&mut self.keys.on);
        let mut now = vec![];
        for (i, b) in binds.iter().enumerate() {
            let k = b.s("key");
            let on = !recording && !k.is_empty() && held.contains(&k) && b.get("mods").arr().iter().all(|m| settings::mod_keys(m.str()).any(|k| held.contains(&k)));
            now.push(on);
            if on == was.get(i).copied().unwrap_or(false) { continue; }
            match (b.get("action").str(), on) {
                ("push_to_talk", true) => { audio::TALK.store(true, Relaxed); self.keys.shut = None; }
                ("push_to_talk", false) => { let ms = self.prefs.get("audio").get("pttDelay"); self.keys.shut = Some(Instant::now() + Duration::from_millis(if ms.is_null() { 20 } else { ms.int().clamp(0, 2000) as u64 })); }
                ("push_to_mute", on) => audio::HUSH.store(on, Relaxed),
                ("toggle_mute", true) => { self.call_do("mute"); }
                ("toggle_deafen", true) => { self.call_do("deafen"); }
                ("toggle_noise", true) => { self.call_do("call-noise"); }
                ("toggle_input_mode", true) => { let on = audio::push_to_talk(); self.prefs.at("audio").set("ptt", !on); self.save_prefs(); self.toast(if on { "Voice activity" } else { "Push to talk" }); }
                ("toggle_camera", true) => self.camera_toggle(),
                ("toggle_screen_share", true) => self.share_toggle(),
                ("disconnect_voice", true) => if self.call.is_some() { self.call_do("call-end"); },
                _ => {}
            }
        }
        self.keys.on = now;
    }
    /// What a call needs doing now and then; gives how soon to look again.
    pub fn call_timers(&mut self) {
        if self.keys.shut.is_some_and(|t| t <= Instant::now()) { self.keys.shut = None; audio::TALK.store(false, Relaxed); }
        if self.keys.test && self.set.as_ref().is_none_or(|s| s.page != "voice") { self.call_do("mic-test"); }
        self.camera_timers();
        if self.call_wake().is_some_and(|w| w >= 50) { self.dirty = true; }
    }
    pub fn call_wake(&self) -> Option<i32> {
        if let Some(t) = self.keys.shut { return Some(t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1); }
        // Levels: the settings page's, and rings that grow.
        let meter = self.set.as_ref().is_some_and(|s| s.page == "voice") && (self.keys.test || self.call.is_some());
        let rings = self.set.is_none() && self.grows() && self.active && self.talking.values().any(|t| t.0);
        (meter || rings).then_some(60)
    }
}
