//! What this app remembers about other people's keys, so none of it can be
//! quietly swapped or dropped later: pqsign.go's pins (pq_identities.json)
//! and the identity keys seen per server (chriscord_e2ee_keys.json).
//!
//! The files are the Go client's. They're read again before every change and
//! written back whole, so what either client knows is kept.

use crate::account::Identity;
use crate::crypto::{ed25519_verify, mldsa, sha256};
use crate::json::Json;
use crate::util::{self, b64, config_dir, unb64, unhex};
use std::collections::HashSet;

pub const PQ_SIG_SUITE: &str = "ed25519+mldsa65";
pub const PQ_SUITE: &str = "x25519+mlkem768+hkdf-sha256+chacha20poly1305";
const CTX: &[u8] = b"chriscord-v1";

pub struct Pins {
    pq: Json,
    people: Json,
    /// The server on screen carries ML-DSA signatures (so they're required).
    pub server_pq: bool,
    /// ML-DSA signatures already checked (they're slow on old laptops, and
    /// the same ones come with every key fetch): hash of key, message, signature.
    good: HashSet<[u8; 32]>,
}

fn load(name: &str) -> Json { std::fs::read_to_string(config_dir().join(name)).ok().and_then(|s| Json::parse(&s)).filter(|j| matches!(j, Json::Obj(_))).unwrap_or(Json::obj()) }
fn save(name: &str, j: &Json) { if let Err(e) = util::write_atomic(&config_dir().join(name), j.pretty().as_bytes()) { crate::log!("WARNING: couldn't save {name}: {e}"); } }
const PQ_FILE: &str = "pq_identities.json";
const PEOPLE_FILE: &str = "chriscord_e2ee_keys.json";

pub fn dsa_sign(id: &Identity, msg: &[u8]) -> String { b64(&id.dsa.sign(CTX, msg)) }

pub fn bind_message(ed: &[u8], sig_pub: &[u8]) -> Vec<u8> { [b"chriscord-pqid-v1/bind\0", PQ_SIG_SUITE.as_bytes(), b"\0", ed, sig_pub].concat() }
pub fn bundle_message(ed: &[u8], sig_pub: &[u8], x: &[u8], ek: &[u8]) -> Vec<u8> { [b"chriscord-pqid-v1/bundle\0", PQ_SIG_SUITE.as_bytes(), b"\0", ed, sig_pub, x, ek].concat() }

impl Pins {
    pub fn load() -> Pins { Pins { pq: load(PQ_FILE), people: load(PEOPLE_FILE), server_pq: false, good: HashSet::new() } }

    fn change_pq(&mut self, f: impl FnOnce(&mut Json)) {
        let mut j = load(PQ_FILE);
        if j == Json::obj() { j = self.pq.clone(); }
        f(&mut j);
        save(PQ_FILE, &j);
        self.pq = j;
    }

    /// Checks sig64 over msg by the ML-DSA key pub64.
    pub fn dsa_verify(&mut self, pub64: &str, msg: &[u8], sig64: &str) -> bool {
        let (Some(pk), Some(sig)) = (unb64(pub64), unb64(sig64)) else { return false };
        let h = sha256(&[&sha256(&pk)[..], &sha256(msg), &sha256(&sig)].concat());
        if self.good.contains(&h) { return true; }
        let ok = mldsa::verify(&pk, CTX, msg, &sig);
        if ok { self.good.insert(h); }
        ok
    }

    /// The ML-DSA key (base64) pinned for an identity key.
    pub fn pinned(&self, ed: &str) -> Option<&str> { self.pq.get("keys").get(&ed.to_lowercase()).opt_str() }

    pub fn pin(&mut self, ed: &str, pub64: &str) -> Result<(), &'static str> {
        match self.pinned(ed) {
            Some(k) if k == pub64 => Ok(()),
            Some(_) => Err("their quantum-safe key isn't the one seen before — someone may be impersonating them"),
            None => { let ed = ed.to_lowercase(); self.change_pq(|j| { if j.get("keys").get(&ed).is_null() { j.at("keys").set(&ed, pub64); } }); Ok(()) }
        }
    }

    /// Whether pub64 is an ML-DSA key that ed's identity key signed as its own.
    pub fn bound(ed: &str, pub64: &str, bind: &str) -> bool {
        match (unhex(ed), unb64(pub64), unhex(bind)) {
            (Some(e), Some(p), Some(b)) => e.len() == 32 && p.len() == mldsa::PK_LEN && ed25519_verify(&e, &bind_message(&e, &p), &b),
            _ => false,
        }
    }

    /// On connecting: once a server has carried ML-DSA signatures it can't
    /// switch the requirement off by claiming otherwise.
    pub fn note_server(&mut self, domain: &str, says: bool) {
        let hp = crate::net::host_port(domain);
        let before = self.pq.get("servers").b(&hp);
        if says && !before { self.change_pq(|j| { j.at("servers").set(&hp, true); }); }
        if before && !says { crate::log!("pq: {hp} says it doesn't carry quantum-safe signatures any more — still requiring them"); }
        self.server_pq = says || before;
    }

    /// The ML-DSA half of checking someone's published keys.
    pub fn check_member(&mut self, ed: &str, m: &Json, x: &[u8], ek: &[u8]) -> bool {
        let who = &ed[..ed.len().min(16)];
        if let (Some(p), Some(bind), Some(sig)) = (m.get("pq_id").opt_str(), m.get("pq_id_bind").opt_str(), m.get("pq_id_sig").opt_str()) {
            let ok = Pins::bound(ed, p, bind) && self.dsa_verify(p, &bundle_message(&unhex(ed).unwrap_or_default(), &unb64(p).unwrap_or_default(), x, ek), sig);
            let why = if !ok { Some("their quantum-safe signatures don't check out") } else { self.pin(ed, p).err() };
            if let Some(w) = why { crate::log!("e2ee: {who}…'s keys: {w} — not sealing anything for them"); }
            return why.is_none();
        }
        if self.server_pq && self.pinned(ed).is_some() {
            crate::log!("e2ee: {who}…'s keys came without their quantum-safe signature (they had one before) — not sealing anything for them");
            return false;
        }
        true
    }

    /// Whether an X25519-only key box may still be opened: only for
    /// generations from before this app first looked at the channel.
    pub fn classical_allowed(&mut self, domain: &str, board: &str, latest: i64, gen: i64) -> bool {
        let k = format!("{}|{board}", crate::net::host_port(domain));
        if self.pq.get("classical").get(&k).is_null() { self.change_pq(|j| { if j.get("classical").get(&k).is_null() { j.at("classical").set(&k, latest); } }); }
        gen <= self.pq.get("classical").i(&k)
    }

    /// Whether a plugin's quantum-safe lane key may be missing: not once
    /// it's had one.
    pub fn lane_pq(&mut self, plugin: &str, has: bool) -> bool {
        let k = plugin.to_lowercase();
        let seen = self.pq.get("lanes").b(&k);
        if has && !seen { self.change_pq(|j| { j.at("lanes").set(&k, true); }); }
        has || !seen
    }
    /// The identity key seen for someone here.
    pub fn key_of(&self, domain: &str, user: &str) -> Option<String> { self.people.get(domain).get(user).opt_str().map(String::from) }

    /// Remembers the identity key seen for a name here. Some(old) the one
    /// time it turns out different.
    pub fn person(&mut self, domain: &str, user: &str, key: &str) -> Option<String> {
        let old = self.people.get(domain).get(user).opt_str().map(String::from);
        if old.as_deref() == Some(key) { return None; }
        let mut j = load(PEOPLE_FILE);
        j.at(domain).set(user, key);
        save(PEOPLE_FILE, &j);
        self.people = j;
        old
    }
}
