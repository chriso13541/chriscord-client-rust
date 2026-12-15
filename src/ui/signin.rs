//! The first screen: unlocking an account that's here, making one, bringing
//! one in from its key, and signing in to one that's online.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Which of the first screen's forms is showing.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Gate { #[default] Unlock, Create, Import, Online, Recover }

const USER: Box_ = Box_::S("on-user");
const PASS: Box_ = Box_::S("on-pass");
const KEY: Box_ = Box_::S("on-key");
const NEW: Box_ = Box_::S("on-new");
const NEW2: Box_ = Box_::S("on-new2");
const IMPORT: Box_ = Box_::S("im-pass");

/// Where a saved sign-in is kept, in words. Asking the keyring can take a
/// moment, so it's asked once, away from the window's thread.
static ABOUT: OnceLock<&'static str> = OnceLock::new();
pub fn find_out() { std::thread::spawn(|| { let _ = ABOUT.set(crate::remember::about()); }); }

impl App {
    /// The form's boxes, in order.
    fn gate_boxes(&self) -> &'static [Box_] {
        match self.x.gate { Gate::Unlock => &[Box_::Pass], Gate::Create => &[Box_::Name, Box_::New, Box_::Again], Gate::Import => &[IMPORT], Gate::Online => &[USER, PASS], Gate::Recover => &[USER, KEY, NEW, NEW2] }
    }
    pub fn show_gate(&mut self, g: Gate) {
        self.give_up();
        self.x.gate = g;
        self.error.clear();
        for (b, secret) in [(USER, false), (PASS, true), (KEY, false), (NEW, true), (NEW2, true), (IMPORT, true)] { self.need(b, secret, false); }
        let first = self.gate_boxes().iter().copied().find(|b| self.boxes[b].text.is_empty()).unwrap_or(self.gate_boxes()[0]);
        self.focus(Some(first));
    }
    /// Stops waiting for the email.
    fn give_up(&mut self) { self.x.stop.store(true, Ordering::Relaxed); if self.x.waiting.take().is_some() { self.busy = false; } }

    /// Enter, or the form's button.
    pub fn gate_go(&mut self) {
        if self.busy { return; }
        self.error.clear();
        let keep = self.x.keep;
        let t = |a: &App, b: Box_| a.boxes.get(&b).map(|f| f.text.clone()).unwrap_or_default();
        let wrong = match self.x.gate {
            Gate::Unlock => { let pass = self.field(Box_::Pass).take(); self.send(Cmd::Unlock { slug: self.picked.clone(), pass, keep }); None }
            Gate::Create => {
                let (name, pass) = (t(self, Box_::Name).trim().to_string(), t(self, Box_::New));
                if name.is_empty() { Some("Choose a username") } else if pass.is_empty() { Some("Choose a passphrase") } else if pass != t(self, Box_::Again) { Some("The passphrases don't match") }
                else { self.send(Cmd::Create { name, pass, keep }); None }
            }
            Gate::Import => match self.x.import.clone() {
                None => Some("Choose your account key first"),
                Some(from) => { self.send(Cmd::Import { from, pass: t(self, IMPORT), keep }); None }
            },
            Gate::Online => {
                let (user, pass) = (t(self, USER).trim().to_string(), t(self, PASS));
                if user.is_empty() { Some("Enter your username or email") } else if pass.is_empty() { Some("Enter your password") } else { self.online(user, pass, String::new()); None }
            }
            Gate::Recover => {
                let (user, key, pass) = (t(self, USER).trim().to_string(), t(self, KEY).trim().to_string(), t(self, NEW));
                if user.is_empty() { Some("Enter your username or email") } else if key.is_empty() { Some("Enter your recovery key") } else if pass.chars().count() < 10 { Some("Your new password needs at least 10 characters") } else if pass != t(self, NEW2) { Some("The passwords don't match") }
                else { self.online(user, pass, key); None }
            }
        };
        match wrong { Some(w) => self.error = w.into(), None => self.busy = true }
    }
    fn online(&mut self, user: String, pass: String, recovery: String) {
        self.x.stop = Arc::new(AtomicBool::new(false));
        self.send(Cmd::Online_ { user, pass, recovery, keep: self.x.keep, stop: self.x.stop.clone() });
    }
    pub fn gate_do(&mut self, what: &str, arg: &str) -> bool {
        match what {
            "keep" => { self.x.keep = !self.x.keep; self.prefs.set("keep", self.x.keep); self.save_prefs(); }
            "gate-cancel" => { self.give_up(); self.focus(Some(PASS)); }
            "gate-key" => { let w = if arg == "folder" { pick::What::Folder } else { pick::What::Files }; let post = self.post.clone(); std::thread::spawn(move || post(Note::Chosen("account-key", pick::ask(w, "", "").map(|v| v.into_iter().next())))); }
            _ => return false,
        }
        true
    }
    /// Tab, through this form's boxes.
    pub fn gate_tab(&mut self, back: bool) { let v = self.gate_boxes(); let i = v.iter().position(|b| Some(*b) == self.focus).unwrap_or(0); self.focus(Some(v[(i + if back { v.len() - 1 } else { 1 }) % v.len()])); }
    pub fn signed_in_boxes(&mut self) { for b in [Box_::Pass, Box_::New, Box_::Again, Box_::Name] { self.field(b).take(); } self.boxes.retain(|b, _| ![USER, PASS, KEY, NEW, NEW2, IMPORT].contains(b)); (self.x.import, self.x.waiting) = (None, None); }

    pub fn gate(&mut self, a: Rect) {
        let w = 420f64.min(a.w - 40.0);
        let c = r(a.x + ((a.w - w) / 2.0).floor(), a.y, w, 0.0);
        let h = self.measured(|s| s.gate_card(c));
        let c = r(c.x, a.y + ((a.h - h) / 2.0).max(8.0).floor(), w, h);
        self.g.round(c, 12.0, bg1());
        self.g.border(c, 12.0, 1.0, line());
        self.gate_card(c);
    }

    fn gate_card(&mut self, c: Rect) -> f64 {
        let (x, w, cx) = (c.x + 31.0, c.w - 62.0, c.mid().0);
        self.heading(cx, c.y + 33.0);
        let mut y = c.y + 119.0;
        let here = !self.accounts.is_empty();
        let gate = self.x.gate;
        if gate == Gate::Unlock {
            for s in self.accounts.clone().iter().take(4) { self.account_row(s, r(x, y, w, 52.0)); y += 58.0; }
            y += 8.0;
            y += self.problem(x, y, w);
            self.label("PASSPHRASE", x, y);
            self.input_box(Box_::Pass, r(x, y + 19.0, w, 37.0), "Unlock your account");
            y += 70.0;
            y += self.keep_tick(x, y, w);
            self.button(if self.busy { "Unlocking…" } else { "Unlock" }, r(x, y, w, 34.0), 13.6, accent(), WHITE, Act::GateGo);
            self.link_line("Not you? ", "Add another account", cx, y + 54.0, Act::Gate(Gate::Create));
            return y + 78.0 - c.y;
        }
        // Three ways in.
        let tw = w / 3.0;
        self.g.rect(r(x, y + 33.0, w, 1.0), line());
        for (i, (g, t)) in [(Gate::Create, "Create Account"), (Gate::Import, "Import Account"), (Gate::Online, "Sign In Online")].into_iter().enumerate() {
            let b = r(x + tw * i as f64, y, tw, 34.0);
            let on = g == gate || (g == Gate::Online && gate == Gate::Recover);
            self.g.centre(t, b, st(13.4, if on { 700 } else { 600 }), if on { accent() } else if self.hot(b) { ink() } else { muted() });
            if on { self.g.rect(r(b.x, b.bottom() - 2.0, b.w, 2.0), accent()); }
            self.hit(b, Act::Gate(g), Cursor::Hand, "");
        }
        y += 52.0;
        if let Some(mail) = self.x.waiting.clone() {
            let t = format!("This account hasn’t been used on this computer before, so we’ve sent a link to {mail}. Open it and confirm it’s you, and this carries on by itself.");
            let at = t.find(&mail).unwrap_or(0);
            let l = self.g.layout(&t, st(13.8, 400).wrap(w - 76.0, 20.0), &[(at..at + mail.len(), Mark::Bold), (at..at + mail.len(), Mark::Color(strong()))]);
            let b = r(x, y, w, l.h + 118.0);
            self.g.round(b, 8.0, bg2());
            self.g.border(b, 8.0, 1.0, line());
            self.g.icon("mark_email_unread", b.x + 16.0, b.y + 16.0, 28.0, accent());
            self.g.text("Check your email", b.x + 58.0, b.y + 14.0, st(15.0, 700), strong());
            self.g.draw(&l, b.x + 58.0, b.y + 38.0, ink());
            self.g.text("The link works for 15 minutes.", b.x + 58.0, b.y + 44.0 + l.h, st(12.5, 400), muted());
            let q = r(b.x + 58.0, b.bottom() - 44.0, 84.0, 30.0);
            self.g.round(q, 6.0, if self.hot(q) { lighten(bg3()) } else { bg3() });
            self.g.centre("Cancel", q, st(13.4, 600), ink());
            self.hit(q, Act::Do("gate-cancel", String::new()), Cursor::Hand, "");
            return b.bottom() + 30.0 - c.y;
        }
        y += self.problem(x, y, w);
        let rows: &[(Box_, &str, &str)] = match gate {
            Gate::Create => &[(Box_::Name, "USERNAME", "How you'll appear everywhere"), (Box_::New, "PASSPHRASE", "Protects your account key at rest"), (Box_::Again, "CONFIRM PASSPHRASE", "Type it again")],
            Gate::Import => &[(IMPORT, "PASSPHRASE", "The passphrase this key was created with")],
            Gate::Online => &[(USER, "USERNAME OR EMAIL", "Your chriscord.app username or email"), (PASS, "PASSWORD", "Your chriscord.app password")],
            _ => &[(USER, "USERNAME OR EMAIL", "Your chriscord.app username or email"), (KEY, "RECOVERY KEY", "ABCD-EFGH-…"), (NEW, "NEW PASSWORD", "At least 10 characters"), (NEW2, "CONFIRM NEW PASSWORD", "Type it again")],
        };
        if gate == Gate::Import {
            self.label("ACCOUNT KEY", x, y);
            let half = (w - 8.0) / 2.0;
            for (i, (t, a)) in [("Choose a file", "file"), ("Choose a folder", "folder")].into_iter().enumerate() { let b = r(x + (half + 8.0) * i as f64, y + 20.0, half, 34.0); self.button(t, b, 13.4, bg3(), ink(), Act::Do("gate-key", a.into())); }
            let t = self.x.import.as_ref().map_or("What Export Account made, or a .zip of it.".into(), |p| p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned());
            self.g.text(&t, x, y + 61.0, st(12.6, 400).max(w), if self.x.import.is_some() { GREEN } else { muted() });
            y += 90.0;
        }
        for (b, name, hint) in rows { self.label(name, x, y); self.input_box(*b, r(x, y + 20.0, w, 37.0), hint); y += 71.0; }
        let note = match gate { Gate::Online => "For an account you made online on another computer. The password also becomes this computer’s passphrase for it.", Gate::Recover => "You’ll get a new recovery key too — the one you used stops working.", _ => "" };
        if !note.is_empty() { let l = self.g.layout(note, st(12.6, 400).wrap(w, 18.0), &[]); self.g.draw(&l, x, y - 8.0, muted()); y += l.h + 6.0; }
        y += self.keep_tick(x, y, w);
        let t = match (gate, self.busy) { (Gate::Create, false) => "Create Account", (Gate::Create, _) => "Creating…", (Gate::Import, false) => "Import Account", (Gate::Import, _) => "Importing…", (Gate::Online, false) => "Sign In", (Gate::Online, _) => "Signing in…", (_, false) => "Recover Account", _ => "Recovering…" };
        self.button(t, r(x, y, w, 34.0), 13.6, accent(), WHITE, Act::GateGo);
        y += 54.0;
        match gate {
            Gate::Online => { self.link_line("Forgot your password? ", "Use your recovery key", cx, y, Act::Gate(Gate::Recover)); y += 24.0; }
            Gate::Recover => { self.link_line("", "Back to sign in with a password", cx, y, Act::Gate(Gate::Online)); y += 24.0; }
            _ => {}
        }
        if here { self.link_line("", "Back to sign in", cx, y, Act::Gate(Gate::Unlock)); y += 24.0; }
        y - c.y
    }

    fn account_row(&mut self, s: &Summary, b: Rect) {
        let on = s.slug == self.picked;
        self.g.round(b, 8.0, if on { bg2() } else { bg0() });
        self.g.border(b, 8.0, 1.0, if on { accent() } else if self.hot(b) { accent_dim() } else { line() });
        if !self.pics.contains_key(&s.slug) { let p = s.pfp.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|d| Image::decode(&d, 160.0)); self.pics.insert(s.slug.clone(), p.map_or(Pic::Failed, Pic::Got)); }
        let av = r(b.x + 11.0, b.y + 9.0, 34.0, 34.0);
        if let Some(Pic::Got(i)) = self.pics.get(&s.slug) { self.g.image(i, av, 17.0, 1.0); } else { self.avatar(&s.username, av.x, av.y, 34.0, 16.0, 1.0); }
        self.g.textc(&s.username, b.x + 55.0, b.mid().1, st(16.0, 600).max(b.w - 100.0), strong());
        if on { self.g.icon("check", b.right() - 30.0, b.mid().1 - 9.0, 18.0, accent()); }
        self.hit(b, Act::Pick(s.slug.clone()), Cursor::Hand, "");
    }

    fn keep_tick(&mut self, x: f64, y: f64, w: f64) -> f64 {
        let h = self.tick(x, y, w, "Keep me signed in on this computer", self.x.keep, false, Act::Do("keep", String::new()));
        let tip = ABOUT.get().copied().unwrap_or("Your account key is saved encrypted on this computer. Log out to undo.");
        self.hit(r(x, y, w.min(280.0), h), Act::Do("keep", String::new()), Cursor::Hand, tip);
        h + 14.0
    }

    pub fn link_line(&mut self, a: &str, b: &str, cx: f64, cy: f64, act: Act) {
        let s = st(13.28, 400);
        let (la, lb) = (self.g.layout(a, s, &[]), self.g.layout(b, s, &[]));
        let x = cx - (la.w + lb.w) / 2.0;
        self.g.draw(&la, x, cy - la.h / 2.0, muted());
        self.g.draw(&lb, x + la.w, cy - lb.h / 2.0, accent());
        self.hit(r(x + la.w, cy - 10.0, lb.w, 20.0), act, Cursor::Hand, "");
    }

    /// How tall something is: it's drawn where nothing shows or can be clicked.
    pub fn measured(&mut self, f: impl FnOnce(&mut App) -> f64) -> f64 { self.g.push(r(-9.0, -9.0, 0.0, 0.0)); let h = f(self); self.g.pop(); h }
}
