//! Keccak-f[1600]: the SHA3 and SHAKE functions ML-KEM and ML-DSA are built on.

const RC: [u64; 24] = [
    0x0000000000000001, 0x0000000000008082, 0x800000000000808a, 0x8000000080008000, 0x000000000000808b, 0x0000000080000001,
    0x8000000080008081, 0x8000000000008009, 0x000000000000008a, 0x0000000000000088, 0x0000000080008009, 0x000000008000000a,
    0x000000008000808b, 0x800000000000008b, 0x8000000000008089, 0x8000000000008003, 0x8000000000008002, 0x8000000000000080,
    0x000000000000800a, 0x800000008000000a, 0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
];
const ROT: [u32; 24] = [1, 3, 6, 10, 15, 21, 28, 36, 45, 55, 2, 14, 27, 41, 56, 8, 25, 43, 62, 18, 39, 61, 20, 44];
const PIL: [usize; 24] = [10, 7, 11, 17, 18, 3, 5, 16, 8, 21, 24, 4, 15, 23, 19, 13, 12, 2, 20, 14, 22, 9, 6, 1];

fn permute(a: &mut [u64; 25]) {
    for rc in RC {
        let mut c = [0; 5];
        for x in 0..5 { c[x] = a[x] ^ a[x + 5] ^ a[x + 10] ^ a[x + 15] ^ a[x + 20]; }
        for x in 0..5 {
            let d = c[(x + 4) % 5] ^ c[(x + 1) % 5].rotate_left(1);
            for y in 0..5 { a[y * 5 + x] ^= d; }
        }
        let mut t = a[1];
        for i in 0..24 { (a[PIL[i]], t) = (t.rotate_left(ROT[i]), a[PIL[i]]); }
        for y in (0..25).step_by(5) {
            let r = [a[y], a[y + 1], a[y + 2], a[y + 3], a[y + 4]];
            for x in 0..5 { a[y + x] = r[x] ^ (!r[(x + 1) % 5] & r[(x + 2) % 5]); }
        }
        a[0] ^= rc;
    }
}

/// An absorbed sponge, ready to be squeezed.
pub struct Xof { a: [u64; 25], rate: usize, pos: usize }

impl Xof {
    fn new(rate: usize, suffix: u8, parts: &[&[u8]]) -> Xof {
        let mut x = Xof { a: [0; 25], rate, pos: 0 };
        for b in parts.iter().flat_map(|p| p.iter()) {
            x.xor(x.pos, *b);
            x.pos += 1;
            if x.pos == rate { permute(&mut x.a); x.pos = 0; }
        }
        x.xor(x.pos, suffix);
        x.xor(rate - 1, 0x80);
        permute(&mut x.a);
        x.pos = 0;
        x
    }
    fn xor(&mut self, i: usize, b: u8) { self.a[i / 8] ^= (b as u64) << (8 * (i % 8)); }
    pub fn read(&mut self, out: &mut [u8]) {
        for o in out {
            if self.pos == self.rate { permute(&mut self.a); self.pos = 0; }
            *o = (self.a[self.pos / 8] >> (8 * (self.pos % 8))) as u8;
            self.pos += 1;
        }
    }
    pub fn take<const N: usize>(&mut self) -> [u8; N] { let mut o = [0; N]; self.read(&mut o); o }
}

pub fn shake128(p: &[&[u8]]) -> Xof { Xof::new(168, 0x1f, p) }
pub fn shake256(p: &[&[u8]]) -> Xof { Xof::new(136, 0x1f, p) }
pub fn sha3_256(p: &[&[u8]]) -> [u8; 32] { Xof::new(136, 0x06, p).take() }
pub fn sha3_512(p: &[&[u8]]) -> [u8; 64] { Xof::new(72, 0x06, p).take() }

#[cfg(test)]
#[test]
fn vectors() {
    use crate::util::hex;
    assert_eq!(hex(&sha3_256(&[b"abc"])), "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532");
    assert_eq!(hex(&shake128(&[]).take::<16>()), "7f9c2ba4e88f827d616045507605853e");
    assert_eq!(hex(&shake256(&[]).take::<16>()), "46b9dd2b0ba88d13233b3feb743eeb24");
}
