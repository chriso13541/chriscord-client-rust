//! A small HTTP/1.1 client for one server: keeps its connection open between
//! requests and opens a new one when the old has gone.

use super::{tls::Conn, Addr, Kind, NetErr};
use crate::json::Json;
use std::io::{BufRead, BufReader, Read, Write};
use std::time::{Duration, Instant};

const MAX_BODY: usize = 64 << 20;

pub struct Http { pub base: String, pub token: String, /** Send the token the standard way (chriscord.app), not as a server's session. */ pub bearer: bool, /** More to say with each request (under "", a User-Agent of its own). */ pub extra: Vec<(&'static str, String)>, conn: Option<(BufReader<Conn>, Instant)> }

pub struct Resp { pub status: u16, pub body: Vec<u8>, pub ctype: String, pub headers: Vec<(String, String)> }
impl Resp { pub fn header(&self, n: &str) -> &str { self.headers.iter().find(|h| h.0 == n).map_or("", |h| &h.1) } }

impl Http {
    pub fn new(base: &str, token: &str) -> Http { Http { base: super::normalise(base), token: token.into(), bearer: false, extra: vec![], conn: None } }

    pub fn raw(&mut self, method: &str, path: &str, body: Option<(&str, &[u8])>) -> Result<Resp, NetErr> {
        let a = Addr::parse(&self.base).ok_or(NetErr::new(Kind::Network, "that isn't a server address"))?;
        // A kept connection may have been closed by the server meanwhile: one
        // fresh try then, and only if nothing came back on the old one.
        if let Some((c, _)) = self.conn.take().filter(|(_, at)| at.elapsed() < Duration::from_secs(20)) {
            if let Ok(r) = self.exchange(c, &a, method, path, body) { return Ok(r); }
            if method == "POST" { return Err(NetErr::new(Kind::Network, "network error: the connection dropped")); }
        }
        let c = BufReader::new(Conn::open(&a)?);
        self.exchange(c, &a, method, path, body).map_err(|e| NetErr::new(Kind::Network, format!("network error: {e}")))
    }

    fn exchange(&mut self, mut c: BufReader<Conn>, a: &Addr, method: &str, path: &str, body: Option<(&str, &[u8])>) -> std::io::Result<Resp> {
        if path.contains(['\r', '\n', ' ']) { return Err(bad("bad path")); }
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\n", a.host_header(), self.extra.iter().find(|e| e.0 == "").map_or(concat!("chriscord-rust/", env!("CARGO_PKG_VERSION")), |e| &e.1));
        if !self.token.is_empty() { req += &format!("{}{}\r\n", if self.bearer { "Authorization: Bearer " } else { "X-Session-Token: " }, self.token); }
        for (k, v) in &self.extra { if !k.is_empty() && !v.contains(['\r', '\n']) { req += &format!("{k}: {v}\r\n"); } }
        if let Some((ct, b)) = body { req += &format!("Content-Type: {ct}\r\nContent-Length: {}\r\n", b.len()); }
        req += "\r\n";
        let mut out = req.into_bytes();
        if let Some((_, b)) = body { out.extend_from_slice(b); }
        c.get_mut().write_all(&out)?;

        let (r, close) = answer(&mut c, method)?;
        if !close { self.conn = Some((c, Instant::now())); }
        Ok(r)
    }

    /// A JSON request; an error answer becomes the server's own words.
    pub fn json(&mut self, method: &str, path: &str, body: Option<&Json>) -> Result<Json, NetErr> {
        let b = body.map(|j| j.to_string());
        let r = self.raw(method, path, b.as_ref().map(|s| ("application/json", s.as_bytes())))?;
        let j = std::str::from_utf8(&r.body).ok().and_then(Json::parse).unwrap_or_default();
        if r.status >= 400 {
            let m = j.s("error");
            return Err(NetErr::new(Kind::Status(r.status), if m.is_empty() { format!("HTTP {}", r.status) } else { m }));
        }
        Ok(j)
    }
    pub fn get(&mut self, path: &str) -> Result<Json, NetErr> { self.json("GET", path, None) }
}

fn bad(m: &str) -> std::io::Error { std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string()) }

fn line(c: &mut BufReader<Conn>) -> std::io::Result<String> {
    let mut l = vec![];
    c.by_ref().take(16384).read_until(b'\n', &mut l)?;
    if l.last() != Some(&b'\n') { return Err(std::io::ErrorKind::UnexpectedEof.into()); }
    Ok(String::from_utf8_lossy(&l).trim_end().to_string())
}

/// An answer's first part: everything before the body.
pub struct Head { pub status: u16, pub len: Option<usize>, chunked: bool, close: bool, ctype: String, headers: Vec<(String, String)> }

pub fn head(c: &mut BufReader<Conn>) -> std::io::Result<Head> {
    loop {
        let first = line(c)?;
        let status = first.strip_prefix("HTTP/1.").and_then(|s| s.get(2..5)).and_then(|s| s.parse::<u16>().ok()).ok_or(bad("not an HTTP answer"))?;
        let mut h = Head { status, len: None, chunked: false, close: first.starts_with("HTTP/1.0"), ctype: String::new(), headers: vec![] };
        loop {
            let l = line(c)?;
            if l.is_empty() { break; }
            let Some((k, v)) = l.split_once(':') else { continue };
            let v = v.trim();
            match k.to_ascii_lowercase().as_str() {
                "content-length" => h.len = Some(v.parse().map_err(|_| bad("bad length"))?),
                "transfer-encoding" => h.chunked = v.eq_ignore_ascii_case("chunked"),
                "connection" => h.close |= v.eq_ignore_ascii_case("close"),
                "content-type" => h.ctype = v.into(),
                _ => {}
            }
            h.headers.push((k.to_ascii_lowercase(), v.into()));
        }
        if status >= 200 { return Ok(h); }
    }
}

/// A whole answer, and whether the connection ends with it.
pub fn answer(c: &mut BufReader<Conn>, method: &str) -> std::io::Result<(Resp, bool)> {
    let mut h = head(c)?;
    let mut b = vec![];
    if h.status == 204 || h.status == 304 || method == "HEAD" {
    } else if h.chunked {
        loop {
            let l = line(c)?;
            let n = usize::from_str_radix(l.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad("bad chunk"))?;
            if b.len().saturating_add(n) > MAX_BODY { return Err(bad("the answer is too big")); }
            let at = b.len();
            b.resize(at + n, 0);
            c.read_exact(&mut b[at..])?;
            let end = line(c)?;
            if n == 0 { if !end.is_empty() { while !line(c)?.is_empty() {} } break; }
        }
    } else if let Some(n) = h.len {
        if n > MAX_BODY { return Err(bad("the answer is too big")); }
        b.resize(n, 0);
        c.read_exact(&mut b)?;
    } else {
        c.by_ref().take(MAX_BODY as u64).read_to_end(&mut b)?;
        h.close = true;
    }
    Ok((Resp { status: h.status, body: b, ctype: h.ctype, headers: h.headers }, h.close))
}
