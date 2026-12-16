//! Drawing: shapes, text, icons and pictures, straight into an array of
//! pixels. There's no graphics card, driver or system library in it, so it
//! looks the same and works the same on every computer; what it makes goes to
//! the window in win.rs. Nothing outside this file knows how any of it's done.
//!
//! Text is shaped by cosmic-text and drawn from the fonts in assets/ (Inter,
//! and OpenMoji for emoji), so lines wrap at the same words everywhere. The
//! system's own fonts are only looked at once there's a character those two
//! don't have.

use super::icons::ICONS;
use cosmic_text as ct;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// 0xRRGGBBAA
pub type Col = u32;
pub const fn rgb(c: u32) -> Col { c << 8 | 0xff }
pub fn fade(c: Col, a: f64) -> Col { c & !0xff | ((c & 0xff) as f64 * a).round() as u32 }

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect { pub x: f64, pub y: f64, pub w: f64, pub h: f64 }
pub fn r(x: f64, y: f64, w: f64, h: f64) -> Rect { Rect { x, y, w, h } }
impl Rect {
    pub fn has(&self, p: (f64, f64)) -> bool { p.0 >= self.x && p.1 >= self.y && p.0 < self.x + self.w && p.1 < self.y + self.h }
    pub fn grow(&self, d: f64) -> Rect { r(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d) }
    pub fn right(&self) -> f64 { self.x + self.w }
    pub fn bottom(&self) -> f64 { self.y + self.h }
    pub fn mid(&self) -> (f64, f64) { (self.x + self.w / 2.0, self.y + self.h / 2.0) }
    pub fn meet(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        r(x, y, (self.right().min(o.right()) - x).max(0.0), (self.bottom().min(o.bottom()) - y).max(0.0))
    }
}

/// How a piece of text is set.
#[derive(Clone, Copy, PartialEq)]
pub struct Style { pub size: f64, pub weight: i32, pub italic: bool, pub spacing: f64, pub line: f64, pub width: f64, pub wrap: bool }
pub fn st(size: f64, weight: i32) -> Style { Style { size, weight, italic: false, spacing: 0.0, line: 0.0, width: 0.0, wrap: false } }
impl Style {
    /// At most this wide, then "…".
    pub fn max(self, width: f64) -> Style { Style { width: width.max(1.0), ..self } }
    pub fn wrap(self, width: f64, line: f64) -> Style { Style { width: width.max(1.0), wrap: true, line, ..self } }
    pub fn italic(self) -> Style { Style { italic: true, ..self } }
    pub fn spacing(self, spacing: f64) -> Style { Style { spacing, ..self } }
}

#[derive(Clone, PartialEq, Hash, Eq)]
pub enum Mark { Color(Col), Back(Col), Bold, Underline,
    /// A red wavy line, for a misspelled word.
    Wrong, Line(Col),
    /// Set at this size (hundredths of a pixel).
    Size(u32),
    /// Moved up (hundredths), and set this much further apart.
    Rise(i32), Apart(i32),
    /// Not slanted, whatever's around it.
    Upright,
    /// Every letter as wide as the next, for code; and struck out.
    Mono, Gone, Slant,
    /// Room this wide and high (hundredths) instead of the character.
    Gap(u32) }
pub type Marks = Vec<(std::ops::Range<usize>, Mark)>;


// ── Pixels ───────────────────────────────────────────────────────────────────

/// A colour as a pixel: alpha, red, green, blue, multiplied by the alpha.
pub fn pixel(c: Col) -> u32 { let a = c & 255; if a == 255 { return 0xff000000 | c >> 8; } let f = |s: u32| ((c >> s & 255) * a + 127) / 255; a << 24 | f(24) << 16 | f(16) << 8 | f(8) }
/// `k`/255 of a pixel.
#[inline(always)]
fn part(p: u32, k: u32) -> u32 {
    let a = (p & 0xff00ff) * k + 0x800080;
    let b = (p >> 8 & 0xff00ff) * k + 0x800080;
    ((a + (a >> 8 & 0xff00ff)) >> 8 & 0xff00ff) | ((b + (b >> 8 & 0xff00ff)) & 0xff00ff00)
}
/// One pixel over another.
#[inline(always)]
fn over(d: u32, s: u32) -> u32 { s.wrapping_add(part(d, 255 - (s >> 24))) }

/// A rounded rectangle in the window's own pixels, and how much of a pixel
/// it covers.
#[derive(Clone, Copy)]
struct Shape { x0: f32, y0: f32, x1: f32, y1: f32, q: [f32; 4] }
impl Shape {
    fn new(a: Rect, q: [f64; 4], k: f64) -> Shape {
        let m = (a.w.min(a.h) / 2.0).max(0.0);
        Shape { x0: (a.x * k) as f32, y0: (a.y * k) as f32, x1: (a.right() * k) as f32, y1: (a.bottom() * k) as f32, q: q.map(|q| (q.min(m) * k) as f32) }
    }
    /// 0 to 1, for the pixel whose corner is at (x, y).
    #[inline]
    fn cover(&self, x: i32, y: i32) -> f32 {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let (l, t) = (px < (self.x0 + self.x1) / 2.0, py < (self.y0 + self.y1) / 2.0);
        let q = self.q[match (l, t) { (true, true) => 0, (false, true) => 1, (false, false) => 2, _ => 3 }];
        // How far inside the straight edges, and the corner's circle.
        let dx = if l { px - self.x0 } else { self.x1 - px };
        let dy = if t { py - self.y0 } else { self.y1 - py };
        if dx < q && dy < q { let (ex, ey) = (q - dx, q - dy); return (q - (ex * ex + ey * ey).sqrt() + 0.5).clamp(0.0, 1.0); }
        // Straight: exactly the part covered, so a thin line keeps its weight.
        let span = |a: f32, b: f32, at: i32| (b.min(at as f32 + 1.0) - a.max(at as f32)).clamp(0.0, 1.0);
        span(self.x0, self.x1, x) * span(self.y0, self.y1, y)
    }
    /// The columns a row covers completely.
    fn solid(&self, y: i32) -> (i32, i32) {
        let yf = y as f32;
        if yf < self.y0 || yf + 1.0 > self.y1 { return (0, 0); }
        let (top, low) = (yf < self.y0 + self.q[0].max(self.q[1]) + 1.0, yf + 1.0 > self.y1 - self.q[2].max(self.q[3]) - 1.0);
        let l = match (top, low) { (false, false) => 0.0, (true, false) => self.q[0], (false, true) => self.q[3], _ => self.q[0].max(self.q[3]) };
        let r = match (top, low) { (false, false) => 0.0, (true, false) => self.q[1], (false, true) => self.q[2], _ => self.q[1].max(self.q[2]) };
        ((self.x0 + l).ceil() as i32, (self.x1 - r).floor() as i32)
    }
}

enum Paint<'a> { Solid(u32), Shade { from: f32, len: f32, down: bool, cols: &'a [Col] }, Pixels { px: &'a [u32], w: i32, x: i32, y: i32, alpha: u32 } }
impl Paint<'_> {
    #[inline]
    fn at(&self, x: i32, y: i32) -> u32 {
        match *self {
            Paint::Solid(c) => c,
            Paint::Shade { from, len, down, cols } => {
                let t = (((if down { y } else { x }) as f32 + 0.5 - from) / len).clamp(0.0, 1.0) * (cols.len() - 1) as f32;
                let (i, f) = ((t as usize).min(cols.len() - 2), t.fract() + if t as usize >= cols.len() - 1 { 1.0 } else { 0.0 });
                let m = |s: u32| ((cols[i] >> s & 255) as f32 * (1.0 - f) + (cols[i + 1] >> s & 255) as f32 * f + 0.5) as u32;
                pixel(m(24) << 24 | m(16) << 16 | m(8) << 8 | m(0))
            }
            Paint::Pixels { px, w, x: ox, y: oy, alpha } => { let p = px[((y - oy) * w + x - ox) as usize]; if alpha == 255 { p } else { part(p, alpha) } }
        }
    }
}

// ── Pictures ─────────────────────────────────────────────────────────────────

/// A picture resized for where it's shown, and when it was last used.
struct Sized_ { w: i32, h: i32, px: Rc<Vec<u32>>, used: u64 }

/// A decoded picture: its pixels (alpha, red, green, blue; colours multiplied
/// by alpha), and copies of it at the sizes it's been shown at. Those are made
/// once, carefully (that's what keeps it sharp), then only copied.
pub struct Image { pub px: Vec<u32>, pub w: f64, pub h: f64, pub full: (i64, i64), sized: RefCell<Vec<Sized_>>, /** A copy of a big one at half the size, for while it moves. */ near: Option<Box<Image>>, /** The rest of it, if it's animated. */ reel: RefCell<Option<super::moving::Reel>> }
unsafe impl Send for Image {} // only ever used by whoever has it

fn resize(px: &[u32], w: usize, h: usize, from: Rect, to: (usize, usize)) -> Vec<u32> { resized(px, w, h, from, to, false) }
/// `fast`: good enough while it's moving.
fn resized(px: &[u32], w: usize, h: usize, from: Rect, to: (usize, usize), fast: bool) -> Vec<u32> {
    use fast_image_resize as fr;
    if (w, h) == to && from == r(0.0, 0.0, w as f64, h as f64) { return px.to_vec(); }
    if fast && from.w <= to.0 as f64 * 2.2 && from.h <= to.1 as f64 * 2.2 { return stretched(px, w, h, from, to); }
    let src = unsafe { std::slice::from_raw_parts(px.as_ptr().cast::<u8>(), px.len() * 4) };
    let mut out = vec![0u32; to.0 * to.1];
    let dst = unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr().cast::<u8>(), out.len() * 4) };
    let (Ok(s), Ok(mut d)) = (fr::images::ImageRef::new(w as u32, h as u32, src, fr::PixelType::U8x4), fr::images::Image::from_slice_u8(to.0 as u32, to.1 as u32, dst, fr::PixelType::U8x4)) else { return out };
    let down = (to.0 as f64) < from.w;
    let o = fr::ResizeOptions::new().crop(from.x.max(0.0), from.y.max(0.0), from.w.min(w as f64 - from.x.max(0.0)), from.h.min(h as f64 - from.y.max(0.0)))
        .resize_alg(fr::ResizeAlg::Convolution(if fast { fr::FilterType::Bilinear } else if down { fr::FilterType::Lanczos3 } else { fr::FilterType::CatmullRom })).use_alpha(false); // (multiplied already)
    let _ = fr::Resizer::new().resize(&s, &mut d, &o);
    // Sharpening can overshoot: a colour is never more than its alpha.
    for p in &mut out { let a = *p >> 24; if a < 255 { let m = |s: u32| (*p >> s & 255).min(a) << s; *p = a << 24 | m(16) | m(8) | m(0); } }
    out
}

/// The quick way: each pixel from the four nearest, in whole numbers.
fn stretched(px: &[u32], w: usize, h: usize, from: Rect, to: (usize, usize)) -> Vec<u32> {
    // Where each column and row comes from: the pixel, the next, and how
    // far between them (of 256).
    let spots = |at: f64, len: f64, n: usize, most: usize| -> Vec<(u32, u32, u32)> {
        (0..n).map(|i| { let v = (at + (i as f64 + 0.5) * len / n as f64 - 0.5).clamp(0.0, (most - 1) as f64); (v as u32, (v as u32 + 1).min(most as u32 - 1), (v.fract() * 256.0) as u32) }).collect()
    };
    let (xs, ys) = (spots(from.x, from.w, to.0, w), spots(from.y, from.h, to.1, h));
    let mix = |a: u32, b: u32, k: u32| { let j = 256 - k; (((a & 0xff00ff) * j + (b & 0xff00ff) * k) >> 8 & 0xff00ff) | (((a >> 8 & 0xff00ff) * j + (b >> 8 & 0xff00ff) * k) & 0xff00ff00) };
    let mut out = Vec::with_capacity(to.0 * to.1);
    for (y0, y1, ky) in ys {
        let (a, b) = (&px[y0 as usize * w..][..w], &px[y1 as usize * w..][..w]);
        out.extend(xs.iter().map(|&(x0, x1, kx)| mix(mix(a[x0 as usize], a[x1 as usize], kx), mix(b[x0 as usize], b[x1 as usize], kx), ky)));
    }
    out
}

impl Image {
    pub fn new(px: Vec<u32>, w: usize, h: usize) -> Image { Image { px, w: w as f64, h: h as f64, full: (w as i64, h as i64), sized: RefCell::default(), near: None, reel: RefCell::default() } }
    /// Pixels as red, green, blue, alpha bytes (not multiplied).
    pub fn rgba(&self) -> Vec<u8> { self.px.iter().flat_map(|p| { let a = p >> 24; let f = |s: u32| if a == 0 { 0 } else { ((p >> s & 255) * 255 / a).min(255) as u8 }; [f(16), f(8), f(0), a as u8] }).collect() }
    pub fn from_rgba(b: &[u8], w: usize, h: usize) -> Image { Image::new(b.chunks_exact(4).map(|c| pixel(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))).collect(), w, h) }
    /// A piece of it as a new picture, `w` by `h`.
    pub fn cut(&self, from: Rect, w: f64, h: f64) -> Image {
        let (w, h) = (w.round().max(1.0) as usize, h.round().max(1.0) as usize);
        Image::new(resize(&self.px, self.w as usize, self.h as usize, from, (w, h)), w, h)
    }
    pub fn png(&self) -> Vec<u8> {
        let mut v = std::io::Cursor::new(vec![]);
        let _ = image::write_buffer_with_format(&mut v, &self.rgba(), self.w as u32, self.h as u32, image::ExtendedColorType::Rgba8, image::ImageFormat::Png);
        v.into_inner()
    }
    /// For photos: far smaller than a PNG.
    pub fn jpeg(&self, quality: u8) -> Vec<u8> {
        let rgb: Vec<u8> = self.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        let mut v = vec![];
        let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, quality).encode(&rgb, self.w as u32, self.h as u32, image::ExtendedColorType::Rgb8);
        v
    }
    /// Blurred by about `px`: made smaller first, which is most of a blur
    /// and keeps it small in memory too.
    pub fn soften(&self, px: f64) -> Image {
        let k = (px / 4.0).max(1.0);
        let i = self.cut(r(0.0, 0.0, self.w, self.h), self.w / k, self.h / k);
        let q = (px / k * 0.6).round() as usize;
        if q == 0 { return i; }
        let mut i = i;
        let (w, h) = (i.w as usize, i.h as usize);
        let px = &mut i.px;
        // Three box blurs are near enough a round one.
        for _ in 0..3 { for (n, len, step, next) in [(h, w, 1, w), (w, h, w, 1)] { for l in 0..n {
            let at = l * next;
            let line: Vec<u32> = (0..len).map(|j| px[at + j * step]).collect();
            let mut sum = [0u32; 4];
            let get = |j: isize| line[j.clamp(0, len as isize - 1) as usize];
            for j in -(q as isize)..=q as isize { for (c, s) in sum.iter_mut().enumerate() { *s += get(j) >> (8 * c) & 255; } }
            for j in 0..len {
                px[at + j * step] = sum.iter().enumerate().map(|(c, s)| (s / (2 * q as u32 + 1)) << (8 * c)).sum();
                for (c, s) in sum.iter_mut().enumerate() { *s = *s + (get(j as isize + q as isize + 1) >> (8 * c) & 255) - (get(j as isize - q as isize) >> (8 * c) & 255); }
            }
        } } }
        i
    }
    /// The colour a profile card takes from a picture: its most common one,
    /// leaving out near-black and near-white.
    pub fn main_colour(&self) -> Option<Col> {
        let i = self.cut(r(0.0, 0.0, self.w, self.h), 32.0, 32.0);
        let mut b: HashMap<u32, [u32; 4]> = HashMap::new();
        let mut all = [0u32; 4];
        for p in &i.px {
            let c = [*p >> 16 & 255, *p >> 8 & 255, *p & 255];
            if *p >> 24 < 128 { continue; }
            let (mx, mn) = (*c.iter().max().unwrap(), *c.iter().min().unwrap());
            for (a, v) in all.iter_mut().zip([c[0], c[1], c[2], 1]) { *a += v; }
            if mx < 28 || mn > 232 { continue; }
            for (a, v) in b.entry((c[0] >> 5) << 6 | (c[1] >> 5) << 3 | c[2] >> 5).or_default().iter_mut().zip([c[0], c[1], c[2], 1]) { *a += v; }
        }
        let t = b.into_values().max_by_key(|e| e[3]).unwrap_or(all);
        (t[3] > 0).then(|| rgb(t[0] / t[3] << 16 | t[1] / t[3] << 8 | t[2] / t[3]))
    }
    /// Decodes a picture, made smaller to fit `max` pixels each way (a
    /// full-size photo would cost tens of megabytes). One that's animated
    /// is left as big as it is, up to a point: its frames are made to fit
    /// as they're shown.
    pub fn decode(data: &[u8], max: f64) -> Option<Image> {
        let moves = super::moving::moves(data);
        let i = Image::still(data, if moves { max.max(2000.0) } else { max })?;
        if moves && (i.w as i64, i.h as i64) == i.full { *i.reel.borrow_mut() = super::moving::Reel::new(data, (i.w as usize, i.h as usize)); }
        Some(i)
    }
    /// The same, but never animated: its first frame.
    pub fn still(data: &[u8], max: f64) -> Option<Image> {
        use image::{ImageDecoder, ImageReader, Limits};
        let mut rd = ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
        rd.format()?;
        let mut lim = Limits::default();
        (lim.max_image_width, lim.max_image_height, lim.max_alloc) = (Some(30000), Some(30000), Some(420 << 20)); // not one made to eat all the memory
        rd.limits(lim);
        let mut d = rd.into_decoder().ok()?;
        let turn = d.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let (w, h) = d.dimensions();
        if w as u64 * h as u64 > 100_000_000 || w == 0 || h == 0 { return None; }
        let mut pic = image::DynamicImage::from_decoder(d).ok()?;
        pic.apply_orientation(turn);
        let full = (pic.width() as i64, pic.height() as i64);
        let shrink = |i: image::RgbaImage| {
            let (w, h) = (i.width() as usize, i.height() as usize);
            let px: Vec<u32> = i.as_raw().chunks_exact(4).map(|c| pixel(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))).collect();
            let k = max / w.max(h) as f64;
            if k >= 1.0 { return (px, w, h); }
            let (nw, nh) = (((w as f64 * k).round() as usize).max(1), ((h as f64 * k).round() as usize).max(1));
            (resize(&px, w, h, r(0.0, 0.0, w as f64, h as f64), (nw, nh)), nw, nh)
        };
        let (px, w, h) = shrink(pic.into_rgba8());
        let mut out = Image::new(px, w, h);
        out.full = full;
        Some(out)
    }
    /// With copies half its size, and half that, and so on, if it's big:
    /// so it can move and change size smoothly.
    pub fn nimble(mut self) -> Image {
        if self.w.max(self.h) > 700.0 && self.w.min(self.h) > 8.0 && self.reel.borrow().is_none() {
            let (w, h) = ((self.w / 2.0).round() as usize, (self.h / 2.0).round() as usize);
            self.near = Some(Box::new(Image::new(resized(&self.px, self.w as usize, self.h as usize, r(0.0, 0.0, self.w, self.h), (w, h), false), w, h).nimble()));
        }
        self
    }
    /// Ready to be shown at this size (in the window's pixels) straight away.
    pub fn ready(self, w: f64, h: f64) -> Image { self.fitted((w.round() as i32).max(1), (h.round() as i32).max(1), u64::MAX / 2); self }
    /// How long the animation is, if it is one.
    pub fn length(&self) -> Option<u64> { self.reel.borrow().as_ref().map(|r| r.length()) }
    /// Shows the frame for `ms` into it; gives how long until the next one,
    /// and how far behind it is (Reel::play).
    pub fn play(&self, ms: u64) -> Option<(u64, u64)> {
        let (new, next, behind) = self.reel.borrow_mut().as_mut()?.play(ms);
        if new { self.sized.borrow_mut().clear(); }
        Some((next, behind))
    }
    /// Stops it, on its first frame.
    pub fn rewind(&self) { if self.reel.borrow_mut().as_mut().is_some_and(|r| r.rewind()) { self.sized.borrow_mut().clear(); } }
    /// Lets go of the copies it's been shown at.
    pub fn forget(&self) { self.sized.borrow_mut().clear(); }
    /// Its pixels for a place `w` by `h`, filling it (the middle of it, if
    /// the shape's different).
    fn fitted(&self, w: i32, h: i32, frame: u64) -> Rc<Vec<u32>> {
        let mut v = self.sized.borrow_mut();
        if let Some(s) = v.iter_mut().find(|s| s.w == w && s.h == h) { s.used = frame; return s.px.clone(); }
        let k = (w as f64 / self.w).max(h as f64 / self.h);
        let (cw, ch) = ((w as f64 / k).min(self.w), (h as f64 / k).min(self.h));
        let reel = self.reel.borrow();
        let px = reel.as_ref().and_then(|r| r.px.as_ref()).unwrap_or(&self.px);
        let fast = !std::ptr::eq(px, &self.px); // the next frame's along soon
        let px = Rc::new(resized(px, self.w as usize, self.h as usize, r((self.w - cw) / 2.0, (self.h - ch) / 2.0, cw, ch), (w as usize, h as usize), fast));
        // Sizes not shown lately go; a window being resized makes many.
        v.retain(|s| s.used + 240 > frame);
        if v.len() > 5 { let i = v.iter().enumerate().min_by_key(|s| s.1.used).unwrap().0; v.remove(i); }
        v.push(Sized_ { w, h, px: px.clone(), used: frame });
        px
    }
}

// ── Text ─────────────────────────────────────────────────────────────────────

/// How a stretch of text is set, once every mark on it is taken together.
#[derive(Clone, Default)]
struct Look { col: Option<Col>, back: Option<Col>, under: bool, gone: bool, wrong: bool, line: Option<Col>, rise: f32, gap: bool }
struct Glyph { x: f32, w: f32, y: f32, start: usize, end: usize, font: ct::fontdb::ID, id: u16, size: f32, weight: ct::fontdb::Weight, flags: ct::CacheKeyFlags, look: u16 }
struct Line { y: f32, h: f32, base: f32, start: usize, end: usize, glyphs: Vec<Glyph> }

pub struct Layout { lines: Vec<Line>, looks: Vec<Look>, size: f32, pub w: f64, pub h: f64, pub base: f64 }
impl Layout {
    fn line_of(&self, i: usize) -> Option<&Line> { self.lines.iter().rev().find(|l| l.start <= i).or(self.lines.first()) }
    /// Where the caret goes for a byte offset: (x, y, height).
    pub fn caret(&self, i: usize) -> (f64, f64, f64) {
        let Some(l) = self.line_of(i) else { return (0.0, 0.0, self.h) };
        let x = l.glyphs.iter().find(|g| g.end > i).map(|g| if i <= g.start { g.x } else { g.x + g.w * (i - g.start) as f32 / (g.end - g.start) as f32 }).unwrap_or_else(|| l.glyphs.last().map_or(0.0, |g| g.x + g.w));
        (x as f64, l.y as f64, l.h as f64)
    }
    /// A character's box.
    pub fn char_at(&self, i: usize) -> Rect {
        let Some(l) = self.line_of(i) else { return Rect::default() };
        let Some(g) = l.glyphs.iter().find(|g| g.start <= i && i < g.end) else { return Rect::default() };
        if self.looks[g.look as usize].gap { return r(g.x as f64, (l.base - g.w * 0.76) as f64, g.w as f64, g.w as f64); }
        r(g.x as f64, l.y as f64, g.w as f64, l.h as f64)
    }
    /// The byte offset nearest a point, and whether the point is on the text.
    pub fn index(&self, x: f64, y: f64, text: &str) -> (usize, bool) {
        let (x, y) = (x as f32, y as f32);
        let Some(l) = self.lines.iter().find(|l| y < l.y + l.h).or(self.lines.last()) else { return (0, false) };
        let inside = y >= l.y && y < l.y + l.h && x >= 0.0;
        for (n, g) in l.glyphs.iter().enumerate() {
            if x < g.x + g.w {
                // Several characters in one glyph: the part of it under the point.
                let s = text.get(g.start..g.end).unwrap_or("");
                let n_ = s.chars().count().max(1);
                let joined = n_ > 1 && s.contains(|c| matches!(c, '\u{200d}' | '\u{fe0f}') || c as u32 > 0x1f000);
                let t = ((x - g.x) / g.w.max(0.1)).clamp(0.0, 1.0);
                let at = if joined { if t < 0.5 { g.start } else { g.end } } else { g.start + s.char_indices().nth((t * n_ as f32).round() as usize).map_or(s.len(), |c| c.0) };
                let _ = n;
                return (at, inside);
            }
        }
        (l.glyphs.last().map_or(l.start, |g| g.end).max(l.start).min(l.end.max(l.start)), false)
    }
    /// The boxes of a stretch of text, one for each line it's on.
    pub fn boxes(&self, a: std::ops::Range<usize>) -> Vec<Rect> {
        self.lines.iter().filter(|l| l.start < a.end && a.start <= l.end).filter_map(|l| {
            let g: Vec<&Glyph> = l.glyphs.iter().filter(|g| g.start < a.end && g.end > a.start).collect();
            let (f, e) = (g.first()?, g.last()?);
            Some(r(f.x as f64, l.y as f64, (e.x + e.w - f.x) as f64, l.h as f64))
        }).collect()
    }
}

struct Fonts { sys: ct::FontSystem, ink: ct::SwashCache, all: bool, gap: f32, inked: usize }

const INTER: &[u8] = include_bytes!("../../assets/Inter.ttf");
const MONO: &[u8] = include_bytes!("../../assets/JetBrainsMono.ttf");
const MOJI: &[u8] = include_bytes!("../../assets/OpenMoji.ttf");
/// Inter's height above and below the line, for each pixel of size.
const UP: f32 = 1984.0 / 2048.0;
const DOWN: f32 = 494.0 / 2048.0;

/// Where to look for a character the text's own font hasn't got: the ones
/// in here first, then the system's usual ones.
struct Ours;
impl ct::Fallback for Ours {
    fn common_fallback(&self) -> &[&'static str] {
        static ALL: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
        ALL.get_or_init(|| ["Inter Variable", "OpenMoji", "JetBrains Mono"].into_iter().chain(ct::PlatformFallback.common_fallback().iter().copied()).collect())
    }
    fn forbidden_fallback(&self) -> &[&'static str] { &[] }
    fn script_fallback(&self, s: unicode_script::Script, locale: &str) -> &[&'static str] { ct::PlatformFallback.script_fallback(s, locale) }
}

impl Fonts {
    fn new() -> Fonts {
        let mut db = ct::fontdb::Database::new();
        for f in [INTER, MOJI, MONO] { db.load_font_source(ct::fontdb::Source::Binary(std::sync::Arc::new(f))); }
        db.set_sans_serif_family("Inter Variable");
        Fonts { sys: ct::FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, Ours), ink: ct::SwashCache::new(), all: false, gap: -1.0, inked: 0 }
    }
    /// Characters Inter hasn't got: now the system's fonts are needed.
    fn need(&mut self, t: &str) {
        if self.all || t.is_ascii() { return; }
        let other = |c: char| !matches!(c as u32, 0..=0x52f | 0x1c80..=0x1c8f | 0x1d00..=0x1dbf | 0x1e00..=0x1fff | 0x2000..=0x24ff | 0x25a0..=0x2bff | 0x2c60..=0x2c7f | 0xa640..=0xa69f | 0xa720..=0xa7ff | 0xfe00..=0xfe0f | 0xfffc | 0xfffd | 0x1f000..=0x1faff | 0xe0000..=0xe01ff);
        if t.chars().any(other) { self.all = true; self.sys.db_mut().load_system_fonts(); }
    }
}

type Cached = (Rc<Layout>, u64);
#[derive(Hash, PartialEq, Eq)]
struct TextKey { text: String, size: u64, weight: i32, italic: bool, spacing: u64, line: u64, width: u64, wrap: bool, marks: Vec<(usize, usize, Mark)> }

#[derive(Clone, Copy)]
enum Seg { M(f64, f64), L(f64, f64), Q(f64, f64, f64, f64, f64, f64), Z }

/// A shape as how much of each pixel it covers, and where it goes.
struct Mask { x: i32, y: i32, w: i32, h: i32, a: Vec<u8> }

pub struct Gfx {
    /// The picture being made, in the window's own pixels.
    pub px: RefCell<Vec<u32>>,
    pub pw: i32,
    pub ph: i32,
    pub w: f64,
    pub h: f64,
    pub scale: f64,
    frame: u64,
    fonts: RefCell<Fonts>,
    texts: RefCell<HashMap<TextKey, Cached>>,
    icons: HashMap<&'static str, Vec<Seg>>,
    icon_ink: RefCell<HashMap<(usize, u32, u8, u8), Rc<Mask>>>,
    clips: RefCell<Vec<(Rect, [i32; 4], Option<Shape>)>>,
}

impl Gfx {
    pub fn new() -> Gfx {
        Gfx { px: RefCell::default(), pw: 0, ph: 0, w: 0.0, h: 0.0, scale: 1.0, frame: 0, fonts: RefCell::new(Fonts::new()), texts: RefCell::default(), icons: ICONS.iter().map(|(n, d)| (*n, parse_path(d))).collect(), icon_ink: RefCell::default(), clips: RefCell::default() }
    }

    /// Starts a frame for a window of pw × ph pixels.
    pub fn begin(&mut self, pw: i32, ph: i32, scale: f64) {
        let (pw, ph) = (pw.max(1), ph.max(1));
        if (self.pw, self.ph) != (pw, ph) { *self.px.borrow_mut() = vec![0xff000000; pw as usize * ph as usize]; }
        if self.scale != scale { self.icon_ink.borrow_mut().clear(); let f = self.fonts.get_mut(); f.ink = ct::SwashCache::new(); f.inked = 0; }
        (self.pw, self.ph, self.w, self.h, self.scale) = (pw, ph, pw as f64 / scale, ph as f64 / scale, scale);
        let all = r(0.0, 0.0, self.w, self.h);
        *self.clips.borrow_mut() = vec![(all, [0, 0, pw, ph], None)];
        self.frame += 1;
    }
    /// Ends it: text not drawn for a while is forgotten.
    pub fn end(&mut self) {
        let f = self.frame;
        // (Kept a while after that: what's scrolled past comes back.)
        if f % 16 == 0 { let mut t = self.texts.borrow_mut(); let keep = if t.len() > 3000 { 16 } else if t.len() > 1000 { 240 } else { 2000 }; t.retain(|_, c| c.1 + keep > f); }
        let k = self.fonts.get_mut();
        if k.inked > 60_000 { k.ink = ct::SwashCache::new(); k.inked = 0; }
        if self.icon_ink.borrow().len() > 400 { self.icon_ink.borrow_mut().clear(); }
    }
    /// What's drawn so far, to be put back with `paste`.
    pub fn copy(&self) -> Vec<u32> { self.px.borrow().clone() }
    pub fn paste(&self, p: &[u32]) { let mut px = self.px.borrow_mut(); if px.len() == p.len() { px.copy_from_slice(p); } }
    /// A part of what's drawn so far (`a`, and whatever pixels it touches), to
    /// be put back with `put`.
    pub fn grab(&self, a: Rect) -> Vec<u32> {
        let (x0, y0, x1, y1) = self.whole(a);
        let px = self.px.borrow();
        (y0..y1).flat_map(|y| px[y * self.pw as usize + x0..y * self.pw as usize + x1].iter().copied()).collect()
    }
    pub fn put(&self, a: Rect, p: &[u32]) {
        let (x0, y0, x1, y1) = self.whole(a);
        if x1 <= x0 || p.len() != (x1 - x0) * (y1 - y0) { return; }
        let mut px = self.px.borrow_mut();
        for (y, l) in (y0..y1).zip(p.chunks_exact(x1 - x0)) { px[y * self.pw as usize + x0..][..l.len()].copy_from_slice(l); }
    }
    fn whole(&self, a: Rect) -> (usize, usize, usize, usize) {
        let k = self.scale;
        let f = |v: f64, most: i32| v.clamp(0.0, most as f64) as usize;
        let (x0, y0) = (f((a.x * k).floor(), self.pw), f((a.y * k).floor(), self.ph));
        (x0, y0, f((a.right() * k).ceil(), self.pw).max(x0), f((a.bottom() * k).ceil(), self.ph).max(y0))
    }
    /// Blurs the top of the window, down to `h`, by `by`.
    pub fn blur_top(&self, h: f64, by: f64) {
        let (w, n) = (self.pw as usize, ((h * self.scale).round() as usize).min(self.ph as usize));
        // (With some of what's under it, so the edge isn't a line.)
        let more = (n + (by * self.scale * 2.0) as usize).min(self.ph as usize);
        let i = Image::new(self.px.borrow()[..w * more].to_vec(), w, more).soften(by * self.scale);
        let p = resize(&i.px, i.w as usize, i.h as usize, r(0.0, 0.0, i.w, i.h), (w, more));
        self.px.borrow_mut()[..w * n].copy_from_slice(&p[..w * n]);
    }
    pub fn save_png(&self, path: &str) { let _ = std::fs::write(path, Image::new(self.px.borrow().clone(), self.pw as usize, self.ph as usize).png()); }

    // ── Shapes ───────────────────────────────────────────────────────────────

    /// Fills a shape (less `hole`, for borders).
    fn fill(&self, s: Shape, hole: Option<Shape>, paint: Paint) {
        let clips = self.clips.borrow();
        let (_, c, round) = clips.last().unwrap();
        // Rounding further up applies in here as well.
        let round = round.as_ref();
        let (y0, y1) = ((s.y0.floor() as i32).max(c[1]), (s.y1.ceil() as i32).min(c[3]));
        let (x0, x1) = ((s.x0.floor() as i32).max(c[0]), (s.x1.ceil() as i32).min(c[2]));
        if x0 >= x1 || y0 >= y1 { return; }
        let mut px = self.px.borrow_mut();
        for y in y0..y1 {
            let row = &mut px[(y * self.pw) as usize..((y + 1) * self.pw) as usize];
            // A gradient going down is one colour all the way along.
            let flat = Paint::Solid(if let Paint::Shade { down: true, .. } = paint { paint.at(x0, y) } else { 0 });
            let paint = if let Paint::Shade { down: true, .. } = paint { &flat } else { &paint };
            let (mut a, mut b) = s.solid(y);
            if let Some(r) = round { let (p, q) = r.solid(y); (a, b) = (a.max(p), b.min(q)); }
            (a, b) = (a.max(x0), b.min(x1));
            let edge = |row: &mut [u32], from: i32, to: i32| for x in from..to {
                let mut k = s.cover(x, y);
                if let Some(h) = &hole { k *= 1.0 - h.cover(x, y); }
                if let Some(r) = round { k *= r.cover(x, y); }
                if k <= 0.0 { continue; }
                let p = paint.at(x, y);
                let d = &mut row[x as usize];
                *d = over(*d, if k >= 1.0 { p } else { part(p, (k * 255.0 + 0.5) as u32) });
            };
            if a >= b { edge(row, x0, x1); continue; }
            edge(row, x0, a);
            edge(row, b, x1);
            if let Some(h) = &hole {
                let (p, q) = h.solid(y);
                if p >= q { edge(row, a, b); } else { edge(row, a, p.clamp(a, b)); edge(row, q.clamp(a, b), b); }
                continue;
            }
            match paint {
                Paint::Solid(p) if p >> 24 == 255 => row[a as usize..b as usize].fill(*p),
                Paint::Solid(p) => for d in &mut row[a as usize..b as usize] { *d = over(*d, *p); },
                Paint::Pixels { px, w, x: ox, y: oy, alpha: 255 } => {
                    let at = ((y - oy) * w + a - ox) as usize;
                    for (d, s) in row[a as usize..b as usize].iter_mut().zip(&px[at..]) { *d = if s >> 24 == 255 { *s } else { over(*d, *s) }; }
                }
                _ => for x in a..b { let d = &mut row[x as usize]; *d = over(*d, paint.at(x, y)); },
            }
        }
    }
    fn shape(&self, a: Rect, q: [f64; 4]) -> Shape { Shape::new(a, q, self.scale) }

    pub fn rect(&self, a: Rect, c: Col) { self.fill(self.shape(a, [0.0; 4]), None, Paint::Solid(pixel(c))) }
    pub fn round(&self, a: Rect, q: f64, c: Col) { self.corners(a, [q; 4], c) }
    pub fn corners(&self, a: Rect, q: [f64; 4], c: Col) { self.fill(self.shape(a, q), None, Paint::Solid(pixel(c))) }
    /// A border just inside the rectangle, like CSS's.
    pub fn border(&self, a: Rect, q: f64, lw: f64, c: Col) {
        // Never thinner than a pixel, and whole ones: a soft line looks like a mistake.
        let lw = (lw * self.scale).round().max(1.0) / self.scale;
        self.fill(self.shape(a, [q; 4]), Some(self.shape(a.grow(-lw), [(q - lw).max(0.0); 4])), Paint::Solid(pixel(c)))
    }
    pub fn dashed(&self, a: Rect, q: f64, lw: f64, c: Col) {
        let (a, q) = (a.grow(-lw / 2.0), (q - lw / 2.0).max(0.0));
        let k = 0.5523 * q;
        let (l, t, rr, b) = (a.x, a.y, a.right(), a.bottom());
        let p = [Seg::M(l + q, t), Seg::L(rr - q, t), Seg::Q(rr - q + k, t, rr, t + q - k, rr, t + q), Seg::L(rr, b - q), Seg::Q(rr, b - q + k, rr - q + k, b, rr - q, b), Seg::L(l + q, b), Seg::Q(l + q - k, b, l, b - q + k, l, b - q), Seg::L(l, t + q), Seg::Q(l, t + q - k, l + q - k, t, l + q, t), Seg::Z];
        let d = [(6.0 * self.scale) as f32, (4.0 * self.scale) as f32];
        let mut s = zeno::Stroke::new((lw * self.scale) as f32);
        s.dash(&d, 0.0);
        self.stroke(&p, s, c);
    }
    pub fn circle(&self, x: f64, y: f64, q: f64, c: Col) { self.round(r(x - q, y - q, 2.0 * q, 2.0 * q), q, c) }
    /// Part of a ring, clockwise from the top: `from` and `to` in turns.
    pub fn arc(&self, x: f64, y: f64, q: f64, lw: f64, from: f64, to: f64, c: Col) {
        let n = (((to - from) * 48.0).abs().ceil() as usize).max(2);
        let pts: Vec<(f64, f64)> = (0..=n).map(|i| { let a = (from + (to - from) * i as f64 / n as f64) * std::f64::consts::TAU; (x + q * a.sin(), y - q * a.cos()) }).collect();
        self.lines(&pts, lw, c)
    }
    pub fn lines(&self, pts: &[(f64, f64)], lw: f64, c: Col) {
        let p: Vec<Seg> = pts.iter().enumerate().map(|(i, p)| if i == 0 { Seg::M(p.0, p.1) } else { Seg::L(p.0, p.1) }).collect();
        self.stroke(&p, zeno::Stroke::new((lw * self.scale) as f32), c);
    }
    /// The hook joining a reply to the message it answers.
    pub fn hook(&self, x: f64, y: f64, w: f64, h: f64, c: Col) {
        let k = 5.0 * (1.0 - 0.5523);
        self.stroke(&[Seg::M(x, y + h), Seg::L(x, y + 5.0), Seg::Q(x, y + k, x + k, y, x + 5.0, y), Seg::L(x + w, y)], zeno::Stroke::new((2.0 * self.scale) as f32), c);
    }
    /// The "away" moon: a disc with a bite out of it.
    pub fn moon(&self, x: f64, y: f64, q: f64, c: Col, back: Col) { self.circle(x, y, q, c); self.push(r(x - q, y - q, 2.0 * q, 2.0 * q)); self.circle(x - q * 0.45, y - q * 0.45, q * 0.78, back); self.pop(); }

    fn stroke(&self, p: &[Seg], s: zeno::Stroke, c: Col) { let m = mask(p, self.scale, (0.0, 0.0), s.into()); self.ink(&m, pixel(c)); }
    /// Colours in a mask.
    fn ink(&self, m: &Mask, c: u32) { self.ink_at(&m.a, m.x, m.y, m.w, m.h, c) }
    fn ink_at(&self, a: &[u8], x: i32, y: i32, w: i32, h: i32, c: u32) {
        let clips = self.clips.borrow();
        let (_, k, round) = clips.last().unwrap();
        let (x0, x1, y0, y1) = (x.max(k[0]), (x + w).min(k[2]), y.max(k[1]), (y + h).min(k[3]));
        if x0 >= x1 || y0 >= y1 { return; }
        let mut px = self.px.borrow_mut();
        for yy in y0..y1 {
            let src = &a[((yy - y) * w + x0 - x) as usize..((yy - y) * w + x1 - x) as usize];
            let dst = &mut px[(yy * self.pw + x0) as usize..(yy * self.pw + x1) as usize];
            for (i, (d, s)) in dst.iter_mut().zip(src).enumerate() {
                if *s == 0 { continue; }
                let mut s = *s as u32;
                if let Some(r) = round { s = (s as f32 * r.cover(x0 + i as i32, yy)) as u32; }
                *d = over(*d, if s == 255 { c } else { part(c, s) });
            }
        }
    }

    /// Draws only inside `a` (and whatever already applied) until pop().
    pub fn push(&self, a: Rect) { self.clip_to(a, None) }
    /// Clips to a rounded shape (or one rounded only at the top).
    pub fn push_round(&self, a: Rect, q: f64) { self.clip_to(a, Some([q; 4])) }
    pub fn push_top(&self, a: Rect, q: f64) { self.clip_to(a, Some([q, q, 0.0, 0.0])) }
    fn clip_to(&self, a: Rect, q: Option<[f64; 4]>) {
        let round = q.map(|q| self.shape(a, q)).or(self.clips.borrow().last().unwrap().2);
        let a = self.clip().meet(&a);
        let k = self.scale;
        let c = [(a.x * k).round() as i32, (a.y * k).round() as i32, (a.right() * k).round() as i32, (a.bottom() * k).round() as i32];
        self.clips.borrow_mut().push((a, [c[0].max(0), c[1].max(0), c[2].min(self.pw), c[3].min(self.ph)], round));
    }
    pub fn pop(&self) { self.clips.borrow_mut().pop(); }
    pub fn clip(&self) -> Rect { self.clips.borrow().last().unwrap().0 }
    /// Fills with one colour turning into another, down or across.
    pub fn shade(&self, a: Rect, q: f64, from: Col, to: Col, down: bool) { self.shades(a, q, &[from, to], down) }
    pub fn shades(&self, a: Rect, q: f64, cols: &[Col], down: bool) {
        let s = self.shape(a, [q; 4]);
        let (from, to) = if down { (s.y0, s.y1) } else { (s.x0, s.x1) };
        self.fill(s, None, Paint::Shade { from, len: (to - from).max(1.0), down, cols });
    }

    // ── Pictures and icons ───────────────────────────────────────────────────

    /// A picture filling `a` (cropped to its shape), corners rounded. It's
    /// put on whole pixels and never stretched while drawing, so it's sharp.
    pub fn image(&self, i: &Image, a: Rect, q: f64, alpha: f64) {
        if a.meet(&self.clip()).w <= 0.0 || a.meet(&self.clip()).h <= 0.0 { return; }
        let k = self.scale;
        let (x, y) = ((a.x * k).round() as i32, (a.y * k).round() as i32);
        let (w, h) = (((a.w * k).round() as i32).max(1), ((a.h * k).round() as i32).max(1));
        if w as i64 * h as i64 > 4 * (self.pw as i64 * self.ph as i64) { return self.piece(i, a); }
        let px = i.fitted(w, h, self.frame);
        let s = Shape { x0: x as f32, y0: y as f32, x1: (x + w) as f32, y1: (y + h) as f32, q: [(q * k).min(w.min(h) as f64 / 2.0) as f32; 4] };
        self.fill(s, None, Paint::Pixels { px: &px, w, x, y, alpha: (alpha * 255.0).round() as u32 });
    }
    /// One so enlarged that only the part that shows is worth making.
    fn piece(&self, i: &Image, a: Rect) {
        let (c, k) = (self.clip().meet(&a), self.scale);
        let (w, h) = (((c.w * k).round() as i32).max(1), ((c.h * k).round() as i32).max(1));
        let (fx, fy) = (i.w / a.w, i.h / a.h);
        let p = i.cut(r((c.x - a.x) * fx, (c.y - a.y) * fy, c.w * fx, c.h * fy), w as f64, h as f64);
        let (x, y) = ((c.x * k).round() as i32, (c.y * k).round() as i32);
        self.fill(Shape { x0: x as f32, y0: y as f32, x1: (x + w) as f32, y1: (y + h) as f32, q: [0.0; 4] }, None, Paint::Pixels { px: &p.px, w, x, y, alpha: 255 });
    }

    /// The same for one that's moving or changing size: made afresh each
    /// time, only the part that shows, quickly rather than carefully.
    pub fn quick(&self, i: &Image, a: Rect, q: f64, alpha: f64) {
        let (c, k) = (self.clip().meet(&a), self.scale);
        if c.w <= 0.0 || c.h <= 0.0 || a.w < 1.0 || a.h < 1.0 { return; }
        let (x, y) = ((c.x * k).floor() as i32, (c.y * k).floor() as i32);
        let (w, h) = (((c.right() * k).ceil() as i32 - x).max(1), ((c.bottom() * k).ceil() as i32 - y).max(1));
        let mut i = i;
        while let Some(n) = i.near.as_deref().filter(|n| (a.w * k).max(1.0) <= n.w && a.h * k <= n.h) { i = n; }
        let reel = i.reel.borrow();
        let (px, iw, ih) = (reel.as_ref().and_then(|r| r.px.as_ref()).unwrap_or(&i.px), i.w, i.h);
        let z = (iw / a.w).min(ih / a.h); // the picture's pixels for each of the window's
        let (ox, oy) = ((iw - a.w * z) / 2.0, (ih - a.h * z) / 2.0);
        let z1 = z / k;
        let from = r(ox + x as f64 * z1 - a.x * z, oy + y as f64 * z1 - a.y * z, w as f64 * z1, h as f64 * z1);
        let from = r(from.x.clamp(0.0, iw - 1.0), from.y.clamp(0.0, ih - 1.0), from.w, from.h);
        let from = r(from.x, from.y, from.w.min(iw - from.x), from.h.min(ih - from.y));
        let p = resized(px, iw as usize, ih as usize, from, (w as usize, h as usize), true);
        self.fill(self.shape(a, [q; 4]), None, Paint::Pixels { px: &p, w, x, y, alpha: (alpha * 255.0).round() as u32 });
    }
    /// What's drawn so far, mixed with an earlier picture of the window: `k`
    /// of the new one, below `top`. In `slid`, the earlier one has moved
    /// that far to the right.
    pub fn blend(&self, old: &[u32], k: f64, top: f64, slid: Option<(Rect, f64)>) {
        let k = (k.clamp(0.0, 1.0) * 255.0).round() as u32;
        let dev = |v: f64| (v * self.scale).round().max(0.0) as usize;
        let w = self.pw as usize;
        let mix = |d: &mut u32, o: u32| if *d != o { *d = part(*d, k).wrapping_add(part(o, 255 - k)) | 0xff000000; };
        let s = slid.map(|(a, by)| (dev(a.x).min(w), dev(a.right()).min(w), dev(a.y), dev(a.bottom()), dev(by)));
        for (y, (row, o)) in self.px.borrow_mut().chunks_exact_mut(w.max(1)).zip(old.chunks_exact(w.max(1))).enumerate().skip(dev(top)) {
            let (x0, x1, by) = s.filter(|s| y >= s.2 && y < s.3).map_or((w, w, 0), |s| (s.0, s.1, s.4));
            for (d, o) in row[..x0].iter_mut().zip(o) { mix(d, *o); }
            for x in (x0 + by).min(x1)..x1 { mix(&mut row[x], o[x - by]); }
            for x in x1..w { mix(&mut row[x], o[x]); }
        }
    }

    pub fn has_icon(&self, name: &str) -> bool { self.icons.contains_key(name) }
    pub fn icon(&self, name: &str, x: f64, y: f64, size: f64, c: Col) {
        let Some(segs) = self.icons.get(name) else { return };
        // Kept by size and where between two pixels it sits, in quarters.
        let (px, py) = (x * self.scale, (y + size) * self.scale);
        let (fx, fy) = (((px - px.floor()) * 4.0) as u8, ((py - py.floor()) * 4.0) as u8);
        let key = (segs.as_ptr() as usize, (size * self.scale * 16.0) as u32, fx, fy);
        let m = self.icon_ink.borrow().get(&key).cloned();
        let m = m.unwrap_or_else(|| { let m = Rc::new(mask(segs, size * self.scale / 960.0, (fx as f32 / 4.0, fy as f32 / 4.0), zeno::Fill::NonZero.into())); self.icon_ink.borrow_mut().insert(key, m.clone()); m });
        self.ink_at(&m.a, m.x + px.floor() as i32, m.y + py.floor() as i32, m.w, m.h, pixel(c));
    }

    // ── Text ─────────────────────────────────────────────────────────────────

    /// Text set and measured. Kept between frames, so drawing the same text
    /// again costs next to nothing.
    pub fn layout(&self, text: &str, s: Style, marks: &[(std::ops::Range<usize>, Mark)]) -> Rc<Layout> {
        let key = TextKey { text: text.into(), size: s.size.to_bits(), weight: s.weight, italic: s.italic, spacing: s.spacing.to_bits(), line: s.line.to_bits(), width: s.width.to_bits(), wrap: s.wrap, marks: marks.iter().map(|(r, m)| (r.start, r.end, m.clone())).collect() };
        if let Some(c) = self.texts.borrow_mut().get_mut(&key) { c.1 = self.frame; return c.0.clone(); }
        let l = Rc::new(self.fonts.borrow_mut().set(text, s, marks));
        self.texts.borrow_mut().insert(key, (l.clone(), self.frame));
        l
    }
    pub fn draw(&self, l: &Layout, x: f64, y: f64, c: Col) {
        let k = self.scale as f32;
        let clip = self.clips.borrow().last().unwrap().1;
        let (ox, oy) = ((x * self.scale) as f32, (y * self.scale) as f32);
        let mut fonts = self.fonts.borrow_mut();
        let Fonts { sys, ink, inked, .. } = &mut *fonts;
        for ln in &l.lines {
            if oy + (ln.y + ln.h + ln.h) * k < clip[1] as f32 || oy + (ln.y - ln.h) * k > clip[3] as f32 { continue; }
            // What's behind and under the words first, joined up.
            for g in runs(&ln.glyphs) {
                let look = &l.looks[g.0 as usize];
                let (a, b) = (x + g.1 as f64, (g.2 - g.1) as f64);
                if let Some(c) = look.back { self.rect(r(a, y + ln.y as f64, b, ln.h as f64), c); }
                let base = y + ln.base as f64;
                if look.under { self.rect(r(a, (base + l.size as f64 * 0.12).round(), b, 1.0), look.col.unwrap_or(c)); }
                if look.gone { self.rect(r(a, (base - l.size as f64 * 0.28).round(), b, 1.0), look.col.unwrap_or(c)); }
                if look.wrong {
                    let n = (b / 2.0).ceil() as i32;
                    let p: Vec<(f64, f64)> = (0..=n).map(|i| (a + (2.0 * i as f64).min(b), base + 3.0 + if i % 2 == 0 { 0.0 } else { 1.8 })).collect();
                    self.lines(&p, 1.0, look.line.unwrap_or(c));
                }
            }
            let base = (oy + ln.base * k).round(); // a line of text sits on a whole pixel
            for g in &ln.glyphs {
                let look = &l.looks[g.look as usize];
                if look.gap { continue; }
                let gx = ox + g.x * k;
                if gx > clip[2] as f32 || gx + (g.w + g.size) * k < clip[0] as f32 { continue; }
                let (key, px, py) = ct::CacheKey::new(g.font, g.id, g.size * k, (gx, (base - (look.rise + g.y) * k).round()), g.weight, g.flags);
                let Some(i) = ink.get_image(sys, key) else { continue };
                let p = i.placement;
                let (gx, gy, gw, gh) = (px + p.left, py - p.top, p.width as i32, p.height as i32);
                match i.content {
                    ct::SwashContent::Mask => self.ink_at(&i.data, gx, gy, gw, gh, pixel(look.col.unwrap_or(c))),
                    ct::SwashContent::Color => {
                        // In its own colours, as faint as the text is.
                        let a = c & 255;
                        let px: Vec<u32> = i.data.chunks_exact(4).map(|c| { let p = pixel(u32::from_be_bytes([c[0], c[1], c[2], c[3]])); if a == 255 { p } else { part(p, a) } }).collect();
                        self.fill(Shape { x0: gx as f32, y0: gy as f32, x1: (gx + gw) as f32, y1: (gy + gh) as f32, q: [0.0; 4] }, None, Paint::Pixels { px: &px, w: gw, x: gx, y: gy, alpha: 255 });
                    }
                    _ => {}
                }
                *inked += 1;
            }
        }
        // (Only new glyphs take room; counting what's drawn over-counts, so
        // the count is how many there are.)
        *inked = ink.image_cache.len();
    }
    /// Text at (x, y), its top left; gives its width.
    pub fn text(&self, t: &str, x: f64, y: f64, s: Style, c: Col) -> f64 { let l = self.layout(t, s, &[]); self.draw(&l, x, y, c); l.w }
    /// Text centred up and down on `cy`.
    pub fn textc(&self, t: &str, x: f64, cy: f64, s: Style, c: Col) -> f64 { let l = self.layout(t, s, &[]); self.draw(&l, x, cy - l.h / 2.0, c); l.w }
    /// Text centred in `a`.
    pub fn centre(&self, t: &str, a: Rect, s: Style, c: Col) { let l = self.layout(t, s, &[]); self.draw(&l, a.x + (a.w - l.w) / 2.0, a.y + (a.h - l.h) / 2.0, c); }
}

/// Glyphs next to each other that look the same: (look, from, to).
fn runs(g: &[Glyph]) -> Vec<(u16, f32, f32)> {
    let mut v: Vec<(u16, f32, f32)> = vec![];
    for g in g { match v.last_mut() { Some(l) if l.0 == g.look => l.2 = g.x + g.w, _ => v.push((g.look, g.x, g.x + g.w)) } }
    v
}

fn mask(p: &[Seg], k: f64, at: (f32, f32), style: zeno::Style) -> Mask {
    use zeno::Command as C;
    let v = |x: f64, y: f64| zeno::Vector::new((x * k) as f32 + at.0, (y * k) as f32 + at.1);
    let cs: Vec<C> = p.iter().map(|s| match *s { Seg::M(x, y) => C::MoveTo(v(x, y)), Seg::L(x, y) => C::LineTo(v(x, y)), Seg::Q(a, b, c, d, x, y) => C::CurveTo(v(a, b), v(c, d), v(x, y)), Seg::Z => C::Close }).collect();
    let (a, p) = zeno::Mask::new(&cs[..]).style(style).origin(zeno::Origin::TopLeft).render();
    Mask { x: p.left, y: p.top, w: p.width as i32, h: p.height as i32, a }
}

/// Where a text's emoji are: characters that are always pictures, and ones
/// that are when told to be (by the selector after them).
pub fn emoji_in(t: &str) -> Vec<std::ops::Range<usize>> {
    let mut at: Vec<std::ops::Range<usize>> = vec![];
    if t.is_ascii() { return at; }
    let mut cs = t.char_indices().peekable();
    while let Some((i, c)) = cs.next() {
        let next = cs.peek().map(|n| n.1);
        let (big, join) = (matches!(c as u32, 0x1f000..=0x1faff | 0xe0020..=0xe007f), matches!(c as u32, 0x200d | 0xfe0f | 0x20e3));
        if !big && !join && !(next == Some('\u{fe0f}')) && !matches!(c as u32, 0x231a | 0x231b | 0x23e9..=0x23f3 | 0x25fd | 0x25fe | 0x2614 | 0x2615 | 0x2648..=0x2653 | 0x267f | 0x2693 | 0x26a1 | 0x26aa | 0x26ab | 0x26bd | 0x26be | 0x26c4 | 0x26c5 | 0x26ce | 0x26d4 | 0x26ea | 0x26f2 | 0x26f3 | 0x26f5 | 0x26fa | 0x26fd | 0x2705 | 0x270a | 0x270b | 0x2728 | 0x274c | 0x274e | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27b0 | 0x27bf | 0x2b1b | 0x2b1c | 0x2b50 | 0x2b55) { continue; }
        let end = i + c.len_utf8();
        match at.last_mut() { Some(r) if r.end == i => r.end = end, _ if join => {} _ => at.push(i..end) }
    }
    at
}

impl Fonts {
    fn set(&mut self, text: &str, s: Style, marks: &[(std::ops::Range<usize>, Mark)]) -> Layout {
        self.need(text);
        if self.gap < 0.0 { self.gap = 0.0; self.gap = self.set("\u{25a0}", st(100.0, 400), &[]).w as f32 / 100.0; }
        // The character that holds a place for a picture has to be one that's
        // really in the font, or how wide it comes out is anyone's guess.
        let held: String;
        let mut t = text;
        if text.contains('\u{fffc}') || (!s.wrap && text.contains(['\n', '\r'])) { held = text.replace('\u{fffc}', "\u{25a0}").replace(|c| !s.wrap && (c == '\n' || c == '\r'), " "); t = &held; }
        let emoji = emoji_in(text);
        // Cut at every place a mark starts or ends; each piece has one look.
        let mut cuts: Vec<usize> = marks.iter().flat_map(|m| [m.0.start, m.0.end]).chain(emoji.iter().flat_map(|e| [e.start, e.end])).filter(|i| *i < text.len() && text.is_char_boundary(*i)).chain([0, text.len()]).collect();
        cuts.sort_unstable();
        cuts.dedup();
        let size = s.size as f32;
        let high = |z: f32| if s.line > 0.0 { s.line as f32 } else { z * (UP + DOWN) };
        let mut looks = vec![];
        let mut spans: Vec<(&str, ct::Attrs)> = vec![];
        for w in cuts.windows(2) {
            let mut k = Look::default();
            let (mut z, mut weight, mut italic, mut apart) = (size, s.weight, s.italic, s.spacing as f32);
            let (mut gap, mut mono) = (None, false);
            for (_, m) in marks.iter().filter(|m| m.0.start <= w[0] && m.0.end >= w[1]) {
                match *m {
                    Mark::Color(c) => k.col = Some(c), Mark::Back(c) => k.back = Some(c), Mark::Bold => weight = weight.max(600), Mark::Underline => k.under = true, Mark::Mono => mono = true, Mark::Gone => k.gone = true, Mark::Slant => italic = true, Mark::Wrong => k.wrong = true, Mark::Line(c) => k.line = Some(c),
                    Mark::Size(v) => z = v as f32 / 100.0, Mark::Rise(v) => k.rise = v as f32 / 100.0, Mark::Apart(v) => apart = v as f32 / 100.0, Mark::Upright => italic = false, Mark::Gap(v) => gap = Some(v as f32 / 100.0),
                }
            }
            let moji = emoji.iter().any(|e| e.start <= w[0] && e.end >= w[1]);
            let mut a = ct::Attrs::new().family(ct::Family::Name(if moji { "OpenMoji" } else if mono { "JetBrains Mono" } else { "Inter Variable" })).weight(ct::Weight(if moji || mono { 400 } else { weight as u16 })).metadata(looks.len());
            if italic && !moji { a = a.cache_key_flags(ct::CacheKeyFlags::FAKE_ITALIC); }
            if let Some(g) = gap { k.gap = true; z = size; apart = g - self.gap * size; }
            if apart != 0.0 { a = a.letter_spacing(apart / z); }
            a = a.metrics(ct::Metrics::new(z, high(size)));
            spans.push((&t[w[0]..w[1]], a));
            looks.push(k);
        }
        if looks.is_empty() { looks.push(Look::default()); }
        let mut b = ct::Buffer::new_empty(ct::Metrics::new(size, high(size)));
        b.set_wrap(if s.wrap { ct::Wrap::WordOrGlyph } else { ct::Wrap::None });
        if !s.wrap && s.width > 0.0 { b.set_ellipsize(ct::Ellipsize::End(ct::EllipsizeHeightLimit::Lines(1))); }
        b.set_size((s.width > 0.0).then_some(s.width as f32), None);
        b.set_rich_text(spans, &ct::Attrs::new().family(ct::Family::Name("Inter Variable")), ct::Shaping::Advanced, None);
        b.shape_until_scroll(&mut self.sys, false);
        // Where each of the text's own lines starts in it.
        let mut starts = vec![];
        let mut at = 0;
        for l in &b.lines { starts.push(at); at += l.text().len() + l.ending().as_str().len(); }
        let mut lines: Vec<Line> = vec![];
        for run in b.layout_runs() {
            let o = starts[run.line_i];
            let h = high(size);
            let y = lines.len() as f32 * h;
            // (The first on its line starts it, and the last ends it; a line
            // with nothing on it is where its text is.)
            let start = run.glyphs.iter().map(|g| g.start).min().unwrap_or(0) + o;
            let end = run.glyphs.iter().map(|g| g.end).max().unwrap_or(0) + o;
            let glyphs = run.glyphs.iter().map(|g| Glyph { x: g.x + g.font_size * g.x_offset, w: g.w, y: g.font_size * g.y_offset + g.y, start: g.start + o, end: g.end + o, font: g.font_id, id: g.glyph_id, size: g.font_size, weight: g.font_weight, flags: g.cache_key_flags, look: g.metadata.min(looks.len() - 1) as u16 }).collect();
            lines.push(Line { y, h, base: y + (h - size * (UP + DOWN)) / 2.0 + size * UP, start, end, glyphs });
        }
        // A wrapped line takes the spaces it was broken at with it.
        for i in 1..lines.len() { let next = lines[i].start; let l = &mut lines[i - 1]; if l.end < next { l.end = next.saturating_sub(1).max(l.end); } }
        let w = lines.iter().flat_map(|l| l.glyphs.iter().rev().find(|g| !(s.wrap && t.get(g.start..g.end) == Some(" ")))).map(|g| g.x + g.w).fold(0.0, f32::max);
        Layout { size, w: w as f64, h: (lines.len().max(1) as f32 * high(size)) as f64, base: lines.first().map_or(size * UP, |l| l.base) as f64, looks, lines }
    }
}

/// The path commands Material Symbols use (no arcs among them).
fn parse_path(d: &str) -> Vec<Seg> {
    let mut nums: Vec<(char, Vec<f64>)> = vec![];
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() { nums.push((b[i] as char, vec![])); i += 1; continue; }
        if b[i] == b' ' || b[i] == b',' { i += 1; continue; }
        let st = i;
        let mut dot = b[i] == b'.';
        i += 1;
        while i < b.len() && (b[i].is_ascii_digit() || (b[i] == b'.' && !dot)) { dot |= b[i] == b'.'; i += 1; }
        if let (Some(l), Ok(v)) = (nums.last_mut(), d[st..i].parse()) { l.1.push(v); }
    }
    let (mut out, mut x, mut y, mut sx, mut sy, mut cx, mut cy) = (vec![], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for (c, v) in nums {
        let rel = c.is_ascii_lowercase();
        let n = match c.to_ascii_lowercase() { 'm' | 'l' | 't' => 2, 'h' | 'v' => 1, 'q' => 4, _ => { out.push(Seg::Z); (x, y) = (sx, sy); continue } };
        let mut curved = false;
        for (k, a) in v.chunks_exact(n).enumerate() {
            let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
            let mut quad = |px: f64, py: f64, qx: f64, qy: f64, x: f64, y: f64| out.push(Seg::Q(px + (qx - px) * 2.0 / 3.0, py + (qy - py) * 2.0 / 3.0, x + (qx - x) * 2.0 / 3.0, y + (qy - y) * 2.0 / 3.0, x, y));
            match c.to_ascii_lowercase() {
                'm' if k == 0 => { (x, y) = (ox + a[0], oy + a[1]); (sx, sy) = (x, y); out.push(Seg::M(x, y)); }
                'm' | 'l' => { (x, y) = (ox + a[0], oy + a[1]); out.push(Seg::L(x, y)); }
                'h' => { x = ox + a[0]; out.push(Seg::L(x, y)); }
                'v' => { y = oy + a[0]; out.push(Seg::L(x, y)); }
                'q' => { let (nx, ny) = (ox + a[2], oy + a[3]); (cx, cy) = (ox + a[0], oy + a[1]); quad(x, y, cx, cy, nx, ny); (x, y) = (nx, ny); curved = true; }
                _ => { let (nx, ny) = (ox + a[0], oy + a[1]); (cx, cy) = (2.0 * x - cx, 2.0 * y - cy); quad(x, y, cx, cy, nx, ny); (x, y) = (nx, ny); curved = true; }
            }
        }
        if !curved { (cx, cy) = (x, y); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text() {
        let g = Gfx::new();
        let t = "hello there\n\nworld 🦀 x";
        let l = g.layout(t, st(14.0, 400).wrap(60.0, 20.0), &[]);
        assert!(l.lines.len() >= 4 && l.h == l.lines.len() as f64 * 20.0, "{} lines", l.lines.len());
        assert_eq!(l.caret(0).0, 0.0);
        assert_eq!(l.caret(12).1, l.lines.iter().find(|x| x.start == 12).unwrap().y as f64, "the empty line has a place for the caret");
        for (i, _) in t.char_indices().filter(|c| !c.1.is_whitespace()) { let (x, y, h) = l.caret(i); assert_eq!(l.index(x + 0.5, y + h / 2.0, t).0, i, "at {i}"); }
        let one = g.layout("a long line that can't fit", st(14.0, 400).max(60.0), &[]);
        assert!(one.w <= 60.5 && one.lines.len() == 1, "{}", one.w);
        let m = g.layout("a\u{fffc}b", st(14.0, 400), &[(1..4, Mark::Gap(2600))]);
        assert!((m.char_at(1).w - 26.0).abs() < 0.6, "{:?}", m.char_at(1));
        assert_eq!(emoji_in("a ❤️ 👩‍💻🦀! 1 ✅").len(), 3);
    }
    #[test]
    fn shapes() {
        let mut g = Gfx::new();
        g.begin(40, 40, 1.0);
        g.rect(r(0.0, 0.0, 40.0, 40.0), 0x000000ff);
        g.round(r(10.0, 10.0, 20.0, 20.0), 10.0, 0xffffffff);
        let at = |g: &Gfx, x: usize, y: usize| g.px.borrow()[y * 40 + x] & 255;
        assert_eq!((at(&g, 20, 20), at(&g, 10, 10), at(&g, 5, 20)), (255, 0, 0));
        let area: f64 = g.px.borrow().iter().map(|p| (p & 255) as f64 / 255.0).sum();
        assert!((area - 314.16).abs() < 3.0, "a circle's area: {area}");
        g.rect(r(0.0, 0.5, 40.0, 1.0), 0xffffffff);
        assert!((127..=128).contains(&at(&g, 3, 0)) && (127..=128).contains(&at(&g, 3, 1)));
        // Made smaller, a picture's fine detail becomes its average, not noise.
        let i = Image::new((0..6400).map(|i| if (i % 80 + i / 80) % 2 == 0 { 0xffffffff } else { 0xff000000 }).collect(), 80, 80);
        g.image(&i, r(0.0, 0.0, 10.0, 10.0), 0.0, 1.0);
        assert!((100..156).contains(&at(&g, 5, 5)));
        let d = Image::decode(&i.png(), 40.0).unwrap();
        assert_eq!((d.w, d.h, d.full), (40.0, 40.0, (80, 80)));
    }
}

#[cfg(test)]
#[test]
fn in_motion() {
    // Quick and careful come out alike, where the picture's smooth.
    let (w, h) = (900usize, 700usize);
    let i = Image::new((0..w * h).map(|n| 0xff000000 | ((n % w * 255 / w) as u32) << 16 | (n / w * 255 / h) as u32).collect(), w, h);
    let all = r(0.0, 0.0, w as f64, h as f64);
    let (a, b) = (resized(&i.px, w, h, all, (500, 400), true), resized(&i.px, w, h, all, (500, 400), false));
    assert!(a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| [16, 0].iter().all(|s| (a >> s & 255).abs_diff(b >> s & 255) < 3) && a >> 24 == 255));
    let i = i.nimble();
    let n = i.near.as_ref().unwrap();
    assert!((n.w, n.h) == (450.0, 350.0) && n.near.is_none());
    // Partly off the window, in every direction, at any size.
    let mut g = Gfx::new();
    g.begin(200, 150, 1.5);
    for a in [r(-300.0, -200.0, 900.0, 700.0), r(10.3, 5.7, 40.1, 60.9), r(120.0, 90.0, 400.0, 100.0), r(500.0, 0.0, 5.0, 5.0), r(0.0, 0.0, 0.5, 0.5), r(-50.0, 20.0, 51.0, 9000.0)] { g.quick(&i, a, 6.0, 0.7); }
    // Half of one and half of the other; and what was there, moved along.
    let mut g = Gfx::new();
    g.begin(100, 10, 1.0);
    g.rect(r(0.0, 0.0, 100.0, 10.0), 0x000000ff);
    let mut old = vec![0xffffffffu32; 1000];
    for y in 0..10 { old[y * 100 + 60] = 0xff0000ff; }
    g.blend(&old, 0.5, 5.0, Some((r(50.0, 0.0, 50.0, 10.0), 8.0)));
    let at = |x: usize, y: usize| g.px.borrow()[y * 100 + x];
    assert_eq!((at(10, 2), at(10, 7) & 255, at(55, 7), at(60, 7) & 0xff00ff, at(68, 7)), (0xff000000, 127, 0xff000000, 0x7f007f, 0xff00007f));
}
