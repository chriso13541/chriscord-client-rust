//! Plugin lanes (lane.go, lanes_app.go): an end-to-end encrypted line between
//! this app and a server's plugin. Commands and clicks go one way, answers
//! and panels the other; the server passes them on without being able to
//! read, change, replay or make them up. It can only hold them back, and the
//! counters show that.

use crate::account::Identity;
use crate::crypto::{self, mlkem, Aead};
use crate::json::Json;
use crate::util::{self, b64, hex, unb64, unhex, unhex_n, Res};
use crate::{e2ee, jobj};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const CTX: &str = "chriscord-lane-v1";
const CTX_PQ: &str = "chriscord-lane-v2";
const MOST: usize = 64 << 10;
const TO: u8 = 1;
const FROM: u8 = 2;

/// One lane's keys and counters.
pub struct Keys { pub sid: String, to: [u8; 32], from: [u8; 32], sent: u64, got: Option<u64>, pub missed: u64 }

impl Keys {
    fn new(ikm: &[u8], salt: &[u8], eph: &[u8; 32], info: &str) -> Keys {
        let k: [u8; 64] = crypto::hkdf_salt(salt, ikm, info.as_bytes());
        Keys { sid: hex(&crypto::sha256(eph)[..16]), to: k[..32].try_into().unwrap(), from: k[32..].try_into().unwrap(), sent: 0, got: None, missed: 0 }
    }
    fn nonce(n: u64) -> [u8; 12] { let mut b = [0; 12]; b[4..].copy_from_slice(&n.to_be_bytes()); b }
    fn aad(&self, dir: u8) -> Vec<u8> { [format!("{CTX}\0{}\0", self.sid).as_bytes(), &[dir]].concat() }
    pub fn seal(&mut self, plain: &str) -> (u64, String) { let n = self.sent; self.sent += 1; (n, b64(&Aead::ChaCha20Poly1305.seal(&self.to, &Self::nonce(n), &self.aad(TO), plain.as_bytes()))) }
    pub fn open(&mut self, n: u64, data: &str) -> Res<Vec<u8>> {
        if data.len() > MOST * 4 / 3 + 8 { return Err("too big".into()); }
        let next = self.got.map_or(0, |g| g.wrapping_add(1));
        if n < next { return Err("an old or repeated message".into()); }
        let p = Aead::ChaCha20Poly1305.open(&self.from, &Self::nonce(n), &self.aad(FROM), &unb64(data).ok_or("unreadable")?).ok_or("doesn't open (tampered with, or not for this lane)")?;
        self.missed += n - next;
        self.got = Some(n);
        Ok(p)
    }
}

/// A new lane to a plugin, and the message that opens it.
fn open(id: &Identity, name: &str, plugin: &str, enc: &[u8; 32], ek: Option<&mlkem::Ek>) -> Res<(Keys, Json)> {
    let eph: [u8; 32] = crypto::random_n();
    let public = crypto::x25519_public(&eph);
    let shared = crypto::x25519(&eph, enc).ok_or("the plugin's key is no good")?;
    let mut m = jobj! { "type": "plugin_lane", "n": 0i64, "eph": b64(&public) };
    let mut k = match ek {
        Some(ek) => {
            let (secret, ct) = ek.encapsulate();
            m.set("kem", b64(&ct));
            Keys::new(&[shared, secret].concat(), &[&public[..], enc, &crypto::sha256(&ct)].concat(), &public, CTX_PQ)
        }
        None => Keys::new(&shared, &[public, *enc].concat(), &public, CTX),
    };
    let at = util::now();
    let mut msg = format!("{CTX}/hello\0{}\0{plugin}\0", k.sid).into_bytes();
    msg.extend((at as u64).to_be_bytes());
    let hello = jobj! { "v": if ek.is_some() { 2i64 } else { 1 }, "plugin": plugin, "key": &id.id, "name": name, "at": at, "sig": id.sign(&msg) };
    let (_, data) = k.seal(&hello.to_string());
    m.set("sid", &k.sid).set("data", data);
    Ok((k, m))
}

struct Lane { keys: Keys, /** The last thing sent, in case the plugin's forgotten the lane. */ last: Option<(String, Instant)>, pinged: Instant }

/// The server's plugins, and the lanes to them.
#[derive(Default)]
pub struct Lanes {
    /// As the server lists them, by id.
    pub plugins: Vec<Json>,
    open: HashMap<String, Lane>,
    /// Panels that came on lanes: plugin → channel ("" for everyone) → panel.
    panels: HashMap<String, HashMap<String, Json>>,
    /// Which channel each command was sent from.
    asked: HashMap<String, String>,
    reopened: HashMap<String, Instant>,
    domain: String,
    pub blocked: HashSet<String>,
    /// Identity keys of plugins seen taking lanes here: never again sent
    /// anything in the clear, whatever the server says about them later.
    pinned: HashSet<String>,
}

const PINS: &str = "chriscord_lane_plugins.json";
const BLOCKED: &str = "chriscord_blocked_plugins.json";
fn read(file: &str, domain: &str) -> HashSet<String> { std::fs::read_to_string(util::config_dir().join(file)).ok().and_then(|s| Json::parse(&s)).map(|j| j.get(domain).arr().iter().map(|x| x.str().to_string()).collect()).unwrap_or_default() }
fn write(file: &str, domain: &str, set: &HashSet<String>) {
    let p = util::config_dir().join(file);
    let mut j = std::fs::read_to_string(&p).ok().and_then(|s| Json::parse(&s)).unwrap_or(Json::obj());
    let mut v: Vec<&String> = set.iter().collect();
    v.sort();
    if v.is_empty() { j.remove(domain) } else { j.set(domain, v.into_iter().map(Json::from).collect::<Vec<_>>()); }
    if let Err(e) = util::write_atomic(&p, j.pretty().as_bytes()) { crate::log!("lanes: saving {file}: {e}"); }
}

/// What the signed member list makes of a key.
pub enum Listed { Plugin, NotPlugin, NoList, Loading, Bad }

/// What came on a lane.
pub enum Came { Nothing, /** Text for you: (plugin, channel, text, an error). */ Reply(String, String, String, bool), /** A panel changed. */ Panel, /** For everyone in a channel: (plugin, channel, id, text, when). */ Notice(String, String, String, String, i64), /** The plugin's forgotten the lane: open another, and send this again. */ Again(String, Option<String>) }

impl Lanes {
    pub fn new(domain: &str) -> Lanes { Lanes { domain: domain.into(), blocked: read(BLOCKED, domain), pinned: read(PINS, domain).into_iter().map(|k| k.to_lowercase()).collect(), ..Default::default() } }
    pub fn get(&self, id: &str) -> &Json { static NONE: Json = Json::Null; self.plugins.iter().find(|p| p.get("id").str() == id).unwrap_or(&NONE) }
    pub fn name(&self, id: &str) -> String { let n = self.get(id).s("name"); if n.is_empty() { id.into() } else { n } }
    fn drop_lane(&mut self, id: &str) { self.open.remove(id); self.panels.remove(id); }

    /// The server's list again: gives the plugins to open lanes to.
    pub fn listed(&mut self, j: &Json) -> Vec<String> {
        let new: Vec<Json> = j.get("plugins").arr().iter().filter(|p| !p.get("id").str().is_empty()).cloned().collect();
        let mut want = vec![];
        let mut pin = false;
        for p in &new {
            let id = p.s("id");
            let old = self.get(&id).clone();
            if !p.b("lanes") { self.drop_lane(&id); continue; }
            pin |= self.pinned.insert(p.s("public_key").to_lowercase());
            // It's restarted, or its keys changed: its lane's gone.
            if !old.is_null() && (!old.b("connected") && p.b("connected") || !old.s("public_key").eq_ignore_ascii_case(p.get("public_key").str()) || old.get("enc_key") != p.get("enc_key")) { self.drop_lane(&id); }
            if p.b("connected") && !self.open.contains_key(&id) && !self.blocked.contains(&id) { want.push(id); }
        }
        let gone: Vec<String> = self.open.keys().filter(|k| !new.iter().any(|p| p.get("id").str() == *k)).cloned().collect();
        for g in gone { self.drop_lane(&g); }
        self.plugins = new;
        if pin { write(PINS, &self.domain, &self.pinned); }
        want
    }
    /// The list for showing: lanes' own panels in place of the server's.
    pub fn shown(&self) -> Json {
        Json::Arr(self.plugins.iter().map(|p| {
            let (mut p, id) = (p.clone(), p.s("id"));
            if p.b("lanes") { let v: Vec<Json> = self.panels.get(&id).into_iter().flatten().map(|(b, x)| jobj! { "board_id": b.as_str(), "panel": x.clone() }).collect(); p.set("panels", v).set("sealed", true); }
            p.set("blocked", self.blocked.contains(&id));
            p
        }).collect())
    }
    pub fn block(&mut self, id: &str, on: bool) { if on { self.blocked.insert(id.into()); self.drop_lane(id); } else { self.blocked.remove(id); } write(BLOCKED, &self.domain, &self.blocked); }

    /// Opens a lane; gives what to send to do it.
    pub fn lane(&mut self, me: &Identity, name: &str, id: &str, list: impl Fn(&str) -> Listed) -> Res<Option<Json>> {
        if self.open.contains_key(id) { return Ok(None); }
        let (p, n) = (self.get(id).clone(), self.name(id));
        if self.blocked.contains(id) { return Err(format!("you've blocked {n} — unblock it in its menu to use it")); }
        let key = p.s("public_key").to_lowercase();
        let (Some(e), Some(sig)) = (unhex_n::<32>(p.get("enc_key").str()), unhex(p.get("enc_sig").str())) else { return Err(format!("{n} hasn't published its encryption key yet — try again in a moment")) };
        let ident = unhex(&key).unwrap_or_default();
        if !crypto::ed25519_verify(&ident, &e2ee::enc_key_message(&e), &sig) { return Err(format!("{n}'s encryption key isn't signed by it — not sending it anything")); }
        match list(&key) {
            Listed::Plugin => {}
            Listed::NotPlugin => return Err(format!("{n} isn't on this server's signed member list as a plugin — not sending it anything")),
            Listed::NoList => return Err("this server doesn't have its signed member list yet — nothing goes to plugins until the owner sets it up".into()),
            Listed::Loading => return Err("still checking this server's signed member list — try again in a moment".into()),
            Listed::Bad => return Err("this server's signed member list doesn't check out — not sending plugins anything".into()),
        }
        // Its ML-KEM key, if it has one: signed along with the other.
        let pq = if p.s("pq_key").is_empty() { None } else {
            let ek = unhex(p.get("pq_key").str()).filter(|k| unhex(p.get("pq_sig").str()).is_some_and(|s| crypto::ed25519_verify(&ident, &e2ee::enc_bundle_message(&e, k), &s))).and_then(|k| mlkem::Ek::new(&k));
            Some(ek.ok_or(format!("{n}: its quantum-safe key isn't signed by it"))?)
        };
        let (keys, mut m) = open(me, name, &key, &e, pq.as_ref())?;
        m.set("plugin", id);
        self.open.insert(id.into(), Lane { keys, last: None, pinged: Instant::now() });
        Ok(Some(m))
    }

    /// Whether something for this plugin goes on a lane; Err if it should
    /// but the server now says it can't.
    pub fn uses(&self, id: &str) -> Res<bool> {
        let p = self.get(id);
        if p.b("lanes") { return Ok(true); }
        if self.pinned.contains(&p.s("public_key").to_lowercase()) { return Err(format!("{} takes encrypted lanes, but this server now says it doesn't — nothing is sent to it in the clear. The server may be downgrading it. (If the plugin really did drop lanes, remove its entry from {PINS} in this app's settings folder.)", self.name(id))); }
        Ok(false)
    }
    /// A command or click, sealed on the plugin's (open) lane.
    pub fn send(&mut self, id: &str, what: Json, board: &str) -> Option<Json> {
        let no = hex(&crypto::random_n::<8>());
        if self.asked.len() > 500 { self.asked.clear(); }
        self.asked.insert(no.clone(), board.into());
        let mut what = what;
        what.set("id", no).set("board", board);
        self.send_raw(id, what.to_string(), true)
    }
    pub fn send_raw(&mut self, id: &str, plain: String, keep: bool) -> Option<Json> {
        let l = self.open.get_mut(id)?;
        let (n, data) = l.keys.seal(&plain);
        if keep { l.last = Some((plain, Instant::now())); }
        l.pinged = Instant::now();
        Some(jobj! { "type": "plugin_lane", "plugin": id, "sid": &l.keys.sid, "n": n as i64, "data": data })
    }
    /// Plugins forget lanes nothing's been said on for two hours.
    pub fn pings(&mut self) -> Vec<Json> { let due: Vec<String> = self.open.iter().filter(|l| l.1.pinged.elapsed().as_secs() > 900).map(|l| l.0.clone()).collect(); due.iter().filter_map(|id| self.send_raw(id, "{\"t\":\"ping\"}".into(), false)).collect() }

    /// plugin_lane and plugin_lane_gone, from the server.
    pub fn incoming(&mut self, m: &Json) -> Vec<Came> {
        let id = m.s("plugin");
        let name = self.name(&id);
        let Some(l) = self.open.get_mut(&id).filter(|l| l.keys.sid == m.get("sid").str()) else { return vec![] };
        if m.get("type").str() == "plugin_lane_gone" {
            let again = l.last.take().filter(|l| l.1.elapsed().as_secs() < 30).map(|l| l.0);
            self.drop_lane(&id);
            if self.reopened.insert(id.clone(), Instant::now()).is_some_and(|t| t.elapsed().as_secs() < 30) { return vec![Came::Panel, Came::Reply(id, String::new(), format!("{name} refused this app's encrypted connection. Its log says why (look for \"a lane from … refused\")."), true)]; }
            return vec![Came::Panel, Came::Again(id, again)];
        }
        let before = l.keys.missed;
        let plain = match l.keys.open(m.i("n") as u64, m.get("data").str()) { Ok(p) => p, Err(e) => { crate::log!("lanes: from {id}: {e}"); return vec![]; } };
        let missed = l.keys.missed - before;
        let mut out = vec![];
        if missed > 0 { out.push(Came::Reply(id.clone(), String::new(), format!("{missed} message{} from this plugin didn’t arrive — the server may be holding some back.", if missed == 1 { "" } else { "s" }), true)); }
        let Some(v) = std::str::from_utf8(&plain).ok().and_then(Json::parse) else { return out };
        let cut = |s: String| s.chars().take(2000).collect::<String>();
        out.push(match v.get("t").str() {
            "reply" => Came::Reply(id, self.asked.get(v.get("to").str()).cloned().unwrap_or_default(), cut(v.s("content")), v.b("error")),
            "notice" => {
                let t = cut(if v.s("text").is_empty() { v.s("content") } else { v.s("text") });
                let (b, n) = (v.s("board"), v.s("id"));
                if v.b("public") && !b.is_empty() && b.len() <= 200 && !n.is_empty() && n.len() <= 64 { Came::Notice(id, b, n, t, v.i("at")) } else { Came::Reply(id, b, t, v.b("error")) }
            }
            "panel" if v.get("board").str().len() <= 200 => { let m = self.panels.entry(id).or_default(); if matches!(v.get("panel"), Json::Obj(_)) { m.insert(v.s("board"), v.get("panel").clone()); } else { m.remove(v.get("board").str()); } Came::Panel }
            _ => Came::Nothing,
        });
        out
    }
}

/// `--go-lane`: a lane to the Go client's own plugin side (tools/gocheck).
pub fn go_lane() {
    let mut l = std::io::stdin().lines().map(|l| Json::parse(&l.unwrap()).unwrap());
    let p = l.next().unwrap();
    let me = Identity::new("me", crypto::random_n());
    let key = |k: &str| unhex_n::<32>(p.get(k).str()).unwrap();
    for pq in [true, false] {
        let ek = mlkem::Ek::new(&unhex(p.get("ek").str()).unwrap());
        let (mut k, m) = open(&me, "Zoë", p.get("key").str(), &key("enc"), ek.as_ref().filter(|_| pq)).unwrap();
        println!("{m}");
        let (n, d) = k.seal(r#"{"t":"command","command":"play","args":{"song":"é"}}"#);
        println!("{}", jobj! { "n": n as i64, "data": d });
        let r = l.next().unwrap();
        assert_eq!(k.open(r.i("n") as u64, r.get("data").str()).unwrap(), "{\"t\":\"reply\",\"content\":\"héllo\"}".as_bytes());
    }
    eprintln!("go's plugin side takes our lanes, and we take its answers");
}

#[cfg(test)]
#[test]
fn lane() {
    let me = Identity::new("me", [1; 32]);
    let plug = Identity::new("plug", [2; 32]);
    let (mut a, m) = open(&me, "me", &plug.id, &plug.enc_pub, Some(&plug.kem.ek)).unwrap();
    // The plugin's side, as lane.go's laneAcceptAtPlugin has it.
    let eph: [u8; 32] = unb64(m.get("eph").str()).unwrap().try_into().unwrap();
    let ct = unb64(m.get("kem").str()).unwrap();
    let shared = crypto::x25519(&plug.enc_priv, &eph).unwrap();
    let b = Keys::new(&[shared, plug.kem.decapsulate(&ct).unwrap()].concat(), &[&eph[..], &plug.enc_pub, &crypto::sha256(&ct)].concat(), &eph, CTX_PQ);
    let hello = Aead::ChaCha20Poly1305.open(&b.to, &Keys::nonce(0), &b.aad(TO), &unb64(m.get("data").str()).unwrap()).unwrap();
    let h = Json::parse(std::str::from_utf8(&hello).unwrap()).unwrap();
    let mut msg = format!("{CTX}/hello\0{}\0{}\0", b.sid, plug.id).into_bytes();
    msg.extend((h.i("at") as u64).to_be_bytes());
    assert!(h.i("v") == 2 && crypto::ed25519_verify(&unhex(&me.id).unwrap(), &msg, &unhex(h.get("sig").str()).unwrap()));
    let say = |n: u64, t: &str| b64(&Aead::ChaCha20Poly1305.seal(&b.from, &Keys::nonce(n), &b.aad(FROM), t.as_bytes()));
    assert_eq!(a.open(0, &say(0, "x")).unwrap(), b"x");
    assert!(a.open(0, &say(0, "x")).is_err(), "no replays");
    assert_eq!((a.open(3, &say(3, "y")).unwrap(), a.missed), (b"y".to_vec(), 2));
    assert!(a.open(4, &say(5, "z")).is_err());
}
