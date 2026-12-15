//! All the cryptography Chriscord uses, in one place.
//!
//! The classical half is aws-lc-rs (the same library rustls uses): SHA-256,
//! HMAC/HKDF, AES-GCM, ChaCha20-Poly1305, Ed25519 and X25519, with the
//! processor's own instructions where it has them. Argon2id, ML-KEM-768 and
//! ML-DSA-65 are RustCrypto's. tools/check_crypto.py checks them against
//! OpenSSL's, and tools/gocheck against the Go client.

use aws_lc_rs::{aead, agreement, digest, hmac as mac, rand as lcrand, signature::{self, KeyPair}};

pub fn random(b: &mut [u8]) { lcrand::fill(b).expect("no randomness"); } // never go on with guessable keys

pub fn random_n<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    random(&mut b);
    b
}

pub fn wipe(b: &mut [u8]) { zeroize::Zeroize::zeroize(b); }

pub fn sha256(d: &[u8]) -> [u8; 32] { digest::digest(&digest::SHA256, d).as_ref().try_into().unwrap() }
pub fn sha1(d: &[u8]) -> [u8; 20] { digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, d).as_ref().try_into().unwrap() }

fn hmac(key: &[u8], d: &[u8]) -> [u8; 32] { mac::sign(&mac::Key::new(mac::HMAC_SHA256, key), d).as_ref().try_into().unwrap() }

/// HKDF-SHA256 without a salt (as almost everywhere in Chriscord).
pub fn hkdf<const N: usize>(ikm: &[u8], info: &[u8]) -> [u8; N] { hkdf_salt(&[0; 32], ikm, info) }
pub fn hkdf_salt<const N: usize>(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; N] {
    let prk = hmac(salt, ikm);
    let (mut out, mut t, mut done, mut i) = ([0; N], vec![], 0, 1u8);
    while done < N {
        t.extend_from_slice(info);
        t.push(i);
        t = hmac(&prk, &t).to_vec();
        let n = (N - done).min(32);
        out[done..done + n].copy_from_slice(&t[..n]);
        done += n;
        i += 1;
    }
    out
}

// ── Sealing ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
pub enum Aead { Aes256Gcm, ChaCha20Poly1305 }

impl Aead {
    fn key(self, key: &[u8; 32]) -> aead::LessSafeKey {
        aead::LessSafeKey::new(aead::UnboundKey::new(match self { Aead::Aes256Gcm => &aead::AES_256_GCM, Aead::ChaCha20Poly1305 => &aead::CHACHA20_POLY1305 }, key).unwrap())
    }
    /// ciphertext || 16-byte tag
    pub fn seal(self, key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], pt: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(pt.len() + 16);
        out.extend_from_slice(pt);
        self.key(key).seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(*nonce), aead::Aad::from(aad), &mut out).expect("sealing failed");
        out
    }
    /// None if it isn't exactly what was sealed.
    pub fn open(self, key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ct: &[u8]) -> Option<Vec<u8>> {
        let mut b = ct.to_vec();
        let n = self.key(key).open_in_place(aead::Nonce::assume_unique_for_key(*nonce), aead::Aad::from(aad), &mut b).ok()?.len();
        b.truncate(n);
        Some(b)
    }
}

/// XChaCha20-Poly1305: HChaCha20 on the first 16 nonce bytes gives a key for
/// the ordinary cipher.
fn xkey(key: &[u8; 32], nonce: &[u8; 24]) -> ([u8; 32], [u8; 12]) {
    let w = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    let mut s = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0u32];
    for i in 0..8 { s[4 + i] = w(&key[i * 4..i * 4 + 4]); }
    for i in 0..4 { s[12 + i] = w(&nonce[i * 4..i * 4 + 4]); }
    let mut qr = |a: usize, b: usize, c: usize, d: usize| {
        s[a] = s[a].wrapping_add(s[b]); s[d] = (s[d] ^ s[a]).rotate_left(16);
        s[c] = s[c].wrapping_add(s[d]); s[b] = (s[b] ^ s[c]).rotate_left(12);
        s[a] = s[a].wrapping_add(s[b]); s[d] = (s[d] ^ s[a]).rotate_left(8);
        s[c] = s[c].wrapping_add(s[d]); s[b] = (s[b] ^ s[c]).rotate_left(7);
    };
    for _ in 0..10 {
        qr(0, 4, 8, 12); qr(1, 5, 9, 13); qr(2, 6, 10, 14); qr(3, 7, 11, 15);
        qr(0, 5, 10, 15); qr(1, 6, 11, 12); qr(2, 7, 8, 13); qr(3, 4, 9, 14);
    }
    let mut k = [0; 32];
    for (i, j) in [0, 1, 2, 3, 12, 13, 14, 15].into_iter().enumerate() { k[i * 4..i * 4 + 4].copy_from_slice(&s[j].to_le_bytes()); }
    let mut n = [0; 12];
    n[4..].copy_from_slice(&nonce[16..]);
    (k, n)
}

/// nonce || ciphertext || tag, with a random nonce.
pub fn xseal(key: &[u8; 32], aad: &[u8], pt: &[u8]) -> Vec<u8> {
    let nonce: [u8; 24] = random_n();
    let (k, n) = xkey(key, &nonce);
    let mut out = nonce.to_vec();
    out.extend(Aead::ChaCha20Poly1305.seal(&k, &n, aad, pt));
    out
}

pub fn xopen(key: &[u8; 32], aad: &[u8], blob: &[u8]) -> Option<Vec<u8>> {
    let (k, n) = xkey(key, blob.get(..24)?.try_into().ok()?);
    Aead::ChaCha20Poly1305.open(&k, &n, aad, &blob[24..])
}

// ── Keys ─────────────────────────────────────────────────────────────────────

// ── Signing and agreeing on keys ─────────────────────────────────────────────

fn ed(seed: &[u8; 32]) -> signature::Ed25519KeyPair { signature::Ed25519KeyPair::from_seed_unchecked(seed).expect("a 32-byte seed") }
pub fn ed25519_public(seed: &[u8; 32]) -> [u8; 32] { ed(seed).public_key().as_ref().try_into().unwrap() }
pub fn ed25519_sign(seed: &[u8; 32], msg: &[u8]) -> [u8; 64] { ed(seed).sign(msg).as_ref().try_into().unwrap() }
pub fn ed25519_verify(public: &[u8], msg: &[u8], sig: &[u8]) -> bool { public.len() == 32 && sig.len() == 64 && signature::UnparsedPublicKey::new(&signature::ED25519, public).verify(msg, sig).is_ok() }

fn x(k: &[u8; 32]) -> agreement::PrivateKey { agreement::PrivateKey::from_private_key(&agreement::X25519, k).expect("a 32-byte key") }
pub fn x25519_public(k: &[u8; 32]) -> [u8; 32] { x(k).compute_public_key().expect("a public key").as_ref().try_into().unwrap() }
/// None for a peer key that gives an all-zero secret (as Go's X25519 refuses).
pub fn x25519(k: &[u8; 32], peer: &[u8; 32]) -> Option<[u8; 32]> {
    let o = agreement::agree(&x(k), agreement::UnparsedPublicKey::new(&agreement::X25519, peer), (), |s| <[u8; 32]>::try_from(s).map_err(|_| ())).ok()?;
    (o != [0; 32]).then_some(o)
}

pub mod argon2 {
    /// Argon2id, filling all of `out`. The settings have been checked already.
    pub fn argon2id(pass: &[u8], salt: &[u8], time: u32, mem_kib: u32, lanes: u32, out: &mut [u8]) {
        use ::argon2::{Algorithm, Argon2, Params, Version};
        let p = Params::new(mem_kib, time, lanes, Some(out.len())).expect("checked settings");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, p).hash_password_into(pass, salt, out).expect("enough memory");
    }
}

/// ML-KEM-768 (FIPS 203): the quantum-safe half of key boxes and lanes.
pub mod mlkem {
    use ml_kem::{kem::{Decapsulate, KeyExport}, ml_kem_768 as k};
    pub const EK_LEN: usize = 1184;
    pub const CT_LEN: usize = 1088;
    pub struct Ek { pub bytes: [u8; EK_LEN], key: k::EncapsulationKey }
    impl Ek {
        pub fn new(b: &[u8]) -> Option<Ek> { Some(Ek { key: k::EncapsulationKey::new(b.try_into().ok()?).ok()?, bytes: b.try_into().ok()? }) }
        /// (the secret, what to send)
        pub fn encapsulate(&self) -> ([u8; 32], Vec<u8>) { self.encapsulate_with(&super::random_n()) }
        pub fn encapsulate_with(&self, m: &[u8; 32]) -> ([u8; 32], Vec<u8>) { let (c, s) = self.key.encapsulate_deterministic(&(*m).into()); (s.into(), c.to_vec()) }
    }
    pub struct Dk { pub ek: Ek, key: k::DecapsulationKey }
    impl Dk {
        pub fn from_seed(seed: &[u8; 64]) -> Dk { let key = k::DecapsulationKey::from_seed((*seed).into()); Dk { ek: Ek::new(&key.encapsulation_key().to_bytes()).expect("its own key"), key } }
        pub fn decapsulate(&self, ct: &[u8]) -> Option<[u8; 32]> { let c: &k::Ciphertext = ct.try_into().ok()?; Some(self.key.decapsulate(c).into()) }
    }
}

/// ML-DSA-65 (FIPS 204): the quantum-safe half of signatures.
pub mod mldsa {
    use ml_dsa::{signature::Keypair, MlDsa65, Signature, SigningKey, VerifyingKey};
    pub const PK_LEN: usize = 1952;
    pub struct Sk { pub pk: Vec<u8>, key: SigningKey<MlDsa65> }
    impl Sk {
        pub fn from_seed(seed: &[u8; 32]) -> Sk { let key = SigningKey::<MlDsa65>::from_seed(&(*seed).into()); Sk { pk: key.verifying_key().encode().to_vec(), key } }
        pub fn sign(&self, ctx: &[u8], msg: &[u8]) -> Vec<u8> { self.key.expanded_key().sign_deterministic(msg, ctx).expect("a short context").encode().to_vec() }
    }
    pub fn verify(pk: &[u8], ctx: &[u8], msg: &[u8], sig: &[u8]) -> bool {
        let (Ok(p), Ok(s)) = (pk.try_into(), sig.try_into()) else { return false };
        Signature::<MlDsa65>::decode(s).is_some_and(|s| VerifyingKey::<MlDsa65>::decode(p).verify_with_context(msg, ctx, &s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{hex, unhex_n};
    #[test]
    fn classical_vectors() {
        // From another X25519 (python cryptography)
        let a = unhex_n("77076d0a7318a57d3c16c17251b26645df4c2f92ebc0992ac177fba51db92c2a").unwrap();
        let bp = unhex_n("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f").unwrap();
        assert_eq!(hex(&x25519(&a, &bp).unwrap()), "ec555394277877e3ef665c2af39d396d8572f112cc8ce2af0972cb6a3989406d");
        assert!(x25519(&a, &[0; 32]).is_none());
        // RFC 8032 §7.1, test 2
        let s = unhex_n("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb").unwrap();
        let p = ed25519_public(&s);
        assert_eq!(hex(&p), "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
        let sig = ed25519_sign(&s, &[0x72]);
        assert!(hex(&sig).starts_with("92a009a9f0d4cab8720e820b5f642540"));
        assert!(ed25519_verify(&p, &[0x72], &sig) && !ed25519_verify(&p, &[0x73], &sig));
        // draft-irtf-cfrg-xchacha §2.2.1 (HChaCha20)
        let k = unhex_n("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f").unwrap();
        let mut n = [0u8; 24];
        n[..16].copy_from_slice(&unhex_n::<16>("000000090000004a0000000031415927").unwrap());
        assert_eq!(hex(&xkey(&k, &n).0), "82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc");
    }
    #[test]
    fn xchacha_matches_go() {
        // chacha20poly1305.NewX (golang.org/x/crypto), which the Go client uses
        let k: [u8; 32] = std::array::from_fn(|i| i as u8);
        let mut b: Vec<u8> = (0..24).map(|i| i * 3).collect();
        b.extend(crate::util::unhex("a9a7837ecea44aad8f4d0413a09ae0d6bedd0eb0e7a6872cea310a2689").unwrap());
        assert_eq!(xopen(&k, b"aad", &b).unwrap(), b"hello xchacha");
    }
    #[test]
    fn sealing() {
        let k = [7; 32];
        for n in [0usize, 1, 64, 1000] {
            let m = vec![3u8; n];
            let b = xseal(&k, b"ctx", &m);
            assert_eq!(xopen(&k, b"ctx", &b).unwrap(), m);
            assert!(xopen(&k, b"ctX", &b).is_none());
            let mut bad = b.clone();
            *bad.last_mut().unwrap() ^= 1;
            assert!(xopen(&k, b"ctx", &bad).is_none());
        }
        assert!(xopen(&k, b"", &[0; 30]).is_none());
    }
}
