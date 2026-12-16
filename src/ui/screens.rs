//! Signing in, the server list, and the dialogs.

use super::*;

const TAGLINE: &str = "Self-hosted chat — your server, your rules.";

impl App {
    pub fn heading(&mut self, cx: f64, y: f64) {
        let l = self.g.layout("CHRISCORD", st(32.0, 800).spacing(4.0), &[]);
        self.logo(cx - l.w / 2.0, y, 32.0, accent());
        let s = self.g.layout(TAGLINE, st(14.4, 400), &[]);
        self.g.draw(&s, cx - s.w / 2.0, y + l.h + 6.0, muted());
    }

    pub fn label(&mut self, t: &str, x: f64, y: f64) { self.g.text(t, x, y, st(12.48, 700).spacing(0.62), muted()); }

    /// What went wrong, in a red box; gives how much room it took.
    pub fn problem(&mut self, x: f64, y: f64, w: f64) -> f64 {
        if self.error.is_empty() { return 0.0; }
        let l = self.g.layout(&self.error, st(13.6, 400).wrap(w - 26.0, 18.0), &[]);
        let b = r(x, y, w, l.h + 18.0);
        self.g.round(b, 6.0, fade(RED, 0.12));
        self.g.border(b, 6.0, 1.0, RED);
        self.g.draw(&l, x + 13.0, y + 9.0, RED);
        b.h + 12.0
    }

    pub fn server_list(&mut self, a: Rect) {
        let w = 480f64.min(a.w - 40.0);
        let (x, cx) = (a.x + ((a.w - w) / 2.0).floor(), a.mid().0);
        self.heading(cx, a.y + 40.0);
        let mut y = a.y + 134.0;
        if !self.x.old.is_empty() { y += self.old_box(x, y, w, a.bottom() - y - 250.0) + 12.0; }
        for (i, s) in self.servers.clone().iter().enumerate() {
            let c = r(x, y, w, 87.0);
            if c.bottom() > a.bottom() - 110.0 && i > 0 { self.g.centre(&format!("…and {} more", self.servers.len() - i), r(x, y, w, 24.0), st(13.0, 400), muted()); y += 30.0; break; }
            self.hit(c, Act::Server(i), Cursor::Arrow, "");
            self.g.round(c, 10.0, bg1());
            self.g.border(c, 10.0, 1.0, if self.hot(c) { accent_dim() } else { line() });
            self.server_icon(&s.domain, &s.name, r(x + 20.0, y + 21.0, 44.0, 44.0), 22.0, 20.8);
            let tw = w - 76.0 - 150.0;
            self.g.text(&s.name, x + 76.0, y + 17.0, st(16.0, 700).max(tw), strong());
            self.g.text(&s.domain, x + 76.0, y + 38.5, st(12.48, 400).max(tw), muted());
            if !s.user.is_empty() { self.g.text(&format!("@{}", s.user), x + 76.0, y + 55.0, st(12.0, 400).max(tw), accent()); }
            let joining = self.joining == s.domain;
            self.button(if joining { "Joining…" } else { "Connect" }, r(c.right() - 90.0, y + 31.0, 71.0, 25.0), 12.48, if joining { accent_dim() } else { accent() }, WHITE, Act::Join(i));
            let d = r(c.right() - 132.0, y + 31.0, 36.0, 25.0);
            self.button("", d, 12.0, bg3(), ink(), Act::Forget(i));
            self.g.icon("close", d.x + 10.0, d.y + 4.5, 16.0, ink());
            y += 97.0;
        }
        let b = r(x, y, w, 48.0);
        let hot = self.hot(b);
        let c = if hot { accent() } else { muted() };
        self.g.dashed(b, 10.0, 2.0, if hot { accent() } else { line() });
        let l = self.g.layout("Add a Server", st(14.4, 600), &[]);
        self.g.icon("add", cx - l.w / 2.0 - 20.0, b.mid().1 - 8.0, 16.0, c);
        self.g.draw(&l, cx - l.w / 2.0 + 4.0, b.mid().1 - l.h / 2.0, c);
        self.hit(b, Act::AddServer, Cursor::Hand, "");
        y += 71.0;
        let t = format!("Signed in as {} ", self.me);
        let l = self.g.layout(&t, st(13.28, 400), &[(13..13 + self.me.len(), Mark::Bold)]);
        let lo = r(cx + l.w / 2.0 - 34.0, y - 13.0, 88.0, 26.0);
        self.g.draw(&l, lo.x - l.w - 8.0, y - l.h / 2.0, muted());
        self.g.border(lo, 6.0, 1.0, if self.hot(lo) { accent() } else { line() });
        self.g.icon("logout", lo.x + 11.0, lo.y + 6.0, 14.0, muted());
        self.g.textc("Log out", lo.x + 31.0, y, st(13.28, 400), muted());
        self.hit(lo, Act::LogOut, Cursor::Hand, "");
        self.tool("settings", r(lo.right() + 8.0, lo.y, 28.0, 26.0), 17.0, muted(), Act::Settings("profile"), "Settings");
        // Still in a call on one of them.
        if self.call.is_some() { let b = r(a.x + 16.0, a.bottom() - 68.0, 300.0, 52.0); self.g.round(b, 10.0, bg2()); self.g.border(b, 10.0, 1.0, line()); self.call_bar(b); }
    }

    /// Servers from before each account had its own list: which are this one's?
    fn old_box(&mut self, x: f64, y: f64, w: f64, room: f64) -> f64 {
        let l = self.g.layout("Servers from before this update. Each account now keeps its own server list. Tick the ones that are this account’s to add them back.", st(14.08, 400).wrap(w - 28.0, 19.5), &[(0..32, Mark::Bold)]);
        let all = self.x.old.len();
        let n = (((room - l.h - 60.0) / 29.0) as usize).clamp(2, 8).min(all);
        let first = ((self.x.pop_scroll / 29.0).round() as usize).min(all - n);
        self.x.pop_scroll = self.x.pop_scroll.min((all - n) as f64 * 29.0);
        let old = self.x.old[first..first + n].to_vec();
        let h = 12.0 + l.h + 10.0 + n as f64 * 29.0 + 10.0 + 28.0 + 12.0;
        let b = r(x, y, w, h);
        self.g.round(b, 10.0, bg2());
        self.g.border(b, 10.0, 1.0, accent());
        self.g.draw(&l, x + 14.0, y + 12.0, ink());
        let mut at = y + 22.0 + l.h;
        for s in &old {
            let who = if s.user.is_empty() { s.domain.clone() } else { format!("{} · @{}", s.domain, s.user) };
            let n = self.g.layout(&who, st(12.0, 400).max(w * 0.55), &[]);
            self.g.draw(&n, x + w - 16.0 - n.w, at + 10.0 - n.h / 2.0, muted());
            let (on, act) = (!self.x.old_off.contains(&s.domain), Act::Do("old-tick", s.domain.clone()));
            self.tick(x + 16.0, at, 26.0, "", on, false, act.clone());
            self.g.text(&s.name, x + 42.0, at, st(14.08, 400).max(w - n.w - 76.0), ink());
            self.hit(r(x + 10.0, at - 4.0, w - 20.0, 28.0), act, Cursor::Hand, "");
            at += 29.0;
        }
        if all > n { let v = n as f64 * 29.0; let k = (v * n as f64 / all as f64).max(24.0); self.g.round(r(b.right() - 8.0, at - v + (v - k) * first as f64 / (all - n) as f64, 4.0, k), 2.0, bg3()); }
        let (add, none) = (r(x + w - 14.0 - 148.0, at + 6.0, 148.0, 28.0), r(x + w - 14.0 - 148.0 - 8.0 - 112.0, at + 6.0, 112.0, 28.0));
        self.button("None are mine", none, 12.48, bg3(), ink(), Act::Do("old-none", String::new()));
        let any = self.x.old.iter().any(|s| !self.x.old_off.contains(&s.domain));
        self.button("Add to this account", add, 12.48, if any { accent() } else { accent_dim() }, WHITE, Act::Do("old-add", self.x.old.iter().map(|s| s.domain.as_str()).collect::<Vec<_>>().join("\n")));
        h
    }
    pub fn old_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "old-tick" => if !self.x.old_off.remove(arg) { self.x.old_off.insert(arg.into()); },
            "old-none" => self.send(Cmd::OldServers(None)),
            "old-add" => { let v: Vec<String> = arg.lines().filter(|d| !self.x.old_off.contains(*d)).map(String::from).collect(); if !v.is_empty() { self.send(Cmd::OldServers(Some(v))); } }
            _ => return false,
        }
        true
    }

    /// A server's picture (as it was when you were last there), or its initial.
    pub fn server_icon(&mut self, domain: &str, name: &str, a: Rect, q: f64, font: f64) {
        let file = icon_file(domain);
        if self.picture(&format!("server:{}", crate::net::host_port(domain)), a, q, |_| Some(std::fs::read(&file).ok().and_then(|d| Image::still(&d, 192.0)).map_or(Pic::Failed, Pic::Got))) { return; }
        self.g.round(a, q, avatar_colour(name));
        let f: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        self.g.centre(&f, a, st(font, 700), WHITE);
    }
    /// The server's picture has come ("" for none): kept for next time.
    pub fn got_server_icon(&mut self, domain: &str, d: &[u8]) {
        let f = icon_file(domain);
        if d.is_empty() { let _ = std::fs::remove_file(&f); } else { let _ = util::write_atomic(&f, d); }
        self.x.icons.remove(&format!("server:{}", crate::net::host_port(domain)));
    }

    pub fn paint_dialog(&mut self, d: &Dialog, a: Rect) {
        match d { Dialog::Profile(..) | Dialog::Server | Dialog::Plugin(_) | Dialog::Downloads | Dialog::Stickers => self.links.clear(), _ => {} }
        match d {
            Dialog::Profile(u, at, place) => return self.paint_profile(u, *at, *place, a),
            Dialog::Plugin(id) => return self.paint_plugin(id, a),
            Dialog::Server => return self.paint_server(a),
            Dialog::Downloads => return self.paint_downloads(a),
            Dialog::Stickers => return self.paint_stickers(a),
            _ => {}
        }
        if let Dialog::Emoji(to, from) = d { self.links.clear(); return self.paint_picker(a, to, *from); }
        self.hits.clear(); // nothing behind it can be clicked
        self.links.clear();
        self.g.rect(a, 0x00000000 | if matches!(d, Dialog::Picture(_)) { 0xe0 } else { 0x99 });
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        match d {
            Dialog::Ask(q) => return self.paint_ask(q, a),
            Dialog::Programs => return self.paint_programs(a),
            Dialog::Share => return self.paint_share(a),
            Dialog::Gone => return self.paint_gone(a),
            Dialog::Token { title, text, token, link, saved, ok } => return self.paint_token(title, text, token, link, saved, *ok, a),
            Dialog::Text(name, t) => return self.paint_text(name, t, a),
            Dialog::Custom => return self.paint_custom(a),
            Dialog::List => return self.paint_list(a),
            Dialog::Invite => return self.paint_invite(a),
            Dialog::Picture(k) => return self.paint_view(k, a),
            _ => {}
        }
        let w = 420f64.min(a.w * 0.95);
        let (title, text, h) = match d {
            Dialog::Add => ("Add a Server", "Enter the address its owner gave you, or paste an invite link.".to_string(), 309.0),
            Dialog::Forget(i) => ("Remove server?", format!("{} is taken off your list. You stay a member, and can add it again.", self.servers.get(*i).map_or("It", |s| &s.name)), 170.0),
            _ => ("Delete message?", "It's deleted for everyone. This can't be undone.".to_string(), 152.0),
        };
        let err = if self.error.is_empty() { 0.0 } else { self.g.layout(&self.error, st(13.6, 400).wrap(w - 86.0, 18.0), &[]).h + 30.0 };
        let b = r(a.mid().0 - w / 2.0, a.mid().1 - (h + err) / 2.0, w, h + err);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let (x, w) = (b.x + 30.0, b.w - 60.0);
        self.g.text(title, x, b.y + 28.0, st(19.2, 700), strong());
        let l = self.g.layout(&text, st(14.4, 400).wrap(w, 21.0), &[]);
        self.g.draw(&l, x, b.y + 62.0, muted());
        let by = b.bottom() - 28.0 - 30.0;
        let (go, act, c, gw) = match d {
            Dialog::Add => {
                let mut y = b.y + 62.0 + l.h + 13.0;
                y += self.problem(x, y, w);
                self.label("SERVER ADDRESS", x, y);
                self.input_box(Box_::Addr, r(x, y + 19.0, w, 37.0), "chat.example.com, or an invite link");
                self.label("JOIN KEY (IF IT HAS ONE)", x, y + 68.0);
                self.input_box(Box_::Key, r(x, y + 87.0, w, 37.0), "Leave empty if you're a member already");
                (if self.joining.is_empty() { "Connect" } else { "Connecting…" }, Act::AddGo, accent(), 104.0)
            }
            Dialog::Forget(i) => ("Remove", Act::ForgetYes(self.servers.get(*i).map(|s| s.domain.clone()).unwrap_or_default()), RED, 82.0),
            Dialog::Delete(id) => ("Delete", Act::DeleteYes(id.clone()), RED, 76.0),
            _ => return,
        };
        self.button(go, r(b.right() - 30.0 - gw, by, gw, 30.0), 13.6, c, WHITE, act);
        self.button("Cancel", r(b.right() - 38.0 - gw - 80.0, by, 80.0, 30.0), 13.6, bg3(), ink(), Act::CloseDialog);
    }

    /// A text file, read here.
    fn paint_text(&mut self, name: &str, t: &str, a: Rect) {
        let b = r(a.x + (a.w - 900f64.min(a.w - 40.0)) / 2.0, a.y + 24.0, 900f64.min(a.w - 40.0), a.h - 48.0);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.textc(name, b.x + 22.0, b.y + 26.0, st(16.0, 700).max(b.w - 90.0), strong());
        self.tool("close", r(b.right() - 44.0, b.y + 11.0, 30.0, 30.0), 20.0, muted(), Act::CloseDialog, "Close");
        let q = r(b.x + 14.0, b.y + 52.0, b.w - 28.0, b.h - 66.0);
        self.g.round(q, 8.0, bg0());
        // In slices of lines: a long file is never laid out all at once.
        let lines: Vec<&str> = t.lines().collect();
        let most = (lines.len() as f64 * 19.0 + 24.0 - q.h).max(0.0);
        self.text_scroll = self.text_scroll.min(most);
        self.g.push(q);
        let first = ((self.text_scroll - 12.0) / 19.0).floor().max(0.0) as usize;
        for (i, l) in lines.iter().enumerate().skip(first).take((q.h / 19.0) as usize + 2) { let l: String = l.replace('\t', "    ").chars().take(400).collect(); self.g.text(&l, q.x + 14.0, q.y + 12.0 + 19.0 * i as f64 - self.text_scroll, st(13.0, 400), ink()); }
        if most > 0.0 { let h = (q.h * q.h / (most + q.h)).max(30.0); self.g.round(r(q.right() - 7.0, q.y + (q.h - h) * self.text_scroll / most, 6.0, h), 3.0, bg3()); }
        self.g.pop();
    }

    pub fn presence(&self, s: &str, x: f64, y: f64, q: f64, back: Col) {
        match s {
            "online" => self.g.circle(x, y, q, GREEN),
            "idle" => self.g.moon(x, y, q, YELLOW, back),
            "invisible" => { self.g.circle(x, y, q, muted()); self.g.circle(x, y, q * 0.5, back); }
            _ => self.g.circle(x, y, q, muted()),
        }
    }
}

fn icon_file(domain: &str) -> std::path::PathBuf { util::cache_dir().join("server-icons").join(crate::net::host_port(domain).replace(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-', "_")) }
