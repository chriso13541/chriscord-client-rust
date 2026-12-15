//! The signed member list's page, and making invites. What's on it is worked
//! out in session/list.rs; this draws it and asks before anything serious.

use super::menu::{perm, say, Ask};
use super::settings::Pen;
use super::*;
use crate::util::Res;

/// What's being chosen on the page.
pub struct Chosen {
    pub page: Box<Page>,
    /// Who approves and how many, if it's been changed: (managers too, "1",
    /// "n" or "majority", n).
    rule: Option<(bool, &'static str, i64)>,
    /// Setting a list up, and who'll manage members.
    starting: bool, managers: HashSet<String>,
    busy: bool, why: bool, asked: HashSet<String>,
    /// An invite: for how many, for how long (minutes), and the link.
    uses: i64, minutes: i64, pub link: Option<(String, Json)>, copied: Option<Instant>, pub tick: Option<Instant>,
}
impl Default for Chosen { fn default() -> Chosen { Chosen { page: Default::default(), rule: None, starting: false, managers: HashSet::new(), busy: false, why: false, asked: HashSet::new(), uses: 1, minutes: 1440, link: None, copied: None, tick: None } } }
const USES: [(i64, &str); 5] = [(1, "1 person"), (5, "5 people"), (10, "10 people"), (25, "25 people"), (0, "No limit")];
const TIMES: [(i64, &str); 3] = [(60, "1 hour"), (1440, "1 day"), (10080, "7 days")];
fn needed(need: &str, n: i64, of: i64) -> i64 { match need { "majority" => of / 2 + 1, "n" => n, _ => 1 } }

impl App {
    pub fn got_list(&mut self, p: Box<Page>) {
        let (was, l) = (self.x.list.page.yours, &mut self.x.list);
        let fresh = l.page.state != p.state;
        l.page = p;
        let (n, state, mine) = (l.page.yours, l.page.state, l.page.owner);
        if n > was && !fresh && !matches!(self.dialog, Some(Dialog::List)) { self.toast(format!("{n} member list change{} to approve: the yellow bar at the top", if n == 1 { "" } else { "s" })); }
        // The list is required: the owner's app goes straight to it, once.
        if state == "none" && mine && self.dialog.is_none() && self.set.is_none() && !self.x.list.page.people.is_empty() && !self.x.list.page.problem.contains("too old") && self.x.list.asked.insert(self.domain.clone()) { self.open_list(); }
    }
    pub fn open_list(&mut self) {
        self.x.pop_scroll = 0.0;
        let l = &mut self.x.list;
        (l.rule, l.starting, l.busy, l.why) = (None, false, false, false);
        self.dialog = Some(Dialog::List);
        self.focus(None);
        self.send(Cmd::Look);
    }
    /// What there is to do about the list, over the chat.
    pub fn list_strip(&mut self, a: Rect) -> f64 {
        let p = &self.x.list.page;
        let t = match p.state {
            "none" if p.problem.contains("too old") => p.problem.clone(),
            "none" if p.owner => "Set up the signed member list: nobody’s app shares keys here until you do.".into(),
            "none" => "This server has no signed member list yet, so nobody’s app shares keys here. Its owner sets it up the next time they open it.".into(),
            "active" if p.yours > 0 => format!("{} member list change{} to approve", p.yours, if p.yours == 1 { "" } else { "s" }),
            _ => return 0.0,
        };
        let h = self.strip(a, &t, YELLOW);
        let b = r(a.x, a.y, a.w, h);
        if self.hot(b) { self.g.rect(b, fade(YELLOW, 0.08)); }
        self.hit(b, Act::Do("list-open", String::new()), Cursor::Hand, "Open the member list");
        h
    }

    fn list_ask(&mut self, what: &'static str, arg: impl Into<Json>, title: &str, text: String, go: &'static str, danger: bool) { self.ask(Ask { what, arg: arg.into(), title: title.into(), text, go, danger, ..Default::default() }, &[]); }
    fn list_send(&mut self, what: &'static str, a: impl Into<Json>) { self.x.list.busy = true; self.send(Cmd::List(what, a.into())); }
    /// A question about the list, answered yes.
    pub fn list_yes(&mut self, what: &'static str, arg: Json) {
        self.x.list.busy = true;
        self.send(match what {
            "list-remove" => Cmd::List("propose", crate::jobj! { "op": "remove", "key": arg }),
            "list-strict" => Cmd::List("propose", crate::jobj! { "op": "pqonly" }),
            "list-accept" => Cmd::List("accept", Json::Null),
            _ => Cmd::List("reject", arg),
        });
        self.dialog = Some(Dialog::List);
    }
    pub fn list_answer(&mut self, what: &str, got: Res<Json>) {
        self.x.list.busy = false;
        match got {
            Ok(j) if what == "invite" => { if j.b("waiting") { self.toast("The other approvers have to approve it first; the link works once they have"); } self.x.list.link = Some((self.domain.clone(), j)); }
            Ok(j) => { if what == "start" { self.x.list.starting = false; } self.x.list.rule = None; match j.str() { "done" => self.toast(if what == "start" { "The signed member list is on" } else { "Done: it’s on the list" }), "waiting" => self.toast("Proposed. The other approvers see it on their member list"), "rejected" => self.toast("Turned down"), _ => {} } }
            Err(e) => if matches!(self.dialog, Some(Dialog::List | Dialog::Invite)) { self.error = e; } else { self.toast(e) },
        }
        self.dirty = true;
    }
    pub fn list_do(&mut self, what: &str, arg: &str) -> bool {
        if !what.starts_with("list-") { return false; }
        self.error.clear();
        self.dirty = true;
        let who = self.x.list.page.members.iter().find(|m| m.key == arg).map(|m| m.name.clone()).unwrap_or_default();
        let (too, need, n) = self.chosen_rule();
        match what {
            "list-open" => self.open_list(),
            _ if self.x.list.busy => {}
            "list-approve" => self.list_send("approve", arg),
            "list-withdraw" => self.list_send("withdraw", arg),
            "list-reject" => self.list_ask("list-reject", arg, "Turn this change down?", "Once it can’t get the approvals it needs, it’s cleared away.".into(), "Turn down", true),
            "list-diff" => if let Some(j) = Json::parse(arg) { self.list_send("propose", j) },
            "list-manager" => { let on = !self.x.list.page.members.iter().any(|m| m.key == arg && m.manager); self.list_send("propose", crate::jobj! { "op": "manager", "key": arg, "on": on }); }
            "list-remove" => self.list_ask("list-remove", arg, &format!("Take {who} off the member list?"), "Nobody’s app gives them keys after this, and every channel they could read gets a new key.".into(), "Remove", true),
            "list-strict" => self.list_ask("list-strict", "", "Require quantum-safe signatures?", "From then on every change to the member list has to be signed with quantum-safe signatures too. Apps from before that can’t make changes here any more, and this can’t be turned off.".into(), "Require them", false),
            "list-accept" => self.list_ask("list-accept", "", "Trust the new member list?", "Only do this if the owner told you, somewhere you know is really them, that they started it over.".into(), "Trust it", true),
            "list-why" => self.x.list.why = !self.x.list.why,
            "list-who" => self.x.list.rule = Some((!arg.is_empty(), need, n)),
            "list-need" => self.x.list.rule = Some((too, match arg { "n" => "n", "majority" => "majority", _ => "1" }, n)),
            "list-n" => self.x.list.rule = Some((too, "n", (n + if arg == "+" { 1 } else { -1 }).clamp(1, 99))),
            "list-rule" => self.list_send("propose", crate::jobj! { "op": "policy", "policy": policy(too, need, n) }),
            "list-setup" => {
                let all = self.x.list.page.people.clone();
                self.x.list.managers = all.iter().filter(|p| p.2 == "member" && p.1 != self.me && self.user_can(&p.1, perm::KICK | perm::BAN)).map(|p| p.0.clone()).collect();
                (self.x.list.starting, self.x.list.rule) = (true, Some((true, "1", 2)));
                self.x.pop_scroll = 0.0;
            }
            "list-back" => { self.x.list.starting = false; self.x.list.rule = None; self.x.pop_scroll = 0.0; }
            "list-manages" => if !self.x.list.managers.remove(arg) { self.x.list.managers.insert(arg.into()); },
            "list-start" => { let m: Vec<Json> = self.x.list.managers.iter().map(Json::from).collect(); self.list_send("start", crate::jobj! { "policy": policy(too, need, n), "managers": m }); }
            "list-invite" => {
                if !self.can(perm::INVITE) { self.toast("You don’t have permission to create invites on this server"); return true; }
                if self.x.list.link.as_ref().is_some_and(|l| l.0 != self.domain || l.1.i("until") <= util::now()) { self.x.list.link = None; }
                self.dialog = Some(Dialog::Invite);
                self.focus(None);
            }
            "list-uses" => self.x.list.uses = arg.parse().unwrap_or(1),
            "list-time" => self.x.list.minutes = arg.parse().unwrap_or(1440),
            "list-make" => { let j = crate::jobj! { "uses": self.x.list.uses, "minutes": self.x.list.minutes }; self.list_send("invite", j); }
            "list-new" => self.x.list.link = None,
            "list-copy" => if let Some(u) = self.x.list.link.as_ref().map(|l| l.1.s("url")) { self.win.copy(&u); self.x.list.copied = Some(Instant::now()); },
            _ => {}
        }
        true
    }
    fn chosen_rule(&self) -> (bool, &'static str, i64) {
        let p = &self.x.list.page;
        self.x.list.rule.unwrap_or((p.managers_too, match p.need.as_str() { "n" => "n", "majority" => "majority", _ => "1" }, if p.need == "n" { p.n } else { 2 }))
    }

    // ── Drawing ──────────────────────────────────────────────────────────────

    pub fn paint_list(&mut self, a: Rect) {
        let w = 680f64.min(a.w - 40.0);
        let tall = self.measured(|s| s.list_body(0.0, 0.0, w - 60.0)) + 24.0;
        let b = r((a.mid().0 - w / 2.0).floor(), 0.0, w, (tall + 70.0).min(a.h - 48.0).floor());
        let b = r(b.x, (a.mid().1 - b.h / 2.0).floor(), b.w, b.h);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        self.g.text("Member list", b.x + 30.0, b.y + 24.0, st(19.2, 700), strong());
        self.tool("close", r(b.right() - 48.0, b.y + 20.0, 30.0, 30.0), 20.0, muted(), Act::CloseDialog, "Close");
        let v = r(b.x, b.y + 64.0, b.w, b.h - 70.0);
        self.x.pop_scroll = self.x.pop_scroll.clamp(0.0, (tall - v.h).max(0.0));
        let at = self.x.pop_scroll;
        self.g.push(v);
        self.list_body(b.x + 30.0, v.y - at, w - 60.0);
        self.g.pop();
        if tall > v.h + 1.0 { let k = (v.h * v.h / tall).max(30.0); self.g.round(r(b.right() - 9.0, v.y + (v.h - k) * at / (tall - v.h), 5.0, k), 2.5, bg3()); }
    }
    fn heads_up(&mut self, p: &mut Pen, bold: &str, t: &str, icon: &str, c: Col) {
        let all = format!("{bold} {t}");
        let l = self.g.layout(all.trim(), st(13.6, 400).wrap(p.w - 58.0, 20.0), &[(0..bold.len(), Mark::Bold)]);
        let b = r(p.x, p.y, p.w, l.h + 22.0);
        self.g.round(b, 8.0, fade(c, 0.12));
        self.g.border(b, 8.0, 1.0, fade(c, 0.5));
        self.g.icon(icon, b.x + 14.0, b.y + 11.0, 18.0, c);
        self.g.draw(&l, b.x + 43.0, b.y + 11.0, ink());
        p.y += b.h + 14.0;
    }
    /// A small button; gives where the next goes.
    fn pill(&mut self, x: f64, y: f64, t: &str, icon: &str, c: Col, act: Act) -> f64 {
        let l = self.g.layout(t, st(12.8, 600), &[]);
        let iw = if icon.is_empty() { 0.0 } else { 20.0 };
        let b = r(x, y, l.w + iw + 22.0, 28.0);
        let on = !self.x.list.busy;
        let k = if on { 1.0 } else { 0.5 };
        self.g.round(b, 6.0, if on && self.hot(b) { bg3() } else { bg2() });
        self.g.border(b, 6.0, 1.0, line());
        if iw > 0.0 { self.g.icon(icon, x + 10.0, b.mid().1 - 7.5, 15.0, fade(c, k)); }
        self.g.draw(&l, x + 11.0 + iw, b.mid().1 - l.h / 2.0, fade(c, k));
        if on { self.hit(b, act, Cursor::Hand, ""); }
        b.right() + 8.0
    }
    fn line_of(&mut self, p: &mut Pen, t: &str, size: f64, c: Col) { self.words(p, t, size, c); p.y += 2.0; }
    /// Who approves, and how many: gives whether that can work.
    fn rule_form(&mut self, p: &mut Pen, could: i64) -> bool {
        let (too, need, n) = self.chosen_rule();
        let h = self.tick(p.x, p.y, 150.0, "The owner", !too, true, say("list-who", ""));
        self.tick(p.x + 160.0, p.y, p.w - 160.0, "The owner and member managers", too, true, say("list-who", "1"));
        p.y += h + 12.0;
        self.tick(p.x, p.y, 150.0, "1 approval", need == "1", true, say("list-need", "1"));
        self.tick(p.x + 160.0, p.y, 130.0, &format!("{n} approvals"), need == "n", true, say("list-need", "n"));
        for (i, s) in ["-", "+"].into_iter().enumerate() { let b = r(p.x + 278.0 + 26.0 * i as f64, p.y - 2.0, 23.0, 23.0); self.g.round(b, 5.0, if self.hot(b) { bg3() } else { bg2() }); self.g.border(b, 5.0, 1.0, line()); self.g.centre(if s == "-" { "−" } else { s }, b, st(14.0, 700), ink()); self.hit(b, say("list-n", s), Cursor::Hand, ""); }
        self.tick(p.x + 350.0, p.y, p.w - 350.0, "A majority of them", need == "majority", true, say("list-need", "majority"));
        p.y += h + 10.0;
        let of = if too { could } else { 1 };
        let k = needed(need, n, of);
        let s = |n: i64| if n == 1 { "" } else { "s" };
        if k > of { self.line_of(p, &format!("There {} only {of} approver{}, so it can’t need {k}.", if of == 1 { "is" } else { "are" }, s(of)), 12.8, RED); } else { self.line_of(p, &format!("{of} approver{}; a change needs {k}. Removing people or access only ever needs one manager, and anyone can leave.", s(of)), 12.8, muted()); }
        p.y += 8.0;
        k <= of
    }
    fn kind_tag(&mut self, x: f64, cy: f64, kind: &str) -> f64 {
        if kind == "member" { return x; }
        let t = kind.to_uppercase();
        let l = self.g.layout(&t, st(9.6, 800), &[]);
        self.g.round(r(x, cy - 7.0, l.w + 9.0, 14.0), 3.0, accent());
        self.g.draw(&l, x + 4.5, cy - l.h / 2.0, WHITE);
        x + l.w + 17.0
    }

    /// Everything under the title; gives its height.
    fn list_body(&mut self, x: f64, y: f64, w: f64) -> f64 {
        let l = self.x.list.page.clone();
        let p = &mut Pen { x, y, w };
        if !self.error.is_empty() { p.y += self.problem(x, p.y, w); }
        match l.state {
            _ if self.x.list.starting && l.state == "none" => self.list_start(p, &l),
            "replaced" => {
                self.heads_up(p, "Nobody gets your keys here until this is sorted out.", &format!("{}.", l.problem), "gpp_maybe", RED);
                self.line_of(p, "If the owner started the list over on purpose (after losing their keys, say), ask them, not in this server but somewhere you know is really them, and compare its code:", 13.8, ink());
                p.y += 6.0;
                self.line_of(p, if l.code.is_empty() { "—" } else { &l.code }, 17.0, strong());
                p.y += 12.0;
                if !l.code.is_empty() { self.pill(p.x, p.y, "Trust the new list…", "", RED, say("list-accept", "")); p.y += 40.0; }
            }
            "none" => {
                self.heads_up(p, "Nobody’s app shares keys here yet.", if l.problem.is_empty() { "This server doesn’t have its signed member list yet." } else { &l.problem }, "gpp_maybe", YELLOW);
                self.line_of(p, "Every server needs a signed member list: the owner and the members who manage members sign every change to who can read what. The server can’t add anyone, and every app checks. Until the list exists, nobody can send or read messages, or hear anyone in a call.", 13.8, ink());
                p.y += 12.0;
                if l.owner && !l.people.is_empty() { self.main_button(p.x, p.y, "Set up the signed member list…", say("list-setup", ""), true, accent()); p.y += 44.0; }
                else if !l.owner { self.line_of(p, "The server’s owner sets it up the next time they open the server in Chriscord.", 13.2, muted()); }
            }
            "active" => self.list_on(p, &l),
            _ => self.line_of(p, "Checking this server’s member list…", 13.8, muted()),
        }
        p.y - y
    }

    fn list_on(&mut self, p: &mut Pen, l: &Page) {
        self.g.icon("verified_user", p.x, p.y + 1.0, 18.0, GREEN);
        let q = &mut Pen { x: p.x + 28.0, y: p.y, w: p.w - 28.0 };
        self.line_of(q, &format!("The list is on. Changes need {}.", l.approval), 14.08, ink());
        let t = format!("List code {}: everyone’s app should show the same.", l.code);
        let c = self.g.layout(&t, st(13.0, 400).wrap(q.w, 19.5), &[(10..10 + l.code.len(), Mark::Bold)]);
        self.g.draw(&c, q.x, q.y, muted());
        q.y += c.h + 2.0;
        if !l.rejected.is_empty() {
            let n = l.rejected.len();
            let y = q.y;
            self.line_of(q, &format!("{n} entr{} the server stored didn’t check out and {} ignored. {}", if n == 1 { "y" } else { "ies" }, if n == 1 { "was" } else { "were" }, if self.x.list.why { "Hide them" } else { "Which, and why" }), 13.0, muted());
            self.hit(r(q.x, y, q.w, q.y - y), say("list-why", ""), Cursor::Hand, "");
            if self.x.list.why { for w in &l.rejected { self.line_of(q, w, 12.4, muted()); } }
        }
        self.line_of(q, if l.strict { "Quantum-safe signatures only: a change counts only when it’s signed with both keys." } else { "Changes signed by older apps, without a quantum-safe signature, still count." }, 13.0, muted());
        p.y = q.y + 8.0;
        if l.may_strict { self.pill(q.x, p.y, "Require quantum-safe signatures…", "verified_user", ink(), say("list-strict", "")); p.y += 38.0; }
        p.y += 6.0;
        if !l.forks.is_empty() { self.heads_up(p, &format!("{} {} being shown a different member list.", l.forks.join(", "), if l.forks.len() == 1 { "is" } else { "are" }), "Their messages were sent with a list your app has never had. The server may be showing people different lists: compare list codes with them. An app on an older version works some entries out differently too, so check everyone is up to date.", "gpp_maybe", RED); }

        self.tag(p, "Waiting for approval");
        if l.waiting.is_empty() { self.line_of(p, "Nothing.", 13.4, muted()); }
        for x in &l.waiting {
            self.line_of(p, &x.what, 14.08, strong());
            if !x.note.is_empty() { self.line_of(p, &format!("“{}”", x.note), 13.0, ink()); }
            self.line_of(p, &x.by, 12.8, muted());
            if !x.bad.is_empty() { self.line_of(p, &x.bad, 12.8, RED); }
            let mut bx = p.x;
            if x.can { bx = self.pill(bx, p.y + 4.0, "Approve", "check", GREEN, say("list-approve", x.id.clone())); bx = self.pill(bx, p.y + 4.0, "Reject", "block", RED, say("list-reject", x.id.clone())); }
            if x.mine || x.clear { bx = self.pill(bx, p.y + 4.0, if x.mine { "Withdraw" } else { "Clear away" }, "close", RED, say("list-withdraw", x.id.clone())); }
            p.y += if bx > p.x { 46.0 } else { 12.0 };
        }
        p.y += 14.0;
        if l.manager {
            self.tag(p, "Where the server and the list disagree");
            if l.diffs.is_empty() { self.line_of(p, "They agree.", 13.4, muted()); }
            for d in &l.diffs {
                self.line_of(p, &d.text, 14.08, strong());
                self.line_of(p, &format!("{}: {}", if l.approver { "Approving would" } else { "Proposes" }, d.proposes), 12.8, muted());
                self.pill(p.x, p.y + 4.0, if l.approver { "Approve" } else { "Propose" }, "verified_user", if l.approver { GREEN } else { ink() }, say("list-diff", d.op.clone()));
                p.y += 46.0;
            }
            p.y += 14.0;
        }
        self.tag(p, &format!("Members — {}", l.members.len()));
        for m in &l.members {
            let row = r(p.x, p.y, p.w, 34.0);
            let cy = row.mid().1;
            self.g.rect(r(row.x, row.bottom(), row.w, 1.0), fade(line(), 0.6));
            let mut right = row.right();
            let mut button = |s: &mut App, t: &str, c: Col, act: Act| { let w = s.g.layout(t, st(12.8, 600), &[]).w + 22.0; s.pill(right - w, cy - 14.0, t, "", c, act); right -= w + 8.0; };
            if l.manager && !m.owner && !m.me { button(self, "Remove", RED, say("list-remove", m.key.clone())); }
            if l.approver && m.kind == "member" && !m.owner { button(self, if m.manager { "Not a manager" } else { "Make manager" }, ink(), say("list-manager", m.key.clone())); }
            let x = row.x + self.g.textc(&m.name, row.x, cy, st(14.08, 600).max(p.w * 0.4), strong()) + 8.0;
            let mut x = self.kind_tag(x, cy, &m.kind);
            if m.owner || m.manager { if m.owner { self.g.icon("crown", x, cy - 7.5, 14.0, YELLOW); x += 18.0; } x += self.g.textc(if m.owner { "Owner" } else { "Manager" }, x, cy, st(12.4, 600), muted()) + 10.0; }
            if !m.also.is_empty() && right - x > 40.0 { self.g.textc(&format!("+ {}", m.also), x, cy, st(12.4, 400).max(right - x - 8.0), muted()); }
            p.y += 35.0;
        }
        p.y += 20.0;
        if l.approver {
            self.tag(p, "Who approves changes");
            let ok = self.rule_form(p, l.could);
            let (too, need, n) = self.chosen_rule();
            if ok && (too != l.managers_too || need != l.need || (need == "n" && n != l.n)) { self.pill(p.x, p.y, if needed(&l.need, l.n, l.approvers) == 1 { "Save" } else { "Propose this" }, "verified_user", GREEN, say("list-rule", "")); p.y += 38.0; }
            p.y += 12.0;
        }
        self.tag(p, "History");
        for (what, by) in &l.history { self.line_of(p, what, 13.6, ink()); self.line_of(p, by, 12.4, muted()); p.y += 7.0; }
    }

    fn list_start(&mut self, p: &mut Pen, l: &Page) {
        self.line_of(p, "The list starts as the server has things now. Check it carefully: anyone on it can read the channels shown. After this, changes need approvals.", 13.8, ink());
        p.y += 14.0;
        self.tag(p, &format!("Members — {}", l.people.len()));
        for (k, n, kind) in &l.people {
            let cy = p.y + 14.0;
            let x = p.x + self.g.textc(n, p.x, cy, st(14.08, 600).max(p.w * 0.5), strong()) + 8.0;
            self.kind_tag(x, cy, kind);
            if kind == "member" && *n != self.me { let on = self.x.list.managers.contains(k); self.tick(p.x + p.w - 160.0, cy - 9.0, 160.0, "Manages members", on, false, say("list-manages", k.clone())); }
            p.y += 29.0;
        }
        p.y += 18.0;
        self.tag(p, "Channels");
        for (c, who) in &l.channels { self.line_of(p, c, 13.8, strong()); self.line_of(p, who, 12.8, muted()); p.y += 6.0; }
        self.line_of(p, "Channels you can’t see aren’t included: a manager who can see them approves them later.", 12.8, muted());
        p.y += 18.0;
        self.tag(p, "Who approves changes");
        let could = 1 + self.x.list.managers.len() as i64;
        let ok = self.rule_form(p, could) && !self.x.list.busy;
        p.y += 6.0;
        let w = self.main_button(p.x, p.y, if self.x.list.busy { "Signing…" } else { "Sign and turn on" }, say("list-start", ""), ok, accent());
        self.grey(p.x + w + 10.0, p.y, "Back", "", say("list-back", ""), true);
        p.y += 44.0;
    }

    pub fn paint_invite(&mut self, a: Rect) {
        let w = 460f64.min(a.w * 0.95);
        let h = self.measured(|s| s.invite_body(0.0, 0.0, w - 60.0));
        let b = r((a.mid().0 - w / 2.0).floor(), (a.mid().1 - (h + 98.0) / 2.0).floor(), w, h + 98.0);
        self.g.round(b, 12.0, bg1());
        self.g.border(b, 12.0, 1.0, line());
        self.hit(b, Act::None, Cursor::Arrow, "");
        let name = self.name.clone();
        self.g.text(&format!("Invite people to {name}"), b.x + 30.0, b.y + 26.0, st(19.2, 700).max(w - 100.0), strong());
        self.tool("close", r(b.right() - 48.0, b.y + 22.0, 30.0, 30.0), 20.0, muted(), Act::CloseDialog, "Close");
        self.invite_body(b.x + 30.0, b.y + 68.0, w - 60.0);
    }
    fn invite_body(&mut self, x: f64, y: f64, w: f64) -> f64 {
        let p = &mut Pen { x, y, w };
        if !self.error.is_empty() { p.y += self.problem(x, p.y, w); }
        if let Some((_, j)) = self.x.list.link.clone() {
            let b = r(p.x, p.y, p.w - 96.0, 37.0);
            self.g.round(b, 6.0, bg2());
            self.g.border(b, 6.0, 1.0, line());
            self.g.textc(j.get("url").str(), b.x + 12.0, b.mid().1, st(13.6, 400).max(b.w - 24.0), ink());
            let done = self.x.list.copied.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
            self.button(if done { "Copied" } else { "Copy" }, r(b.right() + 10.0, p.y + 1.0, 86.0, 35.0), 13.6, accent(), WHITE, say("list-copy", ""));
            p.y += 49.0;
            let left = (j.i("until") - util::now()).max(0);
            let t = if left >= 86400 { format!("{} day{}", left / 86400, if left / 86400 == 1 { "" } else { "s" }) } else if left >= 3600 { format!("{} h {} min", left / 3600, left % 3600 / 60) } else { format!("{}:{:02}", left / 60, left % 60) };
            self.line_of(p, &if left == 0 { "It has expired.".into() } else { format!("Expires in {t}{}", match j.i("uses") { 0 => String::new(), 1 => " · for 1 person".into(), n => format!(" · for {n} people") }) }, 13.0, muted());
            if j.b("waiting") { p.y += 4.0; self.line_of(p, "Waiting for the other approvers (on the member list). The link works once they’ve approved it.", 13.0, YELLOW); }
            p.y += 10.0;
            self.pill(p.x, p.y, "New link", "add", ink(), say("list-new", ""));
            p.y += 30.0;
            return p.y - y;
        }
        let on = self.x.list.page.state == "active";
        let how = self.x.list.page.approval.clone();
        self.line_of(p, &if on { format!("Whoever uses the link gets onto this server’s signed member list, with the channels everyone can read. It needs {how}.") } else { "Whoever uses the link can join for the next ten minutes. This server has no signed member list yet, so they can’t read anything until it does.".into() }, 13.6, muted());
        p.y += 14.0;
        if on {
            for (t, what, all, now) in [("How many people", "list-uses", &USES[..], self.x.list.uses), ("Works for", "list-time", &TIMES[..], self.x.list.minutes)] {
                self.tag(p, t);
                let mut bx = p.x;
                for (v, n) in all {
                    let l = self.g.layout(n, st(13.0, 600), &[]);
                    let b = r(bx, p.y, l.w + 20.0, 30.0);
                    self.g.round(b, 6.0, if *v == now { accent() } else if self.hot(b) { bg3() } else { bg2() });
                    if *v != now { self.g.border(b, 6.0, 1.0, line()); }
                    self.g.draw(&l, b.x + 10.0, b.mid().1 - l.h / 2.0, if *v == now { WHITE } else { ink() });
                    self.hit(b, say(what, v.to_string()), Cursor::Hand, "");
                    bx = b.right() + 6.0;
                }
                p.y += 46.0;
            }
        }
        let go = !self.x.list.busy;
        self.main_button(p.x, p.y, if go { "Create link" } else { "Creating…" }, say("list-make", ""), go, accent());
        p.y += 34.0;
        p.y - y
    }
    /// While a link's on show, its time runs down.
    pub fn list_wake(&self) -> Option<i32> { (matches!(self.dialog, Some(Dialog::Invite)) && self.x.list.link.is_some()).then_some(1000) }
}
fn policy(too: bool, need: &str, n: i64) -> Json { let mut j = crate::jobj! { "approvers": if too { "managers" } else { "owner" }, "need": need }; if need == "n" { j.set("n", n); } j }
