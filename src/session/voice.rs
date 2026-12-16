//! Calls, as far as the server's concerned: joining and leaving, who's in
//! which channel, and getting a call back after the connection's dropped.
//! The sound itself is in call/.
//!
//! The order matters: join_voice, then the offer, then your call key, then
//! ways to reach you. (The server makes a place for you only at the first.)

use super::*;
use crate::call::{self, audio, camera::{State, Want}, crypt::{Crypt, World}, sound::{Stream, Use}, Call};
use std::net::{IpAddr, ToSocketAddrs};

/// Who's in the voice channels, and how they are.
#[derive(Clone, Debug, Default)]
pub struct Calls {
    pub channels: HashMap<String, Vec<String>>,
    /// Dropped out a moment ago, and expected back.
    pub back_soon: HashMap<String, Vec<String>>,
    /// (muted, deafened): by themselves, and by a moderator.
    pub mutes: HashMap<String, (bool, bool)>, pub server: HashMap<String, (bool, bool)>,
    /// Whose camera is on, and who's sharing their screen; and how a shared window is, if it isn't in front.
    pub cameras: HashSet<String>, pub screens: HashSet<String>, pub windows: HashMap<String, String>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage { Joining, On, /** Lost, and trying to get it back. */ Back }
/// The call you're in.
#[derive(Clone, Debug, PartialEq)]
pub struct Now { pub board: String, /** Its name, its server, and that one's name. */ pub channel: String, pub domain: String, pub server: String, pub stage: Stage, /** Everyone in it should see the same one. */ pub code: String, pub with: Vec<(String, With)> }

struct InCall { no: u64, board: String, call: Call, stage: Stage, answered: bool, try_at: Option<Instant>, tries: u32, /** It's worked at least once. */ ever: bool,
    /** Who was already talking when you came in (`listen`): when to look next, and how often each has been heard (255: the server's said). */ listen: Option<Instant>, until: Instant, heard: HashMap<String, u8>,
    /// The screens you're watching: to ask for again on another connection.
    watching: HashSet<String>, most: (i64, i64),
    /// Your camera's on, and the server was last told so then.
    camera: Option<Instant>,
    /// The same of your screen: what it's shared at, whether to carry on after
    /// a drop, and where the window is, if it's one.
    screen: Option<Instant>, at: (usize, u32), resume: bool, window: &'static str }
#[derive(Default)]
pub struct Voice { now: Option<InCall>, muted: bool, deaf: bool, devices: (String, String), test: Option<(Stream, Stream)>, /** Your camera, only for you (settings), and which time that is. */ look: Option<call::camera::Camera>, looks: u64, shown: Option<Now> }

impl Voice { pub fn call(&self) -> Option<&Call> { self.now.as_ref().map(|c| &c.call) } pub fn in_one(&self) -> bool { self.now.is_some() } }

/// What's known of people's keys, for the call's encryption.
struct Known<'a>(&'a mut Core);
impl World for Known<'_> {
    fn sign(&self, m: &[u8]) -> (String, Option<String>) {
        let id = self.0.id.as_ref().unwrap();
        (b64(&crypto::ed25519_sign(&id.seed, m)), self.0.pins.server_pq.then(|| pins::dsa_sign(id, m)))
    }
    fn signed(&mut self, key: &str, m: &[u8], sig: &str, pqs: &str) -> bool {
        let (Some(k), Some(s)) = (unhex_n::<32>(key), util::unb64(sig)) else { return false };
        if !crypto::ed25519_verify(&k, m, &s) { return false; }
        // Someone known to sign with ML-DSA as well has to, wherever the
        // server carries those signatures.
        match self.0.pins.pinned(key).map(String::from) { Some(p) if !pqs.is_empty() || self.0.pins.server_pq => self.0.pins.dsa_verify(&p, m, pqs), _ => true }
    }
    fn changed(&mut self, user: &str, key: &str) -> bool {
        let Some(d) = self.0.live.as_ref().map(|l| l.domain.clone()) else { return false };
        if self.0.pins.person(&d, user, key).is_some() { self.0.changed.insert((d.clone(), user.into())); }
        self.0.changed.contains(&(d, user.into()))
    }
    fn allowed(&self, key: &str, board: &str) -> bool { self.0.allows(key, board) && self.kind(key) == "member" }
    fn automated(&self, key: &str) -> bool { matches!(self.kind(key), "bot" | "plugin") }
}
impl Known<'_> {
    fn kind(&self, key: &str) -> &str {
        self.0.live.as_ref().filter(|l| l.list.state == ListState::Active).and_then(|l| l.list.r.as_ref()?.members.get(&key.to_lowercase())).map_or("", |m| m.kind.as_str())
    }
}

impl Core {
    fn here(&self, board: &str) -> Vec<String> { self.live.as_ref().and_then(|l| l.calls.channels.get(board).cloned()).unwrap_or_default() }
    /// Everyone else in a channel, with those expected back.
    fn there(&self, board: &str) -> HashSet<String> { self.live.as_ref().map(|l| [&l.calls.channels, &l.calls.back_soon].into_iter().filter_map(|c| c.get(board)).flatten().filter(|u| **u != l.me).cloned().collect()).unwrap_or_default() }
    pub(super) fn in_call(&self) -> bool { self.voice.now.is_some() && self.call_is_here() }
    /// The window's forgotten the call along with the server it was showing.
    pub(super) fn call_shown_again(&mut self) { self.voice.shown = None; self.show_call(); }
    fn show_call(&mut self) {
        let Some(c) = &self.voice.now else { return };
        let (board, stage, crypt) = (c.board.clone(), c.stage, c.call.crypt.clone());
        let (code, with) = crypt.lock().unwrap().state(&Known(self));
        let Some(l) = &self.live else { return };
        let server = account::servers(self.slug()).into_iter().find(|s| s.domain == l.domain).map(|s| s.name).unwrap_or(l.domain.clone());
        let n = Some(Now { channel: l.names.get(&board).map(|n| n.0.clone()).unwrap_or_default(), domain: l.domain.clone(), server, board, stage, code, with });
        if self.voice.shown != n { self.voice.shown = n.clone(); self.ui(Ev::Call(n)); }
    }

    pub(super) fn join(&mut self, board: &str) -> Res<()> {
        if self.away.is_some() && !self.behind { self.behind(|s| s.hang_up(true)); } // one call at a time
        audio::GONE.store(false, Relaxed);
        let l = self.live.as_ref().filter(|l| l.ws.is_some()).ok_or("not connected")?;
        let me = l.me.clone();
        let id = self.id.as_ref().ok_or("no account unlocked")?.id.clone();
        self.voice.test = None;
        // Out of any other first, in so many words: the server keeps the old
        // channel's connection otherwise, and while it waits on that one
        // nobody there hears whoever joins next.
        if self.voice.now.take().is_some() { let _ = self.send(jobj! { "type": "leave_voice" }); }
        self.next_no += 1;
        let (no, tx) = (self.next_no, self.tx.clone());
        // (Pictures go straight to the window: this thread may be waiting on the server.)
        let mut call = Call::new(Crypt::new(board, &me, &id), Arc::new(move |e| if let call::Ev::Picture = e { super::emit(Ev::Frame) } else { let _ = tx.send(Cmd::Call(no, e)); }));
        call.devices(&self.voice.devices.0, &self.voice.devices.1);
        self.voice.now = Some(InCall { no, board: board.into(), call, stage: Stage::Joining, answered: false, try_at: None, tries: 0, ever: false, listen: None, until: Instant::now(), heard: HashMap::new(), watching: HashSet::new(), most: (0, 0), camera: None, screen: None, at: (0, 0), resume: true, window: "focused" });
        self.start_call(true);
        self.presence_soon();
        Ok(())
    }
    /// Joins for real: the first time, or again after something broke.
    fn start_call(&mut self, join: bool) {
        let Some(l) = self.live.as_ref().filter(|l| l.ws.is_some()) else { return };
        let Some(c) = &self.voice.now else { return };
        let (me, board, crypt) = (l.me.clone(), c.board.clone(), c.call.crypt.clone());
        let people = self.here(&board);
        let others: Vec<String> = people.iter().filter(|u| **u != me).cloned().collect();
        let server: Vec<IpAddr> = net::Addr::parse(&l.domain).and_then(|a| (a.host.trim_matches(['[', ']']), a.port).to_socket_addrs().ok()).map(|a| a.map(|a| a.ip()).collect()).unwrap_or_default();
        if join { let _ = self.send(jobj! { "type": "join_voice", "board_id": &board, "muted": self.voice.muted, "deafened": self.voice.deaf }); }
        match c.call.connect(server, others.len()) {
            Ok(sdp) => { let _ = self.send(jobj! { "type": "voice_offer", "board_id": &board, "sdp": sdp, "expected_others": others.iter().map(Json::from).collect::<Vec<_>>() }); }
            Err(e) => { log!("call: {e}"); self.hang_up(true); return self.ui(Ev::Toast(format!("Couldn't join the call: {e}"))); }
        }
        crypt.lock().unwrap().people(&people);
        let hello = crypt.lock().unwrap().hello(&Known(self), false);
        self.pass(&board, vec![(None, hello)]);
        if let Some(c) = &mut self.voice.now { c.answered = false; c.try_at = None; let t = Instant::now(); c.listen = Some(t + Duration::from_millis(300)); c.until = t + Duration::from_secs(20); c.heard.clear(); }
        self.show_call();
    }
    fn pass(&self, board: &str, out: Vec<call::crypt::Out>) {
        for (to, data) in out {
            let mut m = jobj! { "type": "voice_e2ee", "board_id": board, "data": data };
            if let Some(t) = to { m.set("to", t); }
            let _ = self.send(m);
        }
    }
    fn presence_soon(&mut self) { if let Some(l) = &mut self.live { l.presence_at = l.presence_at.min(Instant::now() + Duration::from_millis(500)); } }
    /// Ends the call; `say`: the server doesn't know yet.
    pub(super) fn hang_up(&mut self, say: bool) {
        let Some(c) = self.voice.now.take() else { return };
        drop(c);
        self.sharing.clear();
        if say { let _ = self.send(jobj! { "type": "leave_voice" }); }
        self.presence_soon();
        self.voice.shown = None;
        self.ui(Ev::Sound("leave"));
        self.ui(Ev::Call(None));
    }
    /// Sets mute and deafen. Deafening mutes too, and undeafening unmutes.
    pub(super) fn mute(&mut self, muted: bool, deaf: bool) {
        (self.voice.muted, self.voice.deaf) = (muted, deaf);
        audio::MUTED.store(muted, Relaxed);
        audio::DEAF.store(deaf, Relaxed);
        if let Some(c) = &self.voice.now { let _ = self.send(jobj! { "type": "voice_mute_state", "board_id": &c.board, "muted": muted, "deafened": deaf }); }
        self.ui(Ev::Mute(muted, deaf));
    }
    pub(super) fn sound_devices(&mut self, mic: String, speakers: String) {
        self.voice.devices = (mic, speakers);
        let (m, s) = &self.voice.devices;
        if let Some(c) = &mut self.voice.now { c.call.devices(m, s); }
        if self.voice.test.is_some() { self.mic_test(true); }
    }
    /// Plays your microphone back to you, as the others would hear it.
    pub(super) fn mic_test(&mut self, on: bool) {
        self.voice.test = None;
        audio::TEST.store(on, Relaxed);
        if !on { return; }
        let q = Arc::new(std::sync::Mutex::new(VecDeque::<i16>::new()));
        let (q2, mut m) = (q.clone(), audio::Mic::new(true));
        let hear = Stream::open(&self.voice.devices.0, Use::Hear(Box::new(move |f| { m.take(f); let mut q = q2.lock().unwrap(); q.extend(f.iter()); if q.len() > 48 * 200 { let n = q.len() - 48 * 60; q.drain(..n); } })));
        let mut going = false;
        let play = Stream::open(&self.voice.devices.1, Use::Play(Box::new(move || {
            let mut q = q.lock().unwrap();
            going = if going { !q.is_empty() } else { q.len() >= 48 * 60 };
            let g = audio::output();
            let mut f = [0; call::codec::FRAME * 2];
            if going { for s in f.chunks_exact_mut(2) { let v = (q.pop_front().unwrap_or(0) as f64 * g) as i16; s.fill(v); } }
            f
        })));
        self.voice.test = Some((hear, play));
    }

    /// Something from the call's own threads.
    pub(super) fn call_event(&mut self, no: u64, e: call::Ev) {
        let Some(c) = self.voice.now.as_mut().filter(|c| c.no == no) else { return };
        match e {
            call::Ev::Up => {
                c.tries = 0;
                c.ever = true;
                if c.stage != Stage::On { c.stage = Stage::On; self.show_call(); self.ui(Ev::Sound("join")); }
            }
            call::Ev::Down => {
                // Another connection; the server still has us in the call, if
                // we can still talk to it.
                c.tries += 1;
                if !c.ever && (!c.answered || c.tries >= 3) {
                    let t = if c.answered { "Couldn't get through to the call. The server's UDP port may be blocked by a firewall, here or there." } else { "Couldn't join: the server didn't answer." };
                    self.hang_up(true);
                    return self.ui(Ev::Toast(t.into()));
                }
                if c.ever { c.stage = Stage::Back; }
                c.try_at = Some(Instant::now() + Duration::from_secs(c.tries.min(10) as u64));
                if c.tries == 1 { log!("call: lost the connection, trying again"); self.ui(Ev::Sound("error")); }
                self.show_call();
            }
            call::Ev::Candidate { candidate, mid } => { let m = jobj! { "type": "voice_ice", "board_id": &c.board, "candidate": candidate, "sdp_mid": mid, "sdp_mline_index": 0i64 }; let _ = self.send(m); }
            call::Ev::Picture => {}
            call::Ev::Camera(n, s) => {
                if n != c.call.camera_no { return; }
                match &s { State::On(_) => self.camera_said(true), State::Off(_) => { c.call.camera(None, ""); if c.camera.is_some() { self.camera_said(false); } } }
                self.ui(Ev::Camera(s));
            }
            call::Ev::Key(who, screen) => { let mut m = jobj! { "type": "voice_keyframe", "board_id": &c.board, "target": who }; if screen { m.set("kind", "screen"); } let _ = self.send(m); }
            call::Ev::Share(n, s) => {
                use crate::share::State as S;
                if n != c.call.share_no { return; }
                match &s {
                    S::On(i) => { c.at = (i.h, i.fps); self.screen_said(true); }
                    S::Off(_) => { c.call.share(None, ""); self.screen_over(); }
                    S::Window(w) => { c.window = w; let m = jobj! { "type": "voice_screen_window", "board_id": &c.board, "window": *w }; let _ = self.send(m); }
                    _ => {}
                }
                self.ui(Ev::Share(s));
            }
            call::Ev::Talking(on) => {
                let m = jobj! { "type": "speaking", "board_id": &c.board, "speaking": on };
                let _ = self.send(m);
                if let Some(l) = &self.live { self.ui(Ev::Speaking(l.me.clone(), on)); }
            }
        }
    }
    pub(super) fn call_due(&self) -> Option<Instant> { let c = self.voice.now.as_ref()?; Some(c.try_at.map_or(Instant::now() + Duration::from_secs(3600), |t| t).min(c.call.crypt.lock().unwrap().next_due()).min(c.listen.unwrap_or(Instant::now() + Duration::from_secs(3600)))) }
    pub(super) fn call_timers(&mut self) {
        // The call goes with its server.
        if self.voice.now.is_some() && self.live.is_none() { return self.hang_up(false); }
        let Some(c) = &self.voice.now else { return };
        let (crypt, board) = (c.call.crypt.clone(), c.board.clone());
        if c.try_at.is_some_and(|t| t <= Instant::now()) { if self.live.as_ref().is_some_and(|l| l.ws.is_some()) { self.start_call(false); } else { self.voice.now.as_mut().unwrap().try_at = None; } }
        self.listen();
        if crypt.lock().unwrap().next_due() > Instant::now() { return; }
        let out = { let k = Known(self); let o = crypt.lock().unwrap().due(&k); o };
        if self.live.as_ref().is_some_and(|l| l.ws.is_some()) { self.pass(&board, out); }
        self.show_call();
    }
    /// Servers say when someone starts or stops talking; only newer ones tell
    /// someone who's just joined who's in the middle of it. So for a while
    /// after joining, anyone steadily loud that the server hasn't mentioned is
    /// taken to be talking. (It does say when they stop.)
    fn listen(&mut self) {
        let Some(c) = &mut self.voice.now else { return };
        if c.listen.is_none_or(|t| t > Instant::now()) { return; }
        c.listen = (Instant::now() < c.until).then(|| Instant::now() + Duration::from_millis(200));
        let board = c.board.clone();
        let people = self.here(&board);
        let me = self.live.as_ref().map(|l| l.me.clone()).unwrap_or_default();
        let Some(c) = &mut self.voice.now else { return };
        let mut on = vec![];
        for u in people.into_iter().filter(|u| *u != me) {
            let loud = audio::loudness(&u) > 0.24; // −38 dB
            let n = c.heard.entry(u.clone()).or_default();
            *n = match *n { 255 => 255, _ if !loud => 0, 3 => { on.push(u); 255 } n => n + 1 };
        }
        for u in on { self.ui(Ev::Speaking(u, true)); }
    }
    /// Turns your camera on, with these settings, or off.
    pub(super) fn camera(&mut self, w: Option<Want>) {
        let Some(me) = self.live.as_ref().map(|l| l.me.clone()) else { return };
        let Some(c) = &mut self.voice.now else { return self.ui(Ev::Camera(State::Off(String::new()))) };
        self.voice.look = None; // (it can only be open once)
        let off = w.is_none() && c.camera.is_some();
        c.call.camera(w, &me);
        if off { self.camera_said(false); }
    }
    fn camera_said(&mut self, on: bool) {
        let Some(c) = &mut self.voice.now else { return };
        c.camera = on.then(Instant::now);
        let _ = self.send(jobj! { "type": "voice_video", "board_id": &self.voice.now.as_ref().unwrap().board, "video": on });
    }
    /// Starts sharing your screen or a window (in place of any other), or stops.
    pub(super) fn share(&mut self, w: Option<crate::share::Want>) {
        use crate::share::State as S;
        let Some(me) = self.live.as_ref().map(|l| l.me.clone()) else { return };
        let Some(c) = &mut self.voice.now else { return self.ui(Ev::Share(S::Off(String::new()))) };
        let off = w.is_none();
        if let Some(w) = &w { c.resume = w.resume; }
        self.sharing = w.as_ref().filter(|w| w.window).map(|w| w.name.clone()).unwrap_or_default();
        c.call.share(w, &me);
        if off { self.screen_over(); } else { self.presence_soon(); }
    }
    pub(super) fn share_sound(&mut self, on: bool) { if let Some(c) = &self.voice.now { c.call.shared(|s| s.sound(on)); } }
    fn screen_said(&mut self, on: bool) {
        let Some(c) = &mut self.voice.now else { return };
        c.screen = on.then(Instant::now);
        let (b, at, w) = (c.board.clone(), c.at, c.window);
        // (What it's shared at, so the server knows who wants less.)
        if on { let _ = self.send(jobj! { "type": "voice_screen_native", "board_id": &b, "height": at.0 as i64, "fps": at.1 as i64 }); let _ = self.send(jobj! { "type": "voice_screen_window", "board_id": &b, "window": w }); }
        let _ = self.send(jobj! { "type": "voice_screen", "board_id": &b, "screen": on });
    }
    fn screen_over(&mut self) {
        self.sharing.clear();
        self.presence_soon();
        if self.voice.now.as_mut().is_some_and(|c| { c.window = "focused"; c.screen.is_some() }) { self.screen_said(false); }
    }
    /// Your camera in settings, sent nowhere.
    pub(super) fn camera_look(&mut self, w: Option<Want>) {
        let was = self.voice.look.take().is_some();
        self.voice.looks += 1;
        let (Some(mut w), n, tx) = (w, self.voice.looks, self.tx.clone()) else { return };
        w.again = was;
        let own = call::video::Own::new("", false, Arc::new(|| super::emit(Ev::Frame)));
        self.voice.look = Some(call::camera::Camera::start(w, own, Box::new(|_, _| {}), Box::new(move |s| { let _ = tx.send(Cmd::CameraLooked(n, s)); })));
    }
    pub(super) fn camera_looked(&mut self, n: u64, s: State) { if n == self.voice.looks { if let State::Off(_) = s { self.voice.look = None; } self.ui(Ev::CameraLook(s)); } }
    /// Starts or stops receiving someone's screen: nobody's is sent until it's
    /// asked for. `most`: no bigger than this many lines, this many times a second.
    pub(super) fn watch_screen(&mut self, who: &str, on: bool, most: (i64, i64)) {
        let Some(c) = &mut self.voice.now else { return };
        if on { c.watching.insert(who.into()); } else { c.watching.remove(who); c.call.mixer.lock().unwrap().no_screen(who); }
        c.most = most;
        let mut m = jobj! { "type": "voice_watch", "board_id": &c.board, "target": who, "watch": on };
        if most.0 > 0 && most.1 > 0 { m.set("height", most.0).set("fps", most.1); }
        let _ = self.send(m);
    }
    fn watch_again(&mut self) { let Some((v, most)) = self.voice.now.as_ref().map(|c| (c.watching.clone(), c.most)) else { return }; for u in v { self.watch_screen(&u, true, most); } }
    /// The connection to the server's back: so is the call.
    pub(super) fn call_again(&mut self) {
        if !self.call_is_here() { return; }
        if let Some(c) = &mut self.voice.now { c.stage = Stage::Back; self.start_call(true); }
    }
    /// The server's connection has gone.
    pub(super) fn call_lost(&mut self) {
        if !self.call_is_here() { return; }
        if let Some(c) = &mut self.voice.now { c.stage = Stage::Back; c.try_at = None; c.call.disconnect(); c.call.shared(|s| s.smaller(0, 0)); let end = !c.resume && c.call.sharing(); if end { c.call.share(None, ""); c.screen = None; self.sharing.clear(); self.ui(Ev::Share(crate::share::State::Off("Your connection dropped, so your stream ended".into()))); } self.show_call(); self.ui(Ev::Sound("error")); }
    }
    /// The signed member list changed: whoever's off it must not keep a key.
    pub(super) fn call_list_changed(&mut self) { if !self.call_is_here() { return; } if let Some(c) = &self.voice.now { c.call.crypt.lock().unwrap().rotate(); } }
    /// A refusal: if it's the call that was refused, there isn't one.
    pub(super) fn call_denied(&mut self) { if !self.call_is_here() { return; }
        // (Or your camera, if it's only just been turned on.)
        if let Some(c) = self.voice.now.as_mut().filter(|c| c.camera.is_some_and(|t| t.elapsed() < Duration::from_secs(2))) { c.camera = None; c.call.camera(None, ""); self.ui(Ev::Camera(State::Off(String::new()))); }
        if let Some(c) = self.voice.now.as_mut().filter(|c| c.screen.is_some_and(|t| t.elapsed() < Duration::from_secs(2))) { c.screen = None; c.call.share(None, ""); self.screen_over(); self.ui(Ev::Share(crate::share::State::Off(String::new()))); }
        if self.voice.now.as_ref().is_some_and(|c| !c.answered && c.stage == Stage::Joining) { let b = self.voice.now.as_ref().unwrap().board.clone(); let me = self.live.as_ref().map(|l| l.me.clone()).unwrap_or_default(); if !self.here(&b).contains(&me) { self.hang_up(true); } } }

    /// Voice messages from the server.
    pub(super) fn voice_message(&mut self, j: &Json) {
        let here = self.call_is_here();
        let Some(l) = &mut self.live else { return };
        let mine = self.voice.now.as_ref().is_some_and(|c| c.board == j.get("board_id").str());
        let lists = |v: &Json| -> HashMap<String, Vec<String>> { v.fields().iter().map(|(b, u)| (b.clone(), u.arr().iter().map(|x| x.str().into()).collect())).collect() };
        // (Signalling on a server that hasn't got the call is about one you're in
        // on another device.)
        let net = self.voice.now.as_ref().filter(|_| here).and_then(|c| c.call.net());
        match j.get("type").str() {
            "voice_state" => {
                let before = self.voice.now.as_ref().filter(|_| here).map(|c| c.board.clone()).map(|b| self.there(&b)).unwrap_or_default();
                let l = self.live.as_mut().unwrap();
                let was = self.voice.now.as_ref().filter(|_| here).and_then(|c| l.calls.channels.get(&c.board).cloned()).unwrap_or_default();
                let mut s = Calls { channels: lists(j.get("channels")), back_soon: lists(j.get("reconnecting")), ..Default::default() };
                for (u, m) in j.get("mute_states").fields() { s.mutes.insert(u.clone(), (m.b("muted"), m.b("deafened"))); }
                for u in j.get("server_muted").arr() { s.server.entry(u.str().into()).or_default().0 = true; }
                for u in j.get("server_deafened").arr() { s.server.entry(u.str().into()).or_default().1 = true; }
                for (k, v) in [("video_on", &mut s.cameras), ("screen_on", &mut s.screens)] { *v = j.get(k).arr().iter().map(|u| u.str().to_string()).collect(); }
                for (u, w) in j.get("screen_window").fields() { s.windows.insert(u.clone(), w.str().into()); }
                l.calls = s.clone();
                self.ui(Ev::Voice(s));
                let Some(c) = self.voice.now.as_ref().filter(|_| here) else { return };
                let now = self.here(&c.board);
                // Someone else coming or going (dropping out isn't going, yet).
                let there = self.there(&c.board);
                if there.iter().any(|u| !before.contains(u)) { self.ui(Ev::Sound("join")); } else if before.iter().any(|u| !there.contains(u)) { self.ui(Ev::Sound("leave")); }
                c.call.mixer.lock().unwrap().only(&now);
                c.call.crypt.lock().unwrap().people(&now);
                if now != was { self.show_call(); }
                // It's lost track of your camera.
                if self.voice.now.as_ref().is_some_and(|c| c.stage == Stage::On && c.camera.is_some_and(|t| t.elapsed() > Duration::from_secs(3))) { let me = &self.live.as_ref().unwrap().me; if now.contains(me) && !self.live.as_ref().unwrap().calls.cameras.contains(me) { self.camera_said(true); } }
                if self.voice.now.as_ref().is_some_and(|c| c.stage == Stage::On && c.screen.is_some_and(|t| t.elapsed() > Duration::from_secs(3))) { let me = &self.live.as_ref().unwrap().me; if now.contains(me) && !self.live.as_ref().unwrap().calls.screens.contains(me) { self.screen_said(true); } }
            }
            "voice_mute_state" => { l.calls.mutes.insert(j.s("username"), (j.b("muted"), j.b("deafened"))); let s = l.calls.clone(); self.ui(Ev::Voice(s)); }
            "voice_status_snapshot" => { for m in j.get("statuses").arr() { l.calls.mutes.insert(m.s("username"), (m.b("muted"), m.b("deafened"))); } let s = l.calls.clone(); self.ui(Ev::Voice(s)); }
            "voice_speaking" => if j.get("username").str() != l.me { if let Some(c) = &mut self.voice.now { c.heard.insert(j.s("username"), 255); } self.ui(Ev::Speaking(j.s("username"), j.b("speaking"))); },
            "voice_e2ee" => {
                let Some(c) = self.voice.now.as_ref().filter(|_| here) else { return };
                let (crypt, board) = (c.call.crypt.clone(), c.board.clone());
                let out = crypt.lock().unwrap().message(&mut Known(self), j);
                self.pass(&board, out);
                self.show_call();
            }
            "voice_answer" => if let Some(n) = net {
                if let Some(c) = &mut self.voice.now { c.answered = true; }
                if let Err(e) = n.answer(j.get("sdp").str()) { log!("call: the server's answer: {e}"); }
                self.watch_again();
                // (A server that's been restarted doesn't know it's on.)
                if self.voice.now.as_ref().is_some_and(|c| c.camera.is_some()) { self.camera_said(true); }
                if self.voice.now.as_ref().is_some_and(|c| c.screen.is_some()) { self.screen_said(true); }
            },
            "voice_screen_low" => if let Some(c) = self.voice.now.as_ref().filter(|_| here) { let (h, f) = (j.i("height").max(0) as usize, j.i("fps").clamp(0, 240) as u32); c.call.shared(|s| s.smaller(h, f)); },
            "voice_screen_viewers" => if here && mine { let me = l.me.clone(); let v = j.get("viewers").arr().iter().map(|u| u.str().to_string()).filter(|u| *u != me).collect(); self.ui(Ev::Viewers(v)); },
            "voice_ice" => if let Some(n) = net { n.candidate(j.get("candidate").str()); },
            "voice_renegotiate" => if let Some(n) = net { match n.offer(j.get("sdp").str()) {
                Ok(sdp) => { let m = jobj! { "type": "voice_renegotiate_answer", "board_id": &self.voice.now.as_ref().unwrap().board, "sdp": sdp }; let _ = self.send(m); }
                Err(e) => log!("call: the server's offer: {e}"),
            } },
            "voice_removed" => if self.in_call() { self.hang_up(false); let m = j.s("message"); self.ui(Ev::Toast(if m.is_empty() { "You no longer have access to that voice channel".into() } else { m })); },
            "voice_moved" => if self.in_call() && (mine || j.get("board_id").str().is_empty()) { self.hang_up(false); self.ui(Ev::Toast("Your call moved to another device.".into())); },
            "voice_move" => if self.in_call() {
                let (b, by) = (j.s("board_id"), j.s("by"));
                if b.is_empty() { self.hang_up(false); return self.ui(Ev::Toast("A moderator disconnected you from the call".into())); }
                if let Err(e) = self.join(&b) { return self.ui(Ev::Toast(capital(&e))); }
                let to = self.live.as_ref().and_then(|l| l.names.get(&b)).map(|n| n.0.clone()).unwrap_or("another channel".into());
                self.ui(Ev::Moved { by, to });
            },
            _ => {}
        }
    }
}
