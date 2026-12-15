//! Profile cards, and the picture cropper in Settings › Profile.

use super::*;

/// What's known of someone's profile.
#[derive(Default)]
pub struct Profile { pub nick: String, pub global: String, pub bio: String, pub tint: Option<Col>, pub since: String, pub banner: Option<Image>, pub asked: bool, pub imported: Json }

/// A card to draw.
#[derive(Default)]
pub struct Card<'a> {
    pub user: String, pub shown: String, pub bio: String, pub tint: Option<Col>, pub since: String, pub banner: Option<&'a Image>, pub own: bool, pub buttons: bool, pub status: &'static str, pub imported: Json,
    /// Their custom status (emoji, words); what they're doing (icon, what it is, its name, more).
    pub custom: Option<(String, String)>, pub doing: Option<(&'static str, &'static str, String, String)>,
    /// What's known of their key, and what kind of account it is ("", "bot", "plugin") with what it's for.
    pub who: Json, pub kind: String, pub about: String,
    /// Your nickname on this server, and the name you have elsewhere — when you can change it.
    pub nick: Option<(String, String)>,
}
/// Which side of what was clicked a card goes.
#[derive(Clone, Copy, PartialEq)]
pub enum Place { Right, Left, Above }
const NICK: Box_ = Box_::S("card-nick");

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

    /// Opens someone's card beside what was clicked — or shuts it, if it's theirs.
    pub fn show_card(&mut self, u: String, at: Rect, place: Place) {
        if matches!(&self.dialog, Some(Dialog::Profile(x, ..)) if *x == u) { self.dialog = None; return; }
        self.x.card_scroll = 0.0;
        self.x.nicking = false;
        self.send(Cmd::Who(u.clone()));
        if let Some(p) = self.profiles.get_mut(&u) { p.asked = false; } // it may have changed
        self.dialog = Some(Dialog::Profile(u, at, place));
        self.focus(None);
    }
    /// What someone's up to, for their card.
    fn doing(&self, u: &str, p: &Person) -> Option<(&'static str, &'static str, String, String)> {
        let call = self.voice.iter().find(|v| v.1.iter().any(|x| x == u)).map(|v| self.rooms.iter().flat_map(|r| &r.boards).find(|b| b.id == *v.0).map_or("A voice channel".into(), |b| b.name.clone()));
        if !p.game.is_empty() && p.online {
            let long = util::parse_time(&p.since).map(|t| (util::now() - t).max(0) / 60).map_or(String::new(), |m| match m { 0 => "Just started".into(), 1 => "For 1 minute".into(), m if m < 60 => format!("For {m} minutes"), m => format!("For {} hour{}{}", m / 60, if m / 60 == 1 { "" } else { "s" }, if m % 60 > 0 { format!(" {} min", m % 60) } else { String::new() }) });
            return Some(("sports_esports", "Playing", p.game.clone(), long));
        }
        call.map(|c| ("headphones", "In voice", c, String::new()))
    }

    pub fn paint_profile(&mut self, u: &str, at: Rect, place: Place, a: Rect) {
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        self.profile(u);
        let p = self.profiles.remove(u).unwrap();
        let who = self.people.list.iter().find(|x| x.user == u).cloned().unwrap_or_default();
        let own = u == self.me;
        let status = if own { if self.offline { "offline" } else { self.status } } else if !who.online { "offline" } else if who.idle { "idle" } else { "online" };
        let plug = self.plugin_of(u).cloned();
        let said = if own { self.own_status() } else { Some((who.emoji.clone(), who.line.strip_prefix(who.emoji.as_str()).unwrap_or(&who.line).trim().to_string())).filter(|s| who.online && (!s.0.is_empty() || (!s.1.is_empty() && who.line != format!("Playing {}", who.game)))) };
        let ident = self.x.who.get(u).cloned().unwrap_or_default();
        let c = Card {
            user: u.into(), shown: self.display(u), bio: p.bio.clone(), tint: p.tint, since: p.since.clone(), banner: p.banner.as_ref(), own, buttons: own, status, imported: p.imported.clone(),
            custom: said, doing: self.doing(u, &who), kind: if plug.is_some() { "plugin".into() } else { ident.s("kind").replace("member", "") }, about: plug.map(|p| p.s("description")).unwrap_or_default(), who: if p.imported.is_null() { ident } else { Json::Null },
            nick: (own && self.can(super::menu::perm::NICK)).then(|| (who.server_nick.clone(), if p.global.is_empty() { u.into() } else { p.global.clone() })),
        };
        let all = self.measured(|s| s.paint_card(&c, 0.0, 0.0, true));
        let (w, h) = (300.0, all.min(520.0).min(a.h - 16.0));
        self.x.card_scroll = self.x.card_scroll.min(all - h);
        // Beside what was clicked; on the other side if there's no room; and
        // in a narrow window under or over it.
        let (m, gap) = (8.0, 12.0);
        let cx = |x: f64| x.min(a.right() - w - m).max(a.x + m);
        let cy = |y: f64| y.min(a.bottom() - h - m).max(a.y + m);
        let (left, right) = (at.x - gap - w >= a.x + m, at.right() + gap + w <= a.right() - m);
        let (x, y) = if place == Place::Above && at.y - gap - h >= a.y + m { (cx(at.x), at.y - gap - h) }
            else if left && (place == Place::Left || !right) { (at.x - gap - w, cy(at.y - 16.0)) }
            else if right { (at.right() + gap, cy(at.y - 16.0)) }
            else { (cx(at.x), if at.bottom() + gap + h <= a.bottom() - m { at.bottom() + gap } else { (at.y - gap - h).max(a.y + m) }) };
        let b = r(x.floor(), y.floor(), w, h);
        self.shadow(b, 10.0);
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.push_round(b, 10.0);
        self.paint_card(&c, b.x, b.y - self.x.card_scroll, true);
        self.g.pop();
        if all > h { self.g.border(b, 10.0, 1.0, line()); let k = (h * h / all).max(30.0); self.g.round(r(b.right() - 6.0, b.y + 4.0 + (h - 8.0 - k) * self.x.card_scroll / (all - h), 4.0, k), 2.0, 0xffffff50); }
        if who.online && !who.game.is_empty() { self.tick_in(60_000); }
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
            if let Some(i) = c.banner { let h = self.hot(bar); self.animate(&format!("banner:{}", c.user), i, h); }
            let (cx, cy) = (x + 60.0, y + 107.0);
            self.g.circle(cx, cy, 46.0, ring);
            self.avatar(&c.user.clone(), cx - 40.0, cy - 40.0, 80.0, 30.4, 1.0);
            if matches!(self.pics.get(&c.user), Some(Pic::Got(_))) && self.screen == Screen::Chat && self.set.is_none() { self.hit(r(cx - 40.0, cy - 40.0, 80.0, 80.0), Act::Picture(format!("pfp:{}", c.user)), Cursor::Hand, ""); }
            self.g.circle(cx + 33.0, cy + 33.0, 12.0, ring);
            self.presence(c.status, cx + 33.0, cy + 33.0, 7.0, ring);
        }
        let (bx, w) = (x + 17.0, 266.0);
        let mut cy = y + 162.0;
        let put = |s: &App, cy: &mut f64, t: &str, st_: Style, col: Col, gap: f64| { let l = s.g.layout(t, st_.wrap(w, st_.size * 1.4), &[]); if on { s.g.draw(&l, bx, *cy + gap, col); } *cy += l.h + gap; l.w };
        let was = cy;
        let nw = put(self, &mut cy, &c.shown, st(20.0, 800), strong(), 0.0);
        if !c.kind.is_empty() && on && nw < w - 60.0 { self.badge(&c.kind.to_uppercase(), bx + nw + 8.0, was + 15.0); }
        if c.shown != c.user { put(self, &mut cy, &c.user, st(13.6, 400), ink(), 1.0); }
        if let Some(t) = crate::util::parse_time(&c.since) { put(self, &mut cy, &format!("Member since {}", util::short_date(t)), st(12.0, 400), muted(), 2.0); }
        if !c.about.is_empty() { put(self, &mut cy, &c.about, st(13.1, 400), ink(), 6.0); }
        if let Some((e, t)) = &c.custom {
            cy += 8.0;
            let dx = if e.is_empty() { 0.0 } else { if on { self.emoji_key(e, r(bx, cy, 18.0, 18.0)); } 24.0 };
            let l = self.g.layout(t, st(13.6, 400).wrap(w - dx, 19.0), &[]);
            if on { self.g.draw(&l, bx + dx, cy, ink()); }
            cy += l.h.max(if e.is_empty() { 0.0 } else { 18.0 });
        }
        if let Some((ic, what, name, more)) = &c.doing {
            let b = r(bx, cy + 10.0, w, if more.is_empty() { 48.0 } else { 64.0 });
            if on {
                self.g.round(b, 8.0, inner);
                self.g.icon(ic, b.x + 12.0, b.mid().1 - 12.0, 24.0, accent());
                self.g.text(&what.to_uppercase(), b.x + 46.0, b.y + 8.0, st(11.2, 800).spacing(0.34), muted());
                self.g.text(name, b.x + 46.0, b.y + 23.0, st(13.8, 600).max(w - 58.0), strong());
                if !more.is_empty() { self.g.text(more, b.x + 46.0, b.y + 42.0, st(12.0, 400), muted()); }
            }
            cy = b.bottom();
        }
        // About them.
        let im = &c.imported;
        let (head, bio, dim) = if !im.is_null() {
            let from = if im.s("source") == "discord" { "Discord".into() } else { im.s("source") };
            let handle = Some(im.s("handle")).filter(|h| !h.is_empty() && *h != im.s("name")).map_or(String::new(), |h| format!(" (@{h})"));
            let first = crate::util::parse_time(im.get("first_message").str()).map_or(String::new(), |t| format!(" First message {}.", util::short_date(t)));
            (format!("Imported from {from}"), format!("{}{handle} on {from} — their messages were brought over, but nobody here has claimed them yet.{first}", im.s("name")), false)
        } else if c.bio.is_empty() { ("About Me".into(), if c.own { "You haven't written a bio yet.".into() } else { "No bio yet.".to_string() }, true) } else { ("About Me".into(), c.bio.clone(), false) };
        let s = st(13.6, 400).wrap(w - 24.0, 19.0);
        let links = find_links(&bio);
        let l = self.g.layout(&bio, if dim { s.italic() } else { s }, &links.iter().map(|l| (l.0.clone(), Mark::Color(accent()))).collect::<Vec<_>>());
        let sec = r(bx, cy + 12.0, w, l.h + 40.0);
        if on {
            self.g.round(sec, 8.0, inner);
            self.g.textc(&head.to_uppercase(), sec.x + 12.0, sec.y + 17.0, st(11.2, 800).spacing(0.34), muted());
            self.g.draw(&l, sec.x + 12.0, sec.y + 29.0, if dim { muted() } else { ink() });
            if !links.is_empty() { self.spots(String::new(), r(sec.x + 12.0, sec.y + 29.0, l.w, l.h), l, &bio, links.into_iter().map(|l| (l.0, Act::Link(l.1))).collect()); }
        }
        cy = sec.bottom();
        if !im.is_null() && !c.own {
            if im.b("requested") { if on { self.g.icon("schedule", bx, cy + 10.0, 16.0, muted()); self.g.textc("You've asked — the owner will confirm it's you.", bx + 22.0, cy + 18.0, st(12.2, 400).max(w - 22.0), muted()); } cy += 28.0; }
            else { if on { self.wide("This is me", "verified_user", r(bx, cy + 12.0, w, 34.0), inner, Act::Do("claim", c.user.clone())); } cy += 46.0; }
        }
        if let Some((nick, global)) = &c.nick { cy = self.card_nick(nick, global, bx, cy + 12.0, w, inner, on); }
        if c.buttons {
            cy = self.card_status(c, bx, cy + 12.0, w, inner, on);
            if on { self.wide("Edit Profile", "settings", r(bx, cy + 12.0, w, 34.0), inner, Act::Settings("profile")); self.wide("Switch account", "logout", r(bx, cy + 52.0, w, 34.0), inner, Act::LogOut); }
            cy += 86.0;
        }
        if !c.who.is_null() { cy = self.card_identity(&c.who, bx, cy + 12.0, w, inner, on); }
        cy - y + 17.0
    }

    /// The key behind a profile, and what chriscord.app says about it.
    fn card_identity(&mut self, v: &Json, x: f64, y: f64, w: f64, inner: Col, on: bool) -> f64 {
        let name = v.s("name");
        let (ic, col, t) = if v.b("changed") { ("gpp_maybe", RED, "Their key changed while you’ve been here. If they didn’t make a new account, someone may be pretending to be them — check with them.".to_string()) }
            else { match v.get("is").str() {
                "problem" => ("gpp_maybe", RED, if v.s("problem").is_empty() { "chriscord.app’s record for this key doesn’t check out.".into() } else { v.s("problem") }),
                "verified" => ("verified_user", GREEN, format!("{} {name} on chriscord.app", if v.b("self") { "You are" } else { "Verified as" })),
                "unlisted" => ("lock", muted(), "Not on chriscord.app".into()),
                "error" => ("info", muted(), "Couldn’t check chriscord.app right now".into()),
                _ => ("lock", muted(), if v.b("self") { "Your key".into() } else { "Compare this key with them to be sure it’s them".into() }),
            } };
        let bad = col == RED;
        let at = t.find(&name).filter(|_| !name.is_empty() && col == GREEN);
        let l = self.g.layout(&t, st(13.4, 400).wrap(w - 46.0, 18.2), &at.map(|a| vec![(a..a + name.len(), Mark::Bold)]).unwrap_or_default());
        let note = Some(v.s("note")).filter(|n| !n.is_empty()).map(|n| { let mut c = n.chars(); self.g.layout(&format!("{}{}.", c.next().unwrap().to_uppercase(), c.as_str()), st(12.2, 400).wrap(w - 24.0, 17.0), &[]) });
        let key = self.g.layout(&format!("Key {}", v.s("key")), st(11.6, 400).wrap(w - 24.0, 15.5), &[]);
        let h = 42.0 + l.h + note.as_ref().map_or(0.0, |n| n.h + 4.0) + key.h;
        if on {
            self.g.round(r(x, y, w, h), 8.0, inner);
            if bad { self.g.round(r(x, y, w, h), 8.0, fade(RED, 0.14)); }
            self.g.textc("IDENTITY", x + 12.0, y + 17.0, st(11.2, 800).spacing(0.34), muted());
            self.g.icon(ic, x + 12.0, y + 30.0, 16.0, col);
            self.g.draw(&l, x + 34.0, y + 29.0, if bad { rgb(0xf47373) } else { ink() });
            let mut ny = y + 33.0 + l.h;
            if let Some(n) = note { self.g.draw(&n, x + 12.0, ny, muted()); ny += n.h + 2.0; }
            self.g.draw(&key, x + 12.0, ny + 1.0, muted());
            self.hit(r(x + 12.0, ny, key.w, key.h), Act::Do("copy", v.s("key")), Cursor::Hand, "The start of their public key. It never changes, and is the same on every server. Click to copy");
        }
        y + h
    }

    /// Your nickname here, changed in place.
    fn card_nick(&mut self, nick: &str, global: &str, x: f64, y: f64, w: f64, inner: Col, on: bool) -> f64 {
        let h = if self.x.nicking { 136.0 } else { 54.0 };
        if !on { return y + h; }
        self.g.round(r(x, y, w, h), 8.0, inner);
        self.g.textc("SERVER NICKNAME", x + 12.0, y + 17.0, st(11.2, 800).spacing(0.34), muted());
        if !self.x.nicking {
            let s = st(13.6, 400).max(w - 60.0);
            self.g.textc(if nick.is_empty() { "None" } else { nick }, x + 12.0, y + 37.0, if nick.is_empty() { s.italic() } else { s }, if nick.is_empty() { muted() } else { ink() });
            self.tool("edit", r(x + w - 36.0, y + 25.0, 24.0, 24.0), 16.0, muted(), Act::Do("card-nick", nick.into()), "Change your nickname on this server");
        } else {
            self.need(NICK, false, false);
            self.field(NICK).most = 32;
            self.input_box(NICK, r(x + 12.0, y + 28.0, w - 24.0, 32.0), global);
            let l = self.g.layout(&format!("Only on this server. Leave it blank to use {} here.", if global == self.me { "your username" } else { "your display name" }), st(11.5, 400).wrap(w - 24.0, 15.5), &[]);
            self.g.draw(&l, x + 12.0, y + 66.0, muted());
            self.button("Save", r(x + w - 66.0, y + 102.0, 54.0, 26.0), 12.8, accent(), WHITE, Act::Do("card-nick-save", nick.into()));
            self.button("Cancel", r(x + w - 136.0, y + 102.0, 64.0, 26.0), 12.8, bg3(), ink(), Act::Do("card-nick-no", String::new()));
        }
        y + h
    }

    /// Online, away, invisible; and a status of your own.
    fn card_status(&mut self, c: &Card, x: f64, y: f64, w: f64, inner: Col, on: bool) -> f64 {
        let h = 8.0 + 36.0 + 34.0 + 46.0 + 46.0;
        if !on { return y + h; }
        self.g.round(r(x, y, w, h), 8.0, inner);
        let q = r(x + 4.0, y + 4.0, w - 8.0, 34.0);
        if self.hot(q) { self.g.round(q, 6.0, bg3()); }
        self.hit(q, Act::Do("custom", String::new()), Cursor::Hand, "");
        match &c.custom {
            Some((e, t)) => {
                if e.is_empty() { self.g.icon("mood", q.x + 8.0, q.y + 8.0, 18.0, muted()); } else { self.emoji_key(e, r(q.x + 8.0, q.y + 8.0, 18.0, 18.0)); }
                self.g.textc(t, q.x + 36.0, q.mid().1, st(13.6, 400).max(w - 84.0), ink());
                self.tool("close", r(q.right() - 28.0, q.y + 6.0, 22.0, 22.0), 14.0, muted(), Act::Do("custom-clear", String::new()), "Clear it");
            }
            None => { self.g.icon("mood", q.x + 8.0, q.y + 8.0, 18.0, muted()); self.g.textc("Set a custom status", q.x + 36.0, q.mid().1, st(13.6, 400), muted()); }
        }
        let mut oy = q.bottom() + 2.0;
        for (s, t, sub) in [("online", "Online", ""), ("idle", "Away", "Until you set Online again"), ("invisible", "Invisible", "Shown as offline to everyone")] {
            let o = r(x + 4.0, oy, w - 8.0, if sub.is_empty() { 34.0 } else { 46.0 });
            let hot = self.hot(o);
            if hot { self.g.round(o, 6.0, bg3()); }
            self.presence(s, o.x + 17.0, o.mid().1, 5.5, if hot { bg3() } else { bg1() });
            if sub.is_empty() { self.g.textc(t, o.x + 36.0, o.mid().1, st(13.6, 400), ink()); } else { self.g.textc(t, o.x + 36.0, o.y + 16.0, st(13.6, 400), ink()); self.g.textc(sub, o.x + 36.0, o.y + 32.0, st(11.5, 400), muted()); }
            if self.status == s { self.g.icon("check", o.right() - 26.0, o.mid().1 - 8.0, 16.0, accent()); }
            self.hit(o, Act::SetStatus(s), Cursor::Hand, "");
            oy = o.bottom();
        }
        y + h
    }
    pub fn card_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "card-nick" => { self.x.nicking = true; self.need(NICK, false, false); self.field(NICK).set(arg); self.focus(Some(NICK)); self.field(NICK).key(K::Char('a'), Mods { ctrl: true, ..Default::default() }); }
            "card-nick-no" => { self.x.nicking = false; self.focus(None); }
            "card-nick-save" => {
                let now = self.field(NICK).text.split_whitespace().collect::<Vec<_>>().join(" ");
                let was = self.people.list.iter().find(|p| p.user == self.me).map(|p| p.server_nick.clone()).unwrap_or_default();
                // The server sends the member list back with the new name in it.
                if now != was { self.send(Cmd::Say(crate::jobj! { "type": "set_nickname", "nickname": now })); }
                self.card_do("card-nick-no", "");
            }
            _ => return false,
        }
        true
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
    let mk = |w: usize, h: usize| Image::new((0..w * h).map(|i| if i % w < w / 2 { 0xffff0000 } else { 0xff0000ff }).collect(), w, h);
    let raw = mk(400, 200).png();
    let mut c = Crop::new(false, raw.clone()).unwrap();
    c.drag((0.0, 0.0), true);
    c.drag((-5000.0, 0.0), false); // as far left as it goes: all blue
    let d = Image::decode(&c.done().unwrap(), 4096.0).unwrap();
    assert_eq!((d.w, d.h), (200.0, 200.0));
    assert!(d.px.iter().all(|p| *p == 0xff0000ff));
    let b = Crop::new(true, raw).unwrap();
    let d = Image::decode(&b.done().unwrap(), 4096.0).unwrap();
    assert!((d.w / d.h - 340.0 / 120.0).abs() < 0.03 && d.main_colour().is_some());
    assert!(moves(b"GIF89a") && !moves(b"\xff\xd8\xff"));
}
