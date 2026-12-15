//! Connections, and which certificates they accept — the same rules and the
//! same file (server_certs.json) as the Go client's servertls.go:
//!
//!   - a certificate a CA vouches for is fine;
//!   - a home-made one is pinned the first time you connect on purpose (or
//!     must match the invite link's fingerprint), and any other one after
//!     that is refused;
//!   - a host once reached over HTTPS is never talked to in plain HTTP again.
//!
//! Key exchange: X25519MLKEM768 first where OpenSSL has it (3.5 and later),
//! else X25519 — see `pq_tls`.

use super::{Addr, Kind, NetErr};
use crate::{crypto::sha256, json::Json, log, util};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_long, c_ulong, c_void, CStr, CString};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::fd::{AsRawFd, RawFd};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

type P = *mut c_void;
extern "C" {
    fn TLS_client_method() -> *const c_void;
    fn SSL_CTX_new(m: *const c_void) -> P;
    fn SSL_CTX_ctrl(c: P, cmd: c_int, l: c_long, p: *const c_void) -> c_long;
    fn SSL_CTX_set_default_verify_paths(c: P) -> c_int;
    fn SSL_new(c: P) -> P;
    fn SSL_free(s: P);
    fn SSL_set_fd(s: P, fd: c_int) -> c_int;
    fn SSL_ctrl(s: P, cmd: c_int, l: c_long, p: *const c_void) -> c_long;
    fn SSL_set1_host(s: P, h: *const c_char) -> c_int;
    fn SSL_get0_param(s: P) -> P;
    fn X509_VERIFY_PARAM_set1_ip_asc(p: P, ip: *const c_char) -> c_int;
    fn SSL_set_alpn_protos(s: P, p: *const u8, n: u32) -> c_int;
    fn SSL_connect(s: P) -> c_int;
    fn SSL_get_verify_result(s: P) -> c_long;
    fn SSL_get1_peer_certificate(s: P) -> P;
    fn i2d_X509(x: P, out: *mut *mut u8) -> c_int;
    fn X509_free(x: P);
    fn SSL_read(s: P, b: *mut u8, n: c_int) -> c_int;
    fn SSL_write(s: P, b: *const u8, n: c_int) -> c_int;
    fn SSL_get_error(s: P, r: c_int) -> c_int;
    fn SSL_shutdown(s: P) -> c_int;
    fn ERR_get_error() -> c_ulong;
    fn ERR_clear_error();
    fn ERR_reason_error_string(e: c_ulong) -> *const c_char;
}

struct Ctx { ctx: P, pq: bool }
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

fn ctx() -> &'static Ctx {
    static C: OnceLock<Ctx> = OnceLock::new();
    C.get_or_init(|| unsafe {
        let c = SSL_CTX_new(TLS_client_method());
        assert!(!c.is_null(), "no TLS from OpenSSL");
        SSL_CTX_ctrl(c, 123, 0x0303, null()); // TLS 1.2 at least
        SSL_CTX_ctrl(c, 33, 1 | 2, null()); // partial writes, from a moving buffer
        SSL_CTX_set_default_verify_paths(c);
        let pq = SSL_CTX_ctrl(c, 92, 0, c"X25519MLKEM768:X25519:P-256:P-384".as_ptr().cast()) == 1;
        ERR_clear_error();
        if !pq { log!("tls: this OpenSSL is older than 3.5, so connections use X25519 without the quantum-safe half (messages are end-to-end encrypted with it either way)"); }
        Ctx { ctx: c, pq }
    })
}

/// Whether connections offer the quantum-safe key exchange.
pub fn pq_tls() -> bool { ctx().pq }

// ── Pins ─────────────────────────────────────────────────────────────────────

const CA: &str = "ca";

#[derive(Default)]
struct Pins { tofu: HashMap<String, usize>, expect: HashMap<String, String>, verdicts: HashMap<String, String> }
static PINS: Mutex<Option<Pins>> = Mutex::new(None);

fn pins<T>(f: impl FnOnce(&mut Pins) -> T) -> T { f(PINS.lock().unwrap().get_or_insert_with(Pins::default)) }
fn pins_path() -> std::path::PathBuf { util::config_dir().join("server_certs.json") }
fn read_pins() -> Json { std::fs::read_to_string(pins_path()).ok().and_then(|s| Json::parse(&s)).unwrap_or(Json::obj()) }
fn save_pin(hp: &str, v: &str) {
    let mut j = read_pins();
    j.set(hp, v);
    if let Err(e) = util::write_atomic(&pins_path(), j.pretty().as_bytes()) { log!("tls: couldn't save the certificate pin: {e}"); }
}

/// What's pinned for host:port (a fingerprint, or "ca").
pub fn pinned(hp: &str) -> Option<String> { read_pins().get(hp).opt_str().map(String::from) }

/// While this lives, connecting to `hp` may pin its certificate.
pub struct AllowPin(String);
pub fn allow_pinning(hp: &str) -> AllowPin { pins(|p| *p.tofu.entry(hp.into()).or_default() += 1); AllowPin(hp.into()) }
impl Drop for AllowPin { fn drop(&mut self) { pins(|p| if let Some(n) = p.tofu.get_mut(&self.0) { *n -= 1; if *n == 0 { p.tofu.remove(&self.0); } }) } }

/// The fingerprint an invite link says the server must have.
pub fn expect(domain: &str, fp: &str) { if !fp.trim().is_empty() { pins(|p| p.expect.insert(super::host_port(domain), fp.trim().into())); } }

/// What a join to `base` is bound to, from the certificate just checked.
pub fn join_binding(base: &str) -> Result<String, NetErr> {
    let a = Addr::parse(base).ok_or(NetErr::new(Kind::Network, "that isn't a server address"))?;
    if !a.tls { return Ok(String::new()); }
    match pins(|p| p.verdicts.get(&super::host_port(base)).cloned()).as_deref() {
        None => Err(NetErr::new(Kind::CertBad, "the server's certificate wasn't checked")),
        Some(CA) => Ok(format!("host:{}", a.host)),
        Some(fp) => Ok(format!("cert:{fp}")),
    }
}

fn check_cert(hp: &str, der: &[u8], ca_ok: bool) -> Result<(), NetErr> {
    let fp = util::b64url(&sha256(der));
    let known = pinned(hp);
    pins(|p| {
        let asked = p.tofu.contains_key(hp);
        if ca_ok {
            if (known.is_some() || asked) && known.as_deref() != Some(CA) { save_pin(hp, CA); }
            p.verdicts.insert(hp.into(), CA.into());
            return Ok(());
        }
        match known {
            Some(k) if k == fp => {}
            Some(k) if k == CA => return Err(NetErr::new(Kind::CertBad, format!("{hp} used to have a certificate a certificate authority vouched for, and now has a self-made one ({fp}). Someone may be intercepting the connection — not connecting"))),
            Some(k) => return Err(NetErr::new(Kind::CertBad, format!("{hp}'s certificate has changed (it was {k}, now {fp}). If the server's owner made a new one, remove the saved certificate and connect again; otherwise someone may be intercepting the connection — not connecting"))),
            None => {
                match p.expect.get(hp) {
                    Some(w) if *w != fp => return Err(NetErr::new(Kind::CertBad, format!("{hp}'s certificate ({fp}) isn't the one in the invite link ({w}). Someone may be intercepting the connection — not connecting"))),
                    None if !asked => return Err(NetErr::new(Kind::CertUnknown, format!("{hp} uses a certificate this app hasn't seen before (fingerprint {fp}) — connect to it from the server list"))),
                    _ => {}
                }
                p.expect.remove(hp);
                save_pin(hp, &fp);
                log!("tls: pinned {hp}'s certificate {fp}");
            }
        }
        p.verdicts.insert(hp.into(), fp);
        Ok(())
    })
}

// ── Connections ──────────────────────────────────────────────────────────────

struct Ssl(P);
unsafe impl Send for Ssl {}
impl Drop for Ssl { fn drop(&mut self) { unsafe { SSL_shutdown(self.0); SSL_free(self.0); ERR_clear_error(); } } }

/// One connection, encrypted or (only where that's allowed) not.
pub struct Conn { ssl: Option<Ssl>, sock: TcpStream }

impl Conn {
    pub fn open(a: &Addr) -> Result<Conn, NetErr> {
        let net = |m: String| NetErr::new(Kind::Network, m);
        let addrs = (a.host.as_str(), a.port).to_socket_addrs().map_err(|e| net(format!("couldn't find {}: {e}", a.host)))?;
        let mut last = format!("couldn't find {}", a.host);
        let mut sock = None;
        for s in addrs {
            match TcpStream::connect_timeout(&s, Duration::from_secs(8)) {
                Ok(s) => { sock = Some(s); break; }
                Err(e) => last = format!("couldn't connect to {}: {e}", a.host_header()),
            }
        }
        let sock = sock.ok_or(net(last))?;
        let _ = (sock.set_nodelay(true), sock.set_read_timeout(Some(Duration::from_secs(20))), sock.set_write_timeout(Some(Duration::from_secs(20))));
        if !a.tls { return Ok(Conn { ssl: None, sock }); }
        let hp = if a.host.contains(':') { format!("[{}]:{}", a.host, a.port) } else { format!("{}:{}", a.host, a.port) };
        let name = CString::new(a.host.as_str()).map_err(|_| net("bad address".into()))?;
        unsafe {
            let s = Ssl(SSL_new(ctx().ctx));
            SSL_set_fd(s.0, sock.as_raw_fd());
            if a.host.parse::<std::net::IpAddr>().is_ok() {
                X509_VERIFY_PARAM_set1_ip_asc(SSL_get0_param(s.0), name.as_ptr());
            } else {
                SSL_ctrl(s.0, 55, 0, name.as_ptr().cast()); // SNI
                SSL_set1_host(s.0, name.as_ptr());
            }
            SSL_set_alpn_protos(s.0, b"\x08http/1.1".as_ptr(), 9);
            ERR_clear_error();
            if SSL_connect(s.0) != 1 {
                let r = ERR_reason_error_string(ERR_get_error());
                let why = if r.is_null() { "the connection closed during the TLS handshake".into() } else { CStr::from_ptr(r).to_string_lossy().to_string() };
                ERR_clear_error();
                if ["wrong version number", "http request", "packet length too long", "record layer failure"].iter().any(|x| why.contains(x)) {
                    return Err(NetErr::new(Kind::PlainServer, "this server doesn't take encrypted connections yet: ask its owner to update it, or put http:// in front of the address to connect without encryption"));
                }
                return Err(net(format!("{hp}: {why}")));
            }
            // Nothing is sent or read before this says yes.
            let x = SSL_get1_peer_certificate(s.0);
            if x.is_null() { return Err(NetErr::new(Kind::CertBad, "the server sent no certificate")); }
            let mut der = vec![0u8; i2d_X509(x, null_mut()).max(0) as usize];
            let mut p = der.as_mut_ptr();
            i2d_X509(x, &mut p);
            X509_free(x);
            check_cert(&hp, &der, SSL_get_verify_result(s.0) == 0)?;
            Ok(Conn { ssl: Some(s), sock })
        }
    }
    pub fn fd(&self) -> RawFd { self.sock.as_raw_fd() }
    /// How long to wait for the other side, reading and writing.
    pub fn patience(&self, read: Duration, write: Duration) { let _ = (self.sock.set_read_timeout(Some(read)), self.sock.set_write_timeout(Some(write))); }
    pub fn nonblocking(&self) -> io::Result<()> { self.sock.set_nonblocking(true) }

    fn check(&self, r: c_int) -> io::Result<usize> {
        if r > 0 { return Ok(r as usize); }
        let os = io::Error::last_os_error();
        let e = unsafe { SSL_get_error(self.ssl.as_ref().unwrap().0, r) };
        unsafe { ERR_clear_error() };
        match e {
            2 | 3 => Err(io::ErrorKind::WouldBlock.into()),
            6 => Ok(0), // closed properly
            5 if r < 0 && os.raw_os_error().unwrap_or(0) != 0 => Err(os),
            _ => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }
}

impl Read for Conn {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match &self.ssl {
            None => self.sock.read(b),
            Some(s) => { let r = unsafe { ERR_clear_error(); SSL_read(s.0, b.as_mut_ptr(), b.len().min(1 << 30) as c_int) }; self.check(r) }
        }
    }
}
impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.is_empty() { return Ok(0); }
        match &self.ssl {
            None => self.sock.write(b),
            Some(s) => { let r = unsafe { ERR_clear_error(); SSL_write(s.0, b.as_ptr(), b.len().min(1 << 30) as c_int) }; self.check(r) }
        }
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
