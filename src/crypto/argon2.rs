//! Argon2id (RFC 9106) and the BLAKE2b under it: turns an account's
//! passphrase into the key its identity file is locked with.

const IV: [u64; 8] = [
    0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
    0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
];
const SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4], [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13], [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11], [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5], [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];

fn blake2b(out: &mut [u8], data: &[u8]) {
    let mut h = IV;
    h[0] ^= 0x01010000 ^ out.len() as u64;
    let blocks = data.len().div_ceil(128).max(1);
    for i in 0..blocks {
        let chunk = &data[i * 128..data.len().min(i * 128 + 128)];
        let mut b = [0u8; 128];
        b[..chunk.len()].copy_from_slice(chunk);
        let m: [u64; 16] = std::array::from_fn(|j| u64::from_le_bytes(b[j * 8..j * 8 + 8].try_into().unwrap()));
        let mut v = [0u64; 16];
        v[..8].copy_from_slice(&h);
        v[8..].copy_from_slice(&IV);
        v[12] ^= (i * 128 + chunk.len()) as u64;
        if i + 1 == blocks { v[14] = !v[14]; }
        let mut g = |a: usize, b: usize, c: usize, d: usize, x: u64, y: u64| {
            v[a] = v[a].wrapping_add(v[b]).wrapping_add(x); v[d] = (v[d] ^ v[a]).rotate_right(32);
            v[c] = v[c].wrapping_add(v[d]); v[b] = (v[b] ^ v[c]).rotate_right(24);
            v[a] = v[a].wrapping_add(v[b]).wrapping_add(y); v[d] = (v[d] ^ v[a]).rotate_right(16);
            v[c] = v[c].wrapping_add(v[d]); v[b] = (v[b] ^ v[c]).rotate_right(63);
        };
        for r in 0..12 {
            let s = &SIGMA[r % 10];
            g(0, 4, 8, 12, m[s[0]], m[s[1]]); g(1, 5, 9, 13, m[s[2]], m[s[3]]);
            g(2, 6, 10, 14, m[s[4]], m[s[5]]); g(3, 7, 11, 15, m[s[6]], m[s[7]]);
            g(0, 5, 10, 15, m[s[8]], m[s[9]]); g(1, 6, 11, 12, m[s[10]], m[s[11]]);
            g(2, 7, 8, 13, m[s[12]], m[s[13]]); g(3, 4, 9, 14, m[s[14]], m[s[15]]);
        }
        for j in 0..8 { h[j] ^= v[j] ^ v[j + 8]; }
    }
    for (o, x) in out.iter_mut().zip(h.iter().flat_map(|x| x.to_le_bytes())) { *o = x; }
}

/// H': BLAKE2b stretched to any length.
fn long_hash(out: &mut [u8], data: &[u8]) {
    let mut d = (out.len() as u32).to_le_bytes().to_vec();
    d.extend_from_slice(data);
    if out.len() <= 64 { return blake2b(out, &d); }
    let mut v = [0u8; 64];
    blake2b(&mut v, &d);
    let mut pos = 0;
    while out.len() - pos > 64 {
        out[pos..pos + 32].copy_from_slice(&v[..32]);
        pos += 32;
        let prev = v;
        let left = out.len() - pos;
        if left > 64 { blake2b(&mut v, &prev) } else { blake2b(&mut out[pos..], &prev) }
    }
}

type Block = [u64; 128];

fn compress(x: &Block, y: &Block, out: &mut Block, xor: bool) {
    let mut r = [0u64; 128];
    for i in 0..128 { r[i] = x[i] ^ y[i]; }
    let mut q = r;
    #[inline(always)]
    fn g(q: &mut Block, a: usize, b: usize, c: usize, d: usize) {
        #[inline(always)]
        fn f(x: u64, y: u64) -> u64 { x.wrapping_add(y).wrapping_add(2u64.wrapping_mul((x as u32 as u64).wrapping_mul(y as u32 as u64))) }
        q[a] = f(q[a], q[b]); q[d] = (q[d] ^ q[a]).rotate_right(32);
        q[c] = f(q[c], q[d]); q[b] = (q[b] ^ q[c]).rotate_right(24);
        q[a] = f(q[a], q[b]); q[d] = (q[d] ^ q[a]).rotate_right(16);
        q[c] = f(q[c], q[d]); q[b] = (q[b] ^ q[c]).rotate_right(63);
    }
    #[inline(always)]
    fn round(q: &mut Block, i: [usize; 16]) {
        g(q, i[0], i[4], i[8], i[12]); g(q, i[1], i[5], i[9], i[13]); g(q, i[2], i[6], i[10], i[14]); g(q, i[3], i[7], i[11], i[15]);
        g(q, i[0], i[5], i[10], i[15]); g(q, i[1], i[6], i[11], i[12]); g(q, i[2], i[7], i[8], i[13]); g(q, i[3], i[4], i[9], i[14]);
    }
    for i in 0..8 { round(&mut q, std::array::from_fn(|j| i * 16 + j)); }
    for i in 0..8 { round(&mut q, std::array::from_fn(|j| i * 2 + j / 2 * 16 + j % 2)); }
    for i in 0..128 { let v = r[i] ^ q[i]; out[i] = if xor { out[i] ^ v } else { v }; }
}

pub fn argon2id(pass: &[u8], salt: &[u8], time: u32, mem_kib: u32, lanes: u32, out: &mut [u8]) {
    let (t, p) = (time.max(1) as usize, lanes.max(1) as usize);
    let seg = (mem_kib as usize / (4 * p)).max(2);
    let lane = seg * 4;
    let mut h0 = [0u8; 72];
    let mut d = vec![];
    for x in [p as u32, out.len() as u32, mem_kib, t as u32, 0x13, 2] { d.extend(x.to_le_bytes()); }
    for s in [pass, salt, &[], &[]] { d.extend((s.len() as u32).to_le_bytes()); d.extend_from_slice(s); }
    blake2b(&mut h0[..64], &d);

    let mut mem: Vec<Block> = vec![[0; 128]; lane * p];
    for l in 0..p {
        for j in 0..2 {
            h0[64..68].copy_from_slice(&(j as u32).to_le_bytes());
            h0[68..].copy_from_slice(&(l as u32).to_le_bytes());
            let mut b = [0u8; 1024];
            long_hash(&mut b, &h0);
            for i in 0..128 { mem[l * lane + j][i] = u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap()); }
        }
    }

    // Within a slice the lanes are independent: each thread writes only its
    // own lane's segment and reads only segments no one is writing.
    struct Mem(*mut Block);
    unsafe impl Sync for Mem {}
    let shared = Mem(mem.as_mut_ptr());
    for pass_no in 0..t {
        for slice in 0..4 {
            std::thread::scope(|s| {
                for l in 0..p {
                    let shared = &shared;
                    s.spawn(move || {
                        let at = |l: usize, i: usize| unsafe { &*shared.0.add(l * lane + i) };
                        let zero = [0u64; 128];
                        let (mut input, mut addr) = ([0u64; 128], [0u64; 128]);
                        for (i, v) in [pass_no, l, slice, lane * p, t, 2].into_iter().enumerate() { input[i] = v as u64; }
                        let data_free = pass_no == 0 && slice < 2;
                        let mut next = |addr: &mut Block| { input[6] += 1; let mut z = [0; 128]; compress(&zero, &input, &mut z, false); compress(&zero, &z, addr, false); };
                        let first = if pass_no == 0 && slice == 0 { 2 } else { 0 };
                        if data_free && first != 0 { next(&mut addr); }
                        for i in first..seg {
                            let cur = slice * seg + i;
                            let prev = if cur == 0 { lane - 1 } else { cur - 1 };
                            let r = if data_free { if i % 128 == 0 { next(&mut addr); } addr[i % 128] } else { at(l, prev)[0] };
                            let rl = if pass_no == 0 && slice == 0 { l } else { (r >> 32) as usize % p };
                            let same = rl == l;
                            let area = if pass_no == 0 { slice * seg } else { lane - seg };
                            let area = if same { area + i - 1 } else if i == 0 { area - 1 } else { area };
                            let x = (r & 0xffff_ffff) * (r & 0xffff_ffff) >> 32;
                            let z = area - 1 - ((area as u64 * x) >> 32) as usize;
                            let start = if pass_no == 0 { 0 } else { (slice + 1) % 4 * seg };
                            let out = unsafe { &mut *shared.0.add(l * lane + cur) };
                            compress(at(l, prev), at(rl, (start + z) % lane), out, pass_no > 0);
                        }
                    });
                }
            });
        }
    }
    let mut last = mem[lane - 1];
    for l in 1..p { for i in 0..128 { last[i] ^= mem[l * lane + lane - 1][i]; } }
    let bytes: Vec<u8> = last.iter().flat_map(|x| x.to_le_bytes()).collect();
    long_hash(out, &bytes);
}
