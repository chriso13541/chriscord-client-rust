//! Keeping the call out of a shared screen's sound (the Go client's echo.go).
//!
//! On Linux what's shared is everything the computer plays, so the call
//! itself is in there, and everyone would hear themselves. Windows leaves
//! this app out, but not always. What this app played is kept for a few
//! seconds and looked for in the recording; where it's found, it's taken out
//! again with a short filter that's fitted every second. It's a copy, not
//! something a microphone heard, so next to nothing's left of it.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

const RATE: usize = 48000;
/// How much of what was played is kept, and how much is compared.
const KEPT: usize = 4 * RATE;
const WIN: usize = RATE;
/// The search runs at a quarter of the rate, from −200 ms to +600 ms.
const DOWN: usize = 4;
const LAG_MIN: i64 = -(RATE as i64) / 5;
const LAG_MAX: i64 = RATE as i64 * 3 / 5;
/// The filter's length, and how much of it is before the main delay.
const TAPS: usize = 64;
const PRE: usize = 16;
/// How alike is "it's in there"; or this much, if it stands out this far.
const FOUND: f64 = 0.35;
const WEAK: f64 = 0.04;
const STANDS: f64 = 10.0;
/// A hole this long in either is filled with silence.
const GAP: usize = RATE / 20;

struct Ring { buf: Vec<f32>, /** Frames ever added, on the wall clock. */ total: i64, start: Instant }
#[derive(Clone)]
struct Played(Arc<(AtomicBool, Mutex<Ring>)>);
static PLAYED: LazyLock<Played> = LazyLock::new(|| Played::new());
/// What's just been given to the speakers: left and right, side by side.
pub fn played(pcm: &[i16]) { if PLAYED.0 .0.load(Relaxed) { PLAYED.push(pcm); } }

impl Played {
    fn new() -> Played { Played(Arc::new((AtomicBool::new(false), Mutex::new(Ring { buf: vec![], total: 0, start: Instant::now() })))) }
    fn on(&self) { { let mut r = self.0 .1.lock().unwrap(); r.buf = vec![0.0; KEPT * 2]; r.total = 0; r.start = Instant::now(); } self.0 .0.store(true, Relaxed); }
    fn off(&self) { self.0 .0.store(false, Relaxed); self.0 .1.lock().unwrap().buf = vec![]; }
    fn push(&self, pcm: &[i16]) {
        let mut r = self.0 .1.lock().unwrap();
        if r.buf.is_empty() { return; }
        r.fill(pcm.len() / 2);
        for f in pcm.chunks_exact(2) { let p = (r.total as usize % KEPT) * 2; r.buf[p] = f[0] as f32 / 32768.0; r.buf[p + 1] = f[1] as f32 / 32768.0; r.total += 1; }
    }
    fn now(&self) -> i64 { let mut r = self.0 .1.lock().unwrap(); r.fill(0); r.total }
    /// What was played from there on; silence where it isn't known.
    fn read(&self, from: i64, out: &mut [f32]) {
        let r = self.0 .1.lock().unwrap();
        for (i, o) in out.chunks_exact_mut(2).enumerate() {
            let j = from + i as i64;
            if r.buf.is_empty() || j < 0 || j >= r.total || j < r.total - KEPT as i64 { o.fill(0.0); continue; }
            let p = (j as usize % KEPT) * 2;
            o.copy_from_slice(&r.buf[p..p + 2]);
        }
    }
}
impl Ring {
    /// Nothing played for a while is silence.
    fn fill(&mut self, soon: usize) {
        if self.buf.is_empty() { return; }
        let mut gap = (self.start.elapsed().as_secs_f64() * RATE as f64) as i64 - soon as i64 - self.total;
        if gap <= GAP as i64 { return; }
        if gap > KEPT as i64 { self.total += gap - KEPT as i64; gap = KEPT as i64; }
        for i in 0..gap { let p = ((self.total + i) as usize % KEPT) * 2; self.buf[p..p + 2].fill(0.0); }
        self.total += gap;
    }
}

/// Takes what this app played out of what was recorded.
pub struct Remover {
    from: Played, /** Where in what was played the recording began. */ base: i64, start: Instant, heard: i64,
    /** The last second: mono at the lower rate, and as it was. */ hist: Vec<f32>, raw: Vec<f32>, at: usize, sum: f32,
    since: usize, /** How far behind it is, once it's been found. */ lag: Option<i64>, maybe: Option<i64>,
    w: [[f64; TAPS]; 2], /** The fit's sums, fading from one second to the next. */ acc: [[[f64; TAPS]; 2]; 2],
}
impl Remover {
    pub fn new() -> Remover { PLAYED.on(); Remover::of(PLAYED.clone()) }
    fn of(from: Played) -> Remover { let base = from.now(); Remover { from, base, start: Instant::now(), heard: 0, hist: vec![0.0; WIN / DOWN], raw: vec![0.0; WIN * 2], at: 0, sum: 0.0, since: 0, lag: None, maybe: None, w: [[0.0; TAPS]; 2], acc: [[[0.0; TAPS]; 2]; 2] } }
    /// Nothing's been recorded for a while: that counts as time too.
    pub fn catch_up(&mut self) {
        let behind = (self.start.elapsed().as_secs_f64() * RATE as f64) as i64 - self.heard;
        if behind > 4 * GAP as i64 { self.skip((behind - GAP as i64) as usize); }
    }
    pub fn skip(&mut self, n: usize) { for _ in 0..n.min(WIN) { self.keep(0.0, 0.0); } self.heard += n as i64 - n.min(WIN) as i64; }
    fn keep(&mut self, l: f32, r: f32) {
        (self.raw[self.at * 2], self.raw[self.at * 2 + 1]) = (l, r);
        self.sum += (l + r) / 2.0;
        if self.at % DOWN == DOWN - 1 { self.hist[self.at / DOWN] = self.sum / DOWN as f32; self.sum = 0.0; }
        self.at = (self.at + 1) % WIN;
        self.heard += 1;
    }
    pub fn clean(&mut self, f: &mut [f32]) {
        let (n, k0) = (f.len() / 2, self.heard);
        for i in 0..n { self.keep(f[2 * i], f[2 * i + 1]); }
        self.since += n;
        if self.since >= if self.lag.is_some() { RATE } else { RATE / 2 } && self.heard >= WIN as i64 && self.at % DOWN == 0 {
            self.since = 0;
            self.search();
            if self.lag.is_some() { self.fit(); }
        }
        let Some(lag) = self.lag else { return };
        let mut x = vec![0f32; (n + TAPS - 1) * 2];
        self.from.read(self.base + k0 - lag - (TAPS - 1 - PRE) as i64, &mut x);
        let (mut before, mut after) = (0.0, 0.0);
        for c in 0..2 {
            // (The newest last, so the taps run backwards.)
            let one: Vec<f64> = x[c..].iter().step_by(2).map(|v| *v as f64).collect();
            let w: [f64; TAPS] = std::array::from_fn(|t| self.w[c][TAPS - 1 - t]);
            for i in 0..n {
                let y: f64 = w.iter().zip(&one[i..i + TAPS]).map(|(a, b)| a * b).sum();
                let d = f[2 * i + c] as f64;
                before += d * d;
                after += (d - y) * (d - y);
                f[2 * i + c] = (d - y) as f32;
            }
        }
        // Made it louder: it's gone wrong, so nothing till the next fit.
        if after > 2.0 * before + 1e-4 { self.w = [[0.0; TAPS]; 2]; }
    }
    /// Where in the last second what was played is, if it is.
    fn search(&mut self) {
        let nc = self.hist.len();
        let c: Vec<f64> = (0..nc).map(|i| self.hist[(self.at / DOWN + i) % nc] as f64).collect();
        let len = WIN + (LAG_MAX - LAG_MIN) as usize;
        let mut all = vec![0f32; len * 2];
        self.from.read(self.base + self.heard - WIN as i64 - LAG_MAX, &mut all);
        let r: Vec<f64> = all.chunks_exact(DOWN * 2).map(|b| b.iter().map(|v| *v as f64).sum::<f64>() / (2 * DOWN) as f64).collect();
        let (ce, re) = (c.iter().map(|v| v * v).sum::<f64>(), r.iter().map(|v| v * v).sum::<f64>());
        if re / (r.len() as f64) < 1e-7 || ce / (nc as f64) < 1e-8 { return; } // nothing to compare
        let m = alike(&c, &r);
        let mut run = vec![0.0; r.len() + 1];
        for (i, v) in r.iter().enumerate() { run[i + 1] = run[i] + v * v; }
        let (mut best, mut at, mut s, mut s2, mut k) = (0.0, None, 0.0, 0.0, 0.0);
        for (i, v) in m.iter().enumerate() {
            let e = run[i + nc] - run[i];
            if e < 1e-9 { continue; }
            let v = v / (ce * e).sqrt();
            (s, s2, k) = (s + v, s2 + v * v, k + 1.0);
            if v > best { (best, at) = (v, Some(i)); }
        }
        let Some(at) = at.filter(|_| k >= 2.0) else { self.maybe = None; return };
        let mean = s / k;
        let stands = (best - mean) / (s2 / k - mean * mean).max(1e-12).sqrt();
        if best < FOUND && !(best >= WEAK && stands >= STANDS) { self.maybe = None; return; }
        let lag = LAG_MAX - (at * DOWN) as i64;
        // Twice in the same place, or once beyond doubt.
        let sure = best > 0.6 && stands >= STANDS || self.maybe.is_some_and(|m| (m - lag).abs() <= RATE as i64 / 1000);
        self.maybe = Some(lag);
        if !sure || self.lag.is_some_and(|l| (l - lag).abs() <= 2) { return; }
        if self.lag.is_none() { crate::log!("screen: the call's in the shared sound ({:.0} ms behind): taking it out", lag as f64 * 1000.0 / RATE as f64); }
        self.lag = Some(lag);
        (self.w, self.acc) = ([[0.0; TAPS]; 2], [[[0.0; TAPS]; 2]; 2]);
    }
    /// The filter that makes most of the recording out of what was played
    /// (least squares, over the last second and, less and less, those before).
    fn fit(&mut self) {
        let first = self.base + self.heard - WIN as i64 - self.lag.unwrap() - (TAPS - 1 - PRE) as i64;
        let mut x = vec![0f32; (WIN + TAPS - 1) * 2];
        self.from.read(first, &mut x);
        for c in 0..2 {
            let one: Vec<f64> = x[c..].iter().step_by(2).map(|v| *v as f64).collect();
            let d: Vec<f64> = (0..WIN).map(|i| self.raw[((self.at + i) % WIN) * 2 + c] as f64).collect();
            let with = |a: &[f64], t: usize| a.iter().zip(&one[TAPS - 1 - t..]).map(|(a, b)| a * b).sum::<f64>();
            let r: [f64; TAPS] = std::array::from_fn(|t| with(&one[TAPS - 1..], t));
            if r[0] < 1e-4 { continue; } // too little played to go by
            for t in 0..TAPS { self.acc[0][c][t] = 0.75 * self.acc[0][c][t] + r[t]; self.acc[1][c][t] = 0.75 * self.acc[1][c][t] + with(&d, t); }
            let (r, p) = (&self.acc[0][c], &self.acc[1][c]);
            let m: Vec<Vec<f64>> = (0..TAPS).map(|a| (0..TAPS).map(|b| r[a.abs_diff(b)] + if a == b { 1e-4 * r[0] + 1e-9 } else { 0.0 }).chain([p[a]]).collect()).collect();
            if let Some(w) = solve(m) { self.w[c] = w; }
        }
    }
}
impl Drop for Remover { fn drop(&mut self) { self.from.off(); } }

/// Gaussian elimination, the biggest first.
fn solve(mut m: Vec<Vec<f64>>) -> Option<[f64; TAPS]> {
    for c in 0..TAPS {
        let p = (c..TAPS).max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs()))?;
        if m[p][c].abs() < 1e-15 { return None; }
        m.swap(c, p);
        let top = m[c].clone();
        for r in &mut m[c + 1..] { let f = r[c] / top[c]; for (a, b) in r[c..].iter_mut().zip(&top[c..]) { *a -= f * b; } }
    }
    let mut o = [0.0; TAPS];
    for r in (0..TAPS).rev() { let s: f64 = (r + 1..TAPS).map(|k| m[r][k] * o[k]).sum(); o[r] = (m[r][TAPS] - s) / m[r][r]; }
    Some(o)
}
/// How well `c` fits at each place along `r` (Σ c·r), by way of an FFT.
fn alike(c: &[f64], r: &[f64]) -> Vec<f64> {
    let n = r.len().next_power_of_two();
    let wide = |v: &[f64]| { let mut a: Vec<(f64, f64)> = v.iter().map(|x| (*x, 0.0)).collect(); a.resize(n, (0.0, 0.0)); fft(&mut a, -1.0); a };
    let (a, b) = (wide(c), wide(r));
    let mut p: Vec<(f64, f64)> = a.iter().zip(&b).map(|(a, b)| (a.0 * b.0 + a.1 * b.1, a.0 * b.1 - a.1 * b.0)).collect();
    fft(&mut p, 1.0);
    p[..r.len() - c.len() + 1].iter().map(|v| v.0 / n as f64).collect()
}
fn fft(a: &mut [(f64, f64)], way: f64) {
    let n = a.len();
    let bits = n.trailing_zeros();
    for i in 0..n { let j = i.reverse_bits() >> (usize::BITS - bits); if i < j { a.swap(i, j); } }
    let mut size = 2;
    while size <= n {
        let h = size / 2;
        let w: Vec<(f64, f64)> = (0..h).map(|k| { let t = way * std::f64::consts::TAU * k as f64 / size as f64; (t.cos(), t.sin()) }).collect();
        for b in a.chunks_exact_mut(size) {
            let (u, v) = b.split_at_mut(h);
            for ((u, v), w) in u.iter_mut().zip(v).zip(&w) { let t = (v.0 * w.0 - v.1 * w.1, v.0 * w.1 + v.1 * w.0); *v = (u.0 - t.0, u.1 - t.1); *u = (u.0 + t.0, u.1 + t.1); }
        }
        size *= 2;
    }
}

#[cfg(test)]
#[test]
fn out_it_comes() {
    // What was played, 60 ms late and quieter, under something louder.
    let noise = |seed: u64| { let mut s = seed; move || { s ^= s << 13; s ^= s >> 7; s ^= s << 17; (s as f64 / u64::MAX as f64 - 0.5) as f32 * 0.4 } };
    let (mut a, mut b) = (noise(7), noise(99));
    let p = Played::new();
    p.on();
    let mut r = Remover::of(p.clone());
    let mut line = std::collections::VecDeque::from(vec![0f32; 2880 * 2]);
    let (mut left, mut was) = (0.0, 0.0);
    for k in 0..400 {
        let voice: Vec<f32> = (0..1920).map(|_| a()).collect();
        // (Faster than it'd really be, so the clock's kept out of it.)
        p.0 .1.lock().unwrap().start = Instant::now();
        p.push(&voice.iter().map(|v| (v * 32767.0) as i16).collect::<Vec<_>>());
        line.extend(&voice);
        let echo: Vec<f32> = line.drain(..1920).map(|v| v * 0.6).collect();
        let game: Vec<f32> = (0..1920).map(|_| b() * 1.5).collect();
        let mut f: Vec<f32> = echo.iter().zip(&game).map(|(e, g)| e + g).collect();
        r.clean(&mut f);
        if k >= 300 { left += f.iter().zip(&game).map(|(f, g)| ((f - g) as f64).powi(2)).sum::<f64>(); was += echo.iter().map(|v| (*v as f64).powi(2)).sum::<f64>(); }
    }
    let db = 10.0 * (left / was).log10();
    assert!(db < -18.0, "only {db:.1} dB of it went");
    // And with none of it in there, nothing's touched.
    let mut r = Remover::of(p.clone());
    for _ in 0..200 { let game: Vec<f32> = (0..1920).map(|_| b()).collect(); let mut f = game.clone(); r.clean(&mut f); assert!(f == game); }
}
