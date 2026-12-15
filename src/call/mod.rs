//! A voice call, apart from its signalling (session/voice.rs): microphone →
//! cleaned up → Opus → sealed → the server, and back the other way.

pub mod audio;
pub mod codec;
pub mod crypt;
pub mod rtc;
pub mod sound;

use crate::log;
use audio::{Mic, Mixer};
use codec::{Encoder, FRAME};
use crypt::Crypt;
use sound::{Stream, Use};
use std::sync::{Arc, Mutex};

/// What the sound threads tell the rest of the app.
pub enum Ev { Up, Down, Candidate { candidate: String, mid: String }, /** You started or stopped talking. */ Talking(bool) }
type On = Arc<dyn Fn(Ev) + Send + Sync>;

/// The parts that go on through a reconnect.
pub struct Call {
    pub crypt: Arc<Mutex<Crypt>>, pub mixer: Arc<Mutex<Mixer>>, net: Arc<Mutex<Option<Arc<rtc::Net>>>>,
    mic: Option<Stream>, speakers: Option<Stream>, devices: (String, String), on: On,
}
impl Call {
    pub fn new(crypt: Crypt, on: On) -> Call {
        Call { crypt: Arc::new(Mutex::new(crypt)), mixer: Default::default(), net: Default::default(), mic: None, speakers: None, devices: Default::default(), on }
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
                if let Some(p) = enc.encode(pcm) { let p = crypt.lock().unwrap().seal(&p); n.send(at, p); }
            }))));
        }
        if self.speakers.is_none() || self.devices.1 != speakers {
            self.speakers = None;
            let mix = self.mixer.clone();
            self.speakers = Some(Stream::open(speakers, Use::Play(Box::new(move || mix.lock().unwrap().next()))));
        }
        self.devices = (mic.into(), speakers.into());
    }
    /// Starts a connection in place of any there was; gives its offer.
    pub fn connect(&self, server: Vec<std::net::IpAddr>, others: usize) -> Result<String, String> {
        self.disconnect();
        let (crypt, mixer, on) = (self.crypt.clone(), self.mixer.clone(), self.on.clone());
        let (n, offer) = rtc::Net::new(server, others, Box::new(move |e| match e {
            rtc::Ev::Up => on(Ev::Up),
            rtc::Ev::Down => on(Ev::Down),
            rtc::Ev::Candidate { candidate, mid } => on(Ev::Candidate { candidate, mid }),
            rtc::Ev::Sound(who, seq, data) => { let p = crypt.lock().unwrap().open(&who, &data); if let Some(p) = p { mixer.lock().unwrap().packet(&who, seq, &p); } }
        }))?;
        *self.net.lock().unwrap() = Some(n);
        *self.mixer.lock().unwrap() = Mixer::default(); // (packets are numbered afresh)
        Ok(offer)
    }
    pub fn net(&self) -> Option<Arc<rtc::Net>> { self.net.lock().unwrap().clone() }
    pub fn disconnect(&self) { let n = self.net.lock().unwrap().take(); if let Some(n) = n { n.close(); } }
}
impl Drop for Call { fn drop(&mut self) { self.mic = None; self.speakers = None; self.disconnect(); } }
