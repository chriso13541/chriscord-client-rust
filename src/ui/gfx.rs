//! Drawing: shapes, text, icons and pictures, through Cairo and Pango.
//! Nothing outside this file knows about either, so another renderer (or
//! platform) can take its place here.

use super::icons::ICONS;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_double as D, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::Rc;

pub type P = *mut c_void;
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct PRect { x: c_int, y: c_int, w: c_int, h: c_int }
#[repr(C)]
struct PAttr { klass: *const c_void, start: c_uint, end: c_uint }

extern "C" {
    fn cairo_image_surface_create(f: c_int, w: c_int, h: c_int) -> P;
    fn cairo_image_surface_get_data(s: P) -> *mut u8;
    fn cairo_image_surface_get_stride(s: P) -> c_int;
    fn cairo_surface_flush(s: P);
    fn cairo_surface_mark_dirty(s: P);
    fn cairo_surface_destroy(s: P);
    fn cairo_surface_write_to_png(s: P, f: *const c_char) -> c_int;
    fn cairo_create(s: P) -> P;
    fn cairo_destroy(c: P);
    fn cairo_save(c: P);
    fn cairo_restore(c: P);
    fn cairo_scale(c: P, x: D, y: D);
    fn cairo_translate(c: P, x: D, y: D);
    fn cairo_set_source_rgba(c: P, r: D, g: D, b: D, a: D);
    fn cairo_set_source_surface(c: P, s: P, x: D, y: D);
    fn cairo_get_source(c: P) -> P;
    fn cairo_pattern_set_filter(p: P, f: c_int);
    fn cairo_pattern_set_extend(p: P, f: c_int);
    fn cairo_rectangle(c: P, x: D, y: D, w: D, h: D);
    fn cairo_arc(c: P, x: D, y: D, r: D, a: D, b: D);
    fn cairo_new_path(c: P);
    fn cairo_move_to(c: P, x: D, y: D);
    fn cairo_line_to(c: P, x: D, y: D);
    fn cairo_curve_to(c: P, a: D, b: D, d: D, e: D, x: D, y: D);
    fn cairo_close_path(c: P);
    fn cairo_fill(c: P);
    fn cairo_stroke(c: P);
    fn cairo_clip(c: P);
    fn cairo_paint(c: P);
    fn cairo_paint_with_alpha(c: P, a: D);
    fn cairo_set_line_width(c: P, w: D);
    fn cairo_set_dash(c: P, d: *const D, n: c_int, o: D);
    fn cairo_font_options_create() -> P;
    fn cairo_font_options_set_hint_metrics(o: P, v: c_int);
    fn cairo_font_options_set_hint_style(o: P, v: c_int);
    fn cairo_font_options_set_antialias(o: P, v: c_int);
    fn pango_cairo_create_context(c: P) -> P;
    fn pango_cairo_update_context(c: P, x: P);
    fn pango_cairo_context_set_font_options(x: P, o: P);
    fn pango_cairo_context_set_resolution(x: P, dpi: D);
    fn pango_cairo_show_layout(c: P, l: P);
    fn pango_context_set_round_glyph_positions(x: P, v: c_int);
    fn pango_layout_new(x: P) -> P;
    fn pango_layout_set_text(l: P, t: *const c_char, n: c_int);
    fn pango_layout_set_font_description(l: P, d: P);
    fn pango_layout_set_width(l: P, w: c_int);
    fn pango_layout_set_wrap(l: P, w: c_int);
    fn pango_layout_set_ellipsize(l: P, e: c_int);
    fn pango_layout_set_single_paragraph_mode(l: P, e: c_int);
    fn pango_layout_set_attributes(l: P, a: P);
    fn pango_layout_get_extents(l: P, ink: *mut PRect, log: *mut PRect);
    fn pango_layout_get_baseline(l: P) -> c_int;
    fn pango_layout_index_to_pos(l: P, i: c_int, r: *mut PRect);
    fn pango_layout_xy_to_index(l: P, x: c_int, y: c_int, i: *mut c_int, t: *mut c_int) -> c_int;
    fn pango_font_description_from_string(s: *const c_char) -> P;
    fn pango_font_description_set_absolute_size(d: P, s: D);
    fn pango_font_description_set_weight(d: P, w: c_int);
    fn pango_font_description_set_style(d: P, w: c_int);
    fn pango_font_description_free(d: P);
    fn pango_attr_list_new() -> P;
    fn pango_attr_list_insert(l: P, a: *mut PAttr);
    fn pango_attr_list_unref(l: P);
    fn pango_attr_letter_spacing_new(v: c_int) -> *mut PAttr;
    fn pango_attr_rise_new(v: c_int) -> *mut PAttr;
    fn pango_attr_style_new(v: c_int) -> *mut PAttr;
    fn pango_attr_underline_color_new(r: u16, g: u16, b: u16) -> *mut PAttr;
    fn cairo_surface_write_to_png_stream(s: P, f: extern "C" fn(P, *const u8, c_uint) -> c_int, c: P) -> c_int;
    fn gdk_pixbuf_new_from_data(d: *const u8, c: c_int, a: c_int, bits: c_int, w: c_int, h: c_int, stride: c_int, f: P, fd: P) -> P;
    fn gdk_pixbuf_save_to_buffer(p: P, b: *mut *mut u8, n: *mut usize, kind: *const c_char, ...) -> c_int;
    fn g_free(p: P);
    fn cairo_pattern_create_linear(a: f64, b: f64, c: f64, d: f64) -> P;
    fn cairo_pattern_add_color_stop_rgba(p: P, o: f64, r: f64, g: f64, b: f64, a: f64);
    fn cairo_pattern_destroy(p: P);
    fn cairo_set_source(c: P, p: P);
    fn pango_attr_foreground_new(r: u16, g: u16, b: u16) -> *mut PAttr;
    fn pango_attr_background_new(r: u16, g: u16, b: u16) -> *mut PAttr;
    fn pango_attr_weight_new(v: c_int) -> *mut PAttr;
    fn pango_attr_underline_new(v: c_int) -> *mut PAttr;
    fn pango_attr_size_new_absolute(v: c_int) -> *mut PAttr;
    fn pango_attr_shape_new(ink: *const PRect, log: *const PRect) -> *mut PAttr;
    fn gdk_pixbuf_get_option(p: P, k: *const c_char) -> *const c_char;
    fn pango_attr_line_height_new_absolute(v: c_int) -> *mut PAttr;
    fn g_object_unref(o: P);
    fn g_signal_connect_data(o: P, s: *const c_char, f: extern "C" fn(P, c_int, c_int, P), d: P, n: P, fl: c_int) -> std::ffi::c_ulong;
    fn gdk_pixbuf_loader_set_size(l: P, w: c_int, h: c_int);
    fn gdk_pixbuf_loader_new() -> P;
    fn gdk_pixbuf_loader_write(l: P, b: *const u8, n: usize, e: *mut P) -> c_int;
    fn gdk_pixbuf_loader_close(l: P, e: *mut P) -> c_int;
    fn gdk_pixbuf_loader_get_pixbuf(l: P) -> P;
    fn gdk_pixbuf_apply_embedded_orientation(p: P) -> P;
    fn gdk_pixbuf_get_width(p: P) -> c_int;
    fn gdk_pixbuf_get_height(p: P) -> c_int;
    fn gdk_pixbuf_get_rowstride(p: P) -> c_int;
    fn gdk_pixbuf_get_n_channels(p: P) -> c_int;
    fn gdk_pixbuf_read_pixels(p: P) -> *const u8;
    fn FcConfigGetCurrent() -> P;
    fn FcConfigAppFontAddFile(c: P, f: *const u8) -> c_int;
    fn FcConfigParseAndLoadFromMemory(c: P, b: *const u8, complain: c_int) -> c_int;
}

const SCALE: f64 = 1024.0;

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
    /// Room this wide and high (hundredths) instead of the character.
    Gap(u32) }
pub type Marks = Vec<(std::ops::Range<usize>, Mark)>;

pub struct Layout { l: P, pub w: f64, pub h: f64, pub base: f64 }
impl Drop for Layout { fn drop(&mut self) { unsafe { g_object_unref(self.l) } } }
impl Layout {
    /// Where the caret goes for a byte offset: (x, y, height).
    pub fn caret(&self, i: usize) -> (f64, f64, f64) {
        let mut p = PRect::default();
        unsafe { pango_layout_index_to_pos(self.l, i as c_int, &mut p) };
        (p.x as f64 / SCALE, p.y as f64 / SCALE, p.h as f64 / SCALE)
    }
    /// A character's box.
    pub fn char_at(&self, i: usize) -> Rect {
        let mut p = PRect::default();
        unsafe { pango_layout_index_to_pos(self.l, i as c_int, &mut p) };
        r(p.x as f64 / SCALE, p.y as f64 / SCALE, p.w as f64 / SCALE, p.h as f64 / SCALE)
    }
    /// The byte offset nearest a point, and whether the point is on the text.
    pub fn index(&self, x: f64, y: f64, text: &str) -> (usize, bool) {
        let (mut i, mut t) = (0, 0);
        let on = unsafe { pango_layout_xy_to_index(self.l, (x * SCALE) as c_int, (y * SCALE) as c_int, &mut i, &mut t) } != 0;
        let mut at = (i as usize).min(text.len());
        while !text.is_char_boundary(at) { at -= 1; }
        for _ in 0..t { at += text[at..].chars().next().map_or(0, char::len_utf8); }
        (at, on)
    }
}

/// A decoded picture.
pub struct Image { s: P, pub w: f64, pub h: f64, pub full: (i64, i64) }
unsafe impl Send for Image {} // its surface is only ever used by whoever has it
impl Drop for Image { fn drop(&mut self) { unsafe { cairo_surface_destroy(self.s) } } }
impl Image {
    pub fn blank(w: f64, h: f64) -> Image { Image { s: unsafe { cairo_image_surface_create(0, w as c_int, h as c_int) }, w, h, full: (w as i64, h as i64) } }
    pub fn touch(&self) { unsafe { cairo_surface_mark_dirty(self.s) } }
    /// Its pixels (alpha, red, green, blue; colours multiplied by alpha).
    pub fn pixels(&self) -> (&mut [u32], usize, usize) {
        let (w, h) = (self.w as usize, self.h as usize);
        unsafe { cairo_surface_flush(self.s); (std::slice::from_raw_parts_mut(cairo_image_surface_get_data(self.s).cast(), w * h), w, h) }
    }
    /// A piece of it as a new picture, `w` by `h`.
    pub fn cut(&self, from: Rect, w: f64, h: f64) -> Image {
        let (w, h) = (w.round().max(1.0), h.round().max(1.0));
        unsafe {
            let t = cairo_image_surface_create(0, w as c_int, h as c_int);
            let c = cairo_create(t);
            cairo_scale(c, w / from.w, h / from.h);
            cairo_set_source_surface(c, self.s, -from.x, -from.y);
            cairo_pattern_set_filter(cairo_get_source(c), 2);
            cairo_paint(c);
            cairo_destroy(c);
            Image { s: t, w, h, full: (w as i64, h as i64) }
        }
    }
    pub fn png(&self) -> Vec<u8> {
        extern "C" fn more(v: P, d: *const u8, n: c_uint) -> c_int { unsafe { (*(v as *mut Vec<u8>)).extend_from_slice(std::slice::from_raw_parts(d, n as usize)) }; 0 }
        let mut v: Vec<u8> = vec![];
        unsafe { cairo_surface_write_to_png_stream(self.s, more, (&raw mut v).cast()) };
        v
    }
    /// For photos: far smaller than a PNG.
    pub fn jpeg(&self, quality: u8) -> Vec<u8> {
        let (px, w, h) = self.pixels();
        let rgb: Vec<u8> = px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        let q = CString::new(quality.to_string()).unwrap();
        unsafe {
            let p = gdk_pixbuf_new_from_data(rgb.as_ptr(), 0, 0, 8, w as c_int, h as c_int, w as c_int * 3, null_mut(), null_mut());
            let (mut b, mut n) = (null_mut::<u8>(), 0usize);
            let ok = gdk_pixbuf_save_to_buffer(p, &mut b, &mut n, c"jpeg".as_ptr(), null_mut::<P>(), c"quality".as_ptr(), q.as_ptr(), null::<c_char>());
            g_object_unref(p);
            if ok == 0 || b.is_null() { return vec![]; }
            let v = std::slice::from_raw_parts(b, n).to_vec();
            g_free(b.cast());
            v
        }
    }
    /// Blurred by about `px`: made smaller first, which is most of a blur
    /// and keeps it small in memory too.
    pub fn soften(&self, px: f64) -> Image {
        let k = (px / 4.0).max(1.0);
        let i = self.cut(r(0.0, 0.0, self.w, self.h), self.w / k, self.h / k);
        let q = (px / k * 0.6).round() as usize;
        if q == 0 { return i; }
        let (px, w, h) = i.pixels();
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
        unsafe { cairo_surface_mark_dirty(i.s) };
        i
    }
    /// The colour a profile card takes from a picture: its most common one,
    /// leaving out near-black and near-white.
    pub fn main_colour(&self) -> Option<Col> {
        let i = self.cut(r(0.0, 0.0, self.w, self.h), 32.0, 32.0);
        let mut b: HashMap<u32, [u32; 4]> = HashMap::new();
        let mut all = [0u32; 4];
        for p in i.pixels().0 {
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
    /// Decodes a picture, scaled down to fit `max` pixels each way (a
    /// full-size photo would cost tens of megabytes).
    pub fn decode(data: &[u8], max: f64) -> Option<Image> {
        if data.len() > 30 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" { if let Some(i) = webp(data, max) { return Some(i); } }
        unsafe {
            let l = gdk_pixbuf_loader_new();
            let mut e: P = null_mut();
            let mut max = (max, (0i64, 0i64));
            g_signal_connect_data(l, c"size-prepared".as_ptr(), fit, (&raw mut max).cast(), null_mut(), 0);
            let ok = gdk_pixbuf_loader_write(l, data.as_ptr(), data.len(), &mut e) != 0;
            let ok = gdk_pixbuf_loader_close(l, if ok { &mut e } else { null_mut() }) != 0 && ok;
            let raw = if ok { gdk_pixbuf_loader_get_pixbuf(l) } else { null_mut() };
            if raw.is_null() { g_object_unref(l); return None; }
            let turned = gdk_pixbuf_get_option(raw, c"orientation".as_ptr());
            let turned = !turned.is_null() && matches!(CStr::from_ptr(turned).to_bytes(), b"5" | b"6" | b"7" | b"8"); // a quarter turn: shown on its side
            let full = if turned { (max.1 .1, max.1 .0) } else { max.1 };
            let p = gdk_pixbuf_apply_embedded_orientation(raw);
            g_object_unref(l);
            let (w, h) = (gdk_pixbuf_get_width(p) as usize, gdk_pixbuf_get_height(p) as usize);
            let (stride, n, px) = (gdk_pixbuf_get_rowstride(p) as usize, gdk_pixbuf_get_n_channels(p) as usize, gdk_pixbuf_read_pixels(p));
            let s = cairo_image_surface_create(0, w as c_int, h as c_int);
            let d = cairo_image_surface_get_data(s);
            if d.is_null() { cairo_surface_destroy(s); g_object_unref(p); return None; }
            let ds = cairo_image_surface_get_stride(s) as usize;
            cairo_surface_flush(s);
            for y in 0..h {
                let (src, dst) = (px.add(y * stride), d.add(y * ds) as *mut u32);
                for x in 0..w {
                    let c = src.add(x * n);
                    let a = if n == 4 { *c.add(3) as u32 } else { 255 };
                    let m = |v: u8| (v as u32 * a + 127) / 255;
                    *dst.add(x) = a << 24 | m(*c) << 16 | m(*c.add(1)) << 8 | m(*c.add(2));
                }
            }
            cairo_surface_mark_dirty(s);
            g_object_unref(p);
            Some(Image { s, w: w as f64, h: h as f64, full })
        }
    }
}

/// Called once a picture's size is known, before its pixels are unpacked:
/// shrinks it on the way in, and refuses one made to eat all the memory.
extern "C" fn fit(l: P, w: c_int, h: c_int, max: P) {
    let m = unsafe { &mut *(max as *mut (f64, (i64, i64))) };
    m.1 = (w as i64, h as i64);
    let max = m.0;
    let k = max / w.max(h) as f64;
    if w as i64 * h as i64 > 100_000_000 { unsafe { gdk_pixbuf_loader_set_size(l, 0, 0) } }
    else if k < 1.0 { unsafe { gdk_pixbuf_loader_set_size(l, ((w as f64 * k) as c_int).max(1), ((h as f64 * k) as c_int).max(1)) } }
}

/// WebP, through libwebp itself where it's installed: GDK-PixBuf only reads
/// it with an extra package. (Not animated ones.)
fn webp(data: &[u8], max: f64) -> Option<Image> {
    use super::pick::sym;
    unsafe {
        let info: extern "C" fn(*const u8, usize, *mut c_int, *mut c_int) -> c_int = std::mem::transmute(sym(c"libwebp.so.7", c"WebPGetInfo")?);
        let decode: extern "C" fn(*const u8, usize, *mut u8, usize, c_int) -> *mut u8 = std::mem::transmute(sym(c"libwebp.so.7", c"WebPDecodeBGRAInto")?);
        let (mut w, mut h) = (0, 0);
        if info(data.as_ptr(), data.len(), &mut w, &mut h) == 0 || w as i64 * h as i64 > 100_000_000 { return None; }
        let s = cairo_image_surface_create(0, w, h);
        let img = Image { s, w: w as f64, h: h as f64, full: (w as i64, h as i64) };
        let (d, stride) = (cairo_image_surface_get_data(s), cairo_image_surface_get_stride(s));
        if d.is_null() || decode(data.as_ptr(), data.len(), d, stride as usize * h as usize, stride).is_null() { return None; }
        for y in 0..h as usize { for x in 0..w as usize {
            let c = d.add(y * stride as usize + x * 4);
            let a = *c.add(3) as u32;
            for i in 0..3 { *c.add(i) = ((*c.add(i) as u32 * a + 127) / 255) as u8; }
        } }
        cairo_surface_mark_dirty(s);
        let k = max / img.w.max(img.h);
        if k >= 1.0 { return Some(img); }
        let (nw, nh) = ((img.w * k).ceil().max(1.0), (img.h * k).ceil().max(1.0));
        let t = cairo_image_surface_create(0, nw as c_int, nh as c_int);
        let c = cairo_create(t);
        cairo_scale(c, nw / img.w, nh / img.h);
        cairo_set_source_surface(c, s, 0.0, 0.0);
        cairo_pattern_set_filter(cairo_get_source(c), 1);
        cairo_paint(c);
        cairo_destroy(c);
        Some(Image { s: t, w: nw, h: nh, full: img.full })
    }
}

type Cached = (Rc<Layout>, u64);
#[derive(Hash, PartialEq, Eq)]
struct TextKey { text: String, size: u64, weight: i32, italic: bool, spacing: u64, line: u64, width: u64, wrap: bool, marks: Vec<(usize, usize, Mark)> }

enum Seg { M(f64, f64), L(f64, f64), Q(f64, f64, f64, f64, f64, f64), Z }

pub struct Gfx {
    pub surface: P,
    cr: P,
    ctx: P,
    pub w: f64,
    pub h: f64,
    pub scale: f64,
    frame: u64,
    texts: RefCell<HashMap<TextKey, Cached>>,
    icons: HashMap<&'static str, Vec<Seg>>,
    clips: RefCell<Vec<Rect>>,
}

/// Adds the app's emoji font (the Go client's OpenMoji) for this process.
pub fn load_fonts() {
    let path = crate::util::cache_dir().join("OpenMoji.ttf");
    const FONT: &[u8] = include_bytes!("../../assets/OpenMoji.ttf");
    if std::fs::metadata(&path).map_or(true, |m| m.len() != FONT.len() as u64) && crate::util::write_atomic(&path, FONT).is_err() { return; }
    const RULE: &CStr = c"<?xml version=\"1.0\"?><!DOCTYPE fontconfig SYSTEM \"fonts.dtd\"><fontconfig><match target=\"pattern\"><test name=\"family\"><string>emoji</string></test><edit name=\"family\" mode=\"prepend_first\" binding=\"strong\"><string>OpenMoji</string></edit></match></fontconfig>";
    let Ok(p) = CString::new(path.into_os_string().into_encoded_bytes()) else { return };
    unsafe {
        FcConfigAppFontAddFile(FcConfigGetCurrent(), p.as_ptr().cast());
        FcConfigParseAndLoadFromMemory(FcConfigGetCurrent(), RULE.as_ptr().cast(), 0);
    }
}

impl Gfx {
    pub fn new() -> Gfx {
        Gfx { surface: null_mut(), cr: null_mut(), ctx: null_mut(), w: 0.0, h: 0.0, scale: 1.0, frame: 0, texts: RefCell::default(), icons: ICONS.iter().map(|(n, d)| (*n, parse_path(d))).collect(), clips: RefCell::default() }
    }

    /// Starts a frame for a window of pw × ph pixels.
    pub fn begin(&mut self, pw: i32, ph: i32, scale: f64) {
        let (w, h) = (pw as f64 / scale, ph as f64 / scale);
        unsafe {
            if self.surface.is_null() || self.w != w || self.h != h || self.scale != scale {
                if !self.cr.is_null() { cairo_destroy(self.cr); cairo_surface_destroy(self.surface); }
                self.surface = cairo_image_surface_create(1, pw, ph);
                self.cr = cairo_create(self.surface);
                cairo_scale(self.cr, scale, scale);
                if self.ctx.is_null() {
                    self.ctx = pango_cairo_create_context(self.cr);
                    let o = cairo_font_options_create();
                    cairo_font_options_set_hint_metrics(o, 1); // off: text is as wide as it says at any size
                    cairo_font_options_set_hint_style(o, 1);
                    cairo_font_options_set_antialias(o, 2); // grey, as the Go client's
                    pango_cairo_context_set_font_options(self.ctx, o);
                    pango_cairo_context_set_resolution(self.ctx, 96.0);
                    pango_context_set_round_glyph_positions(self.ctx, 0);
                }
                pango_cairo_update_context(self.cr, self.ctx);
                if self.scale != scale { self.texts.borrow_mut().clear(); }
                (self.w, self.h, self.scale) = (w, h, scale);
            }
        }
        *self.clips.borrow_mut() = vec![r(0.0, 0.0, w, h)];
        self.frame += 1;
    }
    /// Ends it: text not drawn for a while is forgotten.
    pub fn end(&mut self) { let f = self.frame; if f % 16 == 0 { self.texts.borrow_mut().retain(|_, c| c.1 + 16 > f); } unsafe { cairo_surface_flush(self.surface) } }
    pub fn save_png(&self, path: &str) { if let Ok(p) = CString::new(path) { unsafe { cairo_surface_write_to_png(self.surface, p.as_ptr()) }; } }

    fn col(&self, c: Col) { let f = |s: u32| (c >> s & 255) as f64 / 255.0; unsafe { cairo_set_source_rgba(self.cr, f(24), f(16), f(8), f(0)) } }

    // ── Shapes ───────────────────────────────────────────────────────────────

    pub fn rect(&self, a: Rect, c: Col) { self.col(c); unsafe { cairo_rectangle(self.cr, a.x, a.y, a.w, a.h); cairo_fill(self.cr) } }
    fn path(&self, a: Rect, q: [f64; 4]) {
        use std::f64::consts::FRAC_PI_2 as H;
        unsafe {
            cairo_new_path(self.cr);
            cairo_arc(self.cr, a.right() - q[1], a.y + q[1], q[1], -H, 0.0);
            cairo_arc(self.cr, a.right() - q[2], a.bottom() - q[2], q[2], 0.0, H);
            cairo_arc(self.cr, a.x + q[3], a.bottom() - q[3], q[3], H, 2.0 * H);
            cairo_arc(self.cr, a.x + q[0], a.y + q[0], q[0], 2.0 * H, 3.0 * H);
            cairo_close_path(self.cr);
        }
    }
    pub fn round(&self, a: Rect, q: f64, c: Col) { self.corners(a, [q; 4], c) }
    pub fn corners(&self, a: Rect, q: [f64; 4], c: Col) { self.col(c); self.path(a, q); unsafe { cairo_fill(self.cr) } }
    /// A border just inside the rectangle, like CSS's.
    pub fn border(&self, a: Rect, q: f64, lw: f64, c: Col) { self.col(c); self.path(a.grow(-lw / 2.0), [(q - lw / 2.0).max(0.0); 4]); unsafe { cairo_set_line_width(self.cr, lw); cairo_stroke(self.cr) } }
    pub fn dashed(&self, a: Rect, q: f64, lw: f64, c: Col) { unsafe { cairo_set_dash(self.cr, [6.0, 4.0].as_ptr(), 2, 0.0) }; self.border(a, q, lw, c); unsafe { cairo_set_dash(self.cr, null(), 0, 0.0) } }
    pub fn circle(&self, x: f64, y: f64, q: f64, c: Col) { self.round(r(x - q, y - q, 2.0 * q, 2.0 * q), q, c) }
    pub fn lines(&self, pts: &[(f64, f64)], lw: f64, c: Col) {
        self.col(c);
        unsafe { for (i, p) in pts.iter().enumerate() { if i == 0 { cairo_move_to(self.cr, p.0, p.1) } else { cairo_line_to(self.cr, p.0, p.1) } } cairo_set_line_width(self.cr, lw); cairo_stroke(self.cr) }
    }
    /// The hook joining a reply to the message it answers.
    pub fn hook(&self, x: f64, y: f64, w: f64, h: f64, c: Col) {
        self.col(c);
        unsafe { cairo_move_to(self.cr, x, y + h); cairo_line_to(self.cr, x, y + 5.0); cairo_arc(self.cr, x + 5.0, y + 5.0, 5.0, std::f64::consts::PI, 1.5 * std::f64::consts::PI); cairo_line_to(self.cr, x + w, y); cairo_set_line_width(self.cr, 2.0); cairo_stroke(self.cr) }
    }
    /// The "away" moon: a disc with a bite out of it.
    pub fn moon(&self, x: f64, y: f64, q: f64, c: Col, back: Col) { self.circle(x, y, q, c); self.push(r(x - q, y - q, 2.0 * q, 2.0 * q)); self.circle(x - q * 0.45, y - q * 0.45, q * 0.78, back); self.pop(); }

    /// Draws only inside `a` (and whatever already applied) until pop().
    pub fn push(&self, a: Rect) {
        let a = self.clip().meet(&a);
        self.clips.borrow_mut().push(a);
        unsafe { cairo_save(self.cr); cairo_rectangle(self.cr, a.x, a.y, a.w, a.h); cairo_clip(self.cr) }
    }
    /// Clips to a rounded shape (or one rounded only at the top).
    pub fn push_round(&self, a: Rect, q: f64) { self.push(a); self.path(a, [q; 4]); unsafe { cairo_clip(self.cr) } }
    pub fn push_top(&self, a: Rect, q: f64) { self.push(a); self.path(a, [q, q, 0.0, 0.0]); unsafe { cairo_clip(self.cr) } }
    /// Fills with one colour turning into another, down or across.
    pub fn shade(&self, a: Rect, q: f64, from: Col, to: Col, down: bool) { self.shades(a, q, &[from, to], down) }
    pub fn shades(&self, a: Rect, q: f64, cols: &[Col], down: bool) {
        unsafe {
            let p = if down { cairo_pattern_create_linear(a.x, a.y, a.x, a.bottom()) } else { cairo_pattern_create_linear(a.x, a.y, a.right(), a.y) };
            for (i, c) in cols.iter().enumerate() { let f = |s: u32| (c >> s & 255) as f64 / 255.0; cairo_pattern_add_color_stop_rgba(p, i as f64 / (cols.len() - 1) as f64, f(24), f(16), f(8), f(0)); }
            cairo_set_source(self.cr, p);
            self.path(a, [q; 4]);
            cairo_fill(self.cr);
            cairo_pattern_destroy(p);
        }
    }
    pub fn pop(&self) { self.clips.borrow_mut().pop(); unsafe { cairo_restore(self.cr) } }
    pub fn clip(&self) -> Rect { *self.clips.borrow().last().unwrap() }

    // ── Pictures and icons ───────────────────────────────────────────────────

    /// A picture filling `a` (cropped to its shape), corners rounded.
    pub fn image(&self, i: &Image, a: Rect, q: f64, alpha: f64) {
        let k = (a.w / i.w).max(a.h / i.h);
        unsafe {
            cairo_save(self.cr);
            self.path(a, [q; 4]);
            cairo_clip(self.cr);
            cairo_translate(self.cr, a.x + (a.w - i.w * k) / 2.0, a.y + (a.h - i.h * k) / 2.0);
            cairo_scale(self.cr, k, k);
            cairo_set_source_surface(self.cr, i.s, 0.0, 0.0);
            cairo_pattern_set_filter(cairo_get_source(self.cr), if k * self.scale < 0.6 { 1 } else { 3 });
            cairo_pattern_set_extend(cairo_get_source(self.cr), 3); // no soft edge
            cairo_paint_with_alpha(self.cr, alpha);
            cairo_restore(self.cr);
        }
    }

    pub fn icon(&self, name: &str, x: f64, y: f64, size: f64, c: Col) {
        let Some(segs) = self.icons.get(name) else { return };
        self.col(c);
        unsafe {
            cairo_save(self.cr);
            cairo_translate(self.cr, x, y + size);
            cairo_scale(self.cr, size / 960.0, size / 960.0);
            cairo_new_path(self.cr);
            for s in segs {
                match *s {
                    Seg::M(x, y) => cairo_move_to(self.cr, x, y),
                    Seg::L(x, y) => cairo_line_to(self.cr, x, y),
                    Seg::Q(a, b, d, e, x, y) => cairo_curve_to(self.cr, a, b, d, e, x, y),
                    Seg::Z => cairo_close_path(self.cr),
                }
            }
            cairo_fill(self.cr);
            cairo_restore(self.cr);
        }
    }

    // ── Text ─────────────────────────────────────────────────────────────────

    /// Text set and measured. Kept between frames, so drawing the same text
    /// again costs next to nothing.
    pub fn layout(&self, text: &str, s: Style, marks: &[(std::ops::Range<usize>, Mark)]) -> Rc<Layout> {
        let key = TextKey { text: text.into(), size: s.size.to_bits(), weight: s.weight, italic: s.italic, spacing: s.spacing.to_bits(), line: s.line.to_bits(), width: s.width.to_bits(), wrap: s.wrap, marks: marks.iter().map(|(r, m)| (r.start, r.end, m.clone())).collect() };
        if let Some(c) = self.texts.borrow_mut().get_mut(&key) { c.1 = self.frame; return c.0.clone(); }
        let l = unsafe {
            let l = pango_layout_new(self.ctx);
            pango_layout_set_text(l, text.as_ptr().cast(), text.len() as c_int);
            let d = pango_font_description_from_string(c"system-ui, sans-serif".as_ptr());
            pango_font_description_set_absolute_size(d, s.size * SCALE);
            pango_font_description_set_weight(d, s.weight);
            if s.italic { pango_font_description_set_style(d, 2); }
            pango_layout_set_font_description(l, d);
            pango_font_description_free(d);
            if s.width > 0.0 { pango_layout_set_width(l, (s.width * SCALE) as c_int); }
            if s.wrap { pango_layout_set_wrap(l, 2); } else if s.width > 0.0 { pango_layout_set_ellipsize(l, 3); }
            if !s.wrap { pango_layout_set_single_paragraph_mode(l, 1); }
            let a = pango_attr_list_new();
            if s.spacing != 0.0 { pango_attr_list_insert(a, pango_attr_letter_spacing_new((s.spacing * SCALE) as c_int)); }
            if s.line > 0.0 { pango_attr_list_insert(a, pango_attr_line_height_new_absolute((s.line * SCALE) as c_int)); }
            for (r, m) in marks {
                let c16 = |c: Col, s: u32| (c >> s & 255) as u16 * 257;
                let x = match *m {
                    Mark::Color(c) => pango_attr_foreground_new(c16(c, 24), c16(c, 16), c16(c, 8)),
                    Mark::Back(c) => pango_attr_background_new(c16(c, 24), c16(c, 16), c16(c, 8)),
                    Mark::Bold => pango_attr_weight_new(600),
                    Mark::Wrong => pango_attr_underline_new(4),
                    Mark::Line(c) => pango_attr_underline_color_new(c16(c, 24), c16(c, 16), c16(c, 8)),
                    Mark::Underline => pango_attr_underline_new(1),
                    Mark::Size(z) => pango_attr_size_new_absolute((z as f64 / 100.0 * SCALE) as c_int),
                    Mark::Rise(z) => pango_attr_rise_new((z as f64 / 100.0 * SCALE) as c_int),
                    Mark::Apart(z) => pango_attr_letter_spacing_new((z as f64 / 100.0 * SCALE) as c_int),
                    Mark::Upright => pango_attr_style_new(0),
                    Mark::Gap(z) => { let z = (z as f64 / 100.0 * SCALE) as c_int; let a = PRect { x: 0, y: -z * 3 / 4, w: z, h: z }; pango_attr_shape_new(&a, &a) }
                };
                ((*x).start, (*x).end) = (r.start as c_uint, r.end as c_uint);
                pango_attr_list_insert(a, x);
            }
            pango_layout_set_attributes(l, a);
            pango_attr_list_unref(a);
            let mut e = PRect::default();
            pango_layout_get_extents(l, null_mut(), &mut e);
            Rc::new(Layout { l, w: e.w as f64 / SCALE, h: e.h as f64 / SCALE, base: pango_layout_get_baseline(l) as f64 / SCALE })
        };
        self.texts.borrow_mut().insert(key, (l.clone(), self.frame));
        l
    }
    pub fn draw(&self, l: &Layout, x: f64, y: f64, c: Col) { self.col(c); unsafe { cairo_move_to(self.cr, x, y); pango_cairo_show_layout(self.cr, l.l) } }
    /// Text at (x, y), its top left; gives its width.
    pub fn text(&self, t: &str, x: f64, y: f64, s: Style, c: Col) -> f64 { let l = self.layout(t, s, &[]); self.draw(&l, x, y, c); l.w }
    /// Text centred up and down on `cy`.
    pub fn textc(&self, t: &str, x: f64, cy: f64, s: Style, c: Col) -> f64 { let l = self.layout(t, s, &[]); self.draw(&l, x, cy - l.h / 2.0, c); l.w }
    /// Text centred in `a`.
    pub fn centre(&self, t: &str, a: Rect, s: Style, c: Col) { let l = self.layout(t, s, &[]); self.draw(&l, a.x + (a.w - l.w) / 2.0, a.y + (a.h - l.h) / 2.0, c); }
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
