//! Sending and saving files, encrypted here (filecrypt.go): a file is read,
//! sealed and sent (or fetched, opened and written) one 64 KB piece at a
//! time, so its size never matters to memory.

use crate::crypto::{self, Aead};
use crate::e2ee::{self, Key, CHUNK};
use crate::json::Json;
use crate::net::{self, http, tls::Conn, Addr, Kind, NetErr};
use crate::util::{b64, pct, Res};
use crate::jobj;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub enum Source { File(PathBuf), Bytes(Arc<Vec<u8>>) }

pub struct Job { pub id: u64, pub name: String, pub src: Source, pub stop: Arc<AtomicBool> }

/// Why a file didn't go: a word or two for its tile, and the whole story.
pub struct Failed { pub short: &'static str, pub why: String }
fn failed(why: impl Into<String>) -> Failed { Failed { short: "Upload failed", why: why.into() } }

pub fn cipher_size(n: u64) -> u64 { 8 + n + 16 * n.div_ceil(CHUNK as u64).max(1) }

/// How big the sealed file is sent as: rounded up (Padmé), so its exact size
/// doesn't show, but never past the server's limit because of it.
pub fn padded_size(n: u64, limit: u64) -> u64 {
    let have = cipher_size(n);
    let want = if have <= 4096 { 4096 } else {
        let e = 63 - have.leading_zeros() as u64;
        let s = 64 - e.leading_zeros() as u64;
        let mask = (1u64 << (e - s)) - 1;
        (have + mask) & !mask
    };
    if limit > 0 && want > limit { have.max(limit) } else { want }
}

pub fn size_text(n: u64) -> String {
    match n { _ if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64), _ if n >= 1 << 20 => format!("{:.0} MB", n as f64 / 1048576.0), _ => format!("{:.0} KB", (n as f64 / 1024.0).max(1.0)) }
}

/// A file's type by its name, the same on every computer.
pub fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|x| x.1.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "webp" => "image/webp", "avif" => "image/avif", "bmp" => "image/bmp", "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4", "webm" => "video/webm", "mov" => "video/quicktime", "mkv" => "video/x-matroska", "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg", "ogg" | "oga" | "opus" => "audio/ogg", "wav" => "audio/wav", "flac" => "audio/flac", "m4a" => "audio/mp4", "aac" => "audio/aac",
        "pdf" => "application/pdf", "txt" | "log" => "text/plain", "md" => "text/markdown", "csv" => "text/csv", "html" | "htm" => "text/html", "css" => "text/css", "js" => "text/javascript", "json" => "application/json", "xml" => "text/xml",
        "zip" => "application/zip", "7z" => "application/x-7z-compressed", "tar" => "application/x-tar", "gz" => "application/gzip",
        _ => "application/octet-stream",
    }
}

impl Source {
    fn open(&self) -> Res<(Box<dyn Read + '_>, u64)> {
        match self {
            Source::Bytes(b) => Ok((Box::new(b.as_slice()), b.len() as u64)),
            Source::File(p) => {
                let cant = |e| format!("couldn't open it: {e}");
                let m = std::fs::metadata(p).map_err(cant)?;
                if m.is_dir() { return Err("it's a folder: zip it first".into()); }
                if !m.is_file() { return Err("it isn't an ordinary file".into()); }
                Ok((Box::new(std::fs::File::open(p).map_err(cant)?), m.len()))
            }
        }
    }
}

/// Seals `size` bytes of `src` under `key` and writes them, padding and all.
fn seal_to(out: &mut dyn Write, src: &mut dyn Read, key: &Key, size: u64, total: u64, tick: &mut dyn FnMut(u64) -> Res<()>) -> Res<()> {
    let gone = |e: std::io::Error| format!("the connection stopped: {e}");
    out.write_all(e2ee::FILE_MAGIC).map_err(gone)?;
    let chunks = size.div_ceil(CHUNK as u64).max(1);
    let mut buf = vec![0u8; CHUNK];
    let mut sent = 8;
    for i in 0..chunks {
        let last = i + 1 == chunks;
        let n = if last { (size - i * CHUNK as u64) as usize } else { CHUNK };
        src.read_exact(&mut buf[..n]).map_err(|_| "the file changed while it was being sent")?;
        out.write_all(&Aead::ChaCha20Poly1305.seal(key, &e2ee::chunk_nonce(i, last), b"", &buf[..n])).map_err(gone)?;
        sent += n as u64 + 16;
        tick(sent)?;
    }
    if src.read(&mut [0]).unwrap_or(0) != 0 { return Err("the file changed while it was being sent".into()); }
    while sent < total { // random, so nothing shows where the file ends
        let n = (total - sent).min(CHUNK as u64) as usize;
        crypto::random(&mut buf[..n]);
        out.write_all(&buf[..n]).map_err(gone)?;
        sent += n as u64;
        tick(sent)?;
    }
    Ok(())
}

/// Sends one file; gives its description for the message (u, n, m, z, k).
/// `limit` is the server's largest file in bytes (0: none).
pub fn upload(base: &str, token: &str, job: &Job, limit: u64, progress: &dyn Fn(u8)) -> Result<Json, Failed> {
    let (mut src, size) = job.src.open().map_err(|e| failed(format!("“{}”: {e}", job.name)))?;
    if limit > 0 && cipher_size(size) > limit { return Err(Failed { short: "Too large", why: format!("“{}” is {} — this server takes files up to {}", job.name, size_text(size), size_text(limit)) }); }
    let key: Key = crypto::random_n();
    let total = padded_size(size, limit);
    let a = Addr::parse(base).ok_or(failed("bad address"))?;
    let mut c = Conn::open(&a).map_err(|e| failed(e.msg))?;
    c.patience(Duration::from_secs(600), Duration::from_secs(120)); // no limit on the whole, only on it standing still
    let mark = format!("----chriscord{}", crate::util::hex(&crypto::random_n::<12>()));
    // The server isn't told the name: that's inside the message.
    let head = format!("--{mark}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"attachment.e2ee\"\r\nContent-Type: application/octet-stream\r\n\r\n");
    let tail = format!("\r\n--{mark}--\r\n");
    let req = format!("POST /api/upload HTTP/1.1\r\nHost: {}\r\nX-Session-Token: {token}\r\nContent-Type: multipart/form-data; boundary={mark}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{head}", a.host_header(), head.len() as u64 + total + tail.len() as u64);
    let mut shown = 101;
    let mut tick = |sent: u64| {
        if job.stop.load(Ordering::Relaxed) { return Err("cancelled".to_string()); }
        let p = (sent * 100 / total) as u8;
        if p != shown { shown = p; progress(p); }
        Ok(())
    };
    let sent = c.write_all(req.as_bytes()).map_err(|e| e.to_string())
        .and_then(|_| seal_to(&mut c, &mut *src, &key, size, total, &mut tick))
        .and_then(|_| c.write_all(tail.as_bytes()).map_err(|e| e.to_string()));
    if job.stop.load(Ordering::Relaxed) { return Err(Failed { short: "Cancelled", why: "cancelled".into() }); }
    let ours = matches!(&sent, Err(e) if e.contains("changed while"));
    if ours { return Err(failed(format!("{}: {}", job.name, sent.unwrap_err()))); }
    // Refused part way (too big, not allowed)? Then its answer says why,
    // better than the write that failed.
    if sent.is_err() { c.patience(Duration::from_secs(3), Duration::from_secs(3)); }
    let r = match http::answer(&mut BufReader::new(c), "POST") { Ok((r, _)) => r, Err(e) => return Err(failed(sent.err().unwrap_or(format!("the server didn't answer after the file was sent: {e}")))) };
    let j = std::str::from_utf8(&r.body).ok().and_then(Json::parse).unwrap_or_default();
    if r.status >= 400 { return Err(Failed { short: if r.status == 413 { "Too large" } else { "Upload failed" }, why: Some(j.s("error")).filter(|e| !e.is_empty()).unwrap_or(format!("HTTP {}", r.status)) }); }
    let url = j.s("url");
    if !url.starts_with("/api/files/") { return Err(failed("the server gave a strange answer")); }
    Ok(jobj! { "u": url, "n": &job.name, "m": mime_of(&job.name), "z": size as i64, "k": b64(&key) })
}

/// Fetches a file and writes it, decrypted, to `to` (only once it's all there).
pub fn download(base: &str, token: &str, url: &str, key: Option<&Key>, size: u64, to: &Path, tick: &mut dyn FnMut(u64, u64) -> bool) -> Res<()> {
    let stored = url.strip_prefix("/api/files/").filter(|s| !s.is_empty() && !s.contains('/')).ok_or("it isn't on this server")?;
    let a = Addr::parse(&net::normalise(base)).ok_or("bad address")?;
    let mut c = Conn::open(&a)?;
    c.patience(Duration::from_secs(60), Duration::from_secs(20));
    c.write_all(format!("GET /api/files/{} HTTP/1.1\r\nHost: {}\r\nX-Session-Token: {token}\r\nConnection: close\r\n\r\n", pct(stored), a.host_header()).as_bytes()).map_err(|e| e.to_string())?;
    let mut r = BufReader::with_capacity(CHUNK, c);
    let h = http::head(&mut r).map_err(|e| e.to_string())?;
    let total = if size > 0 { size } else { h.len.unwrap_or(0) as u64 };
    let mut r = Counted { r: &mut r, n: 0, total, tick, told: 0 };
    if h.status != 200 { return Err(match h.status { 404 => "the file is gone".into(), s => format!("HTTP {s}") }); }
    let part = to.with_extension(format!("part{}", std::process::id()));
    let res = (|| {
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        match key {
            None => { let n = h.len.ok_or("the server didn't say how big it is")? as u64; if std::io::copy(&mut (&mut r).take(n), &mut f).map_err(|e| e.to_string())? != n { return Err("the connection stopped".to_string()); } }
            Some(k) => open_to(&mut f, &mut r, k, size)?,
        }
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&part, to).map_err(|e| e.to_string())
    })();
    if res.is_err() { let _ = std::fs::remove_file(&part); }
    res
}

/// The first of a file, up to `most`, opened; and how big all of it is.
pub fn peek(base: &str, token: &str, url: &str, key: Option<&Key>, size: u64, most: u64) -> Res<(Vec<u8>, u64)> {
    let name = url.strip_prefix("/api/files/").filter(|s| !s.is_empty() && !s.contains('/')).ok_or("it isn't on this server")?;
    let mut http = http::Http::new(base, token);
    let mut get = |a: u64, b: u64| {
        http.extra = vec![("Range".into(), format!("bytes={a}-{}", b - 1))];
        let r = http.raw("GET", &format!("/api/files/{}", pct(name)), None).map_err(|e| e.msg)?;
        // (One that's all been asked for can come as a plain 200; an empty one has no part to give.)
        if r.status == 206 || a == 0 && matches!(r.status, 200 | 416) { Ok(r) } else { Err(if r.status == 404 { "the file is gone".to_string() } else { format!("HTTP {}", r.status) }) }
    };
    const STEP: u64 = 128; // chunks: 8 MB
    let mut out = vec![];
    let Some(key) = key else {
        let mut all = size;
        loop {
            let at = out.len() as u64;
            let r = get(at, (at + STEP * CHUNK as u64).min(most.max(1)))?;
            if r.status == 416 { return Ok((out, 0)); }
            if let Some(n) = r.header("content-range").rsplit('/').next().and_then(|n| n.parse().ok()) { all = n; } else if r.status == 200 { all = r.body.len() as u64; }
            if r.body.is_empty() { break; }
            out.extend(r.body);
            if out.len() as u64 >= all.min(most) { break; }
        }
        out.truncate(most as usize);
        return Ok((out, all));
    };
    let (c, chunks) = (CHUNK as u64, size.div_ceil(CHUNK as u64).max(1));
    let n = chunks.min(most.div_ceil(CHUNK as u64));
    for i in (0..n).step_by(STEP as usize) {
        let e = (i + STEP).min(n);
        let (a, b) = (8 + i * (c + 16), (8 + e * (c + 16)).min(cipher_size(size)));
        let body = get(a, b)?;
        // (A server that sent all of it: the part that was asked for.)
        let body = if body.status == 200 { body.body.get(a as usize..b as usize).map(<[u8]>::to_vec) } else { body.body.get(..(b - a) as usize).map(<[u8]>::to_vec) }.ok_or("the server sent less than it should have")?;
        for (k, p) in body.chunks(CHUNK + 16).enumerate() { let k = i + k as u64; out.extend(Aead::ChaCha20Poly1305.open(key, &e2ee::chunk_nonce(k, k + 1 == chunks), b"", p).ok_or("it didn't decrypt (tampered with?)")?); }
    }
    out.truncate(most as usize);
    Ok((out, size))
}

/// Says how much has been read as it goes; stops when told to.
struct Counted<'a> { r: &'a mut dyn Read, n: u64, total: u64, tick: &'a mut dyn FnMut(u64, u64) -> bool, told: u64 }
impl Read for Counted<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.r.read(b)?;
        self.n += n as u64;
        if self.n >= self.told + (128 << 10) || self.n >= self.total { self.told = self.n; if !(self.tick)(self.n.min(self.total.max(1)), self.total) { return Err(std::io::Error::other("cancelled")); } }
        Ok(n)
    }
}

fn open_to(out: &mut dyn Write, src: &mut dyn Read, key: &Key, size: u64) -> Res<()> {
    let mut m = [0u8; 8];
    src.read_exact(&mut m).map_err(|e| e.to_string())?;
    if m != *e2ee::FILE_MAGIC { return Err("it isn't an encrypted file".into()); }
    let chunks = size.div_ceil(CHUNK as u64).max(1);
    let mut buf = vec![0u8; CHUNK + 16];
    for i in 0..chunks {
        let last = i + 1 == chunks;
        let n = if last { (size - i * CHUNK as u64) as usize } else { CHUNK } + 16;
        src.read_exact(&mut buf[..n]).map_err(|_| "the connection stopped")?;
        let p = Aead::ChaCha20Poly1305.open(key, &e2ee::chunk_nonce(i, last), b"", &buf[..n]).ok_or("it didn't decrypt (tampered with?)")?;
        out.write_all(&p).map_err(|e| format!("couldn't write it: {e}"))?;
    }
    Ok(())
}

/// A sealed file in memory (for gocheck).
pub fn seal_bytes(key: &Key, data: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let n = data.len() as u64;
    seal_to(&mut out, &mut &data[..], key, n, padded_size(n, 0), &mut |_| Ok(())).expect("memory");
    out
}

impl From<NetErr> for Failed { fn from(e: NetErr) -> Failed { Failed { short: if e.kind == Kind::Network { "No connection" } else { "Upload failed" }, why: e.msg } } }

#[cfg(test)]
#[test]
fn sealing_files() {
    let k = [5; 32];
    for n in [0usize, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK + 7] {
        let d: Vec<u8> = (0..n).map(|i| (i * 7 % 251) as u8).collect();
        let s = seal_bytes(&k, &d);
        assert_eq!(s.len() as u64, padded_size(n as u64, 0));
        assert_eq!(e2ee::open_file(&k, n, &s).unwrap(), d);
        let mut o = vec![];
        open_to(&mut o, &mut &s[..], &k, n as u64).unwrap();
        assert_eq!(o, d);
        if n > CHUNK { assert!(open_to(&mut vec![], &mut &s[..], &k, CHUNK as u64).is_err()); } // cut short
    }
    assert_eq!((padded_size(1, 0), padded_size(10_000_000, 10_100_000)), (4096, 10_100_000));
    assert_eq!(seal_to(&mut vec![], &mut &b"abc"[..], &k, 2, 4096, &mut |_| Ok(())).unwrap_err(), "the file changed while it was being sent");
}

/// Puts files into one .zip, as they are (pictures and videos don't get
/// smaller). Names taken twice get "(2)".
pub fn zip(parts: &[(String, PathBuf)], to: &Path) -> Res<()> {
    let e = |e: std::io::Error| e.to_string();
    let mut out = std::io::BufWriter::new(std::fs::File::create(to).map_err(e)?);
    let (mut at, mut index, mut names) = (0u32, vec![], std::collections::HashSet::new());
    for (name, p) in parts {
        let name = name.replace(['/', '\\', '\0'], "_");
        let (stem, ext) = name.rsplit_once('.').map_or((name.as_str(), String::new()), |(a, b)| (a, format!(".{b}")));
        let name = (1..).map(|n| if n == 1 { name.clone() } else { format!("{stem} ({n}){ext}") }).find(|n| names.insert(n.to_lowercase())).unwrap();
        let (mut f, mut b, mut crc, mut size) = (std::fs::File::open(p).map_err(e)?, vec![0; 1 << 16], !0u32, 0u64);
        loop { let n = f.read(&mut b).map_err(e)?; if n == 0 { break; } size += n as u64; for x in &b[..n] { crc ^= *x as u32; for _ in 0..8 { crc = crc >> 1 ^ (0xedb8_8320 & (crc & 1).wrapping_neg()); } } }
        let end = at as u64 + size + 30 + name.len() as u64;
        if end > u32::MAX as u64 { return Err("together they're more than a .zip holds (4 GB)".into()); }
        // Version, flags (the name is UTF-8), stored, no date, sum, sizes.
        let head = [&[20, 0, 0, 8, 0, 0, 0, 0, 0x21, 0][..], &(!crc).to_le_bytes(), &(size as u32).to_le_bytes(), &(size as u32).to_le_bytes(), &(name.len() as u16).to_le_bytes(), &[0, 0]].concat();
        out.write_all(&[b"PK\x03\x04", &head[..], name.as_bytes()].concat()).map_err(e)?;
        std::io::copy(&mut std::fs::File::open(p).map_err(e)?, &mut out).map_err(e)?;
        index.extend([b"PK\x01\x02\x14\0", &head[..], &[0; 10], &at.to_le_bytes(), name.as_bytes()].concat());
        at = end as u32;
    }
    let n = (parts.len() as u16).to_le_bytes();
    out.write_all(&[&index[..], b"PK\x05\x06\0\0\0\0", &n, &n, &(index.len() as u32).to_le_bytes(), &at.to_le_bytes(), &[0, 0]].concat()).map_err(e)?;
    out.flush().map_err(e)
}
