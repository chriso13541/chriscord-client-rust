//! ML-DSA-65 (FIPS 204): the quantum-safe signature beside Ed25519.

use super::keccak::*;

const Q: i32 = 8380417;
const K: usize = 6;
const L: usize = 5;
const D: i32 = 13;
const TAU: usize = 49;
const BETA: i32 = 196;
const GAMMA1: i32 = 1 << 19;
const GAMMA2: i32 = (Q - 1) / 32;
const OMEGA: usize = 55;
const CT: usize = 48;
pub const PK_LEN: usize = 1952;
pub const SIG_LEN: usize = 3309;

type Poly = [i32; 256];
const ZERO: Poly = [0; 256];

const fn mulc(a: i64, b: i64) -> i64 { a * b % Q as i64 }
const ZETAS: [i32; 256] = {
    let mut z = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (mut e, mut b, mut r) = ((i as u8).reverse_bits(), 1753i64, 1i64);
        while e > 0 { if e & 1 == 1 { r = mulc(r, b); } b = mulc(b, b); e >>= 1; }
        z[i] = r as i32;
        i += 1;
    }
    z
};

/// a·b mod Q, in [0, Q), for inputs in (-Q, Q).
#[inline(always)]
fn mul(a: i32, b: i32) -> i32 { fix((a as i64 * b as i64 % Q as i64) as i32) }
/// (-Q, Q) → [0, Q), without branching.
#[inline(always)]
fn fix(x: i32) -> i32 { x + ((x >> 31) & Q) }
#[inline(always)]
fn add(a: i32, b: i32) -> i32 { fix(a + b - Q) }
#[inline(always)]
fn sub(a: i32, b: i32) -> i32 { fix(a - b) }
/// [0, Q) → (-Q/2, Q/2]
#[inline(always)]
fn centre(x: i32) -> i32 { x - ((((Q - 1) / 2 - x) >> 31) & Q) }

fn ntt(mut f: Poly) -> Poly {
    let (mut m, mut len) = (0, 128);
    while len >= 1 {
        for s in (0..256).step_by(2 * len) {
            m += 1;
            let z = ZETAS[m];
            for j in s..s + len {
                let t = mul(z, f[j + len]);
                f[j + len] = sub(f[j], t);
                f[j] = add(f[j], t);
            }
        }
        len /= 2;
    }
    f
}

fn intt(mut f: Poly) -> Poly {
    let (mut m, mut len) = (256, 1);
    while len < 256 {
        for s in (0..256).step_by(2 * len) {
            m -= 1;
            let z = Q - ZETAS[m];
            for j in s..s + len {
                let t = f[j];
                f[j] = add(t, f[j + len]);
                f[j + len] = mul(z, sub(t, f[j + len]));
            }
        }
        len *= 2;
    }
    f.map(|x| mul(x, 8347681))
}

fn pmul(a: &Poly, b: &Poly) -> Poly { std::array::from_fn(|i| mul(a[i], b[i])) }
fn padd(a: &Poly, b: &Poly) -> Poly { std::array::from_fn(|i| add(a[i], b[i])) }
fn psub(a: &Poly, b: &Poly) -> Poly { std::array::from_fn(|i| sub(a[i], b[i])) }
fn norm(p: &Poly) -> i32 { p.iter().map(|x| centre(*x).abs()).max().unwrap() }

fn pack(p: impl Iterator<Item = i32>, bits: usize, out: &mut Vec<u8>) {
    let (mut acc, mut n) = (0u64, 0);
    for x in p {
        acc |= (x as u64) << n;
        n += bits;
        while n >= 8 { out.push(acc as u8); acc >>= 8; n -= 8; }
    }
}
fn unpack(b: &[u8], bits: usize) -> Poly {
    let (mut acc, mut n, mut it) = (0u64, 0, b.iter());
    std::array::from_fn(|_| {
        while n < bits { acc |= (*it.next().unwrap() as u64) << n; n += 8; }
        let v = acc & ((1 << bits) - 1);
        acc >>= bits;
        n -= bits;
        v as i32
    })
}

fn expand_a(rho: &[u8]) -> [[Poly; L]; K] {
    std::array::from_fn(|r| std::array::from_fn(|s| {
        let mut x = shake128(&[rho, &[s as u8, r as u8]]);
        let (mut p, mut n) = (ZERO, 0);
        while n < 256 {
            let c: [u8; 3] = x.take();
            let v = c[0] as i32 | (c[1] as i32) << 8 | (c[2] as i32 & 0x7f) << 16;
            if v < Q { p[n] = v; n += 1; }
        }
        p
    }))
}

fn expand_s(rho: &[u8], r: u16) -> Poly {
    let mut x = shake256(&[rho, &r.to_le_bytes()]);
    let (mut p, mut n) = (ZERO, 0);
    while n < 256 {
        let [b] = x.take::<1>();
        for v in [b & 15, b >> 4] { if v < 9 && n < 256 { p[n] = fix(4 - v as i32); n += 1; } }
    }
    p
}

fn decompose(r: i32) -> (i32, i32) {
    let a = 2 * GAMMA2;
    let mut r0 = r % a;
    if r0 > GAMMA2 { r0 -= a; }
    if r - r0 == Q - 1 { (0, r0 - 1) } else { ((r - r0) / a, r0) }
}

fn in_ball(c: &[u8]) -> Poly {
    let mut x = shake256(&[c]);
    let mut signs = u64::from_le_bytes(x.take());
    let mut p = ZERO;
    for i in 256 - TAU..256 {
        let j = loop { let [b] = x.take::<1>(); if b as usize <= i { break b as usize; } };
        p[i] = p[j];
        p[j] = if signs & 1 == 1 { Q - 1 } else { 1 };
        signs >>= 1;
    }
    p
}

fn message_rep(tr: &[u8], ctx: &[u8], msg: &[u8]) -> [u8; 64] { shake256(&[tr, &[0, ctx.len() as u8], ctx, msg]).take() }

#[derive(Clone)]
pub struct Sk { pub pk: Vec<u8>, key: [u8; 32], tr: [u8; 64], a: [[Poly; L]; K], s1: [Poly; L], s2: [Poly; K], t0: [Poly; K] }

impl Sk {
    pub fn from_seed(seed: &[u8; 32]) -> Sk {
        let h: [u8; 128] = shake256(&[seed, &[K as u8, L as u8]]).take();
        let (rho, rho2, key) = (&h[..32], &h[32..96], &h[96..]);
        let a = expand_a(rho);
        let s1: [Poly; L] = std::array::from_fn(|i| ntt(expand_s(rho2, i as u16)));
        let s2: [Poly; K] = std::array::from_fn(|i| expand_s(rho2, (L + i) as u16));
        let mut pk = rho.to_vec();
        let t0 = std::array::from_fn(|i| {
            let mut t = ZERO;
            for j in 0..L { t = padd(&t, &pmul(&a[i][j], &s1[j])); }
            let t = padd(&intt(t), &s2[i]);
            let hi = t.map(|x| (x + (1 << (D - 1)) - 1) >> D);
            pack(hi.iter().copied(), 10, &mut pk);
            ntt(std::array::from_fn(|n| fix(t[n] - (hi[n] << D))))
        });
        Sk { key: key.try_into().unwrap(), tr: shake256(&[&pk]).take(), pk, a, s1, s2: s2.map(ntt), t0 }
    }

    pub fn sign(&self, ctx: &[u8], msg: &[u8]) -> Vec<u8> {
        let mu = message_rep(&self.tr, ctx, msg);
        let rnd: [u8; 32] = super::random_n(); // hedged, as FIPS 204 recommends
        let rho: [u8; 64] = shake256(&[&self.key, &rnd, &mu]).take();
        let mut kappa = 0u16;
        loop {
            let y: [Poly; L] = std::array::from_fn(|r| {
                let b: [u8; 640] = shake256(&[&rho, &(kappa + r as u16).to_le_bytes()]).take();
                unpack(&b, 20).map(|x| fix(GAMMA1 - x))
            });
            kappa += L as u16;
            let yh = y.map(ntt);
            let w: [Poly; K] = std::array::from_fn(|i| {
                let mut t = ZERO;
                for j in 0..L { t = padd(&t, &pmul(&self.a[i][j], &yh[j])); }
                intt(t)
            });
            let mut w1 = vec![];
            for p in &w { pack(p.iter().map(|x| decompose(*x).0), 4, &mut w1); }
            let c: [u8; CT] = shake256(&[&mu, &w1]).take();
            let ch = ntt(in_ball(&c));
            let z: [Poly; L] = std::array::from_fn(|i| padd(&y[i], &intt(pmul(&ch, &self.s1[i]))));
            if z.iter().any(|p| norm(p) >= GAMMA1 - BETA) { continue; }
            let r: [Poly; K] = std::array::from_fn(|i| psub(&w[i], &intt(pmul(&ch, &self.s2[i]))));
            if r.iter().flatten().any(|x| decompose(*x).1.abs() >= GAMMA2 - BETA) { continue; }
            let ct0: [Poly; K] = std::array::from_fn(|i| intt(pmul(&ch, &self.t0[i])));
            if ct0.iter().any(|p| norm(p) >= GAMMA2) { continue; }

            let mut sig = c.to_vec();
            for p in &z { pack(p.iter().map(|x| GAMMA1 - centre(*x)), 20, &mut sig); }
            let (mut hint, mut n) = ([0u8; OMEGA + K], 0);
            let mut fits = true;
            for i in 0..K {
                for j in 0..256 {
                    if decompose(r[i][j]).0 != decompose(add(r[i][j], ct0[i][j])).0 {
                        if n == OMEGA { fits = false; break; }
                        hint[n] = j as u8;
                        n += 1;
                    }
                }
                hint[OMEGA + i] = n as u8;
            }
            if !fits { continue; }
            sig.extend_from_slice(&hint);
            return sig;
        }
    }
}

pub fn verify(pk: &[u8], ctx: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    if pk.len() != PK_LEN || sig.len() != SIG_LEN { return false; }
    let (c, rest) = sig.split_at(CT);
    let (zb, hb) = rest.split_at(640 * L);
    let z: [Poly; L] = std::array::from_fn(|i| unpack(&zb[640 * i..640 * (i + 1)], 20).map(|x| fix(GAMMA1 - x)));
    if z.iter().any(|p| norm(p) >= GAMMA1 - BETA) { return false; }
    // The hint has exactly one valid encoding: in order, zero padded.
    let mut h = [[false; 256]; K];
    let mut n = 0;
    for i in 0..K {
        let end = hb[OMEGA + i] as usize;
        if end < n || end > OMEGA { return false; }
        for j in n..end {
            if j > n && hb[j - 1] >= hb[j] { return false; }
            h[i][hb[j] as usize] = true;
        }
        n = end;
    }
    if hb[n..OMEGA].iter().any(|b| *b != 0) { return false; }

    let a = expand_a(&pk[..32]);
    let mu = message_rep(&shake256(&[pk]).take::<64>(), ctx, msg);
    let ch = ntt(in_ball(c));
    let zh = z.map(ntt);
    let mut w1 = vec![];
    for i in 0..K {
        let mut t = ZERO;
        for j in 0..L { t = padd(&t, &pmul(&a[i][j], &zh[j])); }
        let t1 = ntt(unpack(&pk[32 + 320 * i..32 + 320 * (i + 1)], 10).map(|x| x << D));
        let w = intt(psub(&t, &pmul(&ch, &t1)));
        pack((0..256).map(|j| {
            let (r1, r0) = decompose(w[j]);
            if !h[i][j] { r1 } else if r0 > 0 { (r1 + 1) & 15 } else { (r1 - 1) & 15 }
        }), 4, &mut w1);
    }
    shake256(&[&mu, &w1]).take::<CT>() == *c
}

#[cfg(test)]
#[test]
fn round_trip() {
    let sk = Sk::from_seed(&super::random_n());
    for i in 0..20u8 {
        let s = sk.sign(b"ctx", &[i; 40]);
        assert_eq!(s.len(), SIG_LEN);
        assert!(verify(&sk.pk, b"ctx", &[i; 40], &s));
        assert!(!verify(&sk.pk, b"ctx", &[i + 1; 40], &s) && !verify(&sk.pk, b"cty", &[i; 40], &s));
        let mut bad = s.clone();
        bad[100 + i as usize * 150] ^= 4;
        assert!(!verify(&sk.pk, b"ctx", &[i; 40], &bad));
    }
}
