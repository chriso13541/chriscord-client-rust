//! End-to-end encryption of messages, statuses and files: the formats. What
//! to do with them (who gets a key, when a new one is made) is session.rs.
//! Ported from textcrypt.go, pqcrypt.go, msgsig.go and filecrypt.go.

use crate::account::Identity;
use crate::crypto::{self, sha256, Aead};
use crate::json::Json;
use crate::pins::PQ_SUITE;
use crate::util::{b64, unb64};

pub const PRESENCE: &str = "@presence";
pub type Key = [u8; 32];

// ── Channel-key boxes ────────────────────────────────────────────────────────

pub fn enc_key_message(x: &[u8]) -> Vec<u8> { [b"chriscord-e2ee-v1/enc-key\0", x].concat() }
pub fn enc_bundle_message(x: &[u8], ek: &[u8]) -> Vec<u8> { [b"chriscord-e2ee-v2/enc-bundle\0", PQ_SUITE.as_bytes(), b"\0", x, ek].concat() }

/// What a box's sealer signs with ML-DSA.
pub fn box_sig_message(board: &str, gen: i64, from: &str, to: &str, sealed: &str) -> Vec<u8> {
    let mut m = format!("chriscord-e2ee-v2/box-sig\0{}\0{board}\0{gen}\0{}\0{}\0", crate::pins::PQ_SIG_SUITE, from.to_lowercase(), to.to_lowercase()).into_bytes();
    m.extend(sha256(sealed.as_bytes()));
    m
}

fn box_context(v: &str, board: &str, gen: i64, from: &str, to: &str, from_x: &Key, to_x: &Key) -> Vec<u8> {
    let mut c = format!("chriscord-e2ee-{v}/channel-key\0{board}\0{gen}\0{}\0{}\0", from.to_lowercase(), to.to_lowercase()).into_bytes();
    c.extend_from_slice(from_x);
    c.extend_from_slice(to_x);
    c
}

/// The one-off key of a hybrid box: breaking it takes X25519 *and* ML-KEM.
pub fn hybrid(dh: &Key, ss: &Key, ek: &[u8], ct: &[u8], ctx: &[u8]) -> Key {
    let mut ikm = [dh.as_slice(), ss].concat();
    let info = [b"chriscord-e2ee-v2/hybrid\0", PQ_SUITE.as_bytes(), b"\0", &sha256(ek), &sha256(ct), ctx].concat();
    let k = crypto::hkdf(&ikm, &info);
    crypto::wipe(&mut ikm);
    k
}

pub fn seal_box(me: &Identity, to: &str, to_x: &Key, to_ek: &crypto::mlkem::Ek, board: &str, gen: i64, key: &Key) -> Option<String> {
    let dh = crypto::x25519(&me.enc_priv, to_x)?;
    let (ss, mut out) = to_ek.encapsulate();
    let k = hybrid(&dh, &ss, &to_ek.bytes, &out, &box_context("v2", board, gen, &me.id, to, &me.enc_pub, to_x));
    let nonce: [u8; 12] = crypto::random_n();
    out.extend(nonce);
    out.extend(Aead::ChaCha20Poly1305.seal(&k, &nonce, b"", key));
    Some(format!("pq1:{}", b64(&out)))
}

/// The key in a box for this account, and whether only classical crypto
/// protected it (an older X25519-only box).
pub fn open_box(me: &Identity, from: &str, from_x: &Key, board: &str, gen: i64, sealed: &str) -> Option<(Key, bool)> {
    let dh = crypto::x25519(&me.enc_priv, from_x)?;
    let (k, rest, classical) = match sealed.strip_prefix("pq1:") {
        Some(b) => {
            let raw = unb64(b)?;
            let (ct, rest) = raw.split_at_checked(crypto::mlkem::CT_LEN)?;
            let ss = me.kem.decapsulate(ct)?;
            (hybrid(&dh, &ss, &me.kem.ek.bytes, ct, &box_context("v2", board, gen, from, &me.id, from_x, &me.enc_pub)), rest.to_vec(), false)
        }
        None => (crypto::hkdf(&dh, &box_context("v1", board, gen, from, &me.id, from_x, &me.enc_pub)), unb64(sealed)?, true),
    };
    let (nonce, ct) = rest.split_at_checked(12)?;
    let key = Aead::ChaCha20Poly1305.open(&k, nonce.try_into().ok()?, b"", ct)?;
    Some((key.try_into().ok()?, classical))
}

// ── Messages ─────────────────────────────────────────────────────────────────

fn msg_aad(board: &str, gen: i64) -> Vec<u8> { format!("chriscord-e2ee-v1/msg\0{board}\0{gen}").into_bytes() }

pub fn seal_text(key: &Key, board: &str, gen: i64, plain: &Json) -> String {
    format!("e2ee:1:{gen}:{}", b64(&crypto::xseal(key, &msg_aad(board, gen), plain.to_string().as_bytes())))
}

/// (generation, ciphertext) of an encrypted message; None for a plain one.
pub fn parse_text(c: &str) -> Option<(i64, Vec<u8>)> {
    let (g, b) = c.strip_prefix("e2ee:1:")?.split_once(':')?;
    let gen = g.parse::<i64>().ok().filter(|g| *g >= 1)?;
    Some((gen, unb64(b)?))
}

pub fn open_text(key: &Key, board: &str, gen: i64, blob: &[u8]) -> Option<Json> {
    Json::parse(std::str::from_utf8(&crypto::xopen(key, &msg_aad(board, gen), blob)?).ok()?).filter(|j| matches!(j, Json::Obj(_)))
}

/// What a message's writer signs: every field with its length in front.
pub fn msg_sig_message(board: &str, gen: i64, p: &Json) -> Vec<u8> {
    let mut b = String::from("chriscord-e2ee-v1/msg-sig\0");
    let put = |b: &mut String, s: &str| { b.push_str(&format!("{}:{s}", s.len())) };
    let files = p.get("a").arr();
    for s in [board, &gen.to_string(), p.get("u").str(), p.get("t").str(), &files.len().to_string()] { put(&mut b, s); }
    for f in files {
        for s in [f.get("u").str(), f.get("n").str(), f.get("m").str(), &f.i("z").to_string(), f.get("k").str(), &f.b("s").to_string(), &f.b("x").to_string()] { put(&mut b, s); }
    }
    let l = p.get("l");
    let preview: Vec<&str> = if l.is_null() { vec![] } else { ["u", "t", "d", "s", "k", "v", "i"].iter().map(|k| l.get(k).str()).collect() };
    b.push_str(&preview.len().to_string());
    for s in preview { b.push_str(&format!(":{}:{s}", s.len())); }
    b.into_bytes()
}

// ── Files ────────────────────────────────────────────────────────────────────

pub const CHUNK: usize = 64 * 1024;
pub const FILE_MAGIC: &[u8; 8] = b"CCE2\x01\0\0\0";

/// A piece's nonce: where it is in the file, and whether it's the last.
pub fn chunk_nonce(i: u64, last: bool) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..8].copy_from_slice(&i.to_be_bytes());
    n[8] = last as u8;
    n
}

/// Decrypts an attachment (64 KB chunks, each sealed with its position; the
/// last one flagged, so a shortened file doesn't open).
pub fn open_file(key: &Key, size: usize, blob: &[u8]) -> Option<Vec<u8>> {
    let mut rest = blob.strip_prefix(FILE_MAGIC)?;
    let chunks = size.div_ceil(CHUNK).max(1);
    let mut out = Vec::with_capacity(size.min(blob.len()));
    for i in 0..chunks {
        let last = i + 1 == chunks;
        let n = if last { size - i * CHUNK } else { CHUNK } + 16;
        let (ct, r) = rest.split_at_checked(n)?;
        out.extend(Aead::ChaCha20Poly1305.open(key, &chunk_nonce(i as u64, last), b"", ct)?);
        rest = r;
    }
    Some(out)
}

#[cfg(test)]
#[test]
fn boxes_and_messages() {
    let (a, b) = (Identity::new("a", [1; 32]), Identity::new("b", [2; 32]));
    let s = seal_box(&a, &b.id, &b.enc_pub, &b.kem.ek, "board", 3, &[9; 32]).unwrap();
    assert_eq!(open_box(&b, &a.id, &a.enc_pub, "board", 3, &s), Some(([9; 32], false)));
    assert!(open_box(&b, &a.id, &a.enc_pub, "board", 4, &s).is_none()); // another generation
    assert!(open_box(&a, &a.id, &a.enc_pub, "board", 3, &s).is_none()); // not for them
    let m = crate::jobj! { "u": "a", "t": "hé <b>" };
    let c = seal_text(&[9; 32], "board", 3, &m);
    let (g, blob) = parse_text(&c).unwrap();
    assert_eq!(open_text(&[9; 32], "board", g, &blob), Some(m));
    assert!(open_text(&[9; 32], "other", g, &blob).is_none());
    assert!(parse_text("hello").is_none() && parse_text("e2ee:1:0:AA==").is_none());
}
