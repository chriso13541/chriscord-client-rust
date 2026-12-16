//! The microphone and the speakers: 20 ms at a time, in on one thread and
//! out on another, for as long as a `Stream` is kept. One that breaks (it
//! was unplugged, the sound server restarted) is opened again by itself, on
//! the system's default if the one chosen is gone.
//!
//! On Linux it speaks to PulseAudio or PipeWire directly, so nothing has to
//! be installed to build or run it; elsewhere it's the system's own sound
//! through cpal.

use super::codec::FRAME;
use crate::log;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

/// What's done with a frame from the microphone, or makes one (left and
/// right side by side) for the speakers.
pub enum Use { Hear(Box<dyn FnMut(&mut [i16; FRAME]) + Send>), Play(Box<dyn FnMut() -> [i16; FRAME * 2] + Send>), /** What the computer's playing, left and right (Linux). */ #[cfg_attr(not(target_os = "linux"), allow(dead_code))] Tap(Box<dyn FnMut(&[i16; FRAME * 2]) + Send>) }
/// Whether there's a sound server.
#[cfg(target_os = "linux")]
pub fn there() -> bool { pulseaudio::socket_path_from_env().is_some() }

pub struct Stream { stop: Arc<AtomicBool>, thread: Option<std::thread::JoinHandle<()>>, #[cfg(target_os = "linux")] sock: Arc<std::sync::Mutex<Option<std::os::unix::net::UnixStream>>> }

impl Stream {
    /// `device` is as the settings have it: "sys:<name>", or empty for the
    /// system's default.
    pub fn open(device: &str, mut what: Use) -> Stream {
        let stop = Arc::new(AtomicBool::new(false));
        let (s, want) = (stop.clone(), device.strip_prefix("sys:").unwrap_or("").to_string());
        #[cfg(target_os = "linux")]
        let sock = Arc::new(std::sync::Mutex::new(None));
        #[cfg(target_os = "linux")]
        let k = sock.clone();
        let thread = std::thread::Builder::new().name("sound".into()).spawn(move || {
            let kind = match what { Use::Hear(_) => "microphone", Use::Play(_) => "speakers", Use::Tap(_) => "shared sound" };
            let (mut fall, mut said) = (false, String::new());
            while !s.load(Relaxed) {
                let dev = if fall { "" } else { &want };
                #[cfg(target_os = "linux")]
                let r = pulse::run(dev, &mut what, &k, &s);
                #[cfg(not(target_os = "linux"))]
                let r = system::run(dev, &mut what, &s);
                if s.load(Relaxed) { break; }
                let Err(e) = r else { continue }; // (only moved to another device)
                if e != said { log!("call: {kind}: {e}"); said = e; }
                fall = !fall && !want.is_empty();
                if !fall { for _ in 0..20 { if !s.load(Relaxed) { std::thread::sleep(Duration::from_millis(100)); } } }
            }
        }).ok();
        Stream { stop, thread, #[cfg(target_os = "linux")] sock }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        #[cfg(target_os = "linux")]
        if let Some(k) = self.sock.lock().unwrap().take() { let _ = k.shutdown(std::net::Shutdown::Both); }
        if let Some(t) = self.thread.take() { t.thread().unpark(); let _ = t.join(); }
    }
}

#[cfg(target_os = "linux")]
mod pulse {
    use super::*;
    use pulseaudio::protocol::{self as p, Command as C, Prop};
    use std::io::{BufReader, Read};
    use std::os::unix::net::UnixStream;
    const MONO: usize = FRAME * 2; // bytes
    const STEREO: usize = FRAME * 4;

    /// Until it breaks or it's stopped.
    pub fn run(dev: &str, what: &mut Use, kill: &std::sync::Mutex<Option<UnixStream>>, stop: &AtomicBool) -> Result<(), String> {
        let path = pulseaudio::socket_path_from_env().ok_or("no PulseAudio or PipeWire sound server is running")?;
        let sock = UnixStream::connect(path).map_err(|e| format!("couldn't reach the sound server: {e}"))?;
        *kill.lock().unwrap() = sock.try_clone().ok();
        if stop.load(Relaxed) { return Ok(()); }
        go(dev, what, BufReader::new(sock)).map_err(|e| e.to_string())
    }
    fn name(dev: &str, or: &std::ffi::CStr) -> Option<std::ffi::CString> { if dev.is_empty() { Some(or.to_owned()) } else { std::ffi::CString::new(dev).ok() } }

    fn go(dev: &str, what: &mut Use, mut s: BufReader<UnixStream>) -> Result<(), Box<dyn std::error::Error>> {
        let cookie = pulseaudio::cookie_path_from_env().and_then(|c| std::fs::read(c).ok()).unwrap_or_default();
        p::write_command_message(s.get_mut(), 0, &C::Auth(p::AuthParams { version: p::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie }), p::MAX_VERSION)?;
        let v = p::read_reply_message::<p::AuthReply>(&mut s, p::MAX_VERSION)?.1.version.min(p::MAX_VERSION);
        let mut props = p::Props::new();
        props.set(Prop::ApplicationName, c"Chriscord");
        p::write_command_message(s.get_mut(), 1, &C::SetClientName(props), v)?;
        p::read_reply_message::<p::SetClientNameReply>(&mut s, v)?;
        let spec = |channels| p::SampleSpec { format: p::SampleFormat::S16Le, channels, sample_rate: 48000 };
        let mut props = p::Props::new();
        props.set(Prop::MediaName, c"Voice call");
        let flags = p::stream::StreamFlags { adjust_latency: true, ..Default::default() };
        match what {
            Use::Hear(f) => {
                p::write_command_message(s.get_mut(), 2, &C::CreateRecordStream(p::RecordStreamParams {
                    sample_spec: spec(1), channel_map: p::ChannelMap::mono(), source_name: name(dev, p::DEFAULT_SOURCE), props, flags,
                    buffer_attr: p::stream::BufferAttr { fragment_size: MONO as u32, ..Default::default() }, ..Default::default()
                }), v)?;
                p::read_reply_message::<p::CreateRecordStreamReply>(&mut s, v)?;
                let mut q: Vec<u8> = vec![];
                loop {
                    let d = p::read_descriptor(&mut s)?;
                    let mut b = vec![0; d.length as usize];
                    s.read_exact(&mut b)?;
                    if d.channel == u32::MAX { broken(&p::Command::read_tag_prefixed(&mut std::io::Cursor::new(b), v)?.1)?; continue; }
                    q.extend(b);
                    let n = q.len() / MONO * MONO;
                    for c in q[..n].chunks_exact(MONO) { f(&mut std::array::from_fn(|i| i16::from_le_bytes([c[2 * i], c[2 * i + 1]]))); }
                    q.drain(..n);
                }
            }
            Use::Tap(f) => {
                let mut props = props;
                props.set(Prop::MediaName, c"Screen share sound");
                p::write_command_message(s.get_mut(), 2, &C::CreateRecordStream(p::RecordStreamParams {
                    sample_spec: spec(2), channel_map: p::ChannelMap::stereo(), source_name: Some(c"@DEFAULT_MONITOR@".to_owned()), props, flags,
                    buffer_attr: p::stream::BufferAttr { fragment_size: STEREO as u32, ..Default::default() }, ..Default::default()
                }), v)?;
                p::read_reply_message::<p::CreateRecordStreamReply>(&mut s, v)?;
                let mut q: Vec<u8> = vec![];
                loop {
                    let d = p::read_descriptor(&mut s)?;
                    let mut b = vec![0; d.length as usize];
                    s.read_exact(&mut b)?;
                    if d.channel == u32::MAX { broken(&p::Command::read_tag_prefixed(&mut std::io::Cursor::new(b), v)?.1)?; continue; }
                    q.extend(b);
                    let n = q.len() / STEREO * STEREO;
                    for c in q[..n].chunks_exact(STEREO) { f(&std::array::from_fn(|i| i16::from_le_bytes([c[2 * i], c[2 * i + 1]]))); }
                    q.drain(..n);
                }
            }
            Use::Play(f) => {
                p::write_command_message(s.get_mut(), 2, &C::CreatePlaybackStream(p::PlaybackStreamParams {
                    sample_spec: spec(2), channel_map: p::ChannelMap::stereo(), sink_name: name(dev, p::DEFAULT_SINK), props, flags,
                    buffer_attr: p::stream::BufferAttr { target_length: 2 * STEREO as u32, minimum_request_length: STEREO as u32, ..Default::default() }, ..Default::default()
                }), v)?;
                let (_, r) = p::read_reply_message::<p::CreatePlaybackStreamReply>(&mut s, v)?;
                let (mut want, mut q): (usize, Vec<u8>) = (r.requested_bytes as usize, vec![]);
                loop {
                    // Only ever what's asked for, so nothing queues up there.
                    while q.len() < want { q.extend(f().iter().flat_map(|s| s.to_le_bytes())); }
                    if want > 0 { p::write_memblock(s.get_mut(), r.channel, &q[..want], 0)?; q.drain(..want); }
                    want = match p::read_command_message(&mut s, v)?.1 { C::Request(r) => r.length as usize, c => { broken(&c)?; 0 } };
                }
            }
        }
    }
    /// The server saying the stream's over.
    fn broken(c: &C) -> Result<(), String> {
        match c { C::PlaybackStreamKilled(_) | C::RecordStreamKilled(_) => Err("the device went away".into()), C::Error(e) => Err(format!("{e:?}")), _ => Ok(()) }
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{Data, SampleFormat};
    use std::sync::mpsc;

    /// Every device, as (id, name): what's heard from, or played to.
    pub fn list(hear: bool) -> Vec<(String, String)> {
        let h = cpal::default_host();
        let all: Vec<cpal::Device> = h.devices().map(|d| d.collect()).unwrap_or_default();
        all.into_iter().filter(|d| if hear { d.supports_input() } else { d.supports_output() }).filter_map(|d| Some((format!("sys:{}", d.id().ok()?), d.description().ok()?.name().to_string()))).collect()
    }
    fn read(d: &Data) -> Vec<f32> {
        match d.sample_format() {
            SampleFormat::F32 => d.as_slice::<f32>().unwrap_or(&[]).to_vec(),
            SampleFormat::I16 => d.as_slice::<i16>().unwrap_or(&[]).iter().map(|s| *s as f32 / 32768.0).collect(),
            SampleFormat::I32 => d.as_slice::<i32>().unwrap_or(&[]).iter().map(|s| (*s as f64 / 2147483648.0) as f32).collect(),
            _ => vec![],
        }
    }
    fn write(d: &mut Data, mut next: impl FnMut() -> f32) {
        match d.sample_format() {
            SampleFormat::F32 => for s in d.as_slice_mut::<f32>().into_iter().flatten() { *s = next(); },
            SampleFormat::I16 => for s in d.as_slice_mut::<i16>().into_iter().flatten() { *s = (next() * 32767.0) as i16; },
            SampleFormat::I32 => for s in d.as_slice_mut::<i32>().into_iter().flatten() { *s = (next() as f64 * 2147483647.0) as i32; },
            _ => {}
        }
    }
    /// Until it breaks, it's stopped, or the default's another device now.
    pub fn run(dev: &str, what: &mut Use, stop: &AtomicBool) -> Result<(), String> {
        let h = cpal::default_host();
        let hear = matches!(what, Use::Hear(_));
        let default = || if hear { h.default_input_device() } else { h.default_output_device() };
        let d = if dev.is_empty() { default() } else { dev.parse().ok().and_then(|id| h.device_by_id(&id)) }.ok_or("there's no such device")?;
        let cfg = if hear { d.default_input_config() } else { d.default_output_config() }.map_err(|e| e.to_string())?;
        let (fmt, rate, ch) = (cfg.sample_format(), cfg.sample_rate(), cfg.channels() as usize);
        if !matches!(fmt, SampleFormat::F32 | SampleFormat::I16 | SampleFormat::I32) { return Err(format!("can't use sound as {fmt}")); }
        // Its sound goes over a channel: what's done with it can take a few
        // milliseconds, too long for where the system calls us.
        let (bad_tx, bad) = mpsc::channel::<String>();
        let err = move |e: cpal::Error| if !matches!(e.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied) { let _ = bad_tx.send(e.to_string()); };
        let moved = || dev.is_empty() && default().and_then(|n| n.id().ok()).is_some_and(|n| d.id().is_ok_and(|o| o != n));
        let mut ticks = 0;
        let mut over = |wait: Duration| -> Option<Result<(), String>> {
            if stop.load(Relaxed) { return Some(Ok(())); }
            if let Ok(e) = bad.recv_timeout(wait) { return Some(Err(e)); }
            ticks += 1;
            (ticks % 100 == 0 && moved()).then_some(Ok(()))
        };
        match what {
            Use::Tap(_) => Err("not on this system".into()),
            Use::Hear(f) => {
                let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(64);
                let s = d.build_input_stream_raw(cfg.into(), fmt, move |d: &Data, _: &_| { let _ = tx.try_send(read(d)); }, err, None).map_err(|e| e.to_string())?;
                s.play().map_err(|e| e.to_string())?;
                let (mut rs, mut q) = (Resample::new(rate, 48000), Vec::<f32>::new());
                loop {
                    while let Ok(b) = rx.recv_timeout(Duration::from_millis(10)) {
                        let mono: Vec<f32> = b.chunks_exact(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect();
                        rs.run(&mono, &mut q);
                        while q.len() >= FRAME { f(&mut std::array::from_fn(|i| (q[i] * 32767.0) as i16)); q.drain(..FRAME); }
                        if stop.load(Relaxed) { break; }
                    }
                    if let Some(r) = over(Duration::from_millis(1)) { return r; }
                }
            }
            Use::Play(f) => {
                // Frames wait here, two of them and what the device takes at once.
                use std::collections::VecDeque;
                let q = Arc::new(std::sync::Mutex::new(VecDeque::<[f32; 2]>::new()));
                let most = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let (q2, m2, me) = (q.clone(), most.clone(), std::thread::current());
                let s = d.build_output_stream_raw(cfg.into(), fmt, move |d: &mut Data, _: &_| {
                    let mut q = q2.lock().unwrap();
                    m2.fetch_max(d.len() / ch, Relaxed);
                    let (mut c, mut now) = (0, [0f32; 2]);
                    write(d, || {
                        if c == 0 { now = q.pop_front().unwrap_or_default(); }
                        let v = match (ch, c) { (1, _) => (now[0] + now[1]) / 2.0, (_, 0 | 1) => now[c], _ => 0.0 };
                        c = (c + 1) % ch;
                        v
                    });
                    drop(q);
                    me.unpark();
                }, err, None).map_err(|e| e.to_string())?;
                s.play().map_err(|e| e.to_string())?;
                let mut rs = [Resample::new(48000, rate), Resample::new(48000, rate)];
                let frame = rate as usize / 50;
                loop {
                    while q.lock().unwrap().len() < most.load(Relaxed).max(frame / 2) + frame / 2 {
                        let x = f();
                        let mut o = [vec![], vec![]];
                        for c in 0..2 { rs[c].run(&x.iter().skip(c).step_by(2).map(|s| *s as f32 / 32768.0).collect::<Vec<_>>(), &mut o[c]); }
                        q.lock().unwrap().extend(o[0].iter().zip(&o[1]).map(|(l, r)| [*l, *r]));
                    }
                    std::thread::park_timeout(Duration::from_millis(10));
                    if let Some(r) = over(Duration::ZERO) { return r; }
                }
            }
        }
    }
}
#[cfg(not(target_os = "linux"))]
pub use system::list;

/// Changes sound from one rate to another (a 44.1 kHz headset), cleanly.
#[cfg(any(test, not(target_os = "linux")))]
pub struct Resample { step: f64, at: f64, past: Vec<f32>, taps: Vec<[f32; Self::N]> }
#[cfg(any(test, not(target_os = "linux")))]
impl Resample {
    const N: usize = 32;
    const PHASES: usize = 256;
    pub fn new(from: u32, to: u32) -> Resample {
        use std::f64::consts::PI;
        // A windowed sinc, cutting off below whichever rate's lower.
        let cut = (to as f64 / from as f64).min(1.0) * 0.94;
        let taps = if from == to { vec![] } else { (0..=Self::PHASES).map(|p| {
            let t: [f64; Self::N] = std::array::from_fn(|i| {
                let x = i as f64 - (Self::N / 2 - 1) as f64 - p as f64 / Self::PHASES as f64;
                let w = 0.5 + 0.5 * (PI * x / (Self::N / 2) as f64).cos();
                w * if x.abs() < 1e-9 { cut } else { (PI * x * cut).sin() / (PI * x) }
            });
            let sum: f64 = t.iter().sum();
            t.map(|v| (v / sum) as f32)
        }).collect() };
        Resample { step: from as f64 / to as f64, at: 0.0, past: vec![0.0; Self::N - 1], taps }
    }
    pub fn run(&mut self, x: &[f32], out: &mut Vec<f32>) {
        if self.taps.is_empty() { out.extend(x); return; }
        self.past.extend(x);
        while self.at as usize + Self::N <= self.past.len() {
            let i = self.at as usize;
            let t = &self.taps[((self.at - i as f64) * Self::PHASES as f64).round() as usize];
            out.push(self.past[i..i + Self::N].iter().zip(t).map(|(a, b)| a * b).sum());
            self.at += self.step;
        }
        let n = (self.at as usize).min(self.past.len());
        self.past.drain(..n);
        self.at -= n as f64;
    }
}

#[cfg(test)]
#[test]
fn resampling() {
    for (from, to) in [(44100u32, 48000u32), (48000, 44100), (16000, 48000), (48000, 48000)] {
        let (mut r, mut out) = (Resample::new(from, to), vec![]);
        let x: Vec<f32> = (0..from).map(|i| (i as f64 * 1000.0 * std::f64::consts::TAU / from as f64).sin() as f32 * 0.5).collect();
        for c in x.chunks(441) { r.run(c, &mut out); }
        assert!((out.len() as i64 - to as i64).abs() < 100, "{from}→{to}: {}", out.len());
        // Still a clean 1 kHz: take the best-fitting one out and see what's left.
        let s = &out[1000..out.len() - 1000];
        let w = 1000.0 * std::f64::consts::TAU / to as f64;
        let (a, b) = s.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, v)| (a + *v as f64 * (i as f64 * w).sin(), b + *v as f64 * (i as f64 * w).cos()));
        let (a, b) = (a * 2.0 / s.len() as f64, b * 2.0 / s.len() as f64);
        let left = (s.iter().enumerate().map(|(i, v)| (*v as f64 - a * (i as f64 * w).sin() - b * (i as f64 * w).cos()).powi(2)).sum::<f64>() / s.len() as f64).sqrt();
        assert!((a.hypot(b) - 0.5).abs() < 0.01 && left < 0.003, "{from}→{to}: {} {left}", a.hypot(b));
    }
}
