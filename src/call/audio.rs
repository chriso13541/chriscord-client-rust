//! What's done to sound between the microphone, the call and the speakers:
//! volumes, telling speech from silence, evening out how loud you are, and
//! playing everyone smoothly. Ported from audio.go and playout.go, whose
//! comments say why the numbers are what they are.

use super::video::{now_ms, Unwrap};
use super::codec::{Decoder, Denoiser, FRAME};
use crate::json::Json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant};

// ── Settings ─────────────────────────────────────────────────────────────────

/// Voice & Video, as the settings page has it. Read for every frame.
#[derive(Clone)]
struct Set { input: f64, output: f64, auto: bool, threshold: f64, agc: bool, denoise: bool, smooth: bool, ptt: bool, people: HashMap<String, f64> }
static SET: LazyLock<RwLock<Set>> = LazyLock::new(|| RwLock::new(Set { input: 1.0, output: 1.0, auto: true, threshold: -50.0, agc: true, denoise: true, smooth: true, ptt: false, people: HashMap::new() }));

/// Takes the settings in, and how loud each person is to you (0: muted).
pub fn configure(prefs: &Json) {
    let a = prefs.get("audio");
    let n = |k: &str, or: i64| match a.get(k) { Json::Null => or, Json::Bool(b) => *b as i64, v => v.int() };
    let gain = |v: i64| v.clamp(0, 200) as f64 / 100.0;
    *SET.write().unwrap() = Set {
        input: gain(n("inputGain", 100)), output: gain(n("outputVolume", 100)), auto: n("autoSensitivity", 1) != 0, threshold: n("thresholdDB", -50).clamp(-100, 0) as f64,
        agc: n("autoGain", 1) != 0, denoise: n("noiseSuppression", 1) != 0, smooth: n("smoothing", 1) != 0, ptt: n("ptt", 0) != 0,
        people: prefs.get("people").fields().iter().map(|(u, p)| (u.clone(), if p.b("muted") { 0.0 } else if p.get("volume").is_null() { 1.0 } else { gain(p.i("volume")) })).collect(),
    };
}
pub fn output() -> f64 { SET.read().unwrap().output }
pub fn push_to_talk() -> bool { SET.read().unwrap().ptt }

/// Muted, deafened; whether a key's holding the microphone open or shut.
pub static MUTED: AtomicBool = AtomicBool::new(false);
pub static DEAF: AtomicBool = AtomicBool::new(false);
pub static TALK: AtomicBool = AtomicBool::new(false);
pub static HUSH: AtomicBool = AtomicBool::new(false);
/// You've hung up: nothing more is sent or heard, even if the rest of it
/// takes a moment.
pub static GONE: AtomicBool = AtomicBool::new(false);
/// Whether what the microphone hears may be sent at all just now.
pub fn gate() -> bool { !GONE.load(Relaxed) && !MUTED.load(Relaxed) && !HUSH.load(Relaxed) && (!push_to_talk() || TALK.load(Relaxed)) }

/// For the settings page: how loud the microphone is and where speech
/// starts (dB), and whether it counts as speech.
pub static LEVEL: AtomicI32 = AtomicI32::new(-100);
pub static EDGE: AtomicI32 = AtomicI32::new(-50);
pub static OPEN: AtomicBool = AtomicBool::new(false);
/// How loud each person was just now (dB), you as "": for rings that grow.
static LEVELS: LazyLock<RwLock<HashMap<String, f64>>> = LazyLock::new(Default::default);
/// That, from 0 to 1.
pub fn loudness(who: &str) -> f64 { let l = if who.is_empty() { LEVEL.load(Relaxed) as f64 } else { LEVELS.read().unwrap().get(who).copied().unwrap_or(-100.0) }; ((l + 50.0) / 40.0).clamp(0.0, 1.0) }
/// Whether it's the settings page's own microphone those are about.
pub static TEST: AtomicBool = AtomicBool::new(false);

fn rms(p: &[i16]) -> f64 { if p.is_empty() { 0.0 } else { (p.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / p.len() as f64).sqrt() } }
pub fn db(p: &[i16]) -> f64 { let r = rms(p); if r < 1.0 { -100.0 } else { (20.0 * (r / 32768.0).log10()).max(-100.0) } }

// ── Your microphone ──────────────────────────────────────────────────────────

/// One microphone: cleaned up, its volume set, and whether you're talking.
pub struct Mic { test: bool, noise: Option<Denoiser>, pub open: bool, quiet: u32, floor: f64, agc: Agc }
impl Mic {
    pub fn new(test: bool) -> Mic { Mic { test, noise: None, open: false, quiet: 0, floor: -60.0, agc: Agc::default() } }
    /// Works on a frame in place. What's below the threshold comes out silent
    /// (not with push to talk: what's said while it's held is all sent).
    pub fn take(&mut self, pcm: &mut [i16; FRAME]) {
        let s = SET.read().unwrap().clone();
        if s.denoise { if self.noise.is_none() { self.noise = Denoiser::new(); } if let Some(n) = &mut self.noise { n.clean(pcm); } } else { self.noise = None; }
        if s.input != 1.0 { for v in pcm.iter_mut() { *v = (*v as f64 * s.input) as i16; } }
        let level = db(pcm);
        let edge = if s.auto {
            // The background: quieter is followed quickly, louder slowly, and
            // never from what's already been taken for speech.
            if level < self.floor { self.floor += (level - self.floor) * 0.1; } else if !self.open { self.floor += (level - self.floor) * 0.01; }
            (self.floor + 12.0).clamp(-65.0, -30.0)
        } else { s.threshold };
        if level >= edge { (self.open, self.quiet) = (true, 0); } else if self.open { self.quiet += 1; if self.quiet > 15 { self.open = false; } } // (held through the gaps between words)
        if s.agc && self.open { self.agc.apply(pcm, level, level >= edge); }
        if !self.open && !s.ptt { pcm.fill(0); }
        self.show(level, edge);
    }
    fn show(&self, level: f64, edge: f64) {
        if self.test != TEST.load(Relaxed) { return; }
        LEVEL.store(level.round() as i32, Relaxed);
        EDGE.store(edge.round() as i32, Relaxed);
        OPEN.store(self.open, Relaxed);
    }
    pub fn shut(&mut self) { (self.open, self.quiet) = (false, 0); self.show(-100.0, EDGE.load(Relaxed) as f64); }
}

/// Brings speech to a steady loudness, slowly enough not to be heard doing it.
#[derive(Default)]
struct Agc { have: bool, speech: f64, gain: f64, now: f64 }
impl Agc {
    fn apply(&mut self, pcm: &mut [i16], level: f64, speech: bool) {
        const AIM: f64 = -23.0;
        let lim = |g: f64| g.clamp(-10.0, 12.0);
        if speech && level > -70.0 {
            if !self.have { *self = Agc { have: true, speech: level, gain: lim(AIM - level) * 0.5, now: self.now }; }
            else { self.speech += (level - self.speech) * if level > self.speech { 0.08 } else { 0.02 }; }
        }
        if self.have { let want = lim(AIM - self.speech); self.gain += (want - self.gain).clamp(-1.0, 0.12); }
        // No boost in the gaps between words: the room isn't turned up with you.
        let (to, step) = if speech { (self.gain, 4.0) } else { (self.gain.min(0.0), 1.5) };
        let from = self.now;
        self.now += (to - from).clamp(-step, step);
        let (a, b) = (10f64.powf(from / 20.0), 10f64.powf(self.now / 20.0));
        let n = pcm.len() as f64;
        for (i, v) in pcm.iter_mut().enumerate() { *v = (soft(*v as f64 * (a + (b - a) * i as f64 / n) / 32768.0) * 32767.0) as i16; }
    }
}
/// Rounded off towards full scale rather than cut off at it.
fn soft(x: f64) -> f64 { let a = x.abs(); if a <= 0.7 { x } else { (0.7 + 0.3 * ((a - 0.7) / 0.3).tanh()).copysign(x) } }

// ── Everyone else ────────────────────────────────────────────────────────────

const MIN_SPARE: usize = FRAME;
const MAX_SPARE: usize = 10 * FRAME;
const CALM: Duration = Duration::from_secs(15);
const NONE: usize = usize::MAX;

/// Plays one person's voice smoothly over an uneven connection (playout.go).
struct Playout { started: bool, spare: usize, calm: Instant, least: usize, before: usize, ticks: u32, speech: f64, was_silent: bool, since_trim: u32 }
impl Playout {
    fn new() -> Playout { Playout { started: false, spare: MIN_SPARE, calm: Instant::now(), least: NONE, before: NONE, ticks: 0, speech: 0.0, was_silent: false, since_trim: 4 } }
    fn fresh(&mut self) { (self.least, self.before, self.ticks) = (NONE, NONE, 0); }
    fn silent(&self, f: &[i16]) -> bool { rms(f) < (self.speech * 0.03).max(40.0) }
    fn shorter(&mut self, n: usize) { for m in [&mut self.least, &mut self.before] { if *m != NONE { *m = m.saturating_sub(n); } } }
    /// Gets the queue ready for the next frame: whether to play one, and
    /// whether it follows a cut. `drop` takes samples off the front.
    fn next(&mut self, q: &mut Queue, now: Instant) -> (bool, bool) {
        let mut fade = false;
        if self.spare > MIN_SPARE && now.duration_since(self.calm) >= CALM { self.spare -= FRAME; self.calm = now; }
        let ready = FRAME + self.spare;
        if q.len() > 48 * 1500 { q.skip(q.len() - ready); self.fresh(); fade = true; } // a long freeze: skipped
        if !self.started {
            if q.len() < ready { return (false, fade); }
            (self.started, fade) = (true, true);
            self.fresh();
        }
        if q.len() == 0 {
            // Ran dry: wait for a few to queue up again, more of them if it
            // was in the middle of a word.
            if !self.was_silent { self.spare = (self.spare + FRAME).min(MAX_SPARE); self.calm = now; }
            self.started = false;
            return (false, fade);
        }
        // The least that's been left over lately is delay nobody needs.
        self.least = self.least.min(q.len().saturating_sub(FRAME));
        self.ticks += 1;
        if self.ticks >= 50 { (self.before, self.least, self.ticks) = (self.least, NONE, 0); }
        let floor = self.least.min(self.before);
        let extra = if floor == NONE { 0 } else { floor.saturating_sub(self.spare) };
        let level = rms(q.head());
        self.speech = if level > self.speech { level } else { self.speech * 0.998 };
        // Taken out of pauses, where nobody can hear it …
        let mut gone = 0;
        while self.was_silent && extra >= gone + FRAME && gone < 10 * FRAME && q.len() >= 2 * FRAME && self.silent(q.head()) { q.skip(FRAME); gone += FRAME; }
        // … or, a long way behind and still talking, one cycle of their voice.
        if gone == 0 && extra >= 48 * 150 && self.since_trim >= 4 && q.len() >= 2 * FRAME && !self.silent(q.head()) { let n = q.trim(); if n > 0 { gone = n; self.since_trim = 0; } }
        self.since_trim += 1;
        if gone > 0 { self.shorter(gone); fade |= gone >= FRAME; }
        self.was_silent = self.silent(q.head());
        (true, fade)
    }
}

/// A voice waiting to be played: the middle of the sound, and beside it how
/// the left differs from the right for one that's in stereo (a music bot).
#[derive(Default)]
struct Queue { mid: Vec<i16>, side: Option<Vec<i16>> }
impl Queue {
    fn len(&self) -> usize { self.mid.len() }
    fn head(&self) -> &[i16] { &self.mid[..FRAME.min(self.mid.len())] }
    fn skip(&mut self, n: usize) { self.mid.drain(..n.min(self.mid.len())); if let Some(s) = &mut self.side { s.drain(..n.min(s.len())); } }
    fn add(&mut self, pcm: &[i16], channels: usize) {
        if channels == 1 { self.mid.extend(pcm); if let Some(s) = &mut self.side { s.resize(self.mid.len(), 0); } return; }
        let s = self.side.get_or_insert_with(Vec::new);
        s.resize(self.mid.len(), 0);
        for c in pcm.chunks_exact(2) { let (l, r) = (c[0] as i32, c[1] as i32); self.mid.push(((l + r) / 2) as i16); s.push(((l - r) / 2) as i16); }
    }
    /// Takes one pitch cycle off the front without it being heard: the first
    /// two are blended into one. Gives how long it was, or 0 if there's none.
    fn trim(&mut self) -> usize {
        let x = &mut self.mid[..FRAME];
        let (mut best, mut close) = (0, 0.9);
        for lag in 120..=480 {
            let (mut xy, mut xx, mut yy) = (0f64, 0f64, 0f64);
            for i in 0..lag { let (a, b) = (x[i] as f64, x[i + lag] as f64); xy += a * b; xx += a * a; yy += b * b; }
            if xx < 1.0 || yy < 1.0 || !(0.5..=2.0).contains(&(xx / yy)) { continue; }
            let c = xy / (xx * yy).sqrt();
            if c > close { (best, close) = (lag, c); }
        }
        for i in 0..best { let w = (i as f64 + 0.5) / best as f64; x[best + i] = (x[i] as f64 * (1.0 - w) + x[best + i] as f64 * w).round() as i16; }
        if best > 0 { self.skip(best); }
        best
    }
}

/// One other person's sound.
struct Voice { dec: Decoder, q: Queue, out: Playout, fade: bool, seq: Option<u64>, high: Option<Instant> }

/// Everyone in the call but you, mixed.
#[derive(Default)]
pub struct Mixer { voices: HashMap<String, Voice>, screens: HashMap<String, Tune> }
impl Mixer {
    /// An opened packet from someone, and its number in the order sent.
    pub fn packet(&mut self, who: &str, seq: u64, data: &[u8]) {
        if !self.voices.contains_key(who) { let Some(dec) = Decoder::new(1) else { return }; self.voices.insert(who.into(), Voice { dec, q: Queue::default(), out: Playout::new(), fade: true, seq: None, high: None }); }
        let v = self.voices.get_mut(who).unwrap();
        let lost = match v.seq { Some(s) if seq <= s && s - seq < 100 => return, Some(s) if seq > s && seq - s <= 6 => seq - s - 1, _ => 0 }; // (late or twice; a few missing)
        v.seq = Some(seq);
        // Opus says in its first byte whether it's stereo.
        if v.dec.1 == 1 && data.first().is_some_and(|b| b & 4 != 0) { if let Some(d) = Decoder::new(2) { v.dec = d; } }
        for _ in 0..lost { if let Some(p) = v.dec.decode(None) { v.q.add(&p, v.dec.1); } }
        if let Some(p) = v.dec.decode(Some(data)) { v.q.add(&p, v.dec.1); }
    }
    pub fn only(&mut self, who: &[String]) { self.voices.retain(|u, _| who.contains(u)); self.screens.retain(|u, _| who.contains(u)); }
    /// A packet of a shared screen's sound, and when it's from.
    pub fn screen(&mut self, who: &str, seq: u64, at: u64, data: &[u8]) { if !self.screens.contains_key(who) { let Some(t) = Tune::new() else { return }; self.screens.insert(who.into(), t); } self.screens.get_mut(who).unwrap().packet(seq, at, data, now_ms()); }
    pub fn no_screen(&mut self, who: &str) { self.screens.remove(who); }

    /// The next 20 ms for the speakers, left and right side by side.
    pub fn next(&mut self) -> [i16; FRAME * 2] { self.at(Instant::now()) }
    fn at(&mut self, now: Instant) -> [i16; FRAME * 2] {
        let s = SET.read().unwrap().clone();
        let deaf = DEAF.load(Relaxed) || GONE.load(Relaxed);
        let mut mix = [0f64; FRAME * 2];
        for (who, v) in &mut self.voices {
            let mut play = true;
            if s.smooth { let (p, f) = v.out.next(&mut v.q, now); play = p; v.fade |= f; } else { v.catch_up(now); }
            let n = if play { FRAME.min(v.q.len()) } else { 0 };
            if let Ok(mut l) = LEVELS.write() { let v = db(&v.q.mid[..n]); match l.get_mut(who) { Some(x) => *x = v, None => { l.insert(who.clone(), v); } } }
            if n == 0 { continue; }
            let g = s.people.get(who).copied().unwrap_or(1.0) * s.output;
            let fade = if std::mem::take(&mut v.fade) { 240 } else { 0 };
            if !deaf && g > 0.0 { for i in 0..n {
                let k = g * if i < fade { i as f64 / fade as f64 } else { 1.0 };
                let (m, d) = (v.q.mid[i] as f64 * k, v.q.side.as_ref().map_or(0.0, |s| s[i] as f64 * k));
                mix[2 * i] += m + d;
                mix[2 * i + 1] += m - d;
            } }
            v.q.skip(n);
        }
        // Deafening is for voices: what you've chosen to watch keeps its sound.
        for (who, t) in &mut self.screens {
            let g = if GONE.load(Relaxed) { 0.0 } else { s.people.get(&format!("screen:{who}")).copied().unwrap_or(1.0) * s.output };
            let f = t.next(who, now_ms());
            for (m, v) in mix.iter_mut().zip(f) { *m += v * g; }
        }
        mix.map(|v| v as i16)
    }
}
/// A shared screen's sound, in stereo, kept in step with its picture: held
/// back until the picture's had time to get here too, by playing it a
/// little faster or slower than it came (avsync.go).
struct Tune {
    dec: Decoder, seq: Option<u64>, stamps: Unwrap, buf: Vec<i16>, frac: f64,
    /** When the first of `buf` is from, by the sharer's clock (ms). */ head: f64,
    /** The soonest any's come after it was captured, over the last few seconds. */ soonest: Option<(f64, f64, f64)>,
    /** How long after it's captured it's to be heard, and since when that's looked wrong. */ aim: f64, off: Option<f64>, fade: bool, /** Waiting till it's time. */ held: bool,
}
/// How long the speakers take, about (ms).
const OUT: f64 = 45.0;
impl Tune {
    fn new() -> Option<Tune> { Some(Tune { dec: Decoder::new(2)?, seq: None, stamps: Unwrap::default(), buf: vec![], frac: 0.0, head: 0.0, soonest: None, aim: 0.0, off: None, fade: true, held: true }) }
    fn packet(&mut self, seq: u64, at: u64, data: &[u8], now: f64) {
        let lost = match self.seq { Some(s) if seq <= s && s - seq < 100 => return, Some(s) if seq > s && seq - s <= 6 => seq - s - 1, _ => 0 };
        self.seq = Some(seq);
        for _ in 0..lost { if let Some(p) = self.dec.decode(None) { self.buf.extend(p); } }
        let Some(p) = self.dec.decode(Some(data)) else { return };
        let from = self.stamps.ms(at, 48000.0);
        let late = now - from;
        self.soonest = Some(match self.soonest { None => (late, late, now), Some((_, w, t)) if now - t > 5000.0 => (w.min(late), late, now), Some((m, w, t)) => (m.min(late), w.min(late), t) });
        let queued = self.buf.len() as f64 / 96.0;
        if self.buf.is_empty() || (self.head + queued - from).abs() > 60.0 { self.head = from - queued; }
        self.buf.extend(p);
    }
    fn drop(&mut self, frames: usize) { let n = (frames * 2).min(self.buf.len()); self.buf.drain(..n); self.head += (n / 2) as f64 / 48.0; }
    /// How fast to play it; None: not yet.
    fn rate(&mut self, who: &str, now: f64) -> Option<f64> {
        if self.buf.len() > 48000 * 4 { self.drop(self.buf.len() / 2 - 96000); }
        let (soonest, _, _) = self.soonest?;
        // Room for an uneven connection, and for the picture; never more than a second.
        let mut want = soonest + 100.0 + OUT;
        if let Some(p) = super::video::picture_lag(who) { want = want.max(p + 20.0); }
        want = want.min(soonest + 1000.0);
        if self.aim == 0.0 || (want - self.aim).abs() > 1500.0 { (self.aim, self.off) = (want, None); }
        else if (want - self.aim).abs() > 60.0 { if now - *self.off.get_or_insert(now) > 3000.0 { (self.aim, self.off) = (want, None); } } else { self.off = None; }
        if self.buf.is_empty() { return Some(1.0); }
        let at = now - self.head + OUT;
        let mut by = at - self.aim;
        super::video::heard(who, if by > 400.0 { self.aim } else { at });
        if by > 0.0 && self.buf.len() / 2 < 48 * 40 { return Some(1.0); } // (hurrying would only run it dry)
        if by > 400.0 { self.drop((by * 48.0) as usize); self.fade = true; by = 0.0; }
        if by < if self.held { -8.0 } else { -150.0 } { (self.fade, self.held) = (true, true); return None; }
        self.held = false;
        Some(if by.abs() > 120.0 { 1.0 + 0.025 * by.signum() } else if by.abs() > 15.0 { 1.0 + by.clamp(-100.0, 100.0) / 10000.0 } else { 1.0 })
    }
    /// The next 20 ms.
    fn next(&mut self, who: &str, now: f64) -> [f64; FRAME * 2] {
        let mut out = [0f64; FRAME * 2];
        let Some(rate) = self.rate(who, now) else { return out };
        let (have, mut at, mut n) = (self.buf.len() / 2, self.frac, 0);
        while n < FRAME {
            let i = at as usize;
            if i + 1 >= have { break; }
            let t = at - i as f64;
            for c in 0..2 { out[2 * n + c] = self.buf[2 * i + c] as f64 * (1.0 - t) + self.buf[2 * i + 2 + c] as f64 * t; }
            n += 1;
            at += rate;
        }
        let used = (at as usize).min(have);
        self.drop(used);
        self.frac = (at - used as f64).max(0.0);
        // Eased in after a break, and out when it runs dry, so neither clicks.
        let k = n.min(96);
        if n > 0 && std::mem::take(&mut self.fade) { for i in 0..k { for c in 0..2 { out[2 * i + c] *= i as f64 / k as f64; } } }
        if n < FRAME { for i in 0..k { for c in 0..2 { out[2 * (n - 1 - i) + c] *= i as f64 / k as f64; } } self.fade = true; }
        out
    }
}

impl Voice {
    /// Without the smoothing: skips ahead when it's got well behind.
    fn catch_up(&mut self, now: Instant) {
        let n = self.q.len();
        if n <= 48 * 120 { self.high = None; return; }
        if n <= 48 * 250 && now.duration_since(*self.high.get_or_insert(now)) < Duration::from_secs(2) { return; }
        self.q.skip(n - 48 * 60);
        (self.high, self.fade) = (None, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn with_the_picture() {
        // Sound captured steadily arrives 30 ms later, unevenly; the picture takes 300.
        let (mut t, mut e) = (Tune::new().unwrap(), Encoder::new().unwrap());
        let p = e.encode(&tone(0, 200.0, 8000.0)).unwrap();
        let base = 5000.0;
        super::super::video::set_picture_lag("tess", base + 300.0);
        let mut quiet = 0;
        for n in 0..600u64 {
            let now = base + 30.0 + n as f64 * 20.0;
            if n % 2 == 1 { for m in [n - 1, n] { t.packet(m, m * 960, &p, now); } }
            let f = t.next("tess", now);
            if n > 50 { quiet += f.iter().all(|v| *v == 0.0) as u32; assert!((now - t.head - base + OUT - 320.0).abs() < 60.0, "{n}: heard {} ms after it was captured", now - t.head - base + OUT); }
        }
        assert_eq!(quiet, 0);
    }
    use crate::call::codec::Encoder;
    use std::sync::Mutex;
    static ONE: Mutex<()> = Mutex::new(()); // (the settings are everyone's)
    fn set(j: &str) { configure(&Json::parse(j).unwrap()); }
    fn tone(n: usize, hz: f64, loud: f64) -> [i16; FRAME] { std::array::from_fn(|i| (((n * FRAME + i) as f64 * hz * std::f64::consts::TAU / 48000.0).sin() * loud) as i16) }

    #[test]
    fn microphone() {
        let _l = ONE.lock().unwrap_or_else(|e| e.into_inner());
        set(r#"{"audio":{"noiseSuppression":false,"autoGain":true}}"#);
        let mut m = Mic::new(false);
        // A quiet room is silence; a quiet voice is brought up.
        for n in 0..100 { let mut f = tone(n, 60.0, 20.0); m.take(&mut f); assert!(!m.open && f.iter().all(|s| *s == 0)); }
        let mut f = [0; FRAME];
        for n in 0..250 { f = tone(n, 200.0, 800.0); m.take(&mut f); assert!(m.open); }
        assert!((db(&tone(0, 200.0, 800.0)) - -35.2).abs() < 0.2 && (db(&f) - -23.2).abs() < 1.0, "{}", db(&f));
        // Held open for a moment after, then shut.
        let mut left = 0;
        while m.open { let mut f = [0; FRAME]; m.take(&mut f); left += 1; }
        assert_eq!(left, 16);
        // Loud isn't cut off, and the input volume counts.
        assert!(soft(5.0) < 1.0 && soft(0.5) == 0.5 && soft(-2.0) > -1.0);
        set(r#"{"audio":{"noiseSuppression":false,"autoGain":false,"inputGain":50,"autoSensitivity":false,"thresholdDB":-60}}"#);
        let mut f = tone(0, 200.0, 8000.0); let was = db(&f); Mic::new(false).take(&mut f);
        assert!((was - db(&f) - 6.0).abs() < 0.1);
        // Push to talk: shut until it's held.
        set(r#"{"audio":{"ptt":true}}"#);
        assert!(!gate()); TALK.store(true, Relaxed); assert!(gate()); HUSH.store(true, Relaxed); assert!(!gate());
        TALK.store(false, Relaxed); HUSH.store(false, Relaxed); set("{}"); assert!(gate());
    }
    #[test]
    fn playing() {
        let _l = ONE.lock().unwrap_or_else(|e| e.into_inner());
        set("{}");
        let (mut m, mut e, t0) = (Mixer::default(), Encoder::new().unwrap(), Instant::now());
        let at = |n: u64| t0 + Duration::from_millis(20 * n);
        let mut send = |m: &mut Mixer, n: usize, loud: f64| { let p = e.encode(&tone(n, 200.0, loud)).unwrap(); m.packet("bob", n as u64, &p) };
        // Waits for two, then plays without a gap though they come in pairs.
        send(&mut m, 0, 8000.0);
        assert!(m.at(at(0)).iter().all(|s| *s == 0));
        for n in 1..60 { if n % 2 == 1 { send(&mut m, n, 8000.0); send(&mut m, n + 1, 8000.0); } let f = m.at(at(n as u64)); if n > 3 { assert!(rms(&f) > 4000.0, "a gap at {n}"); } }
        // Half as loud; then muted; then you're deafened.
        let loud = |m: &mut Mixer, n: usize, j: &str| { set(j); let mut r = 0.0; for i in n..n + 4 { r = rms(&m.at(at(i as u64))); } r };
        for n in 61..80 { send(&mut m, n, 8000.0); }
        let full = loud(&mut m, 60, "{}");
        assert!((loud(&mut m, 64, r#"{"people":{"bob":{"volume":50}}}"#) / full - 0.5).abs() < 0.05);
        assert!((loud(&mut m, 68, r#"{"audio":{"outputVolume":200}}"#) / full - 2.0).abs() < 0.1);
        assert!(loud(&mut m, 72, r#"{"people":{"bob":{"volume":150,"muted":true}}}"#) == 0.0);
        set("{}");
        DEAF.store(true, Relaxed); assert!(m.at(at(76)).iter().all(|s| *s == 0)); DEAF.store(false, Relaxed);
        // A burst after a stall: the delay's gone again a few seconds later.
        for n in 80..130 { send(&mut m, n, 8000.0); }
        assert!(m.voices["bob"].q.len() > 48 * 900);
        for n in 130..430 { send(&mut m, n, if n % 50 < 25 { 8000.0 } else { 0.0 }); m.at(at(n as u64)); }
        assert!(m.voices["bob"].q.len() < 48 * 120, "{} ms behind", m.voices["bob"].q.len() / 48);
        // Late, twice, or a few missing.
        let q = m.voices["bob"].q.len(); m.packet("bob", 400, &[0; 20]); assert_eq!(m.voices["bob"].q.len(), q);
        send(&mut m, 432, 8000.0); assert_eq!(m.voices["bob"].q.len(), q + 3 * FRAME);
        m.only(&["ann".into()]); assert!(m.voices.is_empty());
    }
    #[test]
    fn stereo() {
        let mut q = Queue::default();
        q.add(&[5; 100], 1); q.add(&[1000, 200, -300, 300], 2);
        assert_eq!((q.len(), &q.mid[100..], &q.side.as_ref().unwrap()[99..]), (102, &[600, 0][..], &[0, 400, -300][..]));
        q.skip(101); assert_eq!((q.mid[0] + q.side.as_ref().unwrap()[0], q.mid[0] - q.side.as_ref().unwrap()[0]), (-300, 300));
    }
}
