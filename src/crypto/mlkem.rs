//! ML-KEM-768 (FIPS 203): the quantum-safe half of Chriscord's key boxes.

use super::keccak::*;

const Q: i32 = 3329;
const K: usize = 3;
pub const EK_LEN: usize = 1184;
pub const CT_LEN: usize = 1088;

type Poly = [i32; 256];
type Vect = [Poly; K];
const ZERO: Poly = [0; 256];

const fn pow17(mut e: u32) -> i32 { let mut r = 1; while e > 0 { r = r * 17 % Q; e -= 1; } r }
const fn rev7(i: usize) -> u32 { (i as u8).reverse_bits() as u32 >> 1 }
const ZETAS: [i32; 128] = { let mut z = [0; 128]; let mut i = 0; while i < 128 { z[i] = pow17(rev7(i)); i += 1; } z };
const GAMMAS: [i32; 128] = { let mut z = [0; 128]; let mut i = 0; while i < 128 { z[i] = pow17(2 * rev7(i) + 1); i += 1; } z };

// Barrett: x mod Q in constant time (no data-dependent division).
#[inline(always)]
fn red(x: i32) -> i32 {
    let t = x - ((x as i64 * 80635) >> 28) as i32 * Q; // in [0, 2Q)
    let t = t + ((t >> 31) & Q) - Q;
    t + ((t >> 31) & Q)
}

fn ntt(f: &mut Poly) {
    let (mut i, mut len) = (1, 128);
    while len >= 2 {
        for s in (0..256).step_by(2 * len) {
            let z = ZETAS[i];
            i += 1;
            for j in s..s + len {
                let t = red(z * f[j + len]);
                f[j + len] = red(f[j] - t + Q);
                f[j] = red(f[j] + t);
            }
        }
        len /= 2;
    }
}

fn intt(f: &mut Poly) {
    let (mut i, mut len) = (127, 2);
    while len <= 128 {
        for s in (0..256).step_by(2 * len) {
            let z = ZETAS[i];
            i -= 1;
            for j in s..s + len {
                let t = f[j];
                f[j] = red(t + f[j + len]);
                f[j + len] = red(z * (f[j + len] - t + Q));
            }
        }
        len *= 2;
    }
    for x in f { *x = red(*x * 3303); }
}

fn mul_add(acc: &mut Poly, a: &Poly, b: &Poly) {
    for i in 0..128 {
        let (a0, a1, b0, b1) = (a[2 * i], a[2 * i + 1], b[2 * i], b[2 * i + 1]);
        acc[2 * i] = red(acc[2 * i] + red(a0 * b0) + red(red(a1 * b1) * GAMMAS[i]));
        acc[2 * i + 1] = red(acc[2 * i + 1] + red(a0 * b1) + red(a1 * b0));
    }
}

fn add(a: &mut Poly, b: &Poly) { for i in 0..256 { a[i] = red(a[i] + b[i]); } }

fn sample_ntt(rho: &[u8], i: u8, j: u8) -> Poly {
    let mut x = shake128(&[rho, &[i, j]]);
    let (mut p, mut n) = (ZERO, 0);
    while n < 256 {
        let c: [u8; 3] = x.take();
        let d1 = c[0] as i32 | (c[1] as i32 & 15) << 8;
        let d2 = (c[1] >> 4) as i32 | (c[2] as i32) << 4;
        if d1 < Q { p[n] = d1; n += 1; }
        if d2 < Q && n < 256 { p[n] = d2; n += 1; }
    }
    p
}

fn cbd2(s: &[u8], n: u8) -> Poly {
    let b: [u8; 128] = shake256(&[s, &[n]]).take();
    std::array::from_fn(|i| {
        let x = (b[i / 2] >> (4 * (i % 2))) as i32;
        red((x & 1) + (x >> 1 & 1) - (x >> 2 & 1) - (x >> 3 & 1) + Q)
    })
}

fn pack(p: &Poly, d: usize, out: &mut Vec<u8>) {
    let (mut acc, mut n) = (0u32, 0);
    for x in p {
        acc |= (*x as u32) << n;
        n += d;
        while n >= 8 { out.push(acc as u8); acc >>= 8; n -= 8; }
    }
}

fn unpack(b: &[u8], d: usize) -> Poly {
    let (mut acc, mut n, mut it) = (0u32, 0, b.iter());
    std::array::from_fn(|_| {
        while n < d { acc |= (*it.next().unwrap() as u32) << n; n += 8; }
        let v = acc & ((1 << d) - 1);
        acc >>= d;
        n -= d;
        v as i32
    })
}

// round(x·2^d / Q): the divisor is a constant, so the compiler multiplies.
fn squash(p: &Poly, d: usize) -> Poly { p.map(|x| ((((x as u64) << d) + Q as u64 / 2) * 161271 >> 29) as i32 & ((1 << d) - 1)) }
fn grow(p: Poly, d: usize) -> Poly { p.map(|x| (x * Q + (1 << (d - 1))) >> d) }

fn matrix(rho: &[u8]) -> [Vect; K] { std::array::from_fn(|i| std::array::from_fn(|j| sample_ntt(rho, j as u8, i as u8))) }

/// Someone's encapsulation (public) key.
#[derive(Clone)]
pub struct Ek { pub bytes: [u8; EK_LEN], t: Vect }

impl Ek {
    pub fn new(b: &[u8]) -> Option<Ek> {
        let bytes: [u8; EK_LEN] = b.try_into().ok()?;
        let t: Vect = std::array::from_fn(|i| unpack(&bytes[384 * i..384 * (i + 1)], 12));
        t.iter().flatten().all(|x| *x < Q).then_some(Ek { bytes, t }) // FIPS 203 §7.2
    }
    fn encrypt(&self, m: &[u8; 32], r: &[u8]) -> Vec<u8> {
        let a = matrix(&self.bytes[384 * K..]);
        let y: Vect = std::array::from_fn(|i| { let mut p = cbd2(r, i as u8); ntt(&mut p); p });
        let mut ct = Vec::with_capacity(CT_LEN);
        for i in 0..K {
            let mut u = ZERO;
            for j in 0..K { mul_add(&mut u, &a[j][i], &y[j]); }
            intt(&mut u);
            add(&mut u, &cbd2(r, (K + i) as u8));
            pack(&squash(&u, 10), 10, &mut ct);
        }
        let mut v = ZERO;
        for j in 0..K { mul_add(&mut v, &self.t[j], &y[j]); }
        intt(&mut v);
        add(&mut v, &cbd2(r, 2 * K as u8));
        for i in 0..256 { v[i] = red(v[i] + (Q + 1) / 2 * (m[i / 8] >> (i % 8) & 1) as i32); }
        pack(&squash(&v, 4), 4, &mut ct);
        ct
    }
    pub fn encapsulate(&self) -> ([u8; 32], Vec<u8>) { self.encapsulate_with(&super::random_n()) }
    pub fn encapsulate_with(&self, m: &[u8; 32]) -> ([u8; 32], Vec<u8>) {
        let g = sha3_512(&[m, &sha3_256(&[&self.bytes])]);
        (g[..32].try_into().unwrap(), self.encrypt(m, &g[32..]))
    }
}

/// This account's decapsulation (private) key.
#[derive(Clone)]
pub struct Dk { pub ek: Ek, s: Vect, z: [u8; 32] }

impl Dk {
    pub fn from_seed(seed: &[u8; 64]) -> Dk {
        let g = sha3_512(&[&seed[..32], &[K as u8]]);
        let (rho, sigma) = g.split_at(32);
        let a = matrix(rho);
        let s: Vect = std::array::from_fn(|i| { let mut p = cbd2(sigma, i as u8); ntt(&mut p); p });
        let mut bytes = Vec::with_capacity(EK_LEN);
        for i in 0..K {
            let mut t = cbd2(sigma, (K + i) as u8);
            ntt(&mut t);
            for j in 0..K { mul_add(&mut t, &a[i][j], &s[j]); }
            pack(&t, 12, &mut bytes);
        }
        bytes.extend_from_slice(rho);
        Dk { ek: Ek::new(&bytes).unwrap(), s, z: seed[32..].try_into().unwrap() }
    }
    pub fn decapsulate(&self, ct: &[u8]) -> Option<[u8; 32]> {
        if ct.len() != CT_LEN { return None; }
        let mut w = ZERO;
        for i in 0..K {
            let mut u = grow(unpack(&ct[320 * i..320 * (i + 1)], 10), 10);
            ntt(&mut u);
            mul_add(&mut w, &self.s[i], &u);
        }
        intt(&mut w);
        let v = grow(unpack(&ct[320 * K..], 4), 4);
        let mut m = [0u8; 32];
        let d: Poly = std::array::from_fn(|i| red(v[i] - w[i] + Q));
        for (i, b) in squash(&d, 1).iter().enumerate() { m[i / 8] |= (*b as u8) << (i % 8); }
        let g = sha3_512(&[&m, &sha3_256(&[&self.ek.bytes])]);
        let reject: [u8; 32] = shake256(&[&self.z, ct]).take();
        // A tampered ciphertext gives a random-looking secret, picked without branching.
        let diff = self.ek.encrypt(&m, &g[32..]).iter().zip(ct).fold(0u8, |a, (x, y)| a | (x ^ y));
        let bad = ((diff as u16 | (diff as u16).wrapping_neg()) >> 8) as u8; // 0 or 0xff
        Some(std::array::from_fn(|i| (g[i] & !bad) | (reject[i] & bad)))
    }
}

#[cfg(test)]
#[test]
fn round_trip() {
    for x in 0..Q * Q { if x % 97 == 0 { assert_eq!(red(x), x % Q); } }
    for d in [1usize, 4, 10] {
        for x in 0..Q { assert_eq!(squash(&[x; 256], d)[0] as i64, (((x as i64) << d) * 2 + Q as i64) / (2 * Q as i64) % (1 << d)); }
    }
    let dk = Dk::from_seed(&super::random_n());
    let (ss, mut ct) = dk.ek.encapsulate();
    assert_eq!(dk.decapsulate(&ct), Some(ss));
    ct[5] ^= 1;
    assert_ne!(dk.decapsulate(&ct), Some(ss));
}
