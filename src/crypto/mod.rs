//! All the cryptography Chriscord uses, in one place.
//!
//! The classical half is OpenSSL's (libcrypto): SHA-256, HMAC/HKDF, AES-GCM,
//! ChaCha20-Poly1305, Ed25519 and X25519. The rest isn't in every OpenSSL 3
//! people have, so it's here: Argon2id (3.2+), ML-KEM-768 and ML-DSA-65
//! (3.5+). Those three are checked against independent implementations by
//! tools/check_crypto.py.

pub mod argon2;
pub mod keccak;
pub mod mldsa;
pub mod mlkem;

use std::ffi::{c_char, c_int, c_uchar, c_void};
use std::ptr::{null, null_mut};

type P = *mut c_void;
type CP = *const c_void;

extern "C" {
    fn RAND_bytes(b: *mut u8, n: c_int) -> c_int;
    fn SHA256(d: *const u8, n: usize, out: *mut u8) -> *mut u8;
    fn EVP_sha256() -> CP;
    fn HMAC(md: CP, key: CP, kl: c_int, d: *const u8, n: usize, out: *mut u8, ol: *mut u32) -> *mut u8;
    fn EVP_aes_256_gcm() -> CP;
    fn EVP_chacha20_poly1305() -> CP;
    fn EVP_CIPHER_CTX_new() -> P;
    fn EVP_CIPHER_CTX_free(c: P);
    fn EVP_CIPHER_CTX_ctrl(c: P, t: c_int, a: c_int, p: P) -> c_int;
    fn EVP_EncryptInit_ex(c: P, t: CP, e: P, k: *const u8, iv: *const u8) -> c_int;
    fn EVP_EncryptUpdate(c: P, o: *mut u8, ol: *mut c_int, i: *const u8, il: c_int) -> c_int;
    fn EVP_EncryptFinal_ex(c: P, o: *mut u8, ol: *mut c_int) -> c_int;
    fn EVP_DecryptInit_ex(c: P, t: CP, e: P, k: *const u8, iv: *const u8) -> c_int;
    fn EVP_DecryptUpdate(c: P, o: *mut u8, ol: *mut c_int, i: *const u8, il: c_int) -> c_int;
    fn EVP_DecryptFinal_ex(c: P, o: *mut u8, ol: *mut c_int) -> c_int;
    fn EVP_PKEY_new_raw_private_key(t: c_int, e: P, k: *const u8, n: usize) -> P;
    fn EVP_PKEY_new_raw_public_key(t: c_int, e: P, k: *const u8, n: usize) -> P;
    fn EVP_PKEY_get_raw_public_key(k: CP, o: *mut u8, n: *mut usize) -> c_int;
    fn EVP_PKEY_free(k: P);
    fn EVP_MD_CTX_new() -> P;
    fn EVP_MD_CTX_free(c: P);
    fn EVP_DigestSignInit(c: P, pc: P, md: CP, e: P, k: P) -> c_int;
    fn EVP_DigestSign(c: P, s: *mut u8, sl: *mut usize, d: *const u8, n: usize) -> c_int;
    fn EVP_DigestVerifyInit(c: P, pc: P, md: CP, e: P, k: P) -> c_int;
    fn EVP_DigestVerify(c: P, s: *const u8, sl: usize, d: *const u8, n: usize) -> c_int;
    fn EVP_PKEY_CTX_new(k: P, e: P) -> P;
    fn EVP_PKEY_CTX_free(c: P);
    fn EVP_PKEY_derive_init(c: P) -> c_int;
    fn EVP_PKEY_derive_set_peer(c: P, k: P) -> c_int;
    fn EVP_PKEY_derive(c: P, o: *mut u8, n: *mut usize) -> c_int;
    fn ERR_clear_error();
    fn OPENSSL_cleanse(p: P, n: usize);
    fn OpenSSL_version(t: c_int) -> *const c_char;
}

const X25519: c_int = 1034;
const ED25519: c_int = 1087;

pub fn openssl_version() -> String {
    unsafe { std::ffi::CStr::from_ptr(OpenSSL_version(0)) }.to_string_lossy().into()
}

pub fn random(b: &mut [u8]) {
    let ok = unsafe { RAND_bytes(b.as_mut_ptr(), b.len() as c_int) };
    assert!(ok == 1, "no randomness from OpenSSL"); // never go on with guessable keys
}

pub fn random_n<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    random(&mut b);
    b
}

pub fn wipe(b: &mut [u8]) {
    unsafe { OPENSSL_cleanse(b.as_mut_ptr() as P, b.len()) }
}

pub fn sha256(d: &[u8]) -> [u8; 32] {
    let mut o = [0; 32];
    unsafe { SHA256(d.as_ptr(), d.len(), o.as_mut_ptr()) };
    o
}

fn hmac(key: &[u8], d: &[u8]) -> [u8; 32] {
    let mut o = [0; 32];
    let k = if key.is_empty() { &[0u8; 1][..0] } else { key };
    unsafe { HMAC(EVP_sha256(), k.as_ptr() as CP, k.len() as c_int, d.as_ptr(), d.len(), o.as_mut_ptr(), null_mut()) };
    o
}

/// HKDF-SHA256 without a salt (as everywhere in Chriscord).
pub fn hkdf<const N: usize>(ikm: &[u8], info: &[u8]) -> [u8; N] {
    let prk = hmac(&[0; 32], ikm);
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
    fn cipher(self) -> CP { unsafe { match self { Aead::Aes256Gcm => EVP_aes_256_gcm(), Aead::ChaCha20Poly1305 => EVP_chacha20_poly1305() } } }

    /// ciphertext || 16-byte tag
    pub fn seal(self, key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], pt: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; pt.len() + 16];
        let mut n = 0;
        unsafe {
            let c = EVP_CIPHER_CTX_new();
            let mut ok = EVP_EncryptInit_ex(c, self.cipher(), null_mut(), key.as_ptr(), nonce.as_ptr()) == 1;
            if !aad.is_empty() { ok &= EVP_EncryptUpdate(c, null_mut(), &mut n, aad.as_ptr(), aad.len() as c_int) == 1; }
            if !pt.is_empty() { ok &= EVP_EncryptUpdate(c, out.as_mut_ptr(), &mut n, pt.as_ptr(), pt.len() as c_int) == 1; }
            ok &= EVP_EncryptFinal_ex(c, out.as_mut_ptr().add(pt.len()), &mut n) == 1;
            ok &= EVP_CIPHER_CTX_ctrl(c, 0x10, 16, out.as_mut_ptr().add(pt.len()) as P) == 1;
            EVP_CIPHER_CTX_free(c);
            assert!(ok, "sealing failed"); // only if OpenSSL itself is broken
        }
        out
    }

    /// None if it isn't exactly what was sealed.
    pub fn open(self, key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ct: &[u8]) -> Option<Vec<u8>> {
        let len = ct.len().checked_sub(16)?;
        let mut out = vec![0u8; len.max(1)];
        let mut tag: [u8; 16] = ct[len..].try_into().ok()?;
        let mut n = 0;
        let ok = unsafe {
            let c = EVP_CIPHER_CTX_new();
            let mut ok = EVP_DecryptInit_ex(c, self.cipher(), null_mut(), key.as_ptr(), nonce.as_ptr()) == 1;
            if !aad.is_empty() { ok &= EVP_DecryptUpdate(c, null_mut(), &mut n, aad.as_ptr(), aad.len() as c_int) == 1; }
            if len > 0 { ok &= EVP_DecryptUpdate(c, out.as_mut_ptr(), &mut n, ct.as_ptr(), len as c_int) == 1; }
            ok &= EVP_CIPHER_CTX_ctrl(c, 0x11, 16, tag.as_mut_ptr() as P) == 1;
            let mut end = [0u8; 16];
            ok &= EVP_DecryptFinal_ex(c, end.as_mut_ptr(), &mut n) == 1;
            EVP_CIPHER_CTX_free(c);
            ERR_clear_error();
            ok
        };
        out.truncate(len);
        ok.then_some(out)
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

struct PKey(P);
impl Drop for PKey { fn drop(&mut self) { unsafe { EVP_PKEY_free(self.0) } } }

impl PKey {
    fn private(t: c_int, k: &[u8; 32]) -> PKey {
        let p = unsafe { EVP_PKEY_new_raw_private_key(t, null_mut(), k.as_ptr(), 32) };
        assert!(!p.is_null());
        PKey(p)
    }
    fn public(t: c_int, k: &[u8; 32]) -> Option<PKey> {
        let p = unsafe { EVP_PKEY_new_raw_public_key(t, null_mut(), k.as_ptr(), 32) };
        (!p.is_null()).then_some(PKey(p))
    }
    fn pub_bytes(&self) -> [u8; 32] {
        let (mut o, mut n) = ([0; 32], 32);
        unsafe { EVP_PKEY_get_raw_public_key(self.0, o.as_mut_ptr(), &mut n) };
        o
    }
}

pub fn ed25519_public(seed: &[u8; 32]) -> [u8; 32] { PKey::private(ED25519, seed).pub_bytes() }

pub fn ed25519_sign(seed: &[u8; 32], msg: &[u8]) -> [u8; 64] {
    let k = PKey::private(ED25519, seed);
    let (mut s, mut n) = ([0u8; 64], 64usize);
    let ok = unsafe {
        let c = EVP_MD_CTX_new();
        let ok = EVP_DigestSignInit(c, null_mut(), null(), null_mut(), k.0) == 1 && EVP_DigestSign(c, s.as_mut_ptr(), &mut n, msg.as_ptr(), msg.len()) == 1;
        EVP_MD_CTX_free(c);
        ok
    };
    assert!(ok && n == 64, "signing failed");
    s
}

pub fn ed25519_verify(public: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let (Ok(p), 64) = (public.try_into(), sig.len()) else { return false };
    let Some(k) = PKey::public(ED25519, p) else { return false };
    unsafe {
        let c = EVP_MD_CTX_new();
        let ok = EVP_DigestVerifyInit(c, null_mut(), null(), null_mut(), k.0) == 1
            && EVP_DigestVerify(c, sig.as_ptr() as *const c_uchar, 64, msg.as_ptr(), msg.len()) == 1;
        EVP_MD_CTX_free(c);
        ERR_clear_error();
        ok
    }
}

pub fn x25519_public(k: &[u8; 32]) -> [u8; 32] { PKey::private(X25519, k).pub_bytes() }

/// None for a peer key that gives an all-zero secret (as Go's X25519 refuses).
pub fn x25519(k: &[u8; 32], peer: &[u8; 32]) -> Option<[u8; 32]> {
    let (me, them) = (PKey::private(X25519, k), PKey::public(X25519, peer)?);
    let (mut o, mut n) = ([0u8; 32], 32usize);
    let ok = unsafe {
        let c = EVP_PKEY_CTX_new(me.0, null_mut());
        let ok = EVP_PKEY_derive_init(c) == 1 && EVP_PKEY_derive_set_peer(c, them.0) == 1 && EVP_PKEY_derive(c, o.as_mut_ptr(), &mut n) == 1;
        EVP_PKEY_CTX_free(c);
        ERR_clear_error();
        ok
    };
    (ok && n == 32 && o != [0; 32]).then_some(o)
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
