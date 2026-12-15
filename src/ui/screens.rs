//! Signing in, the server list, and the dialogs.

use super::*;

const TAGLINE: &str = "Self-hosted chat — your server, your rules.";

impl App {
    fn heading(&mut self, cx: f64, y: f64) {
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

    pub fn gate(&mut self, a: Rect) {
        let accounts = self.accounts.clone();
        let err = if self.error.is_empty() { 0.0 } else { self.g.layout(&self.error, st(13.6, 400).wrap(332.0, 18.0), &[]).h + 30.0 };
        let rows = accounts.len().min(4) as f64;
        let h = err + if self.creating { 404.0 + if accounts.is_empty() { 0.0 } else { 32.0 } } else { 291.0 + rows * 58.0 };
        let w = 420f64.min(a.w - 40.0);
        let c = r(a.x + ((a.w - w) / 2.0).floor(), a.y + ((a.h - h) / 2.0).floor(), w, h);
        self.g.round(c, 12.0, bg1());
        self.g.border(c, 12.0, 1.0, line());
        let (x, w) = (c.x + 31.0, c.w - 62.0);
        self.heading(c.mid().0, c.y + 33.0);
        let mut y = c.y + 119.0;
        if self.creating {
            y += self.problem(x, y, w);
            for (b, name, hint) in [(Box_::Name, "USERNAME", "How you'll appear everywhere"), (Box_::New, "PASSPHRASE", "Protects your account key at rest"), (Box_::Again, "CONFIRM PASSPHRASE", "Type it again")] {
                self.label(name, x, y);
                self.input_box(b, r(x, y + 20.0, w, 37.0), hint);
                y += 71.0;
            }
            self.button(if self.busy { "Creating…" } else { "Create Account" }, r(x, y + 6.0, w, 30.0), 13.6, accent(), WHITE, Act::Create);
            if !accounts.is_empty() { self.link_line("Already have one? ", "Sign in", c.mid().0, y + 60.0, Act::ShowCreate(false)); }
            return;
        }
        for s in accounts.iter().take(4) {
            let (b, on) = (r(x, y, w, 52.0), s.slug == self.picked);
            self.g.round(b, 8.0, if on { bg2() } else { bg0() });
            self.g.border(b, 8.0, 1.0, if on { accent() } else if self.hot(b) { accent_dim() } else { line() });
            if !self.pics.contains_key(&s.slug) { let p = s.pfp.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|d| Image::decode(&d, 160.0)); self.pics.insert(s.slug.clone(), p.map_or(Pic::Failed, Pic::Got)); }
            let av = r(x + 11.0, y + 9.0, 34.0, 34.0);
            if let Some(Pic::Got(i)) = self.pics.get(&s.slug) { self.g.image(i, av, 17.0, 1.0); } else { self.avatar(&s.username, av.x, av.y, 34.0, 16.0, 1.0); }
            self.g.textc(&s.username, x + 55.0, b.mid().1, st(16.0, 600).max(w - 100.0), strong());
            if on { self.g.icon("check", b.right() - 30.0, b.mid().1 - 9.0, 18.0, accent()); }
            self.hit(b, Act::Pick(s.slug.clone()), Cursor::Hand, "");
            y += 58.0;
        }
        y += 8.0 + self.problem(x, y + 8.0, w);
        self.label("PASSPHRASE", x, y);
        self.input_box(Box_::Pass, r(x, y + 19.0, w, 37.0), "Unlock your account");
        self.button(if self.busy { "Unlocking…" } else { "Unlock" }, r(x, y + 74.0, w, 30.0), 13.6, accent(), WHITE, Act::Unlock);
        self.link_line("Not you? ", "Create another account", c.mid().0, y + 128.0, Act::ShowCreate(true));
    }

    fn link_line(&mut self, a: &str, b: &str, cx: f64, cy: f64, act: Act) {
        let s = st(13.28, 400);
        let (la, lb) = (self.g.layout(a, s, &[]), self.g.layout(b, s, &[]));
        let x = cx - (la.w + lb.w) / 2.0;
        self.g.draw(&la, x, cy - la.h / 2.0, muted());
        self.g.draw(&lb, x + la.w, cy - lb.h / 2.0, accent());
        self.hit(r(x + la.w, cy - 10.0, lb.w, 20.0), act, Cursor::Hand, "");
    }

    pub fn server_list(&mut self, a: Rect) {
        let w = 480f64.min(a.w - 40.0);
        let (x, cx) = (a.x + ((a.w - w) / 2.0).floor(), a.mid().0);
        self.heading(cx, a.y + 40.0);
        let mut y = a.y + 134.0;
        for (i, s) in self.servers.clone().iter().enumerate() {
            let c = r(x, y, w, 87.0);
            if c.bottom() > a.bottom() - 110.0 && i > 0 { self.g.centre(&format!("…and {} more", self.servers.len() - i), r(x, y, w, 24.0), st(13.0, 400), muted()); y += 30.0; break; }
            self.hit(c, Act::Server(i), Cursor::Arrow, "");
            self.g.round(c, 10.0, bg1());
            self.g.border(c, 10.0, 1.0, if self.hot(c) { accent_dim() } else { line() });
            self.server_icon(&s.name, r(x + 20.0, y + 21.0, 44.0, 44.0), 22.0, 20.8);
            let tw = w - 76.0 - 150.0;
            self.g.text(&s.name, x + 76.0, y + 17.0, st(16.0, 700).max(tw), strong());
            self.g.text(&s.domain, x + 76.0, y + 38.5, st(12.48, 400).max(tw), muted());
            self.g.text(&format!("@{}", s.user), x + 76.0, y + 55.0, st(12.0, 400).max(tw), accent());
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
    }

    pub fn server_icon(&mut self, name: &str, a: Rect, q: f64, font: f64) {
        self.g.round(a, q, avatar_colour(name));
        let f: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        self.g.centre(&f, a, st(font, 700), WHITE);
    }

    pub fn paint_dialog(&mut self, d: &Dialog, a: Rect) {
        if let Dialog::Status = d { return self.status_menu(a); }
        if let Dialog::Profile(u, at) = d { self.links.clear(); return self.paint_profile(u, *at, a); }
        if let Dialog::Emoji(to, from) = d { self.links.clear(); return self.paint_picker(a, to, *from); }
        self.hits.clear(); // nothing behind it can be clicked
        self.links.clear();
        self.g.rect(a, 0x00000000 | if matches!(d, Dialog::Picture(_)) { 0xd9 } else { 0x99 });
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        match d {
            Dialog::Ask(q) => return self.paint_ask(q, a),
            Dialog::Programs => return self.paint_programs(a),
            Dialog::Token { title, text, token, link, saved, ok } => return self.paint_token(title, text, token, link, saved, *ok, a),
            Dialog::Text(name, t) => return self.paint_text(name, t, a),
            _ => {}
        }
        if let Dialog::Picture(k) = d {
            let Some((Pic::Got(i), at)) = self.files.get_mut(k) else { return };
            *at = Instant::now();
            let s = ((a.w - 80.0) / i.w).min((a.h - 80.0) / i.h).min(1.5);
            let (w, h) = (i.w * s, i.h * s);
            return self.g.image(i, r(a.mid().0 - w / 2.0, a.mid().1 - h / 2.0, w, h), 4.0, 1.0);
        }
        let w = 420f64.min(a.w * 0.95);
        let (title, text, h) = match d {
            Dialog::Add => ("Add a Server", "Enter the address its owner gave you.".to_string(), 288.0),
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
                let mut y = b.y + 96.0;
                y += self.problem(x, y, w);
                self.label("SERVER ADDRESS", x, y);
                self.input_box(Box_::Addr, r(x, y + 19.0, w, 37.0), "chat.example.com or 192.168.1.10:7070");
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

    fn status_menu(&mut self, a: Rect) {
        self.hit(a, Act::CloseDialog, Cursor::Arrow, "");
        let b = r(a.x + 64.0, a.bottom() - 74.0 - 124.0, 210.0, 118.0);
        self.g.round(b, 8.0, bg2());
        self.g.border(b, 8.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        for (i, (s, name)) in [("online", "Online"), ("idle", "Away"), ("invisible", "Invisible")].into_iter().enumerate() {
            let x = r(b.x + 6.0, b.y + 6.0 + 36.0 * i as f64, b.w - 12.0, 34.0);
            let hot = self.hot(x);
            if hot || self.status == s { self.g.round(x, 5.0, bg3()); }
            let (dx, dy) = (x.x + 16.0, x.mid().1);
            self.presence(s, dx, dy, 5.0, if hot || self.status == s { bg3() } else { bg2() });
            self.g.textc(name, x.x + 32.0, dy, st(14.4, 400), if self.status == s { strong() } else { ink() });
            self.hit(x, Act::SetStatus(s), Cursor::Hand, "");
        }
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
