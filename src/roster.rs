//! The signed member list ("den of thieves"): who may read each channel, by
//! the signatures of the server's owner and approvers — never by the
//! server's word. A port of the Go client's roster.go, rules version 3.
//!
//! Every app has to work out exactly the same list from the same log (its
//! head is how they notice being shown different ones), so this follows the
//! original check for check. Change the two together.

use crate::crypto::{ed25519_verify, sha256};
use crate::account::Identity;
use crate::json::Json;
use crate::pins::Pins;
use crate::util::{hex, unhex, unhex_n};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

pub const RULES: i64 = 3;
pub const RULES_HEADS: i64 = 2;
const MAX_LIST: usize = 5000;

type R<T> = Result<T, String>;
fn e<T>(m: &str) -> R<T> { Err(m.into()) }

#[derive(Clone, Debug, Default)]
pub struct Sig { pub key: String, pub sig: String, pub pq: String, pub pqk: String, pub pqb: String }
#[derive(Clone, Debug, Default)]
pub struct Entry { pub seq: i64, pub body: String, pub sigs: Vec<Sig> }

impl Sig {
    fn from_json(s: &Json) -> Sig { Sig { key: s.s("key"), sig: s.s("sig"), pq: s.s("pq"), pqk: s.s("pqk"), pqb: s.s("pqb") } }
    pub fn to_json(&self) -> Json { crate::jobj! { "key": &self.key, "sig": &self.sig, "pq": &self.pq, "pqk": &self.pqk, "pqb": &self.pqb } }
}
/// The start of a change: what every one has.
pub fn new_op(list: &str, me: &Identity, op: &str) -> Json {
    let mut j = crate::jobj! { "v": 1i64, "id": hex(&crate::crypto::random_n::<16>()), "at": crate::util::now(), "by": &me.id, "op": op };
    if !list.is_empty() { j.set("roster", list); }
    j
}

/// A change waiting for approvals, and who's turned it down.
#[derive(Clone, Debug, Default)]
pub struct Proposal { pub entry: Entry, pub rejects: Vec<Sig> }
/// What's signed to turn a change down: never the same as approving it.
fn reject_message(body: &str) -> Vec<u8> { [b"chriscord-roster-reject-v1\0", body.as_bytes()].concat() }
impl Proposal {
    pub fn from_json(j: &Json) -> Proposal { Proposal { entry: Entry::from_json(j), rejects: j.get("rejects").arr().iter().map(Sig::from_json).collect() } }
    pub fn reject(body: &str, me: &Identity) -> Sig { Sig { key: me.id.clone(), sig: me.sign(&reject_message(body)), ..Default::default() } }
    /// Everyone whose rejection holds up.
    pub fn rejecters(&self) -> BTreeSet<String> {
        if self.rejects.len() > 64 { return BTreeSet::new(); }
        let m = reject_message(&self.entry.body);
        self.rejects.iter().filter_map(|s| { let k = s.key.to_lowercase(); ed25519_verify(&unhex(&k)?, &m, &unhex(&s.sig)?).then_some(k) }).collect()
    }
}
/// What a change would do, and whether it can yet.
pub struct Trial { pub op: Op, pub approvals: i64, pub needed: i64, /** It'd go through now. */ pub ready: bool, pub problem: String }
impl Trial {
    /// It can't go through whoever approves it: the list has moved on.
    pub fn stuck(&self) -> bool { !self.ready && !self.problem.starts_with("needs ") }
}

impl Entry {
    pub fn from_json(j: &Json) -> Entry {
        Entry { seq: j.i("seq"), body: j.s("body"), sigs: j.get("sigs").arr().iter().map(Sig::from_json).collect() }
    }
    fn message(&self) -> Vec<u8> { [b"chriscord-roster-v1\0", self.body.as_bytes()].concat() }
    /// Joining a list with an invite's secret: signed by you, and by the
    /// invite (its secret's a key like an account's).
    pub fn join(list: &str, invite: &Identity, me: &Identity, name: &str) -> Entry {
        let mut op = new_op(list, me, "join");
        op.set("key", &invite.id).set("name", name);
        let mut e = Entry::new(&op, me);
        e.sign(invite);
        e
    }
    /// A change, signed by whoever proposes it.
    pub fn new(op: &Json, me: &Identity) -> Entry { let mut e = Entry { body: op.to_string(), ..Default::default() }; e.sign(me); e }
    /// Adds someone's signature (once).
    pub fn sign(&mut self, i: &Identity) {
        if self.sigs.iter().any(|s| s.key == i.id) { return; }
        let (m, ed) = (self.message(), unhex(&i.id).unwrap_or_default());
        self.sigs.push(Sig { key: i.id.clone(), sig: i.sign(&m), pq: crate::pins::dsa_sign(i, &m), pqk: crate::util::b64(&i.dsa.pk), pqb: i.sign(&crate::pins::bind_message(&ed, &i.dsa.pk)) });
    }
    pub fn to_json(&self) -> Json { crate::jobj! { "body": &self.body, "sigs": self.sigs.iter().map(Sig::to_json).collect::<Vec<_>>() } }
    /// The keys whose Ed25519 signatures hold up.
    pub fn signers(&self) -> BTreeSet<String> {
        if self.sigs.len() > 64 { return BTreeSet::new(); }
        let msg = self.message();
        self.sigs.iter().filter_map(|s| {
            let k = s.key.to_lowercase();
            let (p, sig) = (unhex(&k)?, unhex(&s.sig)?);
            ed25519_verify(&p, &msg, &sig).then_some(k)
        }).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Policy { pub approvers: String, pub need: String, pub n: i64 }

#[derive(Clone, Debug, Default)]
pub struct Member { pub key: String, pub kind: String, pub name: String }

/// One change, read from a signed body.
#[derive(Clone, Debug, Default)]
pub struct Op {
    v: i64, roster: String, pub id: String, pub at: i64, pub by: String, pub op: String,
    pub key: String, pub kind: String, pub name: String, pub boards: Vec<String>, pub board: String, pub all: Option<bool>,
    pub add: Vec<String>, pub remove: Vec<String>, pub on: Option<bool>, pub policy: Option<Policy>, pub invite: Option<Invite>,
    members: Vec<Member>, managers: Vec<String>, access: Vec<(String, bool, Vec<String>)>, pub note: String,
}
#[derive(Clone, Debug, Default)]
pub struct Invite { key: String, pub uses: i64, pub expires: i64, pub boards: Vec<String>, used: i64, revoked: bool }

// Reads a body as strictly as Go does with DisallowUnknownFields: an unknown
// field or a wrong type refuses the entry, null leaves the field empty, and
// names match in any case.
fn field<'a>(j: &'a Json, known: &[&'static str], f: &mut dyn FnMut(&str, &'a Json) -> R<()>) -> R<()> {
    let Json::Obj(o) = j else { return e("unreadable: not an object") };
    for (k, v) in o {
        let Some(n) = known.iter().find(|n| **n == k).or_else(|| known.iter().find(|n| n.eq_ignore_ascii_case(k))) else { return Err(format!("unreadable: unknown field {k:?}")) };
        if !v.is_null() { f(n, v)?; }
    }
    Ok(())
}
fn st(v: &Json) -> R<String> { v.opt_str().map(String::from).ok_or("unreadable: not text".into()) }
fn int(v: &Json) -> R<i64> { if let Json::Int(i) = v { Ok(*i) } else { e("unreadable: not a number") } }
fn boolean(v: &Json) -> R<bool> { if let Json::Bool(b) = v { Ok(*b) } else { e("unreadable: not true or false") } }
fn list<T: Default>(v: &Json, f: impl Fn(&Json) -> R<T>) -> R<Vec<T>> {
    let Json::Arr(a) = v else { return e("unreadable: not a list") };
    a.iter().map(|x| if x.is_null() { Ok(T::default()) } else { f(x) }).collect()
}

impl Op {
    pub fn read(body: &str) -> R<Op> {
        if body.len() > 64 << 10 { return e("too big"); }
        let j = Json::parse(body).ok_or("unreadable")?;
        let mut o = Op::default();
        field(&j, &["v", "roster", "id", "at", "by", "op", "key", "kind", "name", "boards", "board", "all", "add", "remove", "on", "policy", "invite", "members", "managers", "access", "note", "extra"], &mut |k, v| {
            match k {
                "v" => o.v = int(v)?, "roster" => o.roster = st(v)?, "id" => o.id = st(v)?, "at" => o.at = int(v)?, "by" => o.by = st(v)?, "op" => o.op = st(v)?,
                "key" => o.key = st(v)?, "kind" => o.kind = st(v)?, "name" => o.name = st(v)?, "boards" => o.boards = list(v, st)?, "board" => o.board = st(v)?,
                "all" => o.all = Some(boolean(v)?), "add" => o.add = list(v, st)?, "remove" => o.remove = list(v, st)?, "on" => o.on = Some(boolean(v)?),
                "note" => o.note = st(v)?, "managers" => o.managers = list(v, st)?,
                "policy" => {
                    let mut p = Policy::default();
                    field(v, &["approvers", "need", "n"], &mut |k, v| { match k { "approvers" => p.approvers = st(v)?, "need" => p.need = st(v)?, _ => p.n = int(v)? } Ok(()) })?;
                    o.policy = Some(p);
                }
                "invite" => {
                    let mut i = Invite::default();
                    field(v, &["key", "uses", "expires", "boards"], &mut |k, v| { match k { "key" => i.key = st(v)?, "uses" => i.uses = int(v)?, "expires" => i.expires = int(v)?, _ => i.boards = list(v, st)? } Ok(()) })?;
                    o.invite = Some(i);
                }
                "members" => o.members = list(v, |x| {
                    let mut m = Member::default();
                    field(x, &["key", "kind", "name"], &mut |k, v| { match k { "key" => m.key = st(v)?, "kind" => m.kind = st(v)?, _ => m.name = st(v)? } Ok(()) })?;
                    Ok(m)
                })?,
                "access" => o.access = list(v, |x| {
                    let mut a = (String::new(), false, vec![]);
                    field(x, &["board", "all", "readers"], &mut |k, v| { match k { "board" => a.0 = st(v)?, "all" => a.1 = boolean(v)?, _ => a.2 = list(v, st)? } Ok(()) })?;
                    Ok(a)
                })?,
                _ => {} // extra: reserved
            }
            Ok(())
        })?;
        Ok(o)
    }
}

#[derive(Clone, Default)]
struct Access { all: bool, readers: HashSet<String> }

/// The list, worked out from the log with every entry checked.
#[derive(Clone, Default)]
pub struct Roster {
    pub id: String,
    pub owner: String,
    pub policy: Policy,
    pub members: BTreeMap<String, Member>,
    pub managers: BTreeSet<String>,
    access: BTreeMap<String, Access>,
    invites: HashMap<String, Invite>,
    seen: HashSet<String>,
    pub head: String,
    pub applied: i64,
    pub rejected: i64,
    /// Which entries those were, and why.
    pub why: Vec<String>,
    /// The last changes, newest last, and who signed them.
    pub changes: VecDeque<(Op, Vec<String>)>,
    pub heads: HashSet<String>,
    pub started_at: i64,
    /// Everyone who has ever been in it (their old messages stay theirs).
    pub ever: HashSet<String>,
    pq_seen: HashSet<String>,
    pq_keys: HashMap<String, String>,
    /// Quantum-safe signatures only.
    pub strict: bool,
}

pub fn prefix(h: &str) -> String { h.chars().take(16).collect() }
fn valid_key(k: &str) -> bool { k.len() == 64 && k.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }
fn valid_kind(k: &str) -> bool { matches!(k, "member" | "bot" | "plugin") }
fn valid_name(n: &str) -> bool { n.len() <= 64 && !n.contains(['\0', '\n']) }
fn valid_board(b: &str) -> bool { !b.is_empty() && b.len() <= 100 && !b.contains(['\0', '\n']) }
fn valid_boards(bs: &[String]) -> R<()> { if bs.len() > MAX_LIST { e("too many channels") } else if !bs.iter().all(|b| valid_board(b)) { e("bad channel") } else { Ok(()) } }
fn valid_policy(p: &Policy) -> R<()> {
    if !matches!(p.approvers.as_str(), "owner" | "managers") { return e("approvers must be owner or managers"); }
    match p.need.as_str() { "1" | "majority" => Ok(()), "n" if p.n >= 1 => Ok(()), "n" => e("the number of approvals must be at least 1"), _ => e("need must be 1, n or majority") }
}

impl Roster {
    /// Whether an invite still lets someone in.
    pub fn invite_usable(&self, key: &str, now: i64) -> bool { self.invites.get(key).is_some_and(|i| !i.revoked && (i.uses == 0 || i.used < i.uses) && (i.expires == 0 || now <= i.expires)) }
    pub fn approvers(&self) -> BTreeSet<&String> {
        let mut a = BTreeSet::from([&self.owner]);
        if self.policy.approvers == "managers" { a.extend(&self.managers); }
        a
    }
    pub fn needed(&self) -> i64 { match self.policy.need.as_str() { "n" => self.policy.n, "majority" => self.approvers().len() as i64 / 2 + 1, _ => 1 } }
    fn approvals(&self, s: &BTreeSet<String>) -> i64 { self.approvers().iter().filter(|a| s.contains(**a)).count() as i64 }
    pub fn can_manage(&self, k: &String) -> bool { *k == self.owner || self.managers.contains(k) }
    fn enough(&self) -> bool { self.needed() <= self.approvers().len() as i64 }
    fn drop_member(&mut self, k: &str) { self.members.remove(k); self.managers.remove(k); self.access.values_mut().for_each(|a| { a.readers.remove(k); }); }
    fn readers(&mut self, b: &str) -> &mut HashSet<String> { &mut self.access.entry(b.into()).or_default().readers }

    pub fn can_read(&self, key: &str, board: &str) -> bool {
        let (Some(m), Some(a)) = (self.members.get(key), self.access.get(board)) else { return false };
        a.readers.contains(key) || (a.all && m.kind == "member")
    }
    /// Who a channel's given to by name, and whether it's everyone's (None:
    /// it isn't on the list).
    pub fn access(&self, b: &str) -> Option<(bool, BTreeSet<String>)> { self.access.get(b).map(|a| (a.all, a.readers.iter().cloned().collect())) }
    /// Tries a change on a copy.
    pub fn consider(&self, x: &Entry, pins: &mut Pins) -> Trial {
        let op = match Op::read(&x.body) { Ok(o) => o, Err(problem) => return Trial { op: Op::default(), approvals: 0, needed: 0, ready: false, problem } };
        let signers = self.checked(x, self.strict || op.op == "pqonly", pins).0;
        let (approvals, needed) = (self.approvals(&signers), self.needed());
        let r = self.clone().apply(x, pins);
        Trial { op, approvals, needed, ready: r.is_ok(), problem: r.err().unwrap_or_default() }
    }
    /// Whether enough approvers have turned a change down that it can't get
    /// the approvals it needs.
    pub fn turned_down(&self, by: &BTreeSet<String>) -> bool { let a = self.approvers(); let n = a.iter().filter(|k| by.contains(**k)).count() as i64; n > 0 && a.len() as i64 - n < self.needed() }
    pub fn boards(&self) -> Vec<String> { self.access.keys().cloned().collect() }
    pub fn open_to_all(&self, b: &str) -> bool { self.access.get(b).is_some_and(|a| a.all) }

    pub fn build(entries: &[Entry], pins: &mut Pins) -> R<Roster> {
        let Some(first) = entries.first() else { return e("the member list is empty") };
        if entries.len() > 200_000 { return e("the member list is too long"); }
        let mut r = Roster::start(first, pins).map_err(|w| format!("its first entry doesn't hold up: {w}"))?;
        for x in &entries[1..] { r.add(x, pins); }
        Ok(r)
    }

    /// Applies an entry, or counts it as one that doesn't hold up.
    pub fn add(&mut self, x: &Entry, pins: &mut Pins) -> bool {
        match self.apply(x, pins) { Ok(()) => true, Err(w) => { crate::log!("roster: an entry doesn't hold up: {w}"); self.rejected += 1; self.why.push(format!("#{}: {w}", self.applied + self.rejected - 1)); false } }
    }

    /// Who signed an entry, with the quantum-safe half: whether it counts
    /// depends on the log alone (checkedSigners in roster.go has the why).
    fn checked(&self, x: &Entry, strict: bool, pins: &mut Pins) -> (BTreeSet<String>, HashSet<String>, Vec<(String, String)>) {
        let (mut signers, mut pq, mut keys) = (x.signers(), HashSet::new(), vec![]);
        if x.sigs.len() > 64 { return (signers, pq, keys); }
        let msg = x.message();
        let mut listed = HashSet::new();
        for s in &x.sigs {
            let k = s.key.to_lowercase();
            if !signers.contains(&k) || s.pq.is_empty() { continue; }
            let known = self.pq_keys.get(&k);
            let mut key = known.cloned();
            if !s.pqk.is_empty() {
                let ours = pins.pinned(&k).map_or(true, |p| p == s.pqk);
                if known.is_some_and(|n| *n != s.pqk) || !Pins::bound(&k, &s.pqk, &s.pqb) || !ours { signers.remove(&k); continue; }
                key = Some(s.pqk.clone());
            }
            if let Some(key) = key {
                if !pins.dsa_verify(&key, &msg, &s.pq) { signers.remove(&k); continue; }
                listed.insert(k.clone());
                keys.push((k.clone(), key));
            } else if let Some(p) = pins.pinned(&k).map(String::from) {
                if !pins.dsa_verify(&p, &msg, &s.pq) { signers.remove(&k); continue; }
            }
            pq.insert(k);
        }
        signers.retain(|k| !((strict && !listed.contains(k)) || (self.pq_seen.contains(k) && !pq.contains(k))));
        (signers, pq, keys)
    }

    fn done(&mut self, x: &Entry, op: &Op, pq: HashSet<String>, keys: Vec<(String, String)>) {
        self.pq_seen.extend(pq);
        for (k, v) in keys { self.pq_keys.entry(k).or_insert(v); }
        self.seen.insert(op.id.clone());
        self.ever.extend(self.members.keys().cloned());
        if !op.key.is_empty() { self.ever.insert(op.key.clone()); }
        let mut b = unhex_n::<32>(&self.head).map(|h| h.to_vec()).unwrap_or_default();
        b.extend(sha256(x.body.as_bytes()));
        self.head = hex(&sha256(&b));
        self.heads.insert(prefix(&self.head));
        self.applied += 1;
        self.changes.push_back((op.clone(), x.signers().into_iter().collect()));
        if self.changes.len() > 40 { self.changes.pop_front(); }
    }

    fn start(x: &Entry, pins: &mut Pins) -> R<Roster> {
        let op = Op::read(&x.body)?;
        if op.v != 1 || op.op != "start" || !op.roster.is_empty() || op.id.len() != 32 || !valid_key(&op.by) { return e("not a start"); }
        let (signers, pq, keys) = Roster::default().checked(x, false, pins);
        if !signers.contains(&op.by) { return e("not signed by its owner"); }
        let policy = op.policy.clone().unwrap_or_default();
        valid_policy(&policy)?;
        let mut r = Roster { id: op.id.clone(), owner: op.by.clone(), policy, started_at: op.at, ..Default::default() };
        if op.members.len() > MAX_LIST || op.access.len() > MAX_LIST || op.managers.len() > MAX_LIST { return e("too long"); }
        for m in &op.members {
            if !valid_key(&m.key) || !valid_kind(&m.kind) || !valid_name(&m.name) { return e("bad member"); }
            r.members.insert(m.key.clone(), m.clone());
        }
        r.members.entry(op.by.clone()).or_insert(Member { key: op.by.clone(), kind: "member".into(), name: String::new() });
        for k in &op.managers {
            if r.members.get(k).map_or(true, |m| m.kind != "member") { return e("a manager isn't a member"); }
            r.managers.insert(k.clone());
        }
        for (b, all, readers) in &op.access {
            if !valid_board(b) || readers.len() > MAX_LIST { return e("bad channel"); }
            if !readers.iter().all(|k| r.members.contains_key(k)) { return e("a reader isn't a member"); }
            let a = r.access.entry(b.clone()).or_default();
            a.all = *all;
            a.readers.extend(readers.iter().cloned());
        }
        if !r.enough() { return e("it needs more approvals than there are approvers"); }
        r.done(x, &op, pq, keys);
        Ok(r)
    }

    fn apply(&mut self, x: &Entry, pins: &mut Pins) -> R<()> {
        let op = Op::read(&x.body)?;
        if op.v != 1 { return e("from a newer version"); }
        if op.roster != self.id { return e("for a different member list"); }
        if op.id.len() != 32 || self.seen.contains(&op.id) { return e("a repeat"); }
        if !valid_key(&op.by) || !valid_name(&op.name) || op.note.len() > 500 { return e("malformed"); }
        let (signers, pq, keys) = self.checked(x, self.strict || op.op == "pqonly", pins);
        if !signers.contains(&op.by) { return e("not signed by whoever proposed it (with both of their keys)"); }
        self.change(&op, &signers)?;
        self.done(x, &op, pq, keys);
        Ok(())
    }

    /// Every check comes before any change: a refused op changes nothing.
    fn change(&mut self, op: &Op, signers: &BTreeSet<String>) -> R<()> {
        const LOWER: &str = "there'd be fewer approvers than approvals needed — lower the setting first";
        let have = self.approvals(signers);
        let quorum = if have >= self.needed() { Ok(()) } else { Err(format!("needs {} approval(s), has {have}", self.needed())) };
        let manager = signers.iter().any(|k| self.can_manage(k));
        let is_member = |r: &Roster, k: &str| r.members.get(k).is_some_and(|m| m.kind == "member");
        // A change tried on a copy first, where it could leave too few approvers.
        let light = |r: &Roster| Roster { owner: r.owner.clone(), policy: r.policy.clone(), managers: r.managers.clone(), ..Default::default() };
        match op.op.as_str() {
            "add" => {
                if !valid_key(&op.key) || !valid_kind(&op.kind) { return e("malformed"); }
                if self.members.contains_key(&op.key) { return e("already a member"); }
                valid_boards(&op.boards)?;
                quorum?;
                self.members.insert(op.key.clone(), Member { key: op.key.clone(), kind: op.kind.clone(), name: op.name.clone() });
                for b in &op.boards { self.readers(b).insert(op.key.clone()); }
            }
            "join" => {
                let Some(inv) = self.invites.get(&op.key) else { return e("no such invite") };
                if !signers.contains(&op.key) { return e("not signed with the invite's secret"); }
                if inv.revoked || (inv.uses != 0 && inv.used >= inv.uses) || (inv.expires != 0 && op.at > inv.expires) { return e("the invite is used up, expired or revoked"); }
                if self.members.contains_key(&op.by) { return e("already a member"); }
                let boards = inv.boards.clone();
                self.invites.get_mut(&op.key).unwrap().used += 1;
                self.members.insert(op.by.clone(), Member { key: op.by.clone(), kind: "member".into(), name: op.name.clone() });
                for b in &boards { self.readers(b).insert(op.by.clone()); }
            }
            "remove" => {
                if !self.members.contains_key(&op.key) { return e("not a member"); }
                if op.key == self.owner { return e("the owner can't be removed (hand the server over first)"); }
                let own = op.key == op.by;
                if !own && self.approvers().contains(&op.key) { quorum? } else if !own && !manager { return e("only a manager can remove someone"); }
                let mut after = light(self);
                after.managers.remove(&op.key);
                if !after.enough() { return e(LOWER); }
                self.drop_member(&op.key);
            }
            "access" => {
                if !valid_board(&op.board) || op.add.len() > MAX_LIST || op.remove.len() > MAX_LIST { return e("malformed"); }
                let was_all = self.open_to_all(&op.board);
                if !op.add.iter().all(|k| self.members.contains_key(k)) { return e("someone added isn't a member"); }
                if !op.add.is_empty() || (op.all == Some(true) && !was_all) { quorum? } else if !manager { return e("only a manager can change access"); }
                let a = self.access.entry(op.board.clone()).or_default();
                if let Some(all) = op.all { a.all = all; }
                for k in &op.remove { a.readers.remove(k); }
                a.readers.extend(op.add.iter().cloned());
            }
            "manager" => {
                let Some(on) = op.on else { return e("malformed") };
                if !is_member(self, &op.key) { return e("only a member can be a manager"); }
                if on || op.key != op.by { quorum?; }
                let mut after = light(self);
                if on { after.managers.insert(op.key.clone()); } else { after.managers.remove(&op.key); }
                if !after.enough() { return e(LOWER); }
                self.managers = after.managers;
            }
            "policy" => {
                let Some(p) = &op.policy else { return e("malformed") };
                valid_policy(p)?;
                quorum?;
                let mut after = light(self);
                after.policy = p.clone();
                if !after.enough() { return e("it would need more approvals than there are approvers"); }
                self.policy = p.clone();
            }
            "invite" => {
                let Some(i) = &op.invite else { return e("malformed") };
                if !valid_key(&i.key) || !(0..=10000).contains(&i.uses) || i.expires < 0 { return e("malformed"); }
                if self.invites.contains_key(&i.key) { return e("a repeat"); }
                valid_boards(&i.boards)?;
                quorum?;
                self.invites.insert(i.key.clone(), i.clone());
            }
            "uninvite" => {
                if !self.invites.contains_key(&op.key) { return e("no such invite"); }
                if !manager { return e("only a manager can revoke an invite"); }
                self.invites.get_mut(&op.key).unwrap().revoked = true;
            }
            "owner" => {
                if !is_member(self, &op.key) || op.key == self.owner { return e("can only hand the server to another member"); }
                if !signers.contains(&op.key) { return e("the new owner has to sign it too"); }
                quorum?;
                let mut after = light(self);
                after.owner = op.key.clone();
                if !after.enough() { return e(LOWER); }
                self.owner = op.key.clone();
            }
            "pqonly" => {
                if self.strict { return e("a repeat"); }
                quorum?;
                self.strict = true;
            }
            o => return Err(format!("unknown change {o:?}")),
        }
        Ok(())
    }
}

/// `--go-list`: a list with every kind of change made here, for the Go
/// client's roster.go to work out (tools/gocheck).
pub fn go_list() {
    use crate::jobj;
    let [o, a, b, c] = [(); 4].map(|_| Identity::new("x", crate::crypto::random_n()));
    let mut pins = Pins::load();
    let mut start = new_op("", &o, "start");
    start.set("policy", jobj! { "approvers": "managers", "need": "1" }).set("managers", vec![Json::from(&a.id)]);
    start.set("members", [(&o, "owner"), (&a, "Zoë")].map(|(i, n)| jobj! { "key": &i.id, "kind": "member", "name": n }).to_vec());
    start.set("access", vec![jobj! { "board": "b1", "all": true, "readers": Vec::<Json>::new() }, jobj! { "board": "b2", "all": false, "readers": vec![Json::from(&a.id)] }]);
    let mut es = vec![Entry::new(&start, &o)];
    let mut r = Roster::build(&es, &mut pins).unwrap();
    let id = r.id.clone();
    let mut go = |by: &Identity, j: Json| { let mut op = new_op(&id, by, ""); for (k, v) in j.fields() { op.set(k, v.clone()); } let e = Entry::new(&op, by); assert!(r.add(&e, &mut pins), "{j}"); es.push(e); };
    go(&a, jobj! { "op": "add", "key": &b.id, "kind": "bot", "name": "b", "boards": vec![Json::from("b1")] });
    go(&o, jobj! { "op": "access", "board": "b3", "all": false, "add": vec![Json::from(&a.id), Json::from(&b.id)] });
    go(&a, jobj! { "op": "access", "board": "b3", "remove": vec![Json::from(&b.id)] });
    go(&o, jobj! { "op": "invite", "invite": jobj! { "key": &c.id, "uses": 1i64, "expires": crate::util::now() + 99 } });
    go(&o, jobj! { "op": "add", "key": &c.id, "kind": "member", "name": "c" });
    go(&o, jobj! { "op": "manager", "key": &c.id, "on": true });
    go(&a, jobj! { "op": "remove", "key": &b.id });
    go(&a, jobj! { "op": "policy", "policy": jobj! { "approvers": "managers", "need": "n", "n": 3i64 } });
    let mut op = new_op(&id, &o, "add");
    op.set("key", &b.id).set("kind", "member");
    let plain = |e: &Entry| jobj! { "body": &e.body, "sigs": e.sigs.iter().map(|s| jobj! { "key": &s.key, "sig": &s.sig }).collect::<Vec<_>>() };
    let w = Entry::new(&op, &o);
    println!("{}", jobj! { "entries": es.iter().map(plain).collect::<Vec<_>>(), "head": &r.head, "members": r.members.len(), "waiting": plain(&w), "reject": Proposal::reject(&w.body, &a).sig, "by": &a.id });
}
