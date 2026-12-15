//! Connections, and which certificates they accept — the same rules and the
//! same file (server_certs.json) as the Go client's servertls.go:
//!
//!   - a certificate a CA vouches for is fine;
//!   - a home-made one is pinned the first time you connect on purpose (or
//!     must match the invite link's fingerprint), and any other one after
//!     that is refused;
//!   - a host once reached over HTTPS is never talked to in plain HTTP again.
//!
//! The TLS itself is rustls, which offers X25519MLKEM768 (quantum-safe) first
//! on every system, and X25519 to servers that don't have it.

use super::{Addr, Kind, NetErr};
use crate::{crypto::sha256, json::Json, log, util};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::{aws_lc_rs, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, SignatureScheme, StreamOwned};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

fn provider() -> &'static Arc<CryptoProvider> { static P: OnceLock<Arc<CryptoProvider>> = OnceLock::new(); P.get_or_init(|| Arc::new(aws_lc_rs::default_provider())) }

/// Checks certificates against the authorities this computer trusts.
fn authorities() -> Option<&'static Arc<WebPkiServerVerifier>> {
    static A: OnceLock<Option<Arc<WebPkiServerVerifier>>> = OnceLock::new();
    A.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        let got = rustls_native_certs::load_native_certs();
        roots.add_parsable_certificates(got.certs);
        if roots.is_empty() { log!("tls: this computer has no certificate authorities set up"); return None; }
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider().clone()).build().ok()
    }).as_ref()
}

/// This app's rules for one connection; why it was refused is left in `why`.
#[derive(Debug)]
struct Check { hp: String, why: Arc<Mutex<Option<NetErr>>> }
impl ServerCertVerifier for Check {
    fn verify_server_cert(&self, cert: &CertificateDer, chain: &[CertificateDer], name: &ServerName, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let ca = authorities().is_some_and(|a| a.verify_server_cert(cert, chain, name, ocsp, now).is_ok());
        check_cert(&self.hp, cert, ca).map(|_| ServerCertVerified::assertion()).map_err(|e| { *self.why.lock().unwrap() = Some(e); rustls::Error::General("refused".into()) })
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> { verify_tls12_signature(m, c, d, &provider().signature_verification_algorithms) }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> { verify_tls13_signature(m, c, d, &provider().signature_verification_algorithms) }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { provider().signature_verification_algorithms.supported_schemes() }
}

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

/// What protects a connection, for showing.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Security { pub tls: &'static str, /** The key exchange is a quantum-safe one. */ pub quantum: bool, /** Who vouches for the certificate; "" if it's the server's own, pinned. */ pub issuer: String, pub expires: i64 }

/// Who issued a certificate, whether that's itself, and when it runs out: the
/// few fields of it (DER) that are shown. It's already been checked by then.
fn about_cert(der: &[u8]) -> Option<(String, bool, i64)> {
    /// One element: (its tag, what's in it, what follows).
    fn el(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
        let (&tag, &n) = (b.first()?, b.get(1)?);
        let (len, at) = if n < 128 { (n as usize, 2) } else { let k = (n & 127) as usize; if k == 0 || k > 4 { return None; } (b.get(2..2 + k)?.iter().fold(0usize, |a, x| a << 8 | *x as usize), 2 + k) };
        Some((tag, b.get(at..at.checked_add(len)?)?, &b[at + len..]))
    }
    let (_, cert, _) = el(der)?;
    let (_, mut t, _) = el(cert)?;
    if t.first() == Some(&0xa0) { t = el(t)?.2; } // the version
    for _ in 0..2 { t = el(t)?.2; } // serial, algorithm
    let (_, issuer, t) = el(t)?;
    let (_, valid, t) = el(t)?;
    let (_, subject, _) = el(t)?;
    let (mut org, mut name, mut rest) = (String::new(), String::new(), issuer);
    while let Some((_, set, more)) = el(rest) {
        rest = more;
        let Some((_, pair, _)) = el(set) else { continue };
        if let Some((6, oid, v)) = el(pair).filter(|p| p.0 == 6) { if let Some((_, v, _)) = el(v) {
            let v = String::from_utf8_lossy(v).chars().filter(|c| !c.is_control()).take(80).collect();
            match oid { [0x55, 4, 10] => org = v, [0x55, 4, 3] => name = v, _ => {} }
        } }
    }
    let (tag, end, _) = el(el(valid)?.2)?;
    let d = std::str::from_utf8(end).ok().filter(|d| d.is_ascii() && d.len() >= if tag == 23 { 12 } else { 14 })?;
    let d = if tag == 23 { format!("{}{d}", if &d[..2] < "50" { "20" } else { "19" }) } else { d.to_string() };
    let at = util::parse_time(&format!("{}-{}-{}T{}:{}:{}Z", &d[..4], &d[4..6], &d[6..8], &d[8..10], &d[10..12], d.get(12..14).unwrap_or("00")))?;
    Some((if org.is_empty() { name } else { org }, issuer == subject, at))
}
#[cfg(test)]
#[test]
fn reading_certificates() {
    // A CA's own certificate, and a home-made one, made for this.
    let got = about_cert(include_bytes!("../../assets/test-cert.der")).unwrap();
    assert_eq!(got, ("Some Authority".into(), false, 1893456000)); // 2030-01-01
    assert!(about_cert(&include_bytes!("../../assets/test-cert.der")[..40]).is_none());
}

/// One connection, encrypted or (only where that's allowed) not.
pub enum Conn { Plain(TcpStream), Tls(Box<StreamOwned<ClientConnection, TcpStream>>) }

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
        let mut sock = sock.ok_or(net(last))?;
        let _ = (sock.set_nodelay(true), sock.set_read_timeout(Some(Duration::from_secs(20))), sock.set_write_timeout(Some(Duration::from_secs(20))));
        if !a.tls { return Ok(Conn::Plain(sock)); }
        let hp = if a.host.contains(':') { format!("[{}]:{}", a.host, a.port) } else { format!("{}:{}", a.host, a.port) };
        let name = ServerName::try_from(a.host.clone()).map_err(|_| net("bad address".into()))?;
        let why = Arc::new(Mutex::new(None));
        let mut cfg = ClientConfig::builder_with_provider(provider().clone()).with_safe_default_protocol_versions().map_err(|e| net(e.to_string()))?
            .dangerous().with_custom_certificate_verifier(Arc::new(Check { hp: hp.clone(), why: why.clone() })).with_no_client_auth();
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        cfg.resumption = rustls::client::Resumption::disabled(); // so the certificate's looked at every time
        let mut c = ClientConnection::new(Arc::new(cfg), name).map_err(|e| net(format!("{hp}: {e}")))?;
        // Nothing is sent or read before the certificate's been said yes to.
        while c.is_handshaking() {
            if let Err(e) = c.complete_io(&mut sock) {
                if let Some(e) = why.lock().unwrap().take() { return Err(e); }
                if matches!(e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()), Some(rustls::Error::InvalidMessage(_))) {
                    return Err(NetErr::new(Kind::PlainServer, "this server doesn't take encrypted connections yet: ask its owner to update it, or put http:// in front of the address to connect without encryption"));
                }
                return Err(net(if e.kind() == io::ErrorKind::UnexpectedEof { format!("{hp}: the connection closed during the TLS handshake") } else { format!("{hp}: {e}") }));
            }
        }
        Ok(Conn::Tls(Box::new(StreamOwned::new(c, sock))))
    }
    pub fn sock(&self) -> &TcpStream { match self { Conn::Plain(s) => s, Conn::Tls(s) => &s.sock } }
    /// How long to wait for the other side, reading and writing.
    pub fn patience(&self, read: Duration, write: Duration) { let _ = (self.sock().set_read_timeout(Some(read)), self.sock().set_write_timeout(Some(write))); }
    pub fn nonblocking(&self) -> io::Result<()> { self.sock().set_nonblocking(true) }
    /// Whether something taken by `write` is still to go out.
    pub fn unsent(&self) -> bool { matches!(self, Conn::Tls(s) if s.conn.wants_write()) }
    pub fn security(&self) -> Security {
        let Conn::Tls(s) = self else { return Security::default() };
        let c = &s.conn;
        let (issuer, own, expires) = c.peer_certificates().and_then(|c| about_cert(c.first()?)).unwrap_or_default();
        Security { tls: if c.protocol_version() == Some(rustls::ProtocolVersion::TLSv1_2) { "TLS 1.2" } else { "TLS 1.3" }, quantum: self.exchange().contains("MLKEM"), issuer: if own { String::new() } else { issuer }, expires }
    }
    /// The key exchange used, for showing.
    pub fn exchange(&self) -> String { match self { Conn::Tls(s) => s.conn.negotiated_key_exchange_group().map(|g| format!("{:?}", g.name())).unwrap_or_default(), _ => String::new() } }
}
impl Drop for Conn { fn drop(&mut self) { if let Conn::Tls(s) = self { s.conn.send_close_notify(); let _ = s.conn.write_tls(&mut s.sock); } } }

impl Read for Conn { fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { match self { Conn::Plain(s) => s.read(b), Conn::Tls(s) => s.read(b) } } }
impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.is_empty() { return Ok(0); }
        match self { Conn::Plain(s) => s.write(b), Conn::Tls(s) => s.write(b) }
    }
    fn flush(&mut self) -> io::Result<()> {
        let Conn::Tls(s) = self else { return Ok(()) };
        while s.conn.wants_write() { if s.conn.write_tls(&mut s.sock)? == 0 { return Err(io::ErrorKind::WriteZero.into()); } }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn quantum_safe_first() { assert_eq!(provider().kx_groups[0].name(), rustls::NamedGroup::X25519MLKEM768); }
