//! The connection: the shield and dot beside your name, and the panel they
//! open (how quickly the server answers, and what protects what's sent).

use super::theme::line;
use super::*;
use crate::net::tls::Security;

/// How many pings are remembered, for the graph and the averages.
const KEPT: usize = 30;
const FINE: Col = rgb(0x9ccc65);
const PAD: f64 = 14.0;
const W: f64 = 240.0;

#[derive(Default)]
pub struct Conn { pings: std::collections::VecDeque<Option<f64>>, sec: Security, /** The panel's open, and the engine's been told. */ watched: bool, /** Where the panel goes: its bottom left corner. */ at: (f64, f64) }

/// A ping's colour and word.
fn quality(ms: Option<f64>) -> (Col, &'static str) {
    match ms { None => (RED, "No response"), Some(m) if m < 60.0 => (GREEN, "Excellent"), Some(m) if m < 120.0 => (FINE, "Good"), Some(m) if m < 250.0 => (YELLOW, "Fair"), _ => (RED, "Poor") }
}

impl Conn {
    pub fn reset(&mut self) { self.pings.clear(); self.sec = Security::default(); }
    pub fn secure(&mut self, s: Security) { self.pings.clear(); self.sec = s; }
    pub fn ping(&mut self, ms: Option<f64>) { if self.pings.len() == KEPT { self.pings.pop_front(); } self.pings.push_back(ms); }
    /// Average, how much it varies from one to the next (ms), and how many in a hundred were lost.
    fn sums(&self) -> (Option<f64>, Option<f64>, f64) {
        let ok: Vec<f64> = self.pings.iter().flatten().copied().collect();
        let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        let steps: Vec<f64> = ok.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
        (mean(&ok), mean(&steps), if self.pings.is_empty() { 0.0 } else { 100.0 * (self.pings.len() - ok.len()) as f64 / self.pings.len() as f64 })
    }
    fn words(&self) -> String {
        let s = &self.sec;
        if s.tls.is_empty() { return "This server uses plain HTTP. Messages, files and calls are still end-to-end encrypted, but anyone along the way can see the rest, and could use your session. Fine on your own network; put it behind HTTPS before using it over the internet.".into(); }
        let days = (s.expires - util::now()).div_euclid(86400);
        let who = if s.issuer.is_empty() { "the server’s own certificate, the same one as when you first connected".to_string() } else { format!("certificate from {}", s.issuer) };
        let till = if s.expires == 0 || s.issuer.is_empty() { String::new() } else { format!(" (renews in {days} day{})", if days == 1 { "" } else { "s" }) };
        format!("Encrypted with {}{}, {who}{till}.", s.tls, if s.quantum { ", quantum-safe" } else { "" })
    }
}

/// "0.4", "12": finer when it's tiny, as on your own network.
fn ms(v: f64) -> String { if v < 9.95 { format!("{v:.1}") } else { format!("{v:.0}") } }

impl App {
    /// The shield and the dot.
    pub fn conn_button(&mut self, dock: Rect) {
        let b = r(dock.right() - 46.0, dock.y + 16.0, 41.0, 25.0);
        self.x.conn.at = (dock.x.max(6.0), dock.y - 8.0);
        let safe = !self.x.conn.sec.tls.is_empty();
        let hot = self.hot(b);
        if hot { self.g.round(b, 4.0, bg3()); }
        self.g.icon(if safe { "verified_user" } else { "gpp_maybe" }, b.x + 4.0, b.mid().1 - 7.5, 15.0, if safe { GREEN } else { YELLOW });
        let last = self.x.conn.pings.back().copied();
        let c = if self.offline { RED } else { match last { None => GREEN, Some(m) => quality(m).0 } };
        self.g.circle(b.right() - 8.0, b.mid().1, 4.0, c);
        let how = if safe { "secure (HTTPS)" } else { "not encrypted (HTTP)" };
        let t = if self.offline { "Disconnected".into() } else { match last { Some(Some(v)) => format!("Connected · {} ms ({}) · {how}", ms(v), quality(Some(v)).1.to_lowercase()), _ => format!("Connected · {how}") } };
        self.hit_tip(b, Act::Do("conn", String::new()), Cursor::Hand, t);
    }
    pub fn conn_open(&mut self) { let at = self.x.conn.at; self.show_menu(vec![super::menu::conn()], at); }
    /// Pings come more often while the panel's open.
    pub fn conn_watch(&mut self) {
        let on = self.menu.as_ref().is_some_and(|m| m.conn());
        if on != self.x.conn.watched { self.x.conn.watched = on; self.send(Cmd::Watch(on)); }
    }

    fn conn_text(&self) -> std::rc::Rc<gfx::Layout> { self.g.layout(&self.x.conn.words(), st(11.52, 400).wrap(W - 32.0, 16.0), &[]) }
    fn conn_addr(&self) -> std::rc::Rc<gfx::Layout> { self.g.layout(&self.domain, st(11.2, 400).wrap(W, 15.0), &[]) }
    /// How big the panel is.
    pub fn conn_size(&self) -> (f64, f64) { (W + 2.0 * PAD, 198.0 + self.conn_text().h + self.conn_addr().h) }
    pub fn conn_panel(&mut self, b: Rect) {
        let (x, w) = (b.x + PAD, W);
        let mut y = b.y + 12.0;
        let on = !self.offline;
        let (last, (avg, jitter, lost)) = (self.x.conn.pings.back().copied().flatten().filter(|_| on), self.x.conn.sums());
        self.g.textc("CONNECTION", x, y + 9.0, st(10.88, 800).spacing(0.4), muted());
        let (c, t) = if on { (GREEN, "Connected") } else { (RED, "Disconnected") };
        let l = self.g.layout(t, st(11.52, 700), &[]);
        let p = r(x + w - l.w - 28.0, y, l.w + 28.0, 18.0);
        self.g.round(p, 9.0, bg3());
        self.g.circle(p.x + 11.0, p.mid().1, 3.5, c);
        self.g.draw(&l, p.x + 20.0, p.mid().1 - l.h / 2.0, c);
        y += 26.0;
        // The last one, large.
        let big = self.g.layout(&last.map_or("—".into(), ms), st(25.6, 800), &[]);
        self.g.draw(&big, x, y, strong());
        let mut tx = x + big.w + 3.0;
        let base = y + big.base;
        if last.is_some() { let l = self.g.layout("ms", st(12.8, 700), &[]); self.g.draw(&l, tx, base - l.base, muted()); tx += l.w + 8.0; }
        let (c, t) = if !on { (RED, "Disconnected") } else if self.x.conn.pings.is_empty() { (muted(), "Measuring…") } else { quality(last) };
        let l = self.g.layout(t, st(12.8, 700), &[]);
        self.g.draw(&l, tx, base - l.base, c);
        y += 38.0;
        // The recent ones, newest on the right; a lost one's red all the way up.
        const H: f64 = 44.0;
        let (each, top) = (w / KEPT as f64, self.x.conn.pings.iter().flatten().fold(0.0f64, |a, v| a.max(*v)).max(self.scale_top()) * 1.15);
        let n = self.x.conn.pings.len();
        for (i, v) in self.x.conn.pings.iter().enumerate() {
            let bx = x + (KEPT - n + i) as f64 * each + 1.0;
            match v {
                None => self.g.round(r(bx, y, each - 2.0, H), 1.5, fade(RED, 0.35)),
                Some(m) => { let h = (H * m / top).max(2.0); self.g.round(r(bx, y + H - h, each - 2.0, h), 1.5, quality(Some(*m)).0); }
            }
        }
        y += H + 5.0;
        let say = |v: Option<f64>| v.map_or("—".into(), |v| format!("{} ms", ms(v)));
        let parts = [("avg ", say(avg)), ("jitter ", say(jitter)), ("lost ", format!("{lost:.0}%"))];
        for (i, (k, v)) in parts.iter().enumerate() {
            let t = format!("{k}{v}");
            let l = self.g.layout(&t, st(11.52, 400), &[(k.len()..t.len(), Mark::Bold), (k.len()..t.len(), Mark::Color(ink()))]);
            self.g.draw(&l, x + (w - l.w) * i as f64 / 2.0, y, muted());
        }
        y += 24.0;
        self.g.rect(r(x, y, w, 1.0), line());
        y += 10.0;
        let safe = !self.x.conn.sec.tls.is_empty();
        self.g.icon(if safe { "verified_user" } else { "gpp_maybe" }, x, y, 22.0, if safe { GREEN } else { YELLOW });
        self.g.text(if safe { "Secure connection (HTTPS)" } else { "Not encrypted (HTTP)" }, x + 32.0, y, st(13.12, 700), strong());
        let t = self.conn_text();
        self.g.draw(&t, x + 32.0, y + 18.0, muted());
        y += 18.0 + t.h + 8.0;
        self.g.draw(&self.conn_addr(), x, y, muted());
    }
    /// What fills the graph: 150 ms, or less where everything's far quicker
    /// than that (or the bars would all be specks).
    fn scale_top(&self) -> f64 { if self.x.conn.pings.iter().flatten().all(|v| *v < 25.0) { 30.0 } else { 150.0 } }
}

#[cfg(test)]
#[test]
fn averages() {
    let mut c = Conn::default();
    assert_eq!(c.sums(), (None, None, 0.0));
    for v in [Some(10.0), Some(20.0), None, Some(15.0)] { c.ping(v); }
    assert_eq!(c.sums(), (Some(15.0), Some(7.5), 25.0));
    for _ in 0..40 { c.ping(Some(1.0)); }
    assert_eq!((c.pings.len(), c.sums()), (KEPT, (Some(1.0), Some(0.0), 0.0)));
}
