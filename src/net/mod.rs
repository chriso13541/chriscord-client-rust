//! Talking to servers: TLS with Chriscord's certificate pinning (tls.rs),
//! plain request/response HTTP (http.rs) and the live WebSocket (ws.rs).

pub mod http;
pub mod tls;
pub mod ws;

/// What went wrong with a request, and whether it matters how.
#[derive(Debug, Clone)]
pub struct NetErr { pub kind: Kind, pub msg: String }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// The server answered, with this status.
    Status(u16),
    /// An https:// request reached a server that only speaks plain HTTP.
    PlainServer,
    /// A certificate this app hasn't seen (and wasn't asked to accept).
    CertUnknown,
    /// A changed or mismatched certificate: stop, don't look for a way round.
    CertBad,
    Network,
}

impl NetErr {
    pub fn new(kind: Kind, msg: impl Into<String>) -> NetErr { NetErr { kind, msg: msg.into() } }
    pub fn status(&self) -> u16 { if let Kind::Status(s) = self.kind { s } else { 0 } }
}
impl std::fmt::Display for NetErr { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&self.msg) } }
impl From<NetErr> for String { fn from(e: NetErr) -> String { e.msg } }

/// A server address taken apart.
#[derive(Clone, Debug, PartialEq)]
pub struct Addr { pub tls: bool, pub host: String, pub port: u16 }

impl Addr {
    pub fn parse(domain: &str) -> Option<Addr> {
        let base = normalise(domain);
        let (scheme, rest) = base.split_once("://")?;
        let tls = scheme.eq_ignore_ascii_case("https");
        let auth = rest.split(['/', '?', '#']).next()?;
        let (host, port) = if let Some(r) = auth.strip_prefix('[') {
            let (h, p) = r.split_once(']')?;
            (h, p.strip_prefix(':'))
        } else {
            match auth.rsplit_once(':') { Some((h, p)) => (h, Some(p)), None => (auth, None) }
        };
        if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '@') { return None; }
        let port = match port { Some(p) => p.parse().ok()?, None => if tls { 443 } else { 80 } };
        Some(Addr { tls, host: host.to_lowercase(), port })
    }
    pub fn host_header(&self) -> String {
        let h = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == if self.tls { 443 } else { 80 } { h } else { format!("{h}:{}", self.port) }
    }
}

/// The address with a scheme: https:// unless it says otherwise.
pub fn normalise(domain: &str) -> String {
    let d = domain.trim().trim_end_matches('/');
    let l = d.to_lowercase();
    if l.starts_with("http://") || l.starts_with("https://") { d.into() } else { format!("https://{d}") }
}

/// "host:port" as https would use it: the key of the pins files.
pub fn host_port(domain: &str) -> String {
    let d = domain.trim();
    let portless = |a: &Addr| !d.ends_with(&format!(":{}", a.port)) && !d.contains(&format!(":{}/", a.port));
    match Addr::parse(d) {
        Some(a) => {
            let port = if portless(&a) { 443 } else { a.port };
            if a.host.contains(':') { format!("[{}]:{port}", a.host) } else { format!("{}:{port}", a.host) }
        }
        None => d.to_lowercase(),
    }
}

#[cfg(test)]
#[test]
fn addresses() {
    assert_eq!(normalise(" chat.example:7070/ "), "https://chat.example:7070");
    for (a, b) in [("Chat.example:7070", "chat.example:7070"), ("http://h", "h:443"), ("http://h:80", "h:80"), ("https://h/", "h:443"), ("[::1]:7070", "[::1]:7070")] { assert_eq!(host_port(a), b); }
    assert!(Addr::parse("https://a b").is_none() && Addr::parse("").is_none() && Addr::parse("h:99999").is_none());
}
