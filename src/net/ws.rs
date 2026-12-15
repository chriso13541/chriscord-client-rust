//! The live connection: one thread that reads, writes and notices when the
//! network has quietly gone (a ping every 5 s, given up on after 15 s of
//! silence — as the Go client does).

use super::{tls::{Conn, Security}, Addr, Kind, NetErr};
use crate::{crypto, util};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Out { q: Mutex<(VecDeque<Vec<u8>>, bool)>, wake: polling::Poller, often: AtomicBool }

/// The sending side. Dropping it says goodbye and closes.
pub struct Ws(Arc<Out>, pub Security);
impl Ws {
    pub fn send(&self, text: String) { self.0.q.lock().unwrap().0.push_back(frame(1, text.as_bytes())); let _ = self.0.wake.notify(); }
    /// Times the server more often, while someone's looking at it.
    pub fn often(&self, on: bool) { if self.0.often.swap(on, Relaxed) != on { let _ = self.0.wake.notify(); } }
}
impl Drop for Ws {
    fn drop(&mut self) { let mut q = self.0.q.lock().unwrap(); q.0.push_back(frame(8, &1000u16.to_be_bytes())); q.1 = true; drop(q); let _ = self.0.wake.notify(); }
}

fn frame(op: u8, data: &[u8]) -> Vec<u8> {
    let mut f = vec![0x80 | op];
    match data.len() {
        n if n < 126 => f.push(0x80 | n as u8),
        n if n < 65536 => { f.push(0x80 | 126); f.extend((n as u16).to_be_bytes()); }
        n => { f.push(0x80 | 127); f.extend((n as u64).to_be_bytes()); }
    }
    let m: [u8; 4] = crypto::random_n();
    f.extend(m);
    f.extend(data.iter().enumerate().map(|(i, b)| b ^ m[i % 4]));
    f
}

pub enum Event { Text(String), /** How long the server took to answer a ping (ms); None if it hasn't. */ Pong(Option<f64>), Closed }

/// Connects, then runs the connection on its own thread; `on` gets every
/// message and, last, Closed.
pub fn open(base: &str, path: &str, on: impl Fn(Event) + Send + 'static) -> Result<Ws, NetErr> {
    let net = |m: &str| NetErr::new(Kind::Network, format!("couldn't open the live connection: {m}"));
    let a = Addr::parse(base).ok_or(net("bad address"))?;
    let mut c = Conn::open(&a)?;
    let key = util::b64(&crypto::random_n::<16>());
    let req = format!("GET {path} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n", a.host_header());
    c.write_all(req.as_bytes()).map_err(|e| net(&e.to_string()))?;
    let (mut buf, mut tmp) = (vec![], [0u8; 4096]);
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
        if buf.len() > 32768 { return Err(net("bad answer")); }
        match c.read(&mut tmp) { Ok(0) | Err(_) => return Err(net("the server hung up")), Ok(n) => buf.extend_from_slice(&tmp[..n]) }
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let sha = crypto::sha1(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    let accept = head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-accept")).map(|(_, v)| v.trim().to_string());
    if head.get(9..12) != Some("101") || accept != Some(util::b64(&sha)) { return Err(net(head.lines().next().unwrap_or("bad answer"))); }
    buf.drain(..end);
    c.nonblocking().map_err(|e| net(&e.to_string()))?;
    let out = Arc::new(Out { q: Mutex::new((VecDeque::new(), false)), wake: polling::Poller::new().map_err(|e| net(&e.to_string()))?, often: AtomicBool::new(false) });
    let sec = c.security();
    let o = out.clone();
    std::thread::Builder::new().name("ws".into()).spawn(move || {
        // (The connection is taken out of the poller before it's closed.)
        if unsafe { o.wake.add(c.sock(), polling::Event::readable(1)) }.is_ok() { run(&mut c, buf, &o, &on); let _ = o.wake.delete(c.sock()); }
        on(Event::Closed);
    }).map_err(|e| net(&e.to_string()))?;
    Ok(Ws(out, sec))
}

const MAX_MSG: usize = 64 << 20;

fn run(c: &mut Conn, mut buf: Vec<u8>, out: &Out, on: &impl Fn(Event)) {
    let mut heard = Instant::now();
    // The ping that's out: its number and when it went. The first goes at once.
    let (mut no, mut out_since, mut next) = (0u32, None::<Instant>, Instant::now());
    let mut pending: Vec<u8> = vec![];
    let mut message: Vec<u8> = vec![];
    let mut tmp = vec![0u8; 32768];
    // The server's gone; what it said last (why you were kicked, say) came
    // in the same breath and is still to be read.
    let mut over = false;
    let mut events = polling::Events::new();
    loop {
        // Whole frames so far
        let mut used = 0;
        while let Some((op, fin, start, end)) = header(&buf[used..]) {
            if end - start > MAX_MSG || message.len() + end - start > MAX_MSG { return; }
            if buf.len() - used < end { break; }
            let data = &buf[used + start..used + end];
            match op {
                0..=2 => {
                    message.extend_from_slice(data);
                    if fin { if let Ok(s) = String::from_utf8(std::mem::take(&mut message)) { on(Event::Text(s)); } }
                }
                8 => return,
                9 => pending.extend(frame(10, data)),
                10 if data == no.to_be_bytes() => if let Some(t) = out_since.take() { on(Event::Pong(Some(t.elapsed().as_secs_f64() * 1000.0))); },
                _ => {}
            }
            used += end;
        }
        buf.drain(..used);
        if over { return; }
        if buf.is_empty() && buf.capacity() > 1 << 20 { buf = vec![]; } // a big history doesn't keep its buffer

        let closing = { let mut q = out.q.lock().unwrap(); q.0.drain(..).for_each(|f| pending.extend(f)); q.1 };
        let every = Duration::from_secs(if out.often.load(Relaxed) { 2 } else { 5 });
        next = next.min(Instant::now() + every);
        if out_since.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) { out_since = None; on(Event::Pong(None)); }
        if out_since.is_none() && next <= Instant::now() { no = no.wrapping_add(1); (out_since, next) = (Some(Instant::now()), Instant::now() + every); pending.extend(frame(9, &no.to_be_bytes())); }
        while !pending.is_empty() {
            match c.write(&pending) {
                Ok(0) => return,
                Ok(n) => { pending.drain(..n); }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return,
            }
        }
        if c.unsent() { if let Err(e) = c.flush() { if e.kind() != ErrorKind::WouldBlock { return; } } }
        let unsent = !pending.is_empty() || c.unsent();
        if closing && !unsent || heard.elapsed() > Duration::from_secs(15) { return; }

        let mut read = false;
        loop {
            match c.read(&mut tmp) {
                Ok(0) => { over = true; break; }
                Ok(n) => { buf.extend_from_slice(&tmp[..n]); heard = Instant::now(); read = true; if buf.len() > 1 << 20 { break; } }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => { over = true; break; }
            }
        }
        if read { continue; }
        events.clear();
        if out.wake.modify(c.sock(), polling::Event::new(1, true, unsent)).is_err() || out.wake.wait(&mut events, Some(Duration::from_secs(1))).is_err() { return; }
    }
}

/// (opcode, final, where the data starts, where it ends)
fn header(b: &[u8]) -> Option<(u8, bool, usize, usize)> {
    let (b0, b1) = (*b.first()?, *b.get(1)?);
    let (start, len) = match b1 & 127 {
        126 => (4, u16::from_be_bytes(b.get(2..4)?.try_into().ok()?) as usize),
        127 => (10, u64::from_be_bytes(b.get(2..10)?.try_into().ok()?).min(1 << 40) as usize),
        n => (2, n as usize),
    };
    let start = start + if b1 & 128 != 0 { 4 } else { 0 }; // a server never masks; skipped if it did
    Some((b0 & 15, b0 & 128 != 0, start, start + len))
}
