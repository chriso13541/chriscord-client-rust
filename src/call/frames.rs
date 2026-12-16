//! Pictures to packets and back (the Go client's videoframes.go).
//!
//! A frame's whole the moment its last packet's here (that one's marked),
//! and goes on then. One that's missing has a quarter of a second to turn
//! up, as whoever lost it asks for it again; after that its frame's given
//! up, and the next that begins is where it goes on from.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_millis(250);
/// The most packets held while one's missing.
const SPAN: u64 = 1024;
/// How much of a frame goes in each packet.
const FITS: usize = 1180;

pub struct Packet { pub seq: u64, pub at: u64, pub last: bool, pub vp8: bool, pub data: Arc<[u8]> }
impl Packet {
    /// Whether a frame could begin with it.
    fn first(&self) -> bool {
        let d = &self.data;
        if self.vp8 { return d.first().is_some_and(|b| b & 0x10 != 0 && b & 0x0f == 0); }
        match d.first().map(|b| b & 31) { Some(28) => d.get(1).is_some_and(|b| b & 0x80 != 0), Some(1..=24) => true, _ => false }
    }
    /// Adds what's in it to the frame it's part of.
    fn add(&self, out: &mut Vec<u8>) -> Option<()> {
        let d = &self.data[..];
        if d.is_empty() { return Some(()); }
        if self.vp8 {
            // A byte or more about the packet, then the picture.
            let mut at = 1;
            if d[0] & 0x80 != 0 {
                let x = *d.get(at)?; at += 1;
                if x & 0x80 != 0 { at += if *d.get(at)? & 0x80 != 0 { 2 } else { 1 }; }
                if x & 0x40 != 0 { at += 1; }
                if x & 0x30 != 0 { at += 1; }
            }
            out.extend(d.get(at..)?);
            return Some(());
        }
        const START: [u8; 4] = [0, 0, 0, 1];
        match d[0] & 31 {
            1..=23 => { out.extend(START); out.extend(d); }
            24 => { let mut r = &d[1..]; while r.len() > 2 { let n = u16::from_be_bytes([r[0], r[1]]) as usize; out.extend(START); out.extend(r.get(2..2 + n)?); r = &r[2 + n..]; } }
            28 => { let h = *d.get(1)?; if h & 0x80 != 0 { out.extend(START); out.push(d[0] & 0xe0 | h & 31); } out.extend(&d[2..]); }
            _ => return None,
        }
        Some(())
    }
}

/// A sealed H.264 frame (one unit, after its start code), cut up to be sent.
pub fn cut(f: &[u8]) -> Vec<Vec<u8>> {
    let f = f.strip_prefix(&[0, 0, 0, 1]).unwrap_or(f);
    if f.len() <= FITS || f.is_empty() { return vec![f.to_vec()]; }
    let (head, n) = (f[0], (f.len() - 1).div_ceil(FITS - 2));
    f[1..].chunks(FITS - 2).enumerate().map(|(i, c)| [&[head & 0xe0 | 28, head & 31 | if i == 0 { 0x80 } else { 0 } | if i + 1 == n { 0x40 } else { 0 }][..], c].concat()).collect()
}

#[derive(Default)]
pub struct Joiner {
    held: BTreeMap<u64, Packet>,
    /** The first that's not gone on yet, and the newest there's been. */ next: Option<u64>, newest: u64,
    /** When each that's missing was first missed. */ missed: BTreeMap<u64, Instant>,
    /** Everything's skipped up to the end of a frame that was given up (with this stamp). */ skip: Option<u64>,
    /** Some were given up since the last that went on. */ lost: bool,
    /** The newest frame's unfinished, with nothing after it, since then. */ tail: Option<Instant>,
}
impl Joiner {
    pub fn push(&mut self, p: Packet, now: Instant) {
        let Some(next) = self.next.filter(|n| p.seq < n + SPAN && (p.seq + SPAN > *n)) else {
            // The first, or a long way from where we were: from here, then.
            self.lost |= self.next.is_some();
            self.held.clear(); self.missed.clear(); (self.tail, self.skip) = (None, None);
            self.newest = p.seq;
            if p.first() { self.next = Some(p.seq); self.held.insert(p.seq, p); } else { self.next = Some(p.seq + 1); if !p.last { self.skip = Some(p.at); self.tail = Some(now); } }
            return;
        };
        if p.seq < next { return; } // too late
        if let Some(at) = self.skip {
            let new = p.at != at && p.first();
            if !new && !p.last { return; }
            (self.skip, self.tail) = (None, None);
            self.newest = p.seq;
            if !new { self.next = Some(p.seq + 1); return; }
            self.next = Some(p.seq);
            self.held.insert(p.seq, p);
            return;
        }
        self.missed.remove(&p.seq);
        if p.seq > self.newest { for m in self.newest.max(next.saturating_sub(1)) + 1..p.seq { self.missed.insert(m, now); } self.newest = p.seq; }
        self.held.insert(p.seq, p);
    }
    /// The next whole frame, if there is one: its bytes, its stamp, and
    /// whether none before it was given up.
    pub fn pop(&mut self, now: Instant) -> Option<(Vec<u8>, u64, bool)> {
        while self.skip.is_none() && !self.held.is_empty() {
            let next = self.next?;
            let at = self.held.get(&next).map(|p| p.at);
            let mut end = None;
            let mut hole = next;
            while let Some(p) = self.held.get(&hole) {
                if Some(p.at) != at { break; }
                if p.last { end = Some(hole); break; }
                hole += 1;
            }
            if let Some(end) = end {
                let mut out = vec![];
                let ok = (next..=end).all(|s| self.held.remove(&s).is_some_and(|p| p.add(&mut out).is_some()));
                (self.next, self.tail) = (Some(end + 1), None);
                if !ok || out.is_empty() { self.lost |= !ok; continue; }
                return Some((out, at.unwrap(), !std::mem::take(&mut self.lost)));
            }
            // Another began before this one ended.
            if self.held.contains_key(&hole) { self.from(hole); self.lost = true; continue; }
            if hole > self.newest { self.tail.get_or_insert(now); return None; } // the rest's on its way
            self.tail = None;
            if now.duration_since(*self.missed.entry(hole).or_insert(now)) < WAIT { return None; }
            // It's not coming. On from the next frame there's the beginning of,
            // or from after the end of this one.
            self.lost = true;
            let at = at.or_else(|| self.held.range(hole..).next().map(|p| p.1.at)).unwrap_or(0);
            match self.held.range(hole..).find(|(_, p)| p.last || p.at != at && p.first()).map(|(s, p)| if p.at != at && p.first() { *s } else { s + 1 }) {
                Some(s) => self.from(s),
                None => { self.from(self.newest + 1); (self.skip, self.tail) = (Some(at), Some(now)); }
            }
        }
        None
    }
    fn from(&mut self, s: u64) { self.held = self.held.split_off(&s); self.missed = self.missed.split_off(&s); self.next = Some(s); }
    /// How long until it's worth looking again with nothing new.
    pub fn wait(&self, now: Instant) -> Option<Duration> { self.missed.first_key_value().map(|m| WAIT.saturating_sub(now.duration_since(*m.1)).max(Duration::from_millis(1))) }
    /// How long the newest frame's been waiting for its end, with nothing
    /// after it: if that end was lost and the screen's gone still, nothing
    /// will ever show that it was.
    pub fn stuck(&self, now: Instant) -> Duration { self.tail.map_or(Duration::ZERO, |t| now.duration_since(t)) }
}

/// Puts sound back in order: one that's early waits for those before it,
/// until three are waiting.
#[derive(Default)]
pub struct Order<T> { next: Option<u64>, held: BTreeMap<u64, T> }
impl<T> Order<T> {
    pub fn new() -> Order<T> { Order { next: None, held: BTreeMap::new() } }
    pub fn push(&mut self, seq: u64, v: T) -> VecDeque<(u64, T)> {
        let mut out = VecDeque::new();
        let near = self.next.is_some_and(|n| seq.abs_diff(n) < 100);
        if !near { out.extend(std::mem::take(&mut self.held)); self.next = Some(seq); }
        if seq < self.next.unwrap() { return out; }
        self.held.insert(seq, v);
        if self.held.len() >= 3 && !self.held.contains_key(&self.next.unwrap()) { self.next = self.held.keys().next().copied(); }
        while let Some(v) = self.held.remove(&self.next.unwrap()) { let n = self.next.unwrap(); out.push_back((n, v)); self.next = Some(n + 1); }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Frame `n`: as many packets as it takes, numbered from `seq`.
    fn made(n: u8, len: usize, seq: &mut u64) -> (Vec<u8>, Vec<Packet>) {
        let f = [&[0, 0, 0, 1, 1][..], &vec![n | 0x40; len]].concat();
        let c = cut(&f);
        let k = c.len();
        (f, c.into_iter().enumerate().map(|(i, d)| { *seq += 1; Packet { seq: *seq, at: n as u64 * 3000, last: i + 1 == k, vp8: false, data: d.into() } }).collect())
    }
    #[test]
    fn frames_there_and_back() {
        let (mut j, mut seq, t) = (Joiner::default(), 65530, Instant::now());
        for n in 0..5u8 {
            let (f, mut p) = made(n, [10, 5000, 1179, 1180, 90000][n as usize], &mut seq);
            if n % 2 == 1 { p.reverse(); } // (any order)
            let k = p.len();
            for (i, p) in p.into_iter().enumerate() { assert!(i == 0 || j.pop(t).is_none() || i == k); j.push(p, t); }
            assert_eq!(j.pop(t), Some((f, n as u64 * 3000, true)), "{n}");
            assert!(j.pop(t).is_none() && j.wait(t).is_none());
        }
    }
    #[test]
    fn losses() {
        let (mut j, mut seq, t) = (Joiner::default(), 100, Instant::now());
        let later = t + WAIT;
        let mut one = |j: &mut Joiner, n: u8, len: usize, drop: &[usize]| { let (f, p) = made(n, len, &mut seq); let mut gone = vec![]; for (i, p) in p.into_iter().enumerate() { if drop.contains(&i) { gone.push(p); } else { j.push(p, t); } } (f, gone) };
        // One that turns up in time.
        one(&mut j, 0, 10, &[]); assert!(j.pop(t).is_some());
        let (a, gone) = one(&mut j, 1, 5000, &[2]);
        let (b, _) = one(&mut j, 2, 5000, &[]);
        assert!(j.pop(t).is_none() && j.wait(t) == Some(WAIT));
        for p in gone { j.push(p, t + Duration::from_millis(200)); }
        assert_eq!((j.pop(later).unwrap().0, j.pop(later).unwrap()), (a, (b, 6000, true)));
        // Ones that don't: in the middle, at the beginning, at the end.
        for (n, k) in [(3, 2), (5, 0), (7, 4)] {
            one(&mut j, n, 5000, &[k]);
            let (b, _) = one(&mut j, n + 1, 5000, &[]);
            assert!(j.pop(t).is_none());
            assert_eq!(j.pop(later), Some((b, (n as u64 + 1) * 3000, false)), "without packet {k}");
            let (c, _) = one(&mut j, 20 + n, 10, &[]);
            assert_eq!(j.pop(later), Some((c, (20 + n as u64) * 3000, true)));
        }
        // The very end of the last there is: nothing says so but the time.
        one(&mut j, 30, 5000, &[4]);
        assert!(j.pop(t).is_none() && j.wait(t).is_none() && j.stuck(later) == WAIT);
        // And somewhere else altogether (they've started again).
        let (f, p) = made(40, 10, &mut 900_000);
        for p in p { j.push(p, t); }
        assert_eq!(j.pop(t), Some((f, 120_000, false)));
    }
    #[test]
    fn half_way_in() {
        // Coming in during a frame: from the next.
        let (mut j, mut seq, t) = (Joiner::default(), 7, Instant::now());
        for p in made(1, 5000, &mut seq).1.into_iter().skip(2) { j.push(p, t); assert!(j.pop(t).is_none()); }
        let (f, p) = made(2, 5000, &mut seq);
        for p in p { j.push(p, t); }
        assert_eq!(j.pop(t).unwrap().0, f);
    }
    #[test]
    fn vp8() {
        let (mut j, t) = (Joiner::default(), Instant::now());
        for (i, d) in [&[0x90, 0x80, 0x81, 0x02, 1, 2][..], &[0x80, 0x80, 0x81, 0x02, 3], &[0x10, 9]].into_iter().enumerate() { j.push(Packet { seq: i as u64 + 1, at: if i < 2 { 1 } else { 2 }, last: i > 0, vp8: true, data: d.into() }, t); }
        assert_eq!((j.pop(t).unwrap().0, j.pop(t).unwrap().0), (vec![1, 2, 3], vec![9]));
    }
    #[test]
    fn sound_in_order() {
        let mut o = Order::new();
        let mut go = |s: u64| o.push(s, ()).into_iter().map(|v| v.0).collect::<Vec<_>>();
        assert_eq!((go(5), go(7), go(6), go(6), go(8)), (vec![5], vec![], vec![6, 7], vec![], vec![8]));
        assert_eq!((go(10), go(11), go(12), go(9), go(13)), (vec![], vec![], vec![10, 11, 12], vec![], vec![13]));
        assert_eq!((go(5000), go(15)), (vec![5000], vec![15]));
    }
}
