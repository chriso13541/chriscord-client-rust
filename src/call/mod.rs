//! A voice call, apart from its signalling (session/voice.rs): microphone →
//! cleaned up → Opus → sealed → the server, and back the other way.

pub mod audio;
pub mod camera;
pub mod codec;
pub mod crypt;
pub mod frames;
pub mod rtc;
pub mod sound;
pub mod video;

use crate::log;
use crate::share::{self, Share};
use audio::{Mic, Mixer};
use codec::{Encoder, FRAME};
use crypt::Crypt;
use sound::{Stream, Use};
use std::sync::{Arc, Mutex};

/// What the sound threads tell the rest of the app.
pub enum Ev { Up, Down, Candidate { candidate: String, mid: String }, /** You started or stopped talking. */ Talking(bool), /** A camera or screen can't be shown till there's a whole picture of it. */ Key(String, bool), /** There's a new picture of someone. */ Picture, /** Your camera (that time it was turned on) is on, or has stopped by itself. */ Camera(u64, camera::State), /** The same of what you're sharing. */ Share(u64, share::State) }
type On = Arc<dyn Fn(Ev) + Send + Sync>;

/// The parts that go on through a reconnect.
pub struct Call {
    pub crypt: Arc<Mutex<Crypt>>, pub mixer: Arc<Mutex<Mixer>>, net: Arc<Mutex<Option<Arc<rtc::Net>>>>,
    mic: Option<Stream>, speakers: Option<Stream>, devices: (String, String), on: On,
    camera: Option<camera::Camera>, pub camera_no: u64, /** What you're sharing (and which time that is). */ share: Arc<Mutex<Option<Share>>>, pub share_no: u64,
}
impl Call {
    pub fn new(crypt: Crypt, on: On) -> Call {
        Call { crypt: Arc::new(Mutex::new(crypt)), mixer: Default::default(), net: Default::default(), mic: None, speakers: None, devices: Default::default(), on, camera: None, camera_no: 0, share: Default::default(), share_no: 0 }
    }
    /// The microphone and speakers to use; ones already in use are left be.
    pub fn devices(&mut self, mic: &str, speakers: &str) {
        if self.mic.is_none() || self.devices.0 != mic {
            self.mic = None; // (before opening another)
            let (net, crypt, on) = (self.net.clone(), self.crypt.clone(), self.on.clone());
            let Some(mut enc) = Encoder::new() else { return log!("call: no Opus encoder") };
            let (mut m, mut at, mut talking) = (Mic::new(false), 0u64, false);
            self.mic = Some(Stream::open(mic, Use::Hear(Box::new(move |pcm: &mut [i16; FRAME]| {
                at += 1; // (time goes by while you're muted too)
                let go = audio::gate();
                if go { m.take(pcm); } else { m.shut(); }
                if talking != (go && m.open) { talking = !talking; on(Ev::Talking(talking)); }
                if !go { return; }
                let Some(n) = net.lock().unwrap().clone() else { return };
                if let Some(p) = enc.encode(pcm) { let p = crypt.lock().unwrap().seal(crypt::AUDIO, &p); n.send(at, p); }
            }))));
        }
        if self.speakers.is_none() || self.devices.1 != speakers {
            self.speakers = None;
            let mix = self.mixer.clone();
            self.speakers = Some(Stream::open(speakers, Use::Play(Box::new(move || { let f = mix.lock().unwrap().next(); share::played(&f); f }))));
        }
        self.devices = (mic.into(), speakers.into());
    }
    /// Starts a connection in place of any there was; gives its offer.
    pub fn connect(&self, server: Vec<std::net::IpAddr>, others: usize) -> Result<String, String> {
        self.disconnect();
        let (crypt, mixer, on) = (self.crypt.clone(), self.mixer.clone(), self.on.clone());
        let (a, b, shared) = (on.clone(), on.clone(), self.share.clone());
        let streams = video::Streams::new(crypt.clone(), Arc::new(move |of: &video::Of| a(Ev::Key(of.0.clone(), of.1))), Arc::new(move || b(Ev::Picture)));
        let (n, offer) = rtc::Net::new(server, others, Box::new(move |e| match e {
            rtc::Ev::Up => on(Ev::Up),
            rtc::Ev::Down => on(Ev::Down),
            rtc::Ev::Candidate { candidate, mid } => on(Ev::Candidate { candidate, mid }),
            rtc::Ev::Sound(who, seq, data) => { let p = crypt.lock().unwrap().open(&who, crypt::AUDIO, &data); if let Some(p) = p { mixer.lock().unwrap().packet(&who, seq, &p); } }
            rtc::Ev::Screen(who, seq, at, data) => { let p = crypt.lock().unwrap().open(&who, crypt::AUDIO, &data); if let Some(p) = p { mixer.lock().unwrap().screen(&who, seq, at, &p); } }
            rtc::Ev::Picture(who, screen, f) => streams.push((who, screen), f),
            rtc::Ev::Whole(line) => if let Some(s) = &*shared.lock().unwrap() { s.key(line == 3); },
        }))?;
        *self.net.lock().unwrap() = Some(n);
        *self.mixer.lock().unwrap() = Mixer::default(); // (packets are numbered afresh)
        Ok(offer)
    }
    /// Turns your camera on (in place of one that's on), or off. `who`: you.
    pub fn camera(&mut self, w: Option<camera::Want>, who: &str) {
        let was = self.camera.take().is_some(); // (closed before it's opened again)
        self.camera_no += 1;
        let Some(mut w) = w else { return };
        w.again = was;
        let (net, crypt, on, wake, no) = (self.net.clone(), self.crypt.clone(), self.on.clone(), self.on.clone(), self.camera_no);
        let send = move |at: f64, f: &[u8]| { let Some(n) = net.lock().unwrap().clone() else { return }; let p = crypt.lock().unwrap().seal(crypt::H264, f); n.send_share(0, at, p); };
        self.camera = Some(camera::Camera::start(w, video::Own::new(who, false, Arc::new(move || wake(Ev::Picture))), Box::new(send), Box::new(move |s| on(Ev::Camera(no, s)))));
    }
    /// Starts sharing (in place of what's being shared), or stops. `who`: you.
    pub fn share(&mut self, w: Option<share::Want>, who: &str) {
        let was = self.share.lock().unwrap().take();
        drop(was); // (stopped before another starts)
        self.share_no += 1;
        let Some(w) = w else { return };
        let (net, crypt, on, wake, look, no) = (self.net.clone(), self.crypt.clone(), self.on.clone(), self.on.clone(), self.on.clone(), self.share_no);
        let send = move |line: usize, at: f64, f: &[u8]| { let Some(n) = net.lock().unwrap().clone() else { return }; let p = crypt.lock().unwrap().seal(if line == 2 { crypt::AUDIO } else { crypt::H264 }, f); n.send_share(line, at, p); };
        *self.share.lock().unwrap() = Some(Share::start(w, video::Own::new(who, true, Arc::new(move || wake(Ev::Picture))), Arc::new(move || look(Ev::Picture)), Arc::new(send), Arc::new(move |s| on(Ev::Share(no, s)))));
    }
    pub fn sharing(&self) -> bool { self.share.lock().unwrap().is_some() }
    pub fn shared(&self, f: impl FnOnce(&Share)) { if let Some(s) = &*self.share.lock().unwrap() { f(s); } }
    /// Sends a raw H.264 file over and over as your camera or screen, the
    /// latter with a beep at each whole second (for the checks: `--cli`).
    pub fn send_file(&self, f: Vec<u8>, screen: bool, fps: f64) {
        let (net, crypt) = (self.net.clone(), self.crypt.clone());
        // Split where each picture's only slice ends.
        let starts: Vec<usize> = (0..f.len().saturating_sub(3)).filter(|i| f[*i..*i + 3] == [0, 0, 1]).chain([f.len()]).collect();
        let (mut frames, mut from) = (vec![], 0);
        for w in starts.windows(2) { if matches!(f[w[0] + 3] & 31, 1 | 5) { frames.push(f[from..w[1]].to_vec()); from = w[1]; } }
        std::thread::spawn(move || {
            let (t0, mut enc, mut sound) = (std::time::Instant::now(), codec::Encoder::stereo().unwrap(), 0u64);
            for n in 0u64.. {
                let at = n as f64 * 1000.0 / fps;
                let Some(to) = net.lock().unwrap().clone() else { return };
                while screen && sound as f64 * 20.0 <= at {
                    let pcm: Vec<i16> = (0..FRAME).flat_map(|i| { let t = (sound * FRAME as u64 + i as u64) as f64 / 48000.0; [if t % 1.0 < 0.1 { ((t * 1000.0 * std::f64::consts::TAU).sin() * 12000.0) as i16 } else { 0 }; 2] }).collect();
                    if let Some(p) = enc.encode(&pcm) { let p = crypt.lock().unwrap().seal(crypt::AUDIO, &p); to.send_share(2, sound as f64 * 20.0, p); }
                    sound += 1;
                }
                // (Encoding a picture takes a while, so it goes a little after the sound it belongs to.)
                let due = std::time::Duration::from_secs_f64((at + if screen { 45.0 } else { 0.0 }) / 1000.0);
                std::thread::sleep(due.saturating_sub(t0.elapsed()));
                let p = crypt.lock().unwrap().seal(crypt::H264, &frames[(n % frames.len() as u64) as usize]);
                to.send_share(screen as usize, at, p);
            }
        });
    }
    pub fn net(&self) -> Option<Arc<rtc::Net>> { self.net.lock().unwrap().clone() }
    pub fn disconnect(&self) { let n = self.net.lock().unwrap().take(); if let Some(n) = n { n.close(); } }
}
impl Drop for Call { fn drop(&mut self) { self.camera = None; let s = self.share.lock().unwrap().take(); drop(s); self.mic = None; self.speakers = None; self.disconnect(); } }
