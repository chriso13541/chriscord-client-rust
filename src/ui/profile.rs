//! Profile cards, and the picture cropper in Settings › Profile.

use super::*;

/// What's known of someone's profile.
#[derive(Default)]
pub struct Profile { pub nick: String, pub global: String, pub bio: String, pub tint: Option<Col>, pub since: String, pub banner: Option<Image>, pub asked: bool, pub imported: Json }

/// A card to draw.
pub struct Card<'a> { pub user: String, pub shown: String, pub bio: String, pub tint: Option<Col>, pub since: String, pub banner: Option<&'a Image>, pub own: bool, pub buttons: bool, pub status: &'static str, pub line: String, pub imported: Json }

/// A picture being cropped to a window: drag it, zoom it.
pub struct Crop { pub banner: bool, pub img: Image, raw: Vec<u8>, pub still: bool, photo: bool, pub zoom: f64, at: (f64, f64), grab: Option<((f64, f64), (f64, f64))> }

/// GIF, animated PNG or animated WebP: cropping would freeze it.
fn moves(d: &[u8]) -> bool { d.starts_with(b"GIF8") || (d.starts_with(b"\x89PNG") && d[..d.len().min(4096)].windows(4).any(|w| w == b"acTL")) || (d.len() > 30 && &d[..4] == b"RIFF" && &d[12..16] == b"VP8X" && d[20] & 2 != 0) }
pub const PICTURE_MOST: usize = 8 << 20;

impl Crop {
    pub fn new(banner: bool, raw: Vec<u8>) -> Option<Crop> {
        let img = Image::decode(&raw, 2048.0)?;
        Some(Crop { banner, still: !moves(&raw), photo: raw.starts_with(&[0xff, 0xd8]) || raw.starts_with(b"BM"), img, raw, zoom: 1.0, at: (0.0, 0.0), grab: None })
    }
    pub fn size(&self) -> (f64, f64) { if self.banner { (340.0, 120.0) } else { (256.0, 256.0) } }
    fn scale(&self) -> f64 { let (w, h) = self.size(); (w / self.img.w).max(h / self.img.h) * self.zoom }
    /// `at` is how far the picture's middle is from the window's, in the
    /// picture's own pixels; it can't leave a gap at an edge.
    fn hold(&mut self) {
        let ((w, h), k) = (self.size(), self.scale());
        let (mx, my) = ((self.img.w - w / k).max(0.0) / 2.0, (self.img.h - h / k).max(0.0) / 2.0);
        self.at = (self.at.0.clamp(-mx, mx), self.at.1.clamp(-my, my));
    }
    pub fn drag(&mut self, p: (f64, f64), start: bool) {
        if start || self.grab.is_none() { self.grab = Some((p, self.at)); return; }
        let ((gx, gy), (ax, ay)) = self.grab.unwrap();
        let k = self.scale();
        self.at = (ax - (p.0 - gx) / k, ay - (p.1 - gy) / k);
        self.hold();
    }
    pub fn set_zoom(&mut self, z: f64) { self.zoom = z.clamp(1.0, 3.0); self.hold(); }
    /// What's in the window, as a part of the picture.
    fn part(&self) -> Rect { let ((w, h), k) = (self.size(), self.scale()); let (w, h) = (w / k, h / k); r((self.img.w - w) / 2.0 + self.at.0, (self.img.h - h) / 2.0 + self.at.1, w, h) }
    /// The finished picture, ready to save.
    pub fn done(&self) -> Result<Vec<u8>, String> {
        if !self.still { return if self.raw.len() > PICTURE_MOST { Err("That animated picture is too large (8 MB at most)".into()) } else { Ok(self.raw.clone()) }; }
        let p = self.part();
        let w = p.w.min(if self.banner { 1020.0 } else { 1024.0 });
        let i = self.img.cut(p, w, w * p.h / p.w);
        let d = if self.photo { i.jpeg(92) } else { i.png() };
        // A big PNG of a photo is better as a JPEG than refused.
        let d = if d.is_empty() || d.len() > PICTURE_MOST { i.jpeg(88) } else { d };
        if d.is_empty() { Err("That picture couldn't be saved".into()) } else { Ok(d) }
    }
    pub fn paint(&self, g: &Gfx, b: Rect) {
        let ((_, _), k) = (self.size(), self.scale());
        let p = self.part();
        let q = if self.banner { 8.0 } else { b.w / 2.0 };
        g.round(b, q, bg0());
        g.push_round(b, q);
        g.image(&self.img, r(b.x - p.x * k, b.y - p.y * k, self.img.w * k, self.img.h * k), 0.0, 1.0);
        g.pop();
    }
}

impl App {
    /// Asks the server about someone, once.
    pub fn profile(&mut self, u: &str) -> &mut Profile {
        if !self.profiles.contains_key(u) { self.profiles.insert(u.into(), Profile::default()); }
        if !self.profiles[u].asked && self.screen == Screen::Chat { self.profiles.get_mut(u).unwrap().asked = true; self.api("profile", u, "GET", format!("/api/profile/{}", crate::util::pct(u)), None); }
        self.profiles.get_mut(u).unwrap()
    }
    pub fn got_profile(&mut self, u: &str, j: &Json) {
        if j.b("has_banner") { self.send(Cmd::Blob { what: "banner", note: u.into(), path: format!("/api/banner/{}", crate::util::pct(u)) }); }
        let p = self.profiles.entry(u.into()).or_default();
        (p.nick, p.global, p.bio, p.since, p.tint, p.imported, p.asked) = (j.s("nickname"), j.s("global_nickname"), j.s("bio"), j.s("member_since"), parse(&j.s("tint").to_lowercase()), j.get("imported").clone(), true);
        if !j.b("has_banner") { p.banner = None; }
    }

    /// Someone's card beside where they were clicked.
    pub fn paint_profile(&mut self, u: &str, at: (f64, f64), a: Rect) {
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        self.profile(u);
        let p = self.profiles.remove(u).unwrap();
        let who = self.people.list.iter().find(|x| x.user == u).cloned().unwrap_or_default();
        let own = u == self.me;
        let status = if own { if self.offline { "offline" } else { self.status } } else if !who.online { "offline" } else if who.idle { "idle" } else { "online" };
        let c = Card { user: u.into(), shown: self.display(u), bio: p.bio.clone(), tint: p.tint, since: p.since.clone(), banner: p.banner.as_ref(), own, buttons: own, status, line: if who.online { who.line } else { String::new() }, imported: p.imported.clone() };
        let h = self.paint_card(&c, 0.0, 0.0, false);
        let x = if at.0 + 312.0 < a.right() { at.0 + 12.0 } else { (at.0 - 312.0).max(8.0) };
        let b = r(x.floor(), (at.1 - 40.0).min(a.bottom() - h - 8.0).max(a.y + 8.0).floor(), 300.0, h);
        self.shadow(b, 10.0);
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.paint_card(&c, b.x, b.y, true);
        self.profiles.insert(u.into(), p);
    }

    /// Draws a 300-pixel card; with `on` false, only says how tall it is.
    pub fn paint_card(&mut self, c: &Card, x: f64, y: f64, on: bool) -> f64 {
        if on { let h = self.paint_card(c, 0.0, 0.0, false); let b = r(x, y, 300.0, h); match c.tint { Some(t) => { self.g.round(b, 10.0, bg2()); self.g.shade(b, 10.0, mix(t, bg2(), 0.46), mix(t, bg1(), 0.22), true); self.g.border(b, 10.0, 1.0, mix(t, line(), 0.55)); } None => { self.g.round(b, 10.0, bg2()); self.g.border(b, 10.0, 1.0, line()); } } }
        let bar = r(x + 1.0, y + 1.0, 298.0, 106.0);
        let inner = if c.tint.is_some() { 0x00000038 } else { bg1() };
        let ring = match c.tint { Some(t) => mix(t, bg2(), 0.37), None => bg2() };
        if on {
            self.g.push_top(bar, 9.0);
            let pic = match self.pics.get(&c.user) { Some(Pic::Got(i)) => i.main_colour(), _ => None };
            match c.banner { Some(i) => self.g.image(i, bar, 0.0, 1.0), None => self.g.rect(bar, c.tint.or(pic).unwrap_or(avatar_colour(&c.user))) }
            self.g.pop();
            let (cx, cy) = (x + 60.0, y + 107.0);
            self.g.circle(cx, cy, 46.0, ring);
            self.avatar(&c.user.clone(), cx - 40.0, cy - 40.0, 80.0, 30.4, 1.0);
            self.g.circle(cx + 33.0, cy + 33.0, 12.0, ring);
            self.presence(c.status, cx + 33.0, cy + 33.0, 7.0, ring);
        }
        let (bx, w) = (x + 17.0, 266.0);
        let mut cy = y + 162.0;
        let mut put = |s: &App, t: &str, st_: Style, col: Col, gap: f64| { let l = s.g.layout(t, st_.wrap(w, st_.size * 1.4), &[]); if on { s.g.draw(&l, bx, cy + gap, col); } cy += l.h + gap; };
        put(self, &c.shown, st(20.0, 800), strong(), 0.0);
        if c.shown != c.user { put(self, &c.user, st(13.6, 400), ink(), 1.0); }
        if let Some(t) = crate::util::parse_time(&c.since) { let l = crate::util::local(t); put(self, &format!("Member since {} {}, {}", ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][l.mon.min(11)], l.d, l.y), st(12.0, 400), muted(), 2.0); }
        if !c.line.is_empty() { put(self, &c.line, st(13.6, 400), ink(), 8.0); }
        // About them.
        let im = &c.imported;
        let (head, bio, dim) = if !im.is_null() { (format!("Imported from {}", if im.s("source") == "discord" { "Discord".into() } else { im.s("source") }), format!("{} — their messages were brought over, but nobody here has claimed them yet.", im.s("name")), false) }
            else if c.bio.is_empty() { ("About Me".into(), if c.own { "You haven't written a bio yet.".into() } else { "No bio yet.".to_string() }, true) } else { ("About Me".into(), c.bio.clone(), false) };
        let s = st(13.6, 400).wrap(w - 24.0, 19.0);
        let l = self.g.layout(&bio, if dim { s.italic() } else { s }, &[]);
        let sec = r(bx, cy + 12.0, w, l.h.min(230.0) + 40.0);
        if on {
            self.g.round(sec, 8.0, inner);
            self.g.textc(&head.to_uppercase(), sec.x + 12.0, sec.y + 17.0, st(11.2, 800).spacing(0.34), muted());
            self.g.push(r(sec.x, sec.y + 28.0, sec.w, sec.h - 34.0));
            self.g.draw(&l, sec.x + 12.0, sec.y + 29.0, if dim { muted() } else { ink() });
            self.g.pop();
        }
        cy = sec.bottom();
        if !im.is_null() && !c.own {
            if im.b("requested") { if on { self.g.textc("You've asked — the owner will confirm it's you.", bx, cy + 18.0, st(12.5, 400).max(w), muted()); } cy += 28.0; }
            else { if on { self.wide("This is me", "verified_user", r(bx, cy + 12.0, w, 34.0), inner, Act::Do("claim", c.user.clone())); } cy += 46.0; }
        }
        if c.buttons {
            if on { self.wide("Edit Profile", "settings", r(bx, cy + 12.0, w, 34.0), inner, Act::Settings("profile")); if self.can(super::menu::perm::NICK) { self.wide("Server Nickname", "edit", r(bx, cy + 52.0, w, 34.0), inner, Act::Do("nick", c.user.clone())); } }
            cy += if self.can(super::menu::perm::NICK) { 86.0 } else { 46.0 };
        }
        cy - y + 17.0
    }

    fn wide(&mut self, t: &str, icon: &str, b: Rect, bg: Col, act: Act) {
        self.g.round(b, 6.0, if self.hot(b) { bg3() } else { bg });
        self.g.border(b, 6.0, 1.0, line());
        let l = self.g.layout(t, st(13.6, 600), &[]);
        let x = b.mid().0 - (l.w + 22.0) / 2.0;
        self.g.icon(icon, x, b.mid().1 - 8.0, 16.0, ink());
        self.g.draw(&l, x + 22.0, b.mid().1 - l.h / 2.0, ink());
        self.hit(b, act, Cursor::Hand, "");
    }
}

#[cfg(test)]
#[test]
fn cropping() {
    // A 400×200 picture, left half red, right half blue.
    let mk = |w: usize, h: usize| { let b = Image::blank(w as f64, h as f64); for (i, p) in b.pixels().0.iter_mut().enumerate() { *p = if i % w < w / 2 { 0xffff0000 } else { 0xff0000ff }; } b.touch(); b };
    let raw = mk(400, 200).png();
    let mut c = Crop::new(false, raw.clone()).unwrap();
    c.drag((0.0, 0.0), true);
    c.drag((-5000.0, 0.0), false); // as far left as it goes: all blue
    let d = Image::decode(&c.done().unwrap(), 4096.0).unwrap();
    assert_eq!((d.w, d.h), (200.0, 200.0));
    assert!(d.pixels().0.iter().all(|p| *p == 0xff0000ff));
    let b = Crop::new(true, raw).unwrap();
    let d = Image::decode(&b.done().unwrap(), 4096.0).unwrap();
    assert!((d.w / d.h - 340.0 / 120.0).abs() < 0.03 && d.main_colour().is_some());
    assert!(moves(b"GIF89a") && !moves(b"\xff\xd8\xff"));
}
