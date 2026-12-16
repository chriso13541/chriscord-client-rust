//! The connection a call's sound goes over: WebRTC (str0m) to the server,
//! which passes what each person sends on to the others.
//!
//! str0m does no networking of its own. Here that's one UDP socket for IPv4
//! and one for IPv6, each with a thread reading it, and a thread for its
//! timers. What comes of it goes to `on`, never with the lock held.

use crate::log;
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use super::frames::{cut, Order, Packet};
use str0m::format::Codec;
use str0m::rtp::{rtcp::{Nack, Rtcp}, RawPacket, RtpWrite};
use str0m::media::{Direction, MediaKind, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};

pub enum Ev { Up, /** It broke, or never got through: make another. */ Down, /** A way to reach us, found since the offer. */ Candidate { candidate: String, mid: String }, /** Part of someone's camera or (true) screen. */ Picture(String, bool, Packet), /** Their shared screen's sound: its number, and when it's from (48 kHz). */ Screen(String, u64, u64, Arc<[u8]>), /** Someone's packet, and its number. */ Sound(String, u64, Arc<[u8]>), /** A viewer needs a whole picture of your screen (3: of its smaller version) to start from. */ Whole(usize) }
type On = Box<dyn Fn(Ev) + Send + Sync>;

struct In {
    rtc: Rtc, mic: Mid, /** Your camera, your screen, its sound, and a smaller version of it. */ share: [Mid; 4], pending: Option<SdpPendingOffer>, names: HashMap<Mid, (Line, String)>,
    local: Vec<SocketAddr>, held: Vec<Candidate>, routes: HashMap<IpAddr, Option<IpAddr>>,
    next: Instant, since: Instant, up: bool, down: Option<Instant>, over: bool,
    /** The next number for each line's packets. */ seq: HashMap<Mid, u64>, sound: HashMap<Mid, Order<(u64, Arc<[u8]>)>>,
    /** The last packets of your own pictures, to send again when the server's missed one. */ sent: HashMap<Mid, VecDeque<Sent>>,
}
#[derive(Clone)]
struct Sent { pt: Pt, seq: u64, at: u32, when: Instant, last: bool, data: Arc<[u8]> }
pub struct Net { io: Mutex<In>, socks: Vec<UdpSocket>, server: Vec<IpAddr>, on: On }

/// Which of this computer's addresses it'd use to reach another.
fn route(to: IpAddr) -> Option<IpAddr> {
    let s = UdpSocket::bind(if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
    s.connect((to, 9)).ok()?; // (sends nothing)
    s.local_addr().ok().map(|a| a.ip()).filter(|a| !a.is_unspecified())
}
fn private(a: &IpAddr) -> bool { matches!(a, IpAddr::V4(a) if a.is_private() || a.is_loopback() || a.is_link_local() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64)) }

/// What a line carries.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Line { Voice, Camera, Screen, /** A shared screen's sound. */ Sound }
/// What comes in on which line, and whose it is: the server names each one
/// "audio-<user>", "video-<user>" and so on.
fn names(sdp: &str) -> Vec<(String, Line, String)> {
    sdp.split("\nm=").skip(1).filter_map(|m| {
        let l = || m.lines().map(str::trim);
        if l().any(|l| l == "a=inactive" || l == "a=recvonly") { return None; }
        let who = l().filter_map(|l| l.strip_prefix("a=msid:").or(l.split_once(" msid:").map(|p| p.1))).find_map(|v| { let t = v.split_once(' ')?.1.trim(); [("audio-", Line::Voice), ("video-", Line::Camera), ("screen-", Line::Screen), ("screenaudio-", Line::Sound)].iter().find_map(|(p, k)| Some((*k, t.strip_prefix(p)?))) })?;
        Some((l().find_map(|l| l.strip_prefix("a=mid:"))?.to_string(), who.0, who.1.to_string()))
    }).collect()
}

impl Net {
    /// A new connection, and the offer to send for it. `server`: where the
    /// server is known to be; `others`: how many are in the call.
    pub fn new(server: Vec<IpAddr>, others: usize, on: On) -> Result<(Arc<Net>, String), String> {
        let mut rtc = RtcConfig::new().set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags())).clear_codecs().enable_opus(true, false).enable_h264(true).enable_vp8(true)
            // Packets as they are: they're put together in frames.rs, which
            // waits longer for lost ones than str0m would.
            .set_rtp_mode(true)
            // The only way to be told which packets the server's missed.
            .enable_raw_packets(true).build(Instant::now());
        let mut socks = vec![UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("no network: {e}"))?];
        socks.extend(UdpSocket::bind("[::]:0").ok());
        // (Anywhere on the internet will do to ask which address that'd be from.)
        let mut ips: Vec<IpAddr> = server.iter().copied().chain(["1.1.1.1".parse().unwrap(), "2606:4700:4700::1111".parse().unwrap()]).filter_map(route).collect();
        ips.sort(); ips.dedup();
        let mut local = vec![];
        for ip in ips { local.extend(add(&mut rtc, &socks, ip).map(|c| c.addr())); }
        let mut api = rtc.sdp_api();
        let mic = api.add_media(MediaKind::Audio, Direction::SendOnly, Some("chriscord-mic".into()), Some("audio".into()), None);
        for _ in 0..others.max(1) { api.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None); }
        // After those, as the server goes by their order. It tells these apart by their names.
        let share = [(MediaKind::Video, "chriscord-video", "video"), (MediaKind::Video, "chriscord-screen", "screen"), (MediaKind::Audio, "chriscord-screen", "screenaudio"), (MediaKind::Video, "chriscord-screenlow", "screenlow")].map(|(k, s, t)| api.add_media(k, Direction::SendOnly, Some(s.into()), Some(t.into()), None));
        let (offer, pending) = api.apply().ok_or("nothing to offer")?;
        let t = Instant::now();
        let n = Arc::new(Net { io: Mutex::new(In { rtc, mic, share, pending: Some(pending), names: HashMap::new(), local, held: vec![], routes: HashMap::new(), next: t, since: t, up: false, down: None, over: false, seq: HashMap::new(), sound: HashMap::new(), sent: HashMap::new() }), socks, server, on });
        for i in 0..n.socks.len() {
            let (w, s) = (Arc::downgrade(&n), n.socks[i].try_clone().map_err(|e| e.to_string())?);
            let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
            std::thread::Builder::new().name("call-in".into()).spawn(move || listen(w, s)).map_err(|e| e.to_string())?;
        }
        let w = Arc::downgrade(&n);
        std::thread::Builder::new().name("call-time".into()).spawn(move || timers(w)).map_err(|e| e.to_string())?;
        Ok((n, offer.to_sdp_string()))
    }
    /// Does something with the connection, then sends and tells what came of it.
    fn with<T>(&self, f: impl FnOnce(&mut In) -> T) -> T {
        let mut io = self.io.lock().unwrap();
        let r = f(&mut io);
        let evs = self.drain(&mut io);
        drop(io);
        for e in evs { (self.on)(e); }
        r
    }
    fn drain(&self, io: &mut In) -> Vec<Ev> {
        let mut out = vec![];
        if io.over { return out; }
        loop {
            match io.rtc.poll_output() {
                Ok(Output::Timeout(t)) => { io.next = t; break; }
                Ok(Output::Transmit(t)) => {
                    let Some(s) = self.socks.iter().find(|s| s.local_addr().is_ok_and(|a| a.is_ipv4() == t.destination.is_ipv4())) else { continue };
                    // One the system would send from another address: there's a better pair for that.
                    if *io.routes.entry(t.destination.ip()).or_insert_with_key(|d| route(*d)) == Some(t.source.ip()) { let _ = s.send_to(&t.contents, t.destination); }
                }
                Ok(Output::Event(e)) => match e {
                    Event::Connected => { io.up = true; io.down = None; out.push(Ev::Up); }
                    Event::IceConnectionStateChange(s) => { io.down = (s == IceConnectionState::Disconnected).then(Instant::now); }
                    Event::RtpPacket(p) => {
                        // (Not by the line it names: that's the one it was sent on, to the server.)
                        let Some(mid) = io.rtc.direct_api().stream_rx(&p.header.ssrc).map(|s| s.mid()) else { continue };
                        let Some((line, who)) = io.names.get(&mid).map(|n| (n.0, n.1.clone())) else { continue };
                        // (str0m only asks again for lost ones if they'd come on a line of their own; the server sends them on the same.)
                        if matches!(line, Line::Camera | Line::Screen) { if let Some(s) = io.rtc.direct_api().stream_rx(&p.header.ssrc) { s.suppress_nack(false); } }
                        let (seq, at) = (*p.seq_no, p.time.numer() as u64);
                        match line {
                            Line::Voice | Line::Sound => for (seq, (at, data)) in io.sound.entry(mid).or_insert_with(Order::new).push(seq, (at, p.payload)) { out.push(if line == Line::Voice { Ev::Sound(who.clone(), seq, data) } else { Ev::Screen(who.clone(), seq, at, data) }); },
                            _ => {
                                let vp8 = io.rtc.codec_config().params().iter().any(|c| c.pt() == p.header.payload_type && c.spec().codec == Codec::Vp8);
                                out.push(Ev::Picture(who, line == Line::Screen, Packet { seq, at, last: p.header.marker, vp8, data: p.payload }));
                            }
                        }
                    }
                    Event::RawPacket(r) => match *r {
                        RawPacket::RtcpRx(Rtcp::Nack(n)) => again(io, n),
                        RawPacket::RtcpRx(Rtcp::Pli(p)) => { let m = io.rtc.direct_api().stream_tx(&p.ssrc).map(|s| s.mid()); if let Some(i) = m.and_then(|m| io.share.iter().position(|s| *s == m)).filter(|i| *i % 2 == 1) { out.push(Ev::Whole(i)); } }
                        _ => {}
                    },
                    _ => {}
                },
                Err(e) => { log!("call: the connection failed: {e}"); io.over = true; out.push(Ev::Down); break; }
            }
        }
        // Nothing for four seconds, or fifteen without getting through.
        if !io.over && (io.down.is_some_and(|t| t.elapsed() > Duration::from_secs(4)) || (!io.up && io.since.elapsed() > Duration::from_secs(15)) || !io.rtc.is_alive()) { io.over = true; out.push(Ev::Down); }
        out
    }
    pub fn answer(&self, sdp: &str) -> Result<(), String> {
        self.with(|io| {
            let Some(p) = io.pending.take() else { return Err("an answer nobody asked for".into()) };
            let a = SdpAnswer::from_sdp_string(sdp).map_err(|e| e.to_string())?;
            io.rtc.sdp_api().accept_answer(p, a).map_err(|e| e.to_string())?;
            for (m, k, u) in names(sdp) { io.names.insert(m.as_str().into(), (k, u)); }
            for c in std::mem::take(&mut io.held) { io.rtc.add_remote_candidate(c); }
            io.since = Instant::now();
            Ok(())
        })
    }
    /// The server's own offer (someone came or went); gives the answer.
    pub fn offer(&self, sdp: &str) -> Result<String, String> {
        self.with(|io| {
            if io.pending.is_some() { return Err("an offer before the answer".into()); }
            let a = io.rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(sdp).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            io.names.clear();
            for (m, k, u) in names(sdp) { io.names.insert(m.as_str().into(), (k, u)); }
            Ok(a.to_sdp_string())
        })
    }
    /// Somewhere the server says it can be reached.
    pub fn candidate(&self, s: &str) {
        let Ok(c) = Candidate::from_sdp_string(s.trim()) else { return };
        let mut all = vec![c.clone()];
        // A server behind a router says where it is at home. From outside, the
        // same port where its name points is worth a try as well.
        if c.proto() == Protocol::Udp && c.kind() == str0m::CandidateKind::Host && private(&c.addr().ip()) && c.addr().is_ipv4() {
            for ip in self.server.iter().filter(|ip| ip.is_ipv4() && !private(ip)) {
                let f: Vec<&str> = s.trim().split_whitespace().collect();
                if f.len() < 8 { break; }
                let (id, ip, pri) = (format!("{}d", f[0]), ip.to_string(), f[3].parse::<u32>().unwrap_or(2).saturating_sub(2).to_string());
                let g: Vec<&str> = f.iter().enumerate().map(|(i, v)| match i { 0 => &id, 3 => &pri, 4 => &ip, _ => *v }).collect();
                all.extend(Candidate::from_sdp_string(&g.join(" ")));
            }
        }
        self.with(|io| for c in all {
            // It may be reached from an address we haven't said is ours.
            if let Some(a) = route(c.addr().ip()).filter(|a| !io.local.iter().any(|l| l.ip() == *a)) {
                if let Some(l) = add(&mut io.rtc, &self.socks, a) {
                    io.local.push(l.addr());
                    (self.on)(Ev::Candidate { candidate: l.to_sdp_string(), mid: io.mic.to_string() });
                }
            }
            if io.pending.is_some() { io.held.push(c); } else { io.rtc.add_remote_candidate(c); }
        });
    }
    /// Sends 20 ms of sound, sealed. `at`: how many frames since the start.
    pub fn send(&self, at: u64, data: Vec<u8>) { self.with(|io| { let m = io.mic; write(io, m, Codec::Opus, at * super::codec::FRAME as u64, vec![data]); }) }
    /// Sends a whole sealed frame of your camera (0), your screen (1), its
    /// sound (2) or its smaller version (3), from `ms` on the share's clock.
    pub fn send_share(&self, what: usize, ms: f64, data: Vec<u8>) {
        self.with(|io| {
            let m = io.share[what];
            if what == 2 { write(io, m, Codec::Opus, (ms * 48.0).round() as u64, vec![data]); } else { write(io, m, Codec::H264, (ms * 90.0).round() as u64, cut(&data)); }
        })
    }
    pub fn close(&self) {
        let mut io = self.io.lock().unwrap();
        if !io.over { let _ = io.rtc.close(); self.drain(&mut io); io.over = true; }
    }
}
/// Sends a frame as these packets, stamped `at`.
fn write(io: &mut In, mid: Mid, codec: Codec, at: u64, parts: Vec<Vec<u8>>) {
    if !io.up || io.over { return; }
    // (H.264 the way every side takes it: constrained baseline, in pieces.)
    let ok = |p: &str0m::format::PayloadParams| p.spec().codec == codec && (codec != Codec::H264 || p.spec().format.packetization_mode == Some(1) && p.spec().format.profile_level_id == Some(0x42e01f));
    let Some(pt) = io.rtc.media(mid).map(|m| m.remote_pts().to_vec()).and_then(|r| io.rtc.codec_config().params().iter().filter(|p| ok(p)).map(|p| p.pt()).find(|p| r.contains(p))) else { return };
    let next = io.seq.entry(mid).or_insert_with(|| u16::from_be_bytes(crate::crypto::random_n()) as u64 / 2);
    let (n, now) = (parts.len(), Instant::now());
    let mut api = io.rtc.direct_api();
    let Some(tx) = api.stream_tx_by_mid(mid, None) else { return };
    let sent = io.sent.entry(mid).or_default();
    for (i, p) in parts.into_iter().enumerate() {
        *next += 1;
        let p = Sent { pt, seq: *next, at: at as u32, when: now, last: codec == Codec::H264 && i + 1 == n, data: p.into() };
        tx.write_rtp(p.write());
        if codec == Codec::H264 { sent.push_back(p); }
    }
    while sent.len() > 4096 || sent.front().is_some_and(|p| now - p.when > Duration::from_secs(1)) { sent.pop_front(); }
}
impl Sent { fn write(&self) -> RtpWrite { RtpWrite::new(self.pt, self.seq.into(), self.at, self.when, self.data.clone()).marker(self.last) } }
/// Sends the packets the server's missed again, just as they were. (str0m
/// would only do that on a line of their own, which the server hasn't got.)
fn again(io: &mut In, n: Nack) {
    let mut api = io.rtc.direct_api();
    let Some(tx) = api.stream_tx(&n.ssrc) else { return };
    let Some(sent) = io.sent.get(&tx.mid()) else { return };
    let Some(first) = sent.front().map(|p| p.seq) else { return };
    for e in n.reports.iter() {
        for k in (0..=16).filter(|k| *k == 0 || e.blp >> (k - 1) & 1 == 1) {
            let back = e.pid.wrapping_add(k).wrapping_sub(first as u16);
            if let Some(p) = sent.get(back as usize) { tx.write_rtp(p.write()); }
        }
    }
}
fn add(rtc: &mut Rtc, socks: &[UdpSocket], ip: IpAddr) -> Option<Candidate> {
    let port = socks.iter().filter_map(|s| s.local_addr().ok()).find(|a| a.is_ipv4() == ip.is_ipv4())?.port();
    rtc.add_local_candidate(Candidate::host((ip, port).into(), "udp").ok()?).cloned()
}

fn listen(w: Weak<Net>, s: UdpSocket) {
    let Ok(port) = s.local_addr().map(|a| a.port()) else { return };
    let mut b = vec![0u8; 2000];
    loop {
        let got = s.recv_from(&mut b);
        let Some(n) = w.upgrade() else { return };
        let Ok((len, from)) = got else { if n.io.lock().unwrap().over { return; } continue };
        n.with(|io| {
            let Some(to) = *io.routes.entry(from.ip()).or_insert_with_key(|d| route(*d)) else { return };
            let Ok(contents) = b[..len].try_into() else { return }; // (not for us)
            let i = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source: from, destination: (to, port).into(), contents });
            if io.rtc.accepts(&i) { if let Err(e) = io.rtc.handle_input(i) { log!("call: {e}"); } }
        });
    }
}
fn timers(w: Weak<Net>) {
    loop {
        let Some(n) = w.upgrade() else { return };
        let next = n.with(|io| { if !io.over { let _ = io.rtc.handle_input(Input::Timeout(Instant::now())); } io.next });
        if n.io.lock().unwrap().over { return; }
        drop(n);
        // (It can want waking sooner after something's come in.)
        std::thread::sleep(next.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(20)));
    }
}

#[cfg(test)]
#[test]
fn whose_line() {
    let sdp = "v=0\r\nm=audio 9 X 111\r\na=mid:0\r\na=recvonly\r\nm=audio 9 X 111\r\na=mid:1\r\na=sendonly\r\na=msid:chriscord-bob audio-bob\r\nm=audio 9 X 111\r\na=mid:2\r\na=inactive\r\na=msid:chriscord-cat audio-cat\r\nm=audio 9 X 111\r\na=mid:3\r\na=sendrecv\r\na=ssrc:5 msid:chriscord-dan audio-dan\r\nm=audio 9 X 111\r\na=mid:4\r\na=sendonly\r\na=msid:chriscord-dan screenaudio-dan\r\n";
    assert_eq!(names(sdp), [("1".into(), Line::Voice, "bob".into()), ("3".into(), Line::Voice, "dan".into()), ("4".into(), Line::Sound, "dan".into())]);
    let sdp = "v=0\r\nm=video 9 X 102\r\na=mid:4\r\na=msid:chriscord-ann screen-ann\r\nm=audio 9 X 111\r\na=mid:5\r\na=msid:chriscord-ann screenaudio-ann\r\nm=video 9 X 96\r\na=mid:6\r\na=msid:x video-bob\r\n";
    assert_eq!(names(sdp), [("4".into(), Line::Screen, "ann".into()), ("5".into(), Line::Sound, "ann".into()), ("6".into(), Line::Camera, "bob".into())]);
}
