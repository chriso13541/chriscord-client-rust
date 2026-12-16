//! End-to-end encryption of calls: the sealed frames, and swapping the keys
//! for them. Ported from e2ee.go and e2ee_frame.go, whose header comments
//! say why it is as it is; this has to stay in step with both.
//!
//! Nothing here knows about the connection: what has to be sent comes back
//! as messages, and what's known of people's keys is asked for (`World`).

use crate::crypto::{self, mlkem, Aead};
use crate::e2ee::{hybrid, Key};
use crate::json::Json;
use crate::pins::PQ_SUITE;
use crate::util::{b64, unb64, unhex};
use crate::{jobj, log};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

const TRAILER: usize = 4 + 1 + 2;
const MAGIC: [u8; 2] = [0xcc, 0xe2];
/// What a frame is of, which it's sealed as: sound, or a picture in VP8 or H.264.
pub const AUDIO: u8 = b'a';
pub const VP8: u8 = b'v';
pub const H264: u8 = b'h';
const VERSION: i64 = 2;
/// Joins and leaves this close together make one new key.
const ROTATE: Duration = Duration::from_millis(200);
/// A new key's handed out this long before it's used.
const SWITCH: Duration = Duration::from_millis(800);
/// No hello after this long: their app can't encrypt.
const GRACE: Duration = Duration::from_secs(5);
/// How often to chase anyone keys haven't reached.
const RESYNC: Duration = Duration::from_secs(2);

// ── Frames ───────────────────────────────────────────────────────────────────

fn nonce(counter: u32) -> [u8; 12] { let mut n = [0; 12]; n[8..].copy_from_slice(&counter.to_be_bytes()); n }

/// ciphertext | tag | counter | key id | magic
pub fn seal_frame(key: &Key, kid: u8, counter: u32, kind: u8, frame: &[u8]) -> Vec<u8> {
    let mut aad = counter.to_be_bytes().to_vec();
    aad.extend([kid, MAGIC[0], MAGIC[1], kind]);
    let mut out = Aead::ChaCha20Poly1305.seal(key, &nonce(counter), &aad, frame);
    out.extend(&aad[..TRAILER]);
    if kind == H264 { wrap(&out) } else { out }
}
/// A sealed picture as one H.264 unit, so it goes through what cuts those up
/// for the network: a start code, a header, and a 03 wherever the bytes
/// could be taken for another start code.
fn wrap(f: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(f.len() + f.len() / 64 + 8);
    out.extend([0, 0, 0, 1, 1]);
    let mut zeros = 0;
    for b in f {
        if zeros >= 2 && *b <= 3 { out.push(3); zeros = 0; }
        out.push(*b);
        zeros = if *b == 0 { zeros + 1 } else { 0 };
    }
    out
}
/// And back again; None if it's something else.
pub fn unwrap(f: &[u8]) -> Option<Vec<u8>> {
    let f = f.strip_prefix(&[0, 0, 0, 1]).or(f.strip_prefix(&[0, 0, 1])).unwrap_or(f).strip_prefix(&[1])?;
    let (mut out, mut zeros) = (Vec::with_capacity(f.len()), 0);
    for b in f {
        if zeros >= 2 { if *b == 3 { zeros = 0; continue; } if *b <= 2 { return None; } }
        out.push(*b);
        zeros = if *b == 0 { zeros + 1 } else { 0 };
    }
    Some(out)
}
/// A sealed frame's key id and counter.
pub fn frame_header(f: &[u8]) -> Option<(u8, u32)> {
    let n = f.len();
    (n >= 16 + TRAILER && f[n - 2..] == MAGIC).then(|| (f[n - 3], u32::from_be_bytes(f[n - 7..n - 3].try_into().unwrap())))
}
pub fn open_frame(key: &Key, kind: u8, f: &[u8]) -> Option<Vec<u8>> {
    let (ct, t) = f.split_at(f.len().checked_sub(TRAILER)?);
    Aead::ChaCha20Poly1305.open(key, &nonce(u32::from_be_bytes(t[..4].try_into().ok()?)), &[t, &[kind]].concat(), ct)
}

/// Which of a key's last 4096 counters have been seen: a frame sent twice
/// is dropped, and one that's a little late isn't.
struct Window { max: Option<u32>, bits: [u64; 64] }
impl Window {
    fn new() -> Window { Window { max: None, bits: [0; 64] } }
    /// Whether it's new; if so it's been seen now.
    fn check(&mut self, c: u32) -> bool {
        let at = |c: u32| ((c % 4096 / 64) as usize, 1u64 << (c % 64));
        match self.max {
            None => self.max = Some(c),
            Some(m) if c > m => {
                if c - m >= 4096 { self.bits = [0; 64]; } else { for x in m + 1..=c { let (i, b) = at(x); self.bits[i] &= !b; } }
                self.max = Some(c);
            }
            Some(m) if m - c >= 4096 => return false,
            _ => {}
        }
        let (i, b) = at(c);
        let new = self.bits[i] & b == 0;
        self.bits[i] |= b;
        new
    }
}

// ── Messages ─────────────────────────────────────────────────────────────────

/// What's signed to say "these are my keys for this call".
pub fn hello_message(board: &str, user: &str, eph: &[u8], kem: &[u8]) -> Vec<u8> {
    [b"chriscord-e2ee-v2/hello\0", PQ_SUITE.as_bytes(), b"\0", board.as_bytes(), b"\0", user.as_bytes(), b"\0", eph, kem].concat()
}
fn wrap_context(board: &str, from: &str, to: &str, from_x: &Key, to_x: &Key, kid: u32) -> Vec<u8> {
    [format!("chriscord-e2ee-v2/key\0{board}\0{from}\0{to}\0").as_bytes(), from_x, to_x, &kid.to_be_bytes()].concat()
}
/// One side's keys for a call.
pub struct Eph { x: Key, pub x_pub: Key, kem: mlkem::Dk }
impl Eph {
    pub fn new() -> Eph { Eph::from(crypto::random_n(), &crypto::random_n()) }
    pub fn from(x: Key, seed: &[u8; 64]) -> Eph { Eph { x_pub: crypto::x25519_public(&x), x, kem: mlkem::Dk::from_seed(seed) } }
    pub fn kem_pub(&self) -> &[u8] { &self.kem.ek.bytes }
    /// Seals a sending key for one person.
    pub fn wrap(&self, to_x: &Key, to_kem: &mlkem::Ek, board: &str, from: &str, to: &str, kid: u32, key: &Key) -> Option<Vec<u8>> {
        let dh = crypto::x25519(&self.x, to_x)?;
        let (ss, mut out) = to_kem.encapsulate();
        let k = hybrid(&dh, &ss, &to_kem.bytes, &out, &wrap_context(board, from, to, &self.x_pub, to_x, kid));
        let n: [u8; 12] = crypto::random_n();
        out.extend(n);
        out.extend(Aead::ChaCha20Poly1305.seal(&k, &n, b"", key));
        Some(out)
    }
    pub fn unwrap(&self, from_x: &Key, board: &str, from: &str, to: &str, kid: u32, b: &[u8]) -> Option<Key> {
        let dh = crypto::x25519(&self.x, from_x)?;
        let (ct, rest) = b.split_at_checked(mlkem::CT_LEN)?;
        let k = hybrid(&dh, &self.kem.decapsulate(ct)?, &self.kem.ek.bytes, ct, &wrap_context(board, from, to, from_x, &self.x_pub, kid));
        let (n, ct) = rest.split_at_checked(12)?;
        Aead::ChaCha20Poly1305.open(&k, n.try_into().ok()?, b"", ct)?.try_into().ok()
    }
}
impl Drop for Eph { fn drop(&mut self) { crypto::wipe(&mut self.x); } }

/// Twenty digits worked out from everyone in the call and their keys:
/// everyone should see the same ones.
pub fn call_code(members: &BTreeMap<String, String>) -> String {
    let mut m = b"chriscord-e2ee-v1/code\0".to_vec();
    for (n, k) in members { m.extend(format!("{n}\0{}\0", k.to_lowercase()).bytes()); }
    // The hash as one big number, its last twenty decimal digits.
    const TEN20: u128 = 100_000_000_000_000_000_000;
    let n = crypto::sha256(&m).iter().fold(0u128, |n, b| (n * 256 + *b as u128) % TEN20);
    let d = format!("{n:020}");
    [&d[..5], &d[5..10], &d[10..15], &d[15..]].join(" ")
}

// ── A call ───────────────────────────────────────────────────────────────────

/// What a call needs to know of the account and the server.
pub trait World {
    /// Your signatures over a hello: Ed25519, and ML-DSA where it's carried.
    fn sign(&self, msg: &[u8]) -> (String, Option<String>);
    /// Whether someone's signatures hold up.
    fn signed(&mut self, key: &str, msg: &[u8], sig: &str, pqs: &str) -> bool;
    /// Whether the key's another than the one seen before for that name.
    fn changed(&mut self, user: &str, key: &str) -> bool;
    /// By the signed member list: who may be given keys; who's a bot or plugin.
    fn allowed(&self, key: &str, board: &str) -> bool;
    fn automated(&self, key: &str) -> bool;
}

struct SendKey { kid: u32, key: Key, counter: u32 }
impl Drop for SendKey { fn drop(&mut self) { crypto::wipe(&mut self.key); } }
struct PeerKey { kid: u32, key: Key, seen: Window }
struct Peer { id: String, x: Key, kem: mlkem::Ek, keys: Vec<PeerKey>, changed: bool }

/// A message for the server to pass on: to one person, or everyone.
pub type Out = (Option<String>, Json);

/// How someone's side of it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum With { Ok, Waiting, /** Their app's too old. */ Cant, /** Their key isn't the one from before. */ Changed, /** Not on the member list: they can't hear you. */ Unapproved, /** A bot: you hear it, it can't hear you. */ PlayOnly }

pub struct Crypt {
    pub board: String, me: String, my_id: String, eph: Eph,
    cur: SendKey, next: Option<SendKey>, switch_at: Instant, last: u32,
    rotate_at: Option<Instant>, resync_at: Instant,
    peers: HashMap<String, Peer>, roster: HashMap<String, Instant>, old_apps: HashSet<String>,
    dropped: (u32, Option<Instant>),
}

impl Crypt {
    pub fn new(board: &str, me: &str, my_id: &str) -> Crypt {
        let t = Instant::now();
        Crypt { board: board.into(), me: me.into(), my_id: my_id.into(), eph: Eph::new(), cur: SendKey { kid: 1, key: crypto::random_n(), counter: 0 }, next: None, switch_at: t, last: 1, rotate_at: None, resync_at: t + RESYNC, peers: HashMap::new(), roster: HashMap::new(), old_apps: HashSet::new(), dropped: (0, None) }
    }
    pub fn is(&self, board: &str, me: &str) -> bool { self.board == board && self.me == me }

    pub fn seal(&mut self, kind: u8, frame: &[u8]) -> Vec<u8> {
        if self.next.is_some() && Instant::now() >= self.switch_at { self.cur = self.next.take().unwrap(); }
        let k = &mut self.cur;
        let out = seal_frame(&k.key, k.kid as u8, k.counter, kind, frame);
        k.counter = k.counter.wrapping_add(1);
        if k.counter == 0 { self.rotate(); } // four billion on one key: a new one
        out
    }
    /// Opens a frame from someone; None for one to drop.
    pub fn open(&mut self, from: &str, kind: u8, f: &[u8]) -> Option<Vec<u8>> {
        let got = (|| {
            let whole;
            let f = if kind == H264 { whole = unwrap(f).ok_or("not encrypted")?; &whole[..] } else { f };
            let (kid, counter) = frame_header(f).ok_or("not encrypted")?;
            let k = self.peers.get_mut(from).and_then(|p| p.keys.iter_mut().rev().find(|k| k.kid as u8 == kid)).ok_or("no key yet")?;
            let p = open_frame(&k.key, kind, f).ok_or("didn't decrypt")?;
            // (Only one that opened counts as seen: junk can't use them up.)
            Ok(k.seen.check(counter).then_some(p))
        })();
        got.unwrap_or_else(|why: &str| {
            self.dropped.0 += 1;
            if self.dropped.1.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) { log!("call: dropped {} frame(s) (latest from {from}: {why})", self.dropped.0); self.dropped = (0, Some(Instant::now())); }
            None
        })
    }

    pub fn hello(&self, w: &dyn World, reply: bool) -> Json {
        let (sig, pqs) = w.sign(&hello_message(&self.board, &self.me, &self.eph.x_pub, self.eph.kem_pub()));
        let mut j = jobj! { "t": "hello", "v": VERSION, "reply": reply, "eph": b64(&self.eph.x_pub), "kem": b64(self.eph.kem_pub()), "sig": sig };
        if let Some(p) = pqs { j.set("pqs", p); }
        j
    }
    fn key_for(&self, w: &dyn World, user: &str, k: &SendKey) -> Option<Out> {
        let p = self.peers.get(user)?;
        if !w.allowed(&p.id, &self.board) { return None; } // anyone else may speak, but not listen
        let b = self.eph.wrap(&p.x, &p.kem, &self.board, &self.me, user, k.kid, &k.key)?;
        Some((Some(user.into()), jobj! { "t": "key", "v": VERSION, "kid": k.kid as i64, "box": b64(&b) }))
    }

    /// Takes a voice_e2ee message; gives what to answer.
    pub fn message(&mut self, w: &mut dyn World, j: &Json) -> Vec<Out> {
        let (from, to) = (j.s("from"), j.get("to").str());
        if j.get("board_id").str() != self.board || from.is_empty() || from == self.me || !(to.is_empty() || to == self.me) { return vec![]; }
        let d = j.get("data");
        match d.get("t").str() { "hello" => self.on_hello(w, &from, &j.s("from_key").to_lowercase(), d), "key" => { self.on_key(&from, d); vec![] } _ => vec![] }
    }
    fn on_hello(&mut self, w: &mut dyn World, from: &str, id: &str, d: &Json) -> Vec<Out> {
        if d.i("v") < VERSION {
            if self.old_apps.insert(from.into()) { log!("call: {from}'s app is too old for quantum-safe call keys — they can't hear or be heard until they update"); }
            return vec![];
        }
        let got = (|| {
            let x: Key = unb64(d.get("eph").str())?.try_into().ok()?;
            let kem = unb64(d.get("kem").str())?;
            unhex(id).filter(|i| i.len() == 32)?;
            w.signed(id, &hello_message(&self.board, from, &x, &kem), d.get("sig").str(), d.get("pqs").str()).then_some(())?;
            Some((x, mlkem::Ek::new(&kem)?))
        })();
        let Some((x, kem)) = got else { log!("call: {from}'s call key didn't check out — ignoring it"); return vec![] };
        let new = self.peers.get(from).is_none_or(|p| p.x != x || p.kem.bytes != kem.bytes || p.id != id);
        if new {
            // (A reinstalled plugin has a new key under the same name, signed in by the list's approvers.)
            let changed = w.changed(from, id) && !w.automated(id);
            if changed { log!("call: WARNING: {from}'s identity key is different from the one seen before"); }
            self.peers.insert(from.into(), Peer { id: id.into(), x, kem, keys: vec![], changed });
        }
        let mut out = vec![];
        if !d.b("reply") { out.push((Some(from.to_string()), self.hello(w, true))); } // they need this one to send theirs
        if self.roster.contains_key(from) {
            if new && self.cur.counter == 0 && self.next.is_none() && self.rotate_at.is_none() {
                // Nothing's been sent with it yet, so it gives nothing away.
                out.extend(self.key_for(w, from, &self.cur));
            } else if new { self.rotate(); } // never the one in use before they came
            else { for k in [Some(&self.cur), self.next.as_ref()].into_iter().flatten() { out.extend(self.key_for(w, from, k)); } }
        }
        out
    }
    fn on_key(&mut self, from: &str, d: &Json) {
        let Some(p) = self.peers.get_mut(from) else { return };
        let kid = d.i("kid") as u32;
        if d.i("v") < VERSION || p.keys.iter().any(|k| k.kid == kid) { return; }
        let Some(key) = unb64(d.get("box").str()).and_then(|b| self.eph.unwrap(&p.x, &self.board, from, &self.me, kid, &b)) else { return log!("call: a key from {from} didn't open") };
        p.keys.push(PeerKey { kid, key, seen: Window::new() });
        p.keys.sort_by_key(|k| k.kid);
        if p.keys.len() > 4 { p.keys.remove(0); }
    }

    /// Who's in the call now, you included.
    pub fn people(&mut self, now: &[String]) {
        let now: HashSet<&String> = now.iter().filter(|u| **u != self.me).collect();
        let gone: Vec<String> = self.roster.keys().filter(|u| !now.contains(u)).cloned().collect();
        let mut changed = !gone.is_empty();
        for u in gone { self.roster.remove(&u); self.peers.remove(&u); } // they come back with a fresh hello
        for u in now { if !self.roster.contains_key(u) { self.roster.insert(u.clone(), Instant::now()); changed |= self.peers.contains_key(u); } }
        if changed { self.rotate(); }
    }
    /// A new sending key soon, for whoever may have it then.
    pub fn rotate(&mut self) { if self.rotate_at.is_none() { self.rotate_at = Some(Instant::now() + ROTATE); } }
    pub fn next_due(&self) -> Instant { self.rotate_at.map_or(self.resync_at, |r| r.min(self.resync_at)) }
    pub fn due(&mut self, w: &dyn World) -> Vec<Out> {
        let t = Instant::now();
        let mut out = vec![];
        if self.rotate_at.is_some_and(|r| r <= t) {
            self.rotate_at = None;
            if let Some(n) = self.next.take() { self.cur = n; } // out for a while already
            self.last += 1;
            let k = SendKey { kid: self.last, key: crypto::random_n(), counter: 0 };
            for u in self.roster.keys() { out.extend(self.key_for(w, u, &k)); }
            (self.next, self.switch_at) = (Some(k), t + SWITCH);
        }
        if self.resync_at <= t {
            self.resync_at = t + RESYNC;
            // A hello makes them answer with theirs, and send their keys again.
            for (u, since) in &self.roster { if since.elapsed() >= RESYNC && self.peers.get(u).is_none_or(|p| p.keys.is_empty()) { out.push((Some(u.clone()), self.hello(w, false))); } }
        }
        out
    }

    /// The call's code, and how it is with each of the others.
    pub fn state(&self, w: &dyn World) -> (String, Vec<(String, With)>) {
        let mut all = BTreeMap::from([(self.me.clone(), self.my_id.clone())]);
        let mut v: Vec<(String, With)> = self.roster.iter().map(|(u, since)| {
            let p = self.peers.get(u);
            all.insert(u.clone(), p.map_or("?".into(), |p| p.id.clone()));
            (u.clone(), match p {
                None => if since.elapsed() > GRACE { With::Cant } else { With::Waiting },
                Some(p) if p.changed => With::Changed,
                Some(p) if w.automated(&p.id) => if p.keys.is_empty() { With::Waiting } else { With::PlayOnly },
                Some(p) if !w.allowed(&p.id, &self.board) => With::Unapproved,
                Some(p) => if p.keys.is_empty() { With::Waiting } else { With::Ok },
            })
        }).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        (call_code(&all), v)
    }
}

/// `--go-call`: a call's keys and frames, swapped with the Go client's own
/// code (tools/gocheck).
pub fn go_call() {
    let mut l = std::io::stdin().lines().map(|l| Json::parse(&l.unwrap()).unwrap());
    let b = "bo\tard";
    for i in 0..50u32 {
        let (me, eph) = (crate::account::Identity::new("rust", crypto::random_n()), Eph::new());
        println!("{}", jobj! { "id": &me.id, "eph": b64(&eph.x_pub), "kem": b64(eph.kem_pub()), "sig": b64(&crypto::ed25519_sign(&me.seed, &hello_message(b, "rust", &eph.x_pub, eph.kem_pub()))) });
        let j = l.next().expect("Go stopped");
        let un = |k: &str| unb64(j.get(k).str()).unwrap();
        let (x, kem): (Key, _) = (un("eph").try_into().unwrap(), un("kem"));
        assert!(crypto::ed25519_verify(&unhex(j.get("id").str()).unwrap(), &hello_message(b, "gö", &x, &kem), &un("sig")), "Go's hello");
        let key = eph.unwrap(&x, b, "gö", "rust", j.i("kid") as u32, &un("box")).expect("a key from Go");
        let (kind, mut f) = ([AUDIO, VP8, H264][i as usize % 3], un("frame"));
        if kind == H264 { f = unwrap(&f).expect("a picture from Go"); }
        assert_eq!(frame_header(&f), Some((j.i("kid") as u8, j.i("counter") as u32)));
        assert_eq!(open_frame(&key, kind, &f).expect("a frame from Go"), un("plain"));
        let who = [("gö", j.s("id")), ("rust", me.id.clone()), ("zed", "?".into())].map(|(n, k)| (n.to_string(), k)).into();
        assert_eq!(call_code(&who), j.s("code"));
        let (key, plain) = (crypto::random_n::<32>(), crypto::random_n::<200>());
        println!("{}", jobj! { "kid": i as i64, "counter": i as i64 * 1000, "box": b64(&eph.wrap(&x, &mlkem::Ek::new(&kem).unwrap(), b, "rust", "gö", i, &key).unwrap()), "frame": b64(&seal_frame(&key, i as u8, i * 1000, kind, &plain)), "plain": b64(&plain) });
    }
    eprintln!("calls: go and rust take each other's hellos, keys and frames, and work out the same code");
}

#[cfg(test)]
mod tests {
    use super::*;
    struct All(crate::account::Identity);
    impl World for All {
        fn sign(&self, m: &[u8]) -> (String, Option<String>) { (b64(&crypto::ed25519_sign(&self.0.seed, m)), None) }
        fn signed(&mut self, k: &str, m: &[u8], s: &str, _: &str) -> bool { crypto::ed25519_verify(&unhex(k).unwrap(), m, &unb64(s).unwrap_or_default()) }
        fn changed(&mut self, _: &str, _: &str) -> bool { false }
        fn allowed(&self, _: &str, _: &str) -> bool { true }
        fn automated(&self, _: &str) -> bool { false }
    }
    /// Passes messages between people until there are no more.
    fn pass(ps: &mut [(Crypt, All)], mut q: Vec<(usize, Out)>) {
        while let Some((i, (to, d))) = q.pop() {
            let (from, key) = (ps[i].0.me.clone(), ps[i].1 .0.id.clone());
            for j in 0..ps.len() {
                if j == i || to.as_ref().is_some_and(|t| *t != ps[j].0.me) { continue; }
                let mut m = jobj! { "board_id": "b", "from": &from, "from_key": &key, "data": d.clone() };
                if let Some(t) = &to { m.set("to", t); }
                let (c, w) = &mut ps[j];
                q.extend(c.message(w, &m).into_iter().map(|o| (j, o)));
            }
        }
    }
    #[test]
    fn a_call() {
        let mk = |n: &str, s: u8| { let id = crate::account::Identity::new(n, [s; 32]); (Crypt::new("b", n, &id.id), All(id)) };
        let mut ps = vec![mk("ann", 1), mk("bob", 2)];
        let here = |ps: &mut [(Crypt, All)], v: &[&str]| { let v: Vec<String> = v.iter().map(|s| s.to_string()).collect(); for p in ps.iter_mut() { p.0.people(&v); } };
        here(&mut ps, &["ann", "bob"]);
        for i in 0..2 { let h = ps[i].0.hello(&ps[i].1, false); pass(&mut ps, vec![(i, (None, h))]); }
        let f = ps[0].0.seal(AUDIO, b"hello bob");
        assert_eq!(ps[1].0.open("ann", AUDIO, &f).as_deref(), Some(&b"hello bob"[..]));
        assert!(ps[1].0.open("ann", AUDIO, &f).is_none(), "the same frame twice");
        let mut bad = ps[0].0.seal(AUDIO, b"x"); bad[0] ^= 1;
        assert!(ps[1].0.open("ann", AUDIO, &bad).is_none() && ps[1].0.open("ann", AUDIO, b"plain sound").is_none() && ps[1].0.open("zed", AUDIO, &f).is_none());
        assert_eq!((ps[0].0.state(&ps[0].1).1, ps[0].0.state(&ps[0].1).0), (vec![("bob".into(), With::Ok)], ps[1].0.state(&ps[1].1).0));
        // Someone new doesn't get the key that was in use before they came.
        ps.push(mk("cat", 3));
        here(&mut ps, &["ann", "bob", "cat"]);
        let h = ps[2].0.hello(&ps[2].1, false); pass(&mut ps, vec![(2, (None, h))]);
        let before = ps[0].0.seal(AUDIO, b"still the old key");
        assert!(ps[2].0.open("ann", AUDIO, &before).is_none() && ps[1].0.open("ann", AUDIO, &before).is_some());
        std::thread::sleep(ROTATE + Duration::from_millis(20));
        for i in 0..3 { let o = { let (c, w) = &mut ps[i]; c.due(w) }; pass(&mut ps, o.into_iter().map(|o| (i, o)).collect()); }
        ps[0].0.switch_at = Instant::now();
        let f = ps[0].0.seal(AUDIO, b"hello both");
        assert!((1..3).all(|i| ps[i].0.open("ann", AUDIO, &f).as_deref() == Some(b"hello both")));
        // …and someone who's left doesn't get the next one.
        here(&mut ps, &["ann", "bob"]);
        std::thread::sleep(ROTATE + Duration::from_millis(20));
        for i in 0..2 { let o = { let (c, w) = &mut ps[i]; c.due(w) }; assert!(o.iter().all(|o| o.0.as_deref() != Some("cat"))); pass(&mut ps, o.into_iter().map(|o| (i, o)).collect()); }
        ps[0].0.switch_at = Instant::now();
        let f = ps[0].0.seal(AUDIO, b"without cat");
        assert!(ps[2].0.open("ann", AUDIO, &f).is_none() && ps[1].0.open("ann", AUDIO, &f).is_some());
    }
    #[test]
    fn pictures() {
        let key = [7; 32];
        for (i, n) in [0usize, 1, 5000, 70000].into_iter().enumerate() {
            let p = vec![0u8; n];
            for k in [VP8, H264] {
                let f = seal_frame(&key, 1, i as u32, k, &p);
                let g = if k == H264 { assert!(f[4..].windows(3).all(|w| w != [0, 0, 1])); unwrap(&f).unwrap() } else { f };
                assert_eq!((open_frame(&key, k, &g), open_frame(&key, AUDIO, &g)), (Some(p.clone()), None));
            }
        }
        for v in [&[0, 0, 3, 0, 0, 0, 1, 2][..], &[0, 0], &[3, 0, 0, 2, 0, 0, 3]] { assert_eq!(unwrap(&wrap(v)).as_deref(), Some(v)); }
        assert!(unwrap(&[0, 0, 0, 1, 0x67, 1]).is_none() && unwrap(&[0, 0, 0, 1, 1, 5, 0, 0, 1, 9]).is_none() && unwrap(&[]).is_none());
    }
    #[test]
    fn windows_and_codes() {
        let mut w = Window::new();
        assert!(w.check(10) && !w.check(10) && w.check(5) && w.check(5000) && !w.check(10) && w.check(4999) && !w.check(4999) && w.check(9000) && !w.check(4000));
        // (What the digits are is checked against Go's by tools/gocheck.)
        let m: BTreeMap<String, String> = [("ann", "AA"), ("bob", "bb")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        assert_eq!(call_code(&m).len(), 23);
        assert!(frame_header(&[0; 22]).is_none() && open_frame(&[0; 32], AUDIO, b"abc").is_none());
    }
}
