//! Running the signed member list from here: what's waiting, where it and
//! the server disagree, approving, inviting, and starting one. A port of
//! roster_app.go's second half and what the Go client's page works out from
//! it. What a change may do is decided in roster.rs, the same for everyone.

use super::*;
use crate::roster::{new_op, Proposal};
use std::collections::BTreeSet;

/// The list as the window shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// "loading", "none", "active" or "replaced".
    pub state: &'static str, pub problem: String,
    /// What everyone's app should show the same.
    pub code: String,
    /// You're the server's owner; approve changes; may propose and remove.
    pub owner: bool, pub approver: bool, pub manager: bool,
    pub managers_too: bool, pub need: String, pub n: i64, /** How many approve now, and would with the managers. */ pub approvers: i64, pub could: i64, pub approval: String,
    pub strict: bool, pub may_strict: bool,
    pub rejected: Vec<String>, pub forks: Vec<String>,
    pub waiting: Vec<Waiting>, pub diffs: Vec<Diff>, pub members: Vec<Row>, /** (what, when and by whom) */ pub history: Vec<(String, String)>,
    /// How many of those are yours to approve.
    pub yours: usize,
    /// What a new list would start as: people (key, name, kind), and each
    /// channel with who reads it.
    pub people: Vec<(String, String, String)>, pub channels: Vec<(String, String)>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waiting { pub id: String, pub what: String, pub note: String, pub by: String, /** Why it can't go through, if it can't. */ pub bad: String, pub can: bool, pub mine: bool, pub clear: bool }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff { pub text: String, pub proposes: String, pub op: String, plugin: bool }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row { pub key: String, pub name: String, pub kind: String, pub owner: bool, pub manager: bool, pub me: bool, /** Channels given to them by name. */ pub also: String }

/// What the server says of who sees what (only what it claims).
#[derive(Default)]
pub struct View { members: Vec<(String, String, String)>, bots: Option<HashSet<String>>, boards: BTreeMap<String, BTreeSet<String>> }

fn approval_text(managers: bool, need: &str, n: i64) -> String {
    let who = if managers { "the owner and member managers" } else { "the owner" };
    match (need, n) { ("majority", _) => format!("approval from a majority of {who}"), ("n", n) if n > 1 => format!("{n} approvals from {who}"), _ => format!("1 approval from {who}") }
}
fn code(head: &str) -> String { if head.len() < 12 { String::new() } else { format!("{}-{}-{}", &head[..4], &head[4..8], &head[8..12]).to_uppercase() } }

/// Asks the server who it says can see each channel.
fn view(base: &str, token: &str, boards: &[String]) -> Json {
    let mut http = Http::new(base, token);
    let mut v = jobj! { "boards": Json::obj() };
    if let Ok(b) = http.get("/api/bots") { v.set("bots", b.get("bots").clone()); }
    for b in boards { if let Ok(r) = http.get(&format!("/api/boards/{}/keys", pct(b))) { v.at("boards").set(b, r.get("members").arr().iter().map(|m| jobj! { "k": m.s("public_key").to_lowercase(), "u": m.s("username") }).collect::<Vec<_>>()); } }
    v
}
impl View {
    fn read(j: &Json) -> View {
        let kinds: HashMap<String, &str> = j.get("bots").arr().iter().map(|b| (b.s("public_key").to_lowercase(), if b.b("plugin") { "plugin" } else { "bot" })).collect();
        let mut v = View { bots: (!j.get("bots").is_null()).then(|| kinds.keys().cloned().collect()), ..Default::default() };
        for (b, ms) in j.get("boards").fields() {
            let mut ks = BTreeSet::new();
            for m in ms.arr() {
                let k = m.s("k");
                if unhex_n::<32>(&k).is_none() { continue; }
                if !v.members.iter().any(|x| x.0 == k) { v.members.push((k.clone(), m.s("u"), kinds.get(&k).unwrap_or(&"member").to_string())); }
                ks.insert(k);
            }
            v.boards.insert(b.clone(), ks);
        }
        v.members.sort_by_key(|m| m.1.to_lowercase());
        v
    }
    fn kind(&self, k: &str) -> &str { self.members.iter().find(|m| m.0 == k).map_or("", |m| m.2.as_str()) }
}

/// Names for keys and channels.
struct Names<'a> { r: Option<&'a Roster>, v: &'a View, boards: &'a HashMap<String, (String, bool)> }
impl Names<'_> {
    fn who(&self, k: &str) -> String {
        self.v.members.iter().find(|m| m.0 == k).map(|m| m.1.clone()).or_else(|| self.r?.members.get(k).map(|m| m.name.clone())).filter(|n| !n.is_empty()).unwrap_or_else(|| if k.is_empty() { "?".into() } else { format!("{}…", k.get(..8).unwrap_or(k)) })
    }
    fn all<'b>(&self, ks: impl IntoIterator<Item = &'b String>) -> String { ks.into_iter().map(|k| self.who(k)).collect::<Vec<_>>().join(", ") }
    fn board(&self, b: &str) -> String { match self.boards.get(b) { Some((n, true)) => format!("the {n} voice channel"), Some((n, _)) => format!("#{n}"), None if b == PRESENCE => "everyone’s status".into(), None => "a channel you can’t see".into() } }
    fn chans(&self, bs: &[String]) -> String { bs.iter().map(|b| self.board(b)).collect::<Vec<_>>().join(", ") }
    /// A change, in words.
    fn tell(&self, o: &Op) -> String {
        let s = |n: i64| if n == 1 { "" } else { "s" };
        match o.op.as_str() {
            "start" => format!("{} turned the signed member list on", self.who(&o.by)),
            "add" => format!("Add {}{}{}", if o.name.is_empty() { self.who(&o.key) } else { o.name.clone() }, if matches!(o.kind.as_str(), "" | "member") { String::new() } else { format!(" (a {})", o.kind) }, if o.boards.is_empty() { String::new() } else { format!(", reading {}", self.chans(&o.boards)) }),
            "join" => format!("{} joined with an invite", if o.name.is_empty() { self.who(&o.by) } else { o.name.clone() }),
            "remove" => if o.key == o.by { format!("{} left", self.who(&o.key)) } else { format!("Remove {}", self.who(&o.key)) },
            "access" => {
                let mut p = vec![];
                match o.all { Some(true) => p.push("everyone can read it".to_string()), Some(false) => p.push("no longer everyone’s".into()), None => {} }
                if !o.add.is_empty() { p.push(format!("let {} read it", self.all(&o.add))); }
                if !o.remove.is_empty() { p.push(format!("take {} off it", self.all(&o.remove))); }
                format!("{}: {}", capital(&self.board(&o.board)), if p.is_empty() { "no change".into() } else { p.join("; ") })
            }
            "manager" => if o.on == Some(true) { format!("Make {} a member manager", self.who(&o.key)) } else { format!("{} stops managing members", self.who(&o.key)) },
            "policy" => format!("Approvals: {}", o.policy.as_ref().map(|p| approval_text(p.approvers == "managers", &p.need, p.n)).unwrap_or_default()),
            "invite" => { let i = o.invite.clone().unwrap_or_default(); format!("New invite: {}{}{}", if i.uses == 0 { "no limit".into() } else { format!("{} use{}", i.uses, s(i.uses)) }, if i.expires == 0 { String::new() } else { format!(", until {}", util::short_date(i.expires)) }, if i.boards.is_empty() { String::new() } else { format!(", with {}", self.chans(&i.boards)) }) }
            "uninvite" => "Revoke an invite".into(),
            "owner" => format!("Hand the server to {}", self.who(&o.key)),
            "pqonly" => "Quantum-safe signatures only, from here on".into(),
            x => x.into(),
        }
    }
    /// Where the server and the list disagree, as changes to propose.
    fn diffs(&self, r: &Roster) -> Vec<Diff> {
        let mut out = vec![];
        let mut add = |text: String, op: Json, plugin: bool| {
            let body = op.to_string();
            out.push(Diff { text, proposes: Op::read(&body).map(|o| self.tell(&o)).unwrap_or_default(), op: body, plugin });
        };
        let kind = |k: &str| r.members.get(k).map_or(self.v.kind(k), |m| m.kind.as_str()).to_string();
        let keys = |v: Vec<&String>| v.into_iter().map(Json::from).collect::<Vec<_>>();
        // On the server, not on the list: they can't read anything yet.
        // (Plugins aren't given channels for it: they don't need any.)
        for (k, n, what) in &self.v.members {
            if r.members.contains_key(k) { continue; }
            let bs: Vec<&String> = if what == "plugin" { vec![] } else { self.v.boards.iter().filter(|(b, ks)| *b != PRESENCE && ks.contains(k) && !(what == "member" && r.open_to_all(b))).map(|x| x.0).collect() };
            add(format!("{n} is on the server but not on the list, so nobody’s app gives them keys"), jobj! { "op": "add", "key": k, "kind": what, "name": n, "boards": keys(bs) }, false);
        }
        // Bots and plugins the server no longer has.
        if let Some(there) = &self.v.bots {
            for m in r.members.values().filter(|m| m.kind != "member" && !there.contains(&m.key)) { add(format!("{} ({}) was removed from the server but is still on the list", self.who(&m.key), m.kind), jobj! { "op": "remove", "key": &m.key }, m.kind == "plugin"); }
        }
        for (b, ks) in self.v.boards.iter().filter(|b| b.0 != PRESENCE) {
            let Some((all, readers)) = r.access(b) else {
                let everyone = self.v.members.iter().filter(|m| m.2 == "member").all(|m| ks.contains(&m.0));
                let rs = ks.iter().filter(|k| r.members.contains_key(*k) && kind(k) != "plugin" && !(everyone && self.v.kind(k) == "member")).collect();
                add(format!("{} isn’t on the list yet, so nobody can {} in it", capital(&self.board(b)), if self.boards.get(b).is_some_and(|x| x.1) { "talk" } else { "send" }), jobj! { "op": "access", "board": b, "all": everyone, "add": keys(rs) }, false);
                continue;
            };
            let more: Vec<&String> = ks.iter().filter(|k| r.members.contains_key(*k) && !r.can_read(k, b) && kind(k) != "plugin").collect();
            if !more.is_empty() { add(format!("The server lets {} see {}; the list doesn’t", self.all(more.iter().copied()), self.board(b)), jobj! { "op": "access", "board": b, "add": keys(more) }, false); }
            let _ = all;
            let gone: Vec<&String> = readers.iter().filter(|k| !ks.contains(*k)).collect();
            if !gone.is_empty() { add(format!("The list lets {} read {}; the server doesn’t show them there any more", self.all(gone.iter().copied()), self.board(b)), jobj! { "op": "access", "board": b, "remove": keys(gone) }, false); }
        }
        out
    }
}

impl Core {
    fn page(&mut self) -> Page {
        let Core { live: Some(l), pins, id: Some(id), .. } = self else { return Page::default() };
        let s = &l.list;
        let mut p = Page { state: match s.state { ListState::Loading => "loading", ListState::None => "none", ListState::Active => "active", ListState::Replaced => "replaced" }, problem: s.problem.clone(), owner: !l.owner.is_empty() && l.owner == l.me, ..Default::default() };
        p.forks = s.forks.iter().cloned().collect();
        p.forks.sort();
        let n = Names { r: s.r.as_ref(), v: &l.view, boards: &l.names };
        if s.state == ListState::None {
            p.people = n.v.members.clone();
            p.channels = start_access(n.v).into_iter().map(|(b, all, rs)| (capital(&n.board(&b)), match (all, rs.is_empty()) { (true, true) => "Everyone".into(), (true, _) => format!("Everyone and {}", n.all(&rs)), (_, true) => "Nobody".into(), _ => n.all(&rs) })).collect();
        }
        let Some(r) = &s.r else { return p };
        (p.code, p.strict, p.rejected) = (code(&r.head), r.strict, r.why.clone());
        (p.managers_too, p.need, p.n) = (r.policy.approvers == "managers", r.policy.need.clone(), r.policy.n.max(1));
        p.approvers = r.approvers().len() as i64;
        p.could = 1 + r.managers.iter().filter(|k| **k != r.owner).count() as i64;
        p.approval = approval_text(p.managers_too, &p.need, p.n);
        if s.state != ListState::Active { return p; }
        (p.approver, p.manager) = (r.approvers().contains(&id.id), r.can_manage(&id.id));
        p.may_strict = p.approver && !r.strict;
        for x in &s.proposals {
            let t = r.consider(&x.entry, pins);
            if t.op.id.is_empty() { continue; }
            if t.op.op == "pqonly" { p.may_strict = false; }
            let (signers, no) = (x.entry.signers(), x.rejecters());
            let no: BTreeSet<String> = no.into_iter().filter(|k| r.approvers().contains(k)).collect();
            let (down, stuck, mine) = (r.turned_down(&no), t.stuck(), t.op.by == id.id);
            let mut by = format!("Proposed by {} · {} of {} approval{}", n.who(&t.op.by), t.approvals, t.needed, if t.needed == 1 { "" } else { "s" });
            if !signers.is_empty() { by += &format!(" ({})", n.all(&signers)); }
            if !no.is_empty() { by += &format!(" · turned down by {}", n.all(&no)); }
            let can = p.approver && !signers.contains(&id.id) && !no.contains(&id.id) && !down && !stuck;
            p.yours += (can && !t.ready) as usize;
            p.waiting.push(Waiting { id: t.op.id.clone(), what: n.tell(&t.op), note: t.op.note.clone(), by, bad: if down { "Turned down".into() } else if stuck { format!("Can’t go through: {}", t.problem) } else { String::new() }, can, mine, clear: p.owner && !mine && (down || stuck) });
        }
        if p.manager && !n.v.boards.is_empty() { p.diffs = n.diffs(r); p.yours += p.diffs.iter().filter(|d| !d.plugin).count(); }
        p.members = r.members.values().map(|m| Row { key: m.key.clone(), name: n.who(&m.key), kind: m.kind.clone(), owner: m.key == r.owner, manager: r.managers.contains(&m.key), me: m.key == id.id, also: r.boards().iter().filter(|b| r.access(b).is_some_and(|a| a.1.contains(&m.key))).map(|b| n.board(b)).collect::<Vec<_>>().join(", ") }).collect();
        p.members.sort_by_key(|m| m.name.to_lowercase());
        p.history = r.changes.iter().rev().take(30).map(|(o, by)| (n.tell(o), format!("{} · signed by {}{}", util::short_date(o.at), n.all(by.iter().filter(|k| r.members.contains_key(*k) || **k == o.by)), if o.op == "join" { " with the invite" } else { "" }))).collect();
        p
    }
    pub(super) fn show_list(&mut self) {
        if self.behind || self.live.is_none() { return; }
        let p = self.page();
        self.ui(Ev::List(Box::new(p)));
    }
    /// Has the server's side looked up, off this thread; `view_came` takes it.
    pub(super) fn look(&mut self) {
        if self.behind { return; }
        let Some(l) = &self.live else { return };
        let (no, tx, base, token) = (l.no, self.tx.clone(), l.http.base.clone(), l.http.token.clone());
        let boards: Vec<String> = l.names.keys().cloned().chain([PRESENCE.to_string()]).collect();
        let _ = std::thread::Builder::new().name("view".into()).spawn(move || { let _ = tx.send(Cmd::Viewed(no, view(&base, &token, &boards))); });
    }
    /// Whether it's worth looking: only those who'd do something about it.
    pub(super) fn look_soon(&mut self) {
        let mine = self.id.as_ref().map(|i| i.id.clone()).unwrap_or_default();
        let Some(l) = &mut self.live else { return };
        if l.list.r.as_ref().is_some_and(|r| r.can_manage(&mine)) || l.list.state == ListState::None { l.view_at = Some(Instant::now() + Duration::from_millis(800)); }
    }
    pub(super) fn view_came(&mut self, no: u64, j: &Json) {
        let Some(l) = self.live.as_mut().filter(|l| l.no == no) else { return };
        l.view = View::read(j);
        let p = self.page();
        self.ui(Ev::List(Box::new(p.clone())));
        // What looks after itself, once each: a plugin that's gone from the
        // server comes off, and changes that can't happen any more are
        // cleared away by whoever proposed them, or the owner.
        let l = self.live.as_mut().unwrap();
        let gone: Vec<String> = p.diffs.iter().filter(|d| d.plugin && l.tidied.insert(d.op.clone())).map(|d| d.op.clone()).collect();
        let over: Vec<String> = p.waiting.iter().filter(|w| (w.mine || p.owner) && (w.bad == "Turned down" || ["a repeat", "for a different member list", "already a member", "not a member"].iter().any(|x| w.bad.ends_with(&format!(": {x}")))) && l.tidied.insert(w.id.clone())).map(|w| w.id.clone()).collect();
        let strict = l.want_strict && p.state == "active" && p.may_strict && l.list.r.as_ref().is_some_and(|r| self.id.as_ref().is_some_and(|i| i.id == r.owner)) && l.tidied.insert("strict".into());
        for op in gone { if let Err(e) = self.propose(&Json::parse(&op).unwrap_or_default()) { log!("roster: taking off a removed plugin: {e}"); } }
        for id in over { let _ = self.list_do("withdraw", &id.as_str().into()); }
        if strict { match self.propose(&jobj! { "op": "pqonly", "note": "This server refuses the old sign-in, so its member list takes quantum-safe signatures only from here on." }) { Ok(s) => log!("roster: making the list quantum-safe only: {s}"), Err(e) => log!("roster: making the list quantum-safe only: {e}") } }
    }

    /// Into the list if it's ready, or waiting for the others' approval.
    fn submit(&mut self, e: Entry) -> Res<&'static str> {
        let Core { live: Some(l), pins, .. } = self else { return Err("not connected".into()) };
        let t = l.list.r.as_ref().filter(|_| l.list.state == ListState::Active).ok_or("this server's member list isn't on (or doesn't check out)")?.consider(&e, pins);
        if !t.ready && t.stuck() { return Err(t.problem); }
        l.http.json("POST", if t.ready { "/api/roster" } else { "/api/roster/proposals" }, Some(&e.to_json())).map_err(|e| e.msg)?;
        self.refresh_list();
        Ok(if t.ready { "done" } else { "waiting" })
    }
    fn propose(&mut self, j: &Json) -> Res<&'static str> {
        self.refresh_list(); // against the list as it is now
        let (Some(l), Some(me)) = (&self.live, &self.id) else { return Err("not connected".into()) };
        let r = l.list.r.as_ref().ok_or("this server's member list isn't on (or doesn't check out)")?;
        let mut op = new_op(&r.id, me, j.get("op").str());
        for (k, v) in j.fields() { if !matches!(k.as_str(), "op" | "v" | "id" | "at" | "by" | "roster") { op.set(k, v.clone()); } }
        let e = Entry::new(&op, me);
        self.submit(e)
    }
    fn waiting_change(&self, id: &str) -> Res<Proposal> {
        let (Some(l), Some(me)) = (&self.live, &self.id) else { return Err("not connected".into()) };
        let p = l.list.proposals.iter().find(|p| Op::read(&p.entry.body).is_ok_and(|o| o.id == id)).cloned().ok_or("that change isn't waiting any more")?;
        if !l.list.r.as_ref().is_some_and(|r| r.approvers().contains(&me.id)) { return Err("you're not one of this server's approvers".into()); }
        Ok(p)
    }

    /// Something asked for on the member list's page. Gives "done",
    /// "waiting", "rejected" or (an invite) the link.
    pub(super) fn list_do(&mut self, what: &str, a: &Json) -> Res<Json> {
        match what {
            "propose" => self.propose(a).map(Json::from),
            "approve" => {
                let mut p = self.waiting_change(a.str())?;
                let me = self.id.as_ref().unwrap();
                p.entry.sign(me);
                let mine = p.entry.sigs.iter().find(|s| s.key == me.id).cloned().unwrap_or_default();
                let Core { live: Some(l), pins, .. } = self else { return Err("not connected".into()) };
                let t = l.list.r.as_ref().ok_or("there's no member list")?.consider(&p.entry, pins);
                if t.ready { return self.submit(p.entry).map(Json::from); }
                if t.stuck() { return Err(t.problem); }
                l.http.json("POST", &format!("/api/roster/proposals/{}/sign", pct(a.str())), Some(&mine.to_json())).map_err(|e| e.msg)?;
                self.refresh_list();
                Ok("waiting".into())
            }
            "reject" => {
                let p = self.waiting_change(a.str())?;
                let s = Proposal::reject(&p.entry.body, self.id.as_ref().unwrap());
                self.live.as_mut().unwrap().http.json("POST", &format!("/api/roster/proposals/{}/reject", pct(a.str())), Some(&jobj! { "key": s.key, "sig": s.sig })).map_err(|e| e.msg)?;
                self.refresh_list();
                Ok("rejected".into())
            }
            "withdraw" => { self.live.as_mut().ok_or("not connected")?.http.json("DELETE", &format!("/api/roster/proposals/{}", pct(a.str())), None).map_err(|e| e.msg)?; self.refresh_list(); Ok(Json::Null) }
            // Trusting the list as it is now, after it was started over.
            "accept" => {
                let s = &mut self.live.as_mut().ok_or("not connected")?.list;
                (s.pin, s.r, s.last, s.state) = (Json::obj(), None, 0, ListState::None);
                s.entries.clear();
                self.save_list_pin();
                self.refresh_list();
                Ok("done".into())
            }
            "start" => {
                let (Some(l), Some(me)) = (&mut self.live, &self.id) else { return Err("not connected".into()) };
                let mut op = new_op("", me, "start");
                op.set("policy", a.get("policy").clone());
                op.set("members", l.view.members.iter().map(|(k, n, kind)| jobj! { "key": k, "kind": kind, "name": n }).collect::<Vec<_>>());
                op.set("managers", a.get("managers").clone());
                op.set("access", start_access(&l.view).into_iter().map(|(b, all, rs)| jobj! { "board": b, "all": all, "readers": rs.iter().map(Json::from).collect::<Vec<_>>() }).collect::<Vec<_>>());
                let e = Entry::new(&op, me);
                // Checked here first, as every app will check it.
                Roster::build(std::slice::from_ref(&e), &mut self.pins)?;
                l.http.json("POST", "/api/roster", Some(&e.to_json())).map_err(|e| e.msg)?;
                self.refresh_list();
                Ok("done".into())
            }
            // A link: the server's own invite, and one signed into the list,
            // whose secret goes in the link and never to the server.
            "invite" => {
                let l = self.live.as_mut().ok_or("not connected")?;
                let on = l.list.state == ListState::Active;
                let r = l.http.json("POST", "/api/invites", Some(&if on { jobj! { "minutes": a.i("minutes") } } else { Json::obj() })).map_err(|e| e.msg)?;
                let base = net::normalise(&l.domain);
                let fp = if base.to_lowercase().starts_with("http://") { String::new() } else { tls::pinned(&net::host_port(&l.domain)).filter(|p| p.len() == 43).unwrap_or_default() };
                let until = parse_time(r.get("expires_at").str()).unwrap_or(0);
                let mut after = vec![];
                let mut waiting = false;
                if on {
                    let seed: [u8; 32] = crypto::random_n();
                    let inv = Identity::new("", seed);
                    waiting = self.propose(&jobj! { "op": "invite", "invite": jobj! { "key": &inv.id, "uses": a.i("uses"), "expires": until } })? == "waiting";
                    after.push(format!("k={}", util::b64url(&seed)));
                }
                if !fp.is_empty() { after.push(format!("c={fp}")); }
                Ok(jobj! { "url": format!("{base}/invite/{}{}{}", r.s("code"), if after.is_empty() { "" } else { "#" }, after.join("&")), "until": until, "waiting": waiting, "uses": if on { a.i("uses") } else { 0 } })
            }
            _ => Err("?".into()),
        }
    }
}
/// What each channel would start as: everyone's where all the people see it.
fn start_access(v: &View) -> Vec<(String, bool, Vec<String>)> {
    v.boards.iter().filter(|b| b.0 != PRESENCE).map(|(b, ks)| {
        let all = v.members.iter().filter(|m| m.2 == "member").all(|m| ks.contains(&m.0));
        (b.clone(), all, ks.iter().filter(|k| v.kind(k) != "plugin" && !(all && v.kind(k) == "member")).cloned().collect())
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disagreements() {
        let mk = |n: &str, s: u8| Identity::new(n, [s; 32]);
        let (o, a, b, bot) = (mk("own", 1), mk("ann", 2), mk("bob", 3), mk("bot", 4));
        let mut pins = Pins::load();
        let v = |j: &str| View::read(&Json::parse(&j.replace("OWN", &o.id).replace("ANN", &a.id).replace("BOB", &b.id).replace("BOT", &bot.id)).unwrap());
        let start = v(r#"{"bots":[{"public_key":"BOT","plugin":true}],"boards":{"b1":[{"k":"OWN","u":"own"},{"k":"ANN","u":"ann"},{"k":"BOT","u":"bot"}],"b2":[{"k":"OWN","u":"own"}]}}"#);
        assert_eq!(start_access(&start), [("b1".into(), true, vec![]), ("b2".into(), false, vec![o.id.clone()])]);
        let mut op = new_op("", &o, "start");
        op.set("policy", jobj! { "approvers": "managers", "need": "n", "n": 2i64 }).set("members", vec![jobj! { "key": &a.id, "kind": "member", "name": "ann" }, jobj! { "key": &bot.id, "kind": "plugin", "name": "bot" }]).set("managers", vec![Json::from(&a.id)]).set("access", vec![jobj! { "board": "b1", "all": true }]);
        let mut r = Roster::build(&[Entry::new(&op, &o)], &mut pins).unwrap();
        let boards = HashMap::from([("b1".to_string(), ("general".to_string(), false)), ("b2".into(), ("Lounge".into(), true))]);
        // Bob's new, the plugin's gone, and a channel nobody's signed.
        let now = v(r#"{"bots":[],"boards":{"b1":[{"k":"OWN","u":"own"},{"k":"ANN","u":"ann"},{"k":"BOB","u":"bob"}],"b2":[{"k":"OWN","u":"own"}]}}"#);
        let d = Names { r: Some(&r), v: &now, boards: &boards }.diffs(&r);
        assert_eq!(d.iter().map(|d| d.proposes.as_str()).collect::<Vec<_>>(), ["Add bob", "Remove bot", "The Lounge voice channel: no longer everyone’s; let own read it"]);
        assert!(d[1].plugin && !d[0].plugin);
        // Two approvals: one waits, two go through; a rejection of two stops it.
        let mut j = new_op(&r.id, &o, "add");
        j.set("key", &b.id).set("kind", "member").set("name", "bob");
        let mut e = Entry::new(&j, &o);
        let t = r.consider(&e, &mut pins);
        assert!(!t.ready && !t.stuck() && (t.approvals, t.needed) == (1, 2), "{}", t.problem);
        let no = Proposal { entry: e.clone(), rejects: vec![Proposal::reject(&e.body, &a), crate::roster::Sig { key: o.id.clone(), sig: "00".into(), ..Default::default() }] };
        assert!(no.rejecters() == BTreeSet::from([a.id.clone()]) && r.turned_down(&no.rejecters()));
        e.sign(&a); e.sign(&a);
        assert!(e.sigs.len() == 2 && r.consider(&e, &mut pins).ready && !r.members.contains_key(&b.id));
        assert!(r.add(&e, &mut pins) && r.can_read(&b.id, "b1"));
        assert!(r.consider(&e, &mut pins).stuck());
        assert_eq!((approval_text(true, "majority", 0).as_str(), approval_text(false, "1", 1).as_str()), ("approval from a majority of the owner and member managers", "1 approval from the owner"));
    }
}
