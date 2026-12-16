//! The server's own look: its banner over the channels, and the card behind
//! the ⓘ by its name (index.html's sidebar-header and server-info-pop).

use super::*;
use super::gfx::Image;

pub const BANNER: f64 = 140.0;
const REPO: &str = "https://github.com/chriso13541/chriscord-server";

impl App {
    /// /api/info has come: fetches the banner if it's one we haven't got.
    pub fn got_banner_time(&mut self, i: &Json) {
        let at = i.i("banner_updated_at");
        let host = crate::net::host_port(&self.domain);
        if at == 0 { self.x.banners.remove(&host); }
        else if self.x.banners.get(&host).is_none_or(|b| b.0 != at) { self.send(Cmd::Blob { what: "server-banner", note: format!("{at} {host}"), path: "/api/server/banner".into() }); }
    }
    pub fn got_banner(&mut self, note: &str, i: Option<Image>) {
        let Some((at, host)) = note.split_once(' ') else { return };
        if let Some(i) = i { self.x.banners.insert(host.into(), (at.parse().unwrap_or(0), i)); }
    }
    fn with_banner(&mut self, f: impl FnOnce(&mut App, Option<&Image>)) {
        let host = crate::net::host_port(&self.domain);
        let b = self.x.banners.remove(&host);
        f(self, b.as_ref().map(|b| &b.1));
        if let Some(b) = b { self.x.banners.insert(host, b); }
    }

    /// The server's name over its channels, on its banner if it has one.
    /// Gives how tall that is.
    pub fn sidebar_top(&mut self, a: Rect) -> f64 {
        let has = self.x.banners.contains_key(&crate::net::host_port(&self.domain));
        let h = self.size("banner", if has { BANNER } else { 48.0 }, 200.0).round();
        let top = r(a.x, a.y, a.w - 1.0, h);
        if has {
            self.with_banner(|s, i| if let Some(i) = i {
                let hot = s.hot(top);
                s.animate("server-banner", i, hot);
                s.g.push(top);
                // (As tall as it'll be: it's uncovered, not stretched.)
                s.g.image(i, r(top.x, top.y, top.w, BANNER), 0.0, 1.0);
                s.g.shade(r(top.x, top.y, top.w, BANNER * 0.55), 0.0, 0x0000008c, 0x00000000, true);
                s.g.pop();
            });
        } else { self.g.rect(r(a.x, a.y + h, a.w - 1.0, 1.0), line()); }
        let cy = a.y + 25.0;
        // (Clear of the ledge, with the rail put away.)
        let nx = a.x + self.size("name", if self.rail_hidden() { 28.0 } else { 16.0 }, 200.0);
        let l = self.g.layout(&self.name, st(16.8, 800).max(a.w - 82.0 - (nx - a.x)), &[]);
        if has { for d in [2.0, 1.0] { self.g.draw(&l, nx, cy - l.h / 2.0 + d, 0x00000080); } }
        self.g.draw(&l, nx, cy - l.h / 2.0, if has { WHITE } else { strong() });
        let open = matches!(self.dialog, Some(Dialog::Server));
        for (ic, b, size, act, tip) in [("info", r(nx + 6.0 + l.w, cy - 11.0, 22.0, 22.0), 18.0, Act::Do("server-card", String::new()), "About this server"), ("close", r(a.right() - 43.0, cy - 11.0, 26.0, 22.0), 18.0, Act::ServerList, "Server list")] {
            if has { let c = if self.hot(b) || open && ic == "info" { 0x00000099 } else { 0x00000059 }; self.g.round(b, if ic == "info" { 11.0 } else { 4.0 }, c); self.g.icon(ic, b.mid().0 - size / 2.0, b.mid().1 - size / 2.0, size, WHITE); self.hit(b, act, Cursor::Hand, tip); }
            else { self.tool(ic, b, size, if open && ic == "info" { strong() } else { muted() }, act, tip); }
        }
        h
    }

    pub fn paint_server(&mut self, a: Rect) {
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        let all = self.measured(|s| s.server_card(0.0, 0.0, true));
        let top = if self.x.banners.contains_key(&crate::net::host_port(&self.domain)) { BANNER } else { 48.0 };
        let b = r(a.x + self.x.rail + 8.0, a.y + top + 6.0, 300.0, all.min(a.h * 0.7));
        self.x.card_scroll = self.x.card_scroll.clamp(0.0, all - b.h);
        self.shadow(b, 10.0);
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.round(b, 10.0, bg2());
        self.g.push_round(b, 10.0);
        self.server_card(b.x, b.y - self.x.card_scroll, true);
        self.g.pop();
        self.g.border(b, 10.0, 1.0, line());
        if all > b.h { let k = (b.h * b.h / all).max(30.0); self.g.round(r(b.right() - 6.0, b.y + 4.0 + (b.h - 8.0 - k) * self.x.card_scroll / (all - b.h), 4.0, k), 2.0, 0xffffff50); }
    }
    /// The card, 300 wide; gives its height.
    fn server_card(&mut self, x: f64, y: f64, on: bool) -> f64 {
        let info = self.x.info.clone();
        let (name, domain) = (self.name.clone(), self.domain.clone());
        let key = format!("server:{}", crate::net::host_port(&domain));
        let (bx, w) = (x + 16.0, 268.0);
        let bar = r(x, y, 300.0, 96.0);
        let plain = match self.x.icons.get(&key) { Some(Pic::Got(i)) => i.main_colour(), _ => None }.unwrap_or(avatar_colour(&domain));
        self.with_banner(|s, i| match i { Some(i) => { s.animate("server-banner", i, true); s.g.image(i, bar, 0.0, 1.0); } None => s.g.rect(bar, plain) });
        self.g.circle(x + 56.0, y + 96.0, 42.0, bg2());
        let ic = r(x + 19.0, y + 59.0, 74.0, 74.0);
        self.server_icon(&domain, &name, ic, 37.0, 28.8);
        if matches!(self.x.icons.get(&key), Some(Pic::Got(_))) { self.hit(ic, Act::Picture(key), Cursor::Hand, ""); }
        let mut cy = y + 144.0;
        let l = self.g.layout(&name, st(16.0, 800).wrap(w, 21.0), &[]);
        self.g.draw(&l, bx, cy, strong());
        cy += l.h + 8.0;
        let label = |s: &App, t: &str, cy: &mut f64| { s.g.textc(t, bx, *cy + 7.0, st(11.2, 800).spacing(0.34), muted()); *cy += 18.0; };
        let about = info.s("description").trim().to_string();
        if !about.is_empty() {
            label(self, "ABOUT", &mut cy);
            let links = find_links(&about);
            let l = self.g.layout(&about, st(13.76, 400).wrap(w, 20.0), &links.iter().map(|l| (l.0.clone(), Mark::Color(accent()))).collect::<Vec<_>>());
            self.g.draw(&l, bx, cy, ink());
            let h = l.h;
            if on && !links.is_empty() { self.spots(String::new(), r(bx, cy, l.w, l.h), l, &about, links.into_iter().map(|l| (l.0, Act::Link(l.1))).collect()); }
            cy += h + 12.0;
        }
        let owner = info.s("owner");
        if !owner.is_empty() {
            self.g.icon("crown", bx, cy + 1.0, 14.0, YELLOW);
            let who = self.display(&owner);
            self.g.textc(&format!("Owned by {who}"), bx + 18.0, cy + 8.0, st(12.8, 400).max(w - 18.0), muted());
            cy += 30.0;
        }
        for (t, ic, what) in [("Server Settings", "settings", "manage-open"), ("Invite people", "person_add", "list-invite"), ("Member list", "verified_user", "list-open"), ("Who’s left", "person_remove", "gone")] {
            if what == "manage-open" && !self.can_manage() { continue; }
            if what == "list-invite" && !self.can(super::menu::perm::INVITE) { continue; }
            let b = r(bx, cy, w, 34.0);
            let todo = what == "list-open" && (self.x.list.page.yours > 0 || self.x.list.page.state == "none" || !self.warning.is_empty());
            self.g.round(b, 6.0, if self.hot(b) { bg3() } else { bg1() });
            self.g.border(b, 6.0, 1.0, line());
            self.g.icon(ic, b.x + 11.0, b.mid().1 - 8.0, 16.0, if todo { YELLOW } else { ink() });
            self.g.textc(t, b.x + 36.0, b.mid().1, st(13.6, 600), ink());
            if todo { self.g.circle(b.right() - 16.0, b.mid().1, 4.0, YELLOW); }
            self.hit(b, Act::Do(what, String::new()), Cursor::Hand, "");
            cy += 41.0;
        }
        cy += 7.0;
        label(self, "SERVER VERSION", &mut cy);
        let b = info.get("build");
        let (commit, ours) = (b.s("commit"), b.s("name") == "chriscord-server");
        let (ic, c, title, more) = self.version_said();
        self.g.icon(ic, bx, cy + 1.0, 18.0, c);
        self.g.text(&title, bx + 26.0, cy, st(13.44, 700).max(w - 26.0), strong());
        cy += 19.0;
        let l = self.g.layout(&more, st(12.3, 400).wrap(w - 26.0, 17.0), &[]);
        self.g.draw(&l, bx + 26.0, cy, muted());
        cy += l.h + 3.0;
        let day = util::parse_time(b.get("commit_date").str()).map(util::short_date);
        let first = Some(commit.get(..7).unwrap_or("")).filter(|c| ours && !c.is_empty()).map(|c| format!("commit {c}"));
        let sub = first.map(|f| [Some(f), day].into_iter().flatten().collect::<Vec<_>>().join(" · ")).unwrap_or_default();
        if !sub.is_empty() {
            let at = commit.get(..7).filter(|_| ours && commit.bytes().all(|c| c.is_ascii_hexdigit())).map(|c| 0..7 + c.len());
            let l = self.g.layout(&sub, st(12.3, 400).wrap(w - 26.0, 17.0), &at.iter().map(|a| (a.clone(), Mark::Color(accent()))).collect::<Vec<_>>());
            self.g.draw(&l, bx + 26.0, cy, muted());
            let h = l.h;
            if let (true, Some(at)) = (on, at) {
                let repo = b.s("repository");
                let repo = if repo.starts_with("https://github.com/") && title.starts_with("Not an") { repo } else { REPO.into() };
                self.spots(String::new(), r(bx + 26.0, cy, l.w, l.h), l, &sub, vec![(at, Act::Link(format!("{repo}/commit/{commit}")))]);
            }
            cy += h;
        }
        // The way out, at the bottom.
        cy += 14.0;
        self.g.rect(r(bx, cy, w, 1.0), line());
        cy += 13.0;
        let mine = !owner.is_empty() && owner == self.me;
        let b = r(bx, cy, w, 34.0);
        let hot = !mine && self.hot(b);
        self.g.round(b, 6.0, if mine { bg1() } else if hot { lighten(RED) } else { RED });
        let l = self.g.layout("Leave Server", st(13.6, 600), &[]);
        let (lx, c) = (b.mid().0 - (l.w + 24.0) / 2.0, if mine { fade(muted(), 0.6) } else { WHITE });
        self.g.icon("logout", lx, b.mid().1 - 8.0, 16.0, c);
        self.g.draw(&l, lx + 24.0, b.mid().1 - l.h / 2.0, c);
        cy += 34.0;
        if mine {
            let l = self.g.layout("You own this server — hand the crown to someone else in the admin panel first.", st(12.3, 400).wrap(w, 17.0), &[]);
            self.g.draw(&l, bx, cy + 8.0, muted());
            cy += l.h + 8.0;
        } else if on { self.hit(b, Act::Do("leave", String::new()), Cursor::Hand, ""); }
        cy - y + 16.0
    }

    pub fn ask_leave(&mut self) {
        let call = if self.in_call_here() { " — your call on it ends" } else { "" };
        let list = if self.x.list.page.state == "active" { ", and to be approved on the signed member list again" } else { "" };
        self.ask(super::menu::Ask { what: "leave-server", title: format!("Leave {}?", self.name), go: "Leave Server", danger: true,
            text: format!("You’ll be taken off its member list and it comes off your server list{call}. Your messages stay. To come back you’ll need its join key or a new invite{list}."), ..Default::default() }, &[]);
    }

    /// Who's left, or been removed, newest first: kept by the server until they're back.
    pub fn paint_gone(&mut self, a: Rect) {
        let w = 440f64.min(a.w - 40.0);
        let rows = match &self.x.gone { Some(Ok(j)) => j.arr().to_vec(), _ => vec![] };
        let said = match &self.x.gone {
            None => "Loading…".to_string(),
            Some(Err(e)) if e.contains("needs updating") => "This server doesn’t keep track of who’s left yet — it needs updating.".into(),
            Some(Err(e)) => format!("Couldn’t get the list: {e}"),
            Some(Ok(_)) if rows.is_empty() => "Nobody’s left since the server started keeping track.".into(),
            _ => String::new(),
        };
        let l = self.g.layout(&said, st(14.4, 400).wrap(w - 60.0, 20.0), &[]);
        let tall = if rows.is_empty() { l.h + 12.0 } else { rows.len() as f64 * 50.0 };
        let v = tall.min((a.h * 0.55).max(100.0));
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - (v + 96.0) / 2.0).floor(), w, v + 96.0);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.text(&format!("Who’s left {}", self.name), b.x + 30.0, b.y + 24.0, st(19.2, 700).max(w - 100.0), strong());
        self.tool("close", r(b.right() - 48.0, b.y + 20.0, 30.0, 30.0), 20.0, muted(), Act::CloseDialog, "Close");
        let v = r(b.x + 22.0, b.y + 70.0, w - 44.0, v);
        if rows.is_empty() { self.g.draw(&l, b.x + 30.0, v.y, muted()); return; }
        self.x.pop_scroll = self.x.pop_scroll.clamp(0.0, (tall - v.h).max(0.0));
        let at = self.x.pop_scroll;
        self.g.push(v);
        for (i, j) in rows.iter().enumerate() {
            let q = r(v.x, v.y + i as f64 * 50.0 - at, v.w, 48.0);
            if q.bottom() < v.y || q.y > v.bottom() { continue; }
            if self.hot(q) { self.g.round(q, 6.0, bg2()); }
            let left = j.get("how").str() == "left";
            self.g.text(j.get("username").str(), q.x + 8.0, q.y + 5.0, st(14.72, 600).max(q.w - 130.0), strong());
            self.g.text(&j.get("fingerprint").str().chars().take(16).collect::<String>(), q.x + 8.0, q.y + 26.0, st(11.5, 400), muted());
            let end = |s: &App, t: &str, y: f64, z: Style, c: Col| { let l = s.g.layout(t, z, &[]); s.g.draw(&l, q.right() - 12.0 - l.w, y, c); };
            end(self, if left { "Left" } else { "Removed" }, q.y + 7.0, st(12.0, 700), if left { ink() } else { RED });
            end(self, &util::parse_time(j.get("left_at").str()).map(util::short_date).unwrap_or_default(), q.y + 25.0, st(12.0, 400), muted());
        }
        self.g.pop();
        if tall > v.h + 1.0 { let k = (v.h * v.h / tall).max(30.0); self.g.round(r(b.right() - 9.0, v.y + (v.h - k) * at / (tall - v.h), 5.0, k), 2.5, bg3()); }
    }
}
