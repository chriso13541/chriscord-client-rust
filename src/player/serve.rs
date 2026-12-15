//! Attached files, handed to FFmpeg as it asks for them: over HTTP, to this
//! computer only, decrypted on the way. It reads the parts it wants (the
//! index at the end, wherever you've skipped to), so a long video plays
//! without being fetched whole, and nothing decrypted is ever on the disk.
//!
//! The port's a random one on 127.0.0.1, and only a request carrying the
//! random word made at start is answered.

use crate::crypto::{self, Aead};
use crate::e2ee::{self, Key, CHUNK};
use crate::files::cipher_size;
use crate::log;
use crate::net::http::Http;
use crate::util::{hex, pct, Res};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// Where a file is, and what opens it.
#[derive(Clone)]
pub struct Remote { pub base: String, pub token: String, pub url: String, pub key: Option<Key>, pub size: u64 }

/// How many pieces (64 KB) are remembered, over all files: 24 MB of them.
const KEPT: usize = 384;
/// The most fetched at once.
const MOST: u64 = 64;

type Piece = (String, u64);
#[derive(Default)]
struct Shelf { files: HashMap<String, Arc<Remote>>, got: HashMap<Piece, (Arc<Vec<u8>>, u64)>, now: u64 }
static SHELF: LazyLock<Mutex<Shelf>> = LazyLock::new(Default::default);

/// The server's address, once it's running.
fn door() -> Option<&'static str> {
    static AT: LazyLock<Option<String>> = LazyLock::new(|| {
        let l = TcpListener::bind("127.0.0.1:0").map_err(|e| log!("player: {e}")).ok()?;
        let at = l.local_addr().ok()?;
        let word = hex(&crypto::random_n::<16>());
        let (w, host) = (word.clone(), at.to_string());
        std::thread::Builder::new().name("media".into()).spawn(move || for c in l.incoming().flatten() {
            let (w, host) = (w.clone(), host.clone());
            let _ = std::thread::Builder::new().name("media".into()).spawn(move || { let _ = answer(c, &w, &host); });
        }).ok()?;
        Some(format!("http://{at}/{word}/"))
    });
    AT.as_deref()
}

/// The address FFmpeg can read a file at.
pub fn offer(f: Remote) -> Option<String> {
    let id = hex(&crypto::sha256(format!("{}\0{}", f.base, f.url).as_bytes())[..12]);
    let at = format!("{}{id}", door()?);
    SHELF.lock().unwrap().files.insert(id, Arc::new(f));
    Some(at)
}
/// Forgets everything kept (nothing's playing any more).
pub fn forget() { let mut s = SHELF.lock().unwrap(); s.got = HashMap::new(); }

fn answer(c: TcpStream, word: &str, host: &str) -> Res<()> {
    let e = |e: std::io::Error| e.to_string();
    c.set_read_timeout(Some(Duration::from_secs(10))).map_err(e)?;
    let mut r = BufReader::new(c.try_clone().map_err(e)?);
    let mut out = c;
    let (mut first, mut range, mut asked) = (String::new(), None, String::new());
    for i in 0.. {
        let mut l = String::new();
        if r.by_ref().take(8192).read_line(&mut l).map_err(e)? == 0 || i > 64 { return Err("cut short".into()); }
        let l = l.trim_end();
        if i == 0 { first = l.into(); continue; }
        if l.is_empty() { break; }
        match l.split_once(':').map(|(k, v)| (k.to_ascii_lowercase(), v.trim())) { Some((k, v)) if k == "range" => range = v.strip_prefix("bytes=").map(String::from), Some((k, v)) if k == "host" => asked = v.into(), _ => {} }
    }
    let mut say = |s: &str| { let _ = out.write_all(format!("HTTP/1.1 {s}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()); Ok(()) };
    let mut w = first.split(' ');
    let (method, path) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
    let Some(id) = path.strip_prefix('/').and_then(|p| p.strip_prefix(word)).and_then(|p| p.strip_prefix('/')).filter(|_| asked == host && method == "GET") else { return say("403 Forbidden") };
    let Some(f) = SHELF.lock().unwrap().files.get(id).cloned() else { return say("404 Not Found") };
    // "a-b" or "a-", as FFmpeg asks.
    let (from, to) = range.as_deref().and_then(|r| r.split_once('-')).map_or((0, f.size), |(a, b)| (a.parse().unwrap_or(0), b.parse::<u64>().map_or(f.size, |b| b.saturating_add(1).min(f.size))));
    if from >= f.size || to <= from { return say("416 Range Not Satisfiable"); }
    let h = if range.is_some() { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}", to - 1, f.size) } else { "200 OK".into() };
    out.write_all(format!("HTTP/1.1 {h}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", to - from).as_bytes()).map_err(e)?;
    // More at a time the longer it reads on: it often only wants a little.
    let (mut at, mut ask) = (from, 4);
    let mut http = None;
    while at < to {
        let i = at / CHUNK as u64;
        let p = match take(id, i) { Some(p) => p, None => {
            fetch(id, &f, i, ask, &mut http).map_err(|e| { log!("player: {e}"); e })?;
            ask = (ask * 2).min(MOST);
            take(id, i).ok_or("it's gone already")?
        } };
        let k = (at - i * CHUNK as u64) as usize;
        let n = (p.len() - k).min((to - at) as usize);
        out.write_all(&p[k..k + n]).map_err(e)?; // (fails once FFmpeg has had enough)
        at += n as u64;
    }
    Ok(())
}

fn take(id: &str, i: u64) -> Option<Arc<Vec<u8>>> {
    let mut s = SHELF.lock().unwrap();
    s.now += 1;
    let now = s.now;
    s.got.get_mut(&(id.to_string(), i)).map(|p| { p.1 = now; p.0.clone() })
}

/// Fetches up to `n` pieces from the `i`th on, and opens them.
fn fetch(id: &str, f: &Remote, i: u64, n: u64, http: &mut Option<Http>) -> Res<()> {
    let name = f.url.strip_prefix("/api/files/").filter(|s| !s.is_empty() && !s.contains('/')).ok_or("it isn't on this server")?;
    let (c, all) = (CHUNK as u64, f.size.div_ceil(CHUNK as u64));
    let n = n.min(all - i);
    let (a, b) = if f.key.is_some() { (8 + i * (c + 16), (8 + (i + n) * (c + 16)).min(cipher_size(f.size))) } else { (i * c, ((i + n) * c).min(f.size)) };
    let h = http.get_or_insert_with(|| Http::new(&f.base, &f.token));
    h.extra = vec![("Range".into(), format!("bytes={a}-{}", b - 1))];
    let r = h.raw("GET", &format!("/api/files/{}", pct(name)), None).map_err(|e| e.msg)?;
    // (A file that's all been asked for can come as a plain 200.)
    if !(r.status == 206 || r.status == 200 && a == 0) { return Err(if r.status == 404 { "the file is gone".into() } else { format!("HTTP {}", r.status) }); }
    let body = r.body.get(..(b - a) as usize).ok_or("the server sent less than it should have")?;
    let mut got = Vec::with_capacity(n as usize);
    for (k, p) in body.chunks(CHUNK + if f.key.is_some() { 16 } else { 0 }).enumerate() {
        let k = i + k as u64;
        got.push((k, match &f.key { None => p.to_vec(), Some(key) => Aead::ChaCha20Poly1305.open(key, &e2ee::chunk_nonce(k, k + 1 == all), b"", p).ok_or("it didn't decrypt (tampered with?)")? }));
    }
    let mut s = SHELF.lock().unwrap();
    s.now += 1;
    let now = s.now;
    for (k, p) in got { s.got.insert((id.into(), k), (Arc::new(p), now)); }
    while s.got.len() > KEPT { let Some(old) = s.got.iter().min_by_key(|p| p.1.1).map(|p| p.0.clone()) else { break }; s.got.remove(&old); }
    Ok(())
}
