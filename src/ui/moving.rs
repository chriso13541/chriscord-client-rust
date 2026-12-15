//! Animated pictures: how long each frame of a GIF, animated WebP or PNG is
//! shown, read straight from the file, and the frames themselves, unpacked
//! one at a time as they're due. A long one costs no more memory than a
//! still picture that way, and starts as soon as its first frame's ready.

use std::sync::{mpsc::{sync_channel, Receiver, SyncSender}, Arc};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Gif, Webp, Png }

fn u32be(d: &[u8], at: usize) -> Option<usize> { Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize) }
fn u32le(d: &[u8], at: usize) -> Option<usize> { Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize) }
/// Browsers show a frame that says it lasts no time (or nearly) for 100 ms.
fn shown(ms: u32) -> u32 { if ms < 20 { 100 } else { ms } }

fn gif(d: &[u8]) -> Option<Vec<u32>> {
    if !d.starts_with(b"GIF8") { return None; }
    let table = |f: u8| if f & 0x80 != 0 { 3usize << ((f & 7) + 1) } else { 0 };
    let mut i = 13 + table(*d.get(10)?);
    let blocks = |mut i: usize| -> Option<usize> { loop { let n = *d.get(i)? as usize; i += n + 1; if n == 0 { return Some(i); } } };
    let (mut v, mut delay) = (vec![], 0);
    loop {
        let step = || -> Option<(usize, bool)> {
            match *d.get(i)? {
                0x21 => Some((blocks(i + 2)?, false)),
                0x2c => Some((blocks(i + 10 + table(*d.get(i + 9)?) + 1)?, true)),
                _ => None,
            }
        };
        // (Cut short, or the end: what there is so far.)
        if d.get(i) == Some(&0x21) && d.get(i + 1) == Some(&0xf9) { delay = d.get(i + 4).copied().unwrap_or(0) as u32 | (d.get(i + 5).copied().unwrap_or(0) as u32) << 8; }
        let Some((next, frame)) = step() else { return Some(v) };
        if frame { v.push(shown(delay * 10)); delay = 0; }
        i = next;
    }
}
fn webp(d: &[u8]) -> Option<Vec<u32>> {
    if !(d.starts_with(b"RIFF") && d.get(8..16)? == b"WEBPVP8X" && d.get(20)? & 2 != 0) { return None; }
    let (mut v, mut i) = (vec![], 12);
    while let (Some(name), Some(n)) = (d.get(i..i + 4), u32le(d, i + 4)) {
        if name == b"ANMF" { let Some(t) = d.get(i + 20..i + 23) else { break }; v.push(shown(t[0] as u32 | (t[1] as u32) << 8 | (t[2] as u32) << 16)); }
        i = i.checked_add(8 + n + (n & 1))?;
    }
    Some(v)
}
fn png(d: &[u8]) -> Option<Vec<u32>> {
    if !d.starts_with(b"\x89PNG\r\n\x1a\n") { return None; }
    let (mut v, mut i, mut moves) = (vec![], 8, false);
    while let (Some(n), Some(name)) = (u32be(d, i), d.get(i + 4..i + 8)) {
        match name {
            b"acTL" => moves = true,
            b"IDAT" if !moves => return None,
            b"fcTL" => if let Some(t) = d.get(i + 28..i + 32) { let (a, b) = (u16::from_be_bytes([t[0], t[1]]) as u32, u16::from_be_bytes([t[2], t[3]]) as u32); v.push(shown(a * 1000 / if b == 0 { 100 } else { b })); },
            _ => {}
        }
        i = i.checked_add(12 + n)?;
    }
    moves.then_some(v)
}
fn look(d: &[u8]) -> Option<(Kind, Vec<u32>)> { [(Kind::Gif, gif(d)), (Kind::Webp, webp(d)), (Kind::Png, png(d))].into_iter().find_map(|(k, v)| v.filter(|v| v.len() > 1).map(|v| (k, v))) }
/// Whether a picture's animated.
pub fn moves(d: &[u8]) -> bool { look(d).is_some() }

/// An animation being played. Its frames are unpacked by a thread of its
/// own, a couple ahead; that stops when this is rewound or let go of.
pub struct Reel { data: Arc<Vec<u8>>, kind: Kind, times: Vec<u32>, size: (u32, u32), ahead: Option<Receiver<(usize, Vec<u32>)>>, held: Option<(usize, Vec<u32>)>, now: usize, /** The frame showing; none for the first, which its picture has. */ pub px: Option<Vec<u32>> }

impl Reel {
    pub fn new(data: &[u8], size: (usize, usize)) -> Option<Reel> {
        let (kind, times) = look(data)?;
        Some(Reel { data: Arc::new(data.to_vec()), kind, times, size: (size.0 as u32, size.1 as u32), ahead: None, held: None, now: 0, px: None })
    }
    pub fn length(&self) -> u64 { self.times.iter().map(|t| *t as u64).sum::<u64>().max(1) }
    /// Back to the first frame, letting go of the rest.
    pub fn rewind(&mut self) -> bool { let was = self.px.is_some(); (self.ahead, self.held, self.now, self.px) = (None, None, 0, None); was }
    /// Shows the frame for `ms` into it, or as near as there is yet. Gives
    /// whether that's another one, how long until the next, and how far
    /// behind this is: it never skips ahead, it carries on from where it was.
    pub fn play(&mut self, ms: u64) -> (bool, u64, u64) {
        let (all, n) = (self.length(), self.times.len());
        let (mut want, mut t) = (0, ms % all);
        while want + 1 < n && t >= self.times[want] as u64 { t -= self.times[want] as u64; want += 1; }
        let left = (self.times[want] as u64).saturating_sub(t).max(1);
        let ahead = self.ahead.get_or_insert_with(|| { let (tx, rx) = sync_channel(2); let (d, k, s) = (self.data.clone(), self.kind, self.size); std::thread::spawn(move || unpack(d, k, s, tx)); rx });
        let mut new = false;
        while self.now != want {
            let Some((i, px)) = self.held.take().or_else(|| ahead.try_recv().ok()) else { break };
            // Fewer than it said, or broken from here: it goes round what there is.
            if px.is_empty() && i == n { continue; }
            if px.is_empty() { self.times.truncate(i.max(1)); self.now = self.now.min(i.max(1) - 1); return (new, 20, 0); }
            if (i + n - self.now) % n > (want + n - self.now) % n { self.held = Some((i, px)); break; }
            (self.now, self.px, new) = (i, Some(px), true);
        }
        if self.now == want { return (new, left, 0); }
        let began: u64 = self.times[..self.now].iter().map(|t| *t as u64).sum();
        let this = self.times[self.now] as u64;
        if new { (true, this, (ms % all + all - began) % all) } else { (false, 5, (ms % all + all - began - this) % all) }
    }
}
/// Unpacks the frames after the first, then round again, for as long as
/// they're wanted. An empty one says there aren't any more than that.
fn unpack(data: Arc<Vec<u8>>, kind: Kind, size: (u32, u32), to: SyncSender<(usize, Vec<u32>)>) {
    for round in 0.. {
        let mut n = 0;
        for f in open(data.clone(), kind).into_iter().flatten() {
            let Ok(f) = f else { break };
            if f.buffer().dimensions() != size { break; }
            n += 1;
            if round == 0 && n == 1 { continue; }
            let px = f.buffer().as_raw().chunks_exact(4).map(|c| super::gfx::pixel(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))).collect();
            if to.send((n - 1, px)).is_err() { return; }
        }
        if to.send((n, vec![])).is_err() || n < 2 { return; }
    }
}
fn open(data: Arc<Vec<u8>>, kind: Kind) -> Option<image::Frames<'static>> {
    use image::AnimationDecoder;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(256 << 20);
    let cur = std::io::Cursor::new(Bytes(data));
    Some(match kind {
        Kind::Gif => { let mut d = image::codecs::gif::GifDecoder::new(cur).ok()?; image::ImageDecoder::set_limits(&mut d, lim).ok()?; d.into_frames() }
        Kind::Webp => image::codecs::webp::WebPDecoder::new(cur).ok()?.into_frames(),
        Kind::Png => image::codecs::png::PngDecoder::with_limits(cur, lim).ok()?.apng().ok()?.into_frames(),
    })
}
/// The file, shared with whatever's unpacking it.
struct Bytes(Arc<Vec<u8>>);
impl AsRef<[u8]> for Bytes { fn as_ref(&self) -> &[u8] { &self.0 } }

#[cfg(test)]
#[test]
fn animations() {
    use image::{codecs::gif::GifEncoder, Delay, Frame, RgbaImage};
    // 200 frames of 300 × 200: 48 MB unpacked. Each is one shade of grey.
    let mut d = vec![];
    { let mut e = GifEncoder::new_with_speed(&mut d, 30); for i in 0..200u32 { e.encode_frame(Frame::from_parts(RgbaImage::from_pixel(300, 200, image::Rgba([i as u8, i as u8, i as u8, 255])), 0, 0, Delay::from_numer_denom_ms(if i == 0 { 10 } else { 50 }, 1))).unwrap(); } }
    let mut r = Reel::new(&d, (300, 200)).unwrap();
    assert!(moves(&d) && r.times.len() == 200 && r.times[..2] == [100, 50] && r.length() == 100 + 199 * 50);
    let shade = |r: &Reel| r.px.as_ref().map_or(0, |p| p[0] & 255);
    // (Waits for each to be unpacked, as the window would.)
    let wait = |r: &mut Reel, ms: u64| loop { let x = r.play(ms); if x.0 { break x; } std::thread::sleep(std::time::Duration::from_millis(1)); };
    let mut t = 0;
    for i in 1..200 { t += if i == 1 { 100 } else { 50 }; assert_eq!(wait(&mut r, t), (true, 50, 0)); assert!(shade(&r).abs_diff(i) <= 2, "frame {i}: {}", shade(&r)); }
    let all = r.length();
    assert!(wait(&mut r, all).0 && r.now == 0 && shade(&r) <= 2 && wait(&mut r, all + 100).0 && r.now == 1, "round again");
    // Left for a while: it carries on, and says how far it's behind.
    let (_, _, behind) = wait(&mut r, 100 + 99 * 50);
    assert!(r.now < 10 && behind == (101 - r.now as u64 - 1) * 50, "{} {behind}", r.now);
    assert!(r.rewind() && r.px.is_none() && r.now == 0);
    // Cut short: plays what's there.
    let mut h = Reel::new(&d[..d.len() / 2], (300, 200)).unwrap();
    let (mut t, mut most, mut rounds) = (0, 0, 0);
    while rounds < 2 { let (new, n, b) = h.play(t); if new && h.now < most { rounds += 1; } most = most.max(h.now); t = (t + n).saturating_sub(b); std::thread::sleep(std::time::Duration::from_micros(300)); }
    assert!(h.times.len() > 50 && h.times.len() < 150 && most + 1 == h.times.len());
    for junk in [&b""[..], b"GIF89a", b"GIF8", b"RIFF\0\0\0\0WEBPVP8X", b"\x89PNG\r\n\x1a\n\0\0\0\x08acTL"] { assert!(!moves(junk)); }
}
