//! The colours, which Settings › Appearance (or a server's own theme) can
//! change. Every shade is worked out from one theme colour and an accent, by
//! the Go client's rules (themeVars in its index.html).

use super::gfx::*;
use crate::json::Json;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

pub const WHITE: Col = c(0xffffff);
pub type Palette = [Col; 10];
const fn c(x: u32) -> Col { x << 8 | 0xff }
pub const DEFAULT: Palette = [c(0x0e1117), c(0x1a1d27), c(0x20232f), c(0x2a2d3e), c(0x2e3248), c(0x7289da), c(0x4e5d94), c(0xdcddde), c(0x72767d), c(0xffffff)];
static NOW: [AtomicU32; 10] = [const { AtomicU32::new(0) }; 10];

macro_rules! colours { ($($n:ident $i:expr),*) => { $(pub fn $n() -> Col { NOW[$i].load(Relaxed) })* } }
colours!(bg0 0, bg1 1, bg2 2, bg3 3, line 4, accent 5, accent_dim 6, ink 7, muted 8, strong 9);

pub fn wear(p: &Palette) { for (n, v) in NOW.iter().zip(p) { n.store(*v, Relaxed); } }

fn hsl(x: Col) -> (f64, f64, f64) {
    let [r, g, b] = [24, 16, 8].map(|s| (x >> s & 255) as f64 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let l = (mx + mn) / 2.0;
    if mx == mn { return (0.0, 0.0, l); }
    let d = mx - mn;
    let h = if mx == r { (g - b) / d + if g < b { 6.0 } else { 0.0 } } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h * 60.0, if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) }, l)
}
fn from_hsl(h: f64, s: f64, l: f64) -> Col {
    let l = l.clamp(0.0, 1.0);
    let a = s * l.min(1.0 - l);
    let f = |k: f64| { let x = (k + h / 30.0) % 12.0; (255.0 * (l - a * (x - 3.0).min(9.0 - x).clamp(-1.0, 1.0))).round() as u32 };
    rgb(f(0.0) << 16 | f(8.0) << 8 | f(4.0))
}
/// For the colour picker: hue 0–360, the rest 0–1.
pub fn hsv(x: Col) -> (f64, f64, f64) { let (h, s, l) = hsl(x); let v = l + s * l.min(1.0 - l); (h, if v == 0.0 { 0.0 } else { 2.0 * (1.0 - l / v) }, v) }
pub fn from_hsv(h: f64, s: f64, v: f64) -> Col { let l = v * (1.0 - s / 2.0); from_hsl(h % 360.0, if l <= 0.0 || l >= 1.0 { 0.0 } else { (v - l) / l.min(1.0 - l) }, l) }

/// `k` of one colour with the rest of another.
/// Whether the window's light, with dark words.
pub fn light() -> bool { hsl(bg1()).2 > 0.5 }
pub fn mix(a: Col, b: Col, k: f64) -> Col { let f = |s: u32| (((a >> s & 255) as f64 * k + (b >> s & 255) as f64 * (1.0 - k)).round() as u32) << s; f(24) | f(16) | f(8) | 0xff }

/// "#rrggbb" ↔ colour.
pub fn parse(s: &str) -> Option<Col> { let h = s.strip_prefix('#')?; if h.len() != 6 { return None; } u32::from_str_radix(h, 16).ok().map(rgb) }
pub fn hex(c: Col) -> String { format!("#{:06x}", c >> 8) }

pub fn palette(base: Option<Col>, accent: Option<Col>) -> Palette {
    let mut p = DEFAULT;
    if let Some(b) = base {
        let (h, s, l) = hsl(b);
        p[1] = b;
        if l <= 0.55 { for (i, d) in [(0, (l - 0.055).max(0.02)), (2, l + 0.022), (3, l + 0.07), (4, l + 0.09)] { p[i] = from_hsl(h, s, d); } }
        else {
            for (i, d) in [(0, (l + 0.035).min(0.99)), (2, l - 0.03), (3, l - 0.075), (4, l - 0.12)] { p[i] = from_hsl(h, s, d); }
            (p[7], p[8], p[9]) = (c(0x2e3338), c(0x5c6370), c(0x060607));
        }
    }
    if let Some(a) = accent { let (h, s, l) = hsl(a); (p[5], p[6]) = (a, from_hsl(h, s, l * 0.68)); }
    p
}
/// An appearance as the Go client saves it: {base, accent, image, blur, dim}.
pub fn palette_of(a: &Json) -> Palette { palette(parse(a.get("base").str()), parse(a.get("accent").str())) }

#[cfg(test)]
#[test]
fn colours() {
    // Worked out by the Go client's own page for these two.
    for x in [0x152238u32, 0x7289da, 0xf2f3f5, 0x2b1a17, 0xff0000, 0x00ff00] { let (h, s, v) = hsv(rgb(x)); assert_eq!(hex(from_hsv(h, s, v)), format!("#{x:06x}")); }
    assert_eq!(palette(None, None), DEFAULT);
    assert!(palette(parse("#f2f3f5"), None)[7] == c(0x2e3338), "light themes have dark words");
}
