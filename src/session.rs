//! The engine: one thread that signs in, keeps the connection, opens and
//! seals messages and shares channel keys. The window sends it `Cmd`s and
//! gets `Ev`s back; nothing here knows about drawing.
//!
//! Everything on that thread runs one thing at a time, so there are no locks.
//! Pictures and files are fetched on a second thread.

use crate::account::{self, Identity, Server, Summary};
use crate::crypto;
use crate::e2ee::{self, Key, PRESENCE};
use crate::files::{self, Job, Source};
use crate::json::Json;
use crate::net::{self, http::Http, tls, ws, Kind, NetErr};
use crate::pins::{self, Pins};
use crate::roster::{self, Entry, Op, Roster};
use crate::util::{self, b64, hex, now, parse_time, pct, unhex, unhex_n, Res};
use crate::{bots, cloud, jobj, log, prefs, video};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HISTORY_PAGE: usize = 50;

// ── What goes back and forth ─────────────────────────────────────────────────

pub enum Cmd {
    Unlock { slug: String, pass: String },
    Create { name: String, pass: String },
    LogOut,
    Connect { domain: String, key: String },
    Disconnect,
    RemoveServer(String),
    Open(String),
    Older { board: String, before: String },
    /// Files are descriptions from Ev::Uploaded. Answered with Sent or
    /// SendFailed, with the same tag.
    Send { tag: u64, board: String, text: String, reply: String, files: Vec<Json> },
    Upload { id: u64, name: String, src: Source, stop: Arc<AtomicBool> },
    Edit { id: String, board: String, text: String },
    Delete(String),
    React { id: String, emoji: String, on: bool },
    Typing(bool),
    Presence(String),
    Picture(String),
    EmojiPicture(String),
    File { id: String, meta: Att, save: bool },
    Ws(u64, ws::Event),
    /// A request to the server as you: answered with Ev::Answer, with the
    /// same `what` and `note`.
    Api { what: &'static str, note: String, method: &'static str, path: String, body: Option<Json> },
    /// Something for the server that has no answer.
    Say(Json),
    /// A picture the server has, by path: answered with Ev::Blob.
    Blob { what: &'static str, note: String, path: String },
    /// The game you're playing ("" for none).
    Game(String),
    /// The account's name, picture or profile changed in its folder.
    Renamed(String),
    /// Saves these files together as one .zip.
    Zip(Vec<Att>),
    EditServer { old: String, domain: String, key: String, name: String },
    /// Your own bots, and the online account: (what, its details).
    Bots(&'static str, Json),
    Online(&'static str, Json),
}

pub enum Ev {
    Accounts { list: Vec<Summary>, active: Option<String> },
    Unlocked(String),
    Failed(String),
    LoggedOut,
    Servers(Vec<Server>),
    Connecting(String),
    ConnectFailed(String),
    Connected { domain: String, name: String, me: String },
    Dropped,
    Left,
    Rooms(Vec<Room>),
    History { board: String, msgs: Vec<Msg> },
    Older { board: String, msgs: Vec<Msg> },
    Message(Msg),
    Edited { id: String, text: String, state: State },
    Deleted(String),
    Reaction { id: String, emoji: String, user: String, on: bool },
    Pinned(String, bool),
    People(People),
    Typing(String, bool),
    Voice(HashMap<String, Vec<String>>),
    Picture(String, Vec<u8>),
    File(String, Vec<u8>),
    EmojiPicture(String, Vec<u8>),
    Emoji(Vec<Emoji>),
    Progress(u64, u8),
    Uploaded(u64, Json),
    UploadFailed { id: u64, short: &'static str, why: String },
    Sent(u64),
    SendFailed { tag: u64, why: String },
    Toast(String),
    /// Something about the server's member list the person should know ("" = fine).
    Warning(String),
    Answer { what: &'static str, note: String, got: Res<Json> },
    Blob { what: &'static str, note: String, data: Vec<u8> },
    Game(String),
    /// A video being made playable: its file, how far.
    Converting(u64, u8),
    /// What /api/info says, on connecting: the theme, upload limit and so on.
    Info(Json),
    /// Someone's profile changed.
    Profile(String),
    Slug(String),
}

/// One of the server's own emoji.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Emoji { pub id: String, pub name: String, pub animated: bool, pub hidden: bool }

#[derive(Clone, Debug, Default)]
pub struct Room { pub id: String, pub name: String, pub voice: bool, pub boards: Vec<Board> }
#[derive(Clone, Debug, Default)]
pub struct Board { pub id: String, pub name: String, pub private: bool }

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum State { #[default] Plain, Ok, Locked, Broken, Forged }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Att { pub url: String, pub name: String, pub mime: String, pub size: i64, pub key: Option<Key>, pub spoiler: bool, pub missing: bool, pub w: i64, pub h: i64 }

#[derive(Clone, Debug, Default)]
pub struct Reply { pub id: String, pub user: String, pub text: String, pub files: i64, pub deleted: bool }

#[derive(Clone, Debug, Default)]
pub struct Msg {
    pub id: String, pub board: String, pub user: String, pub text: String, pub at: i64,
    pub atts: Vec<Att>, pub edited: bool, pub pinned: bool, pub reactions: Vec<(String, i64, Vec<String>)>,
    pub reply_to: String, pub reply: Option<Reply>, pub kind: String, pub state: State,
    /// "bot" or "plugin", by the signed member list.
    pub author_kind: String,
    pub unverified: bool, pub imported_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct Person { pub user: String, pub nick: String, /** The nickname set on this server, if any. */ pub server_nick: String, pub online: bool, pub idle: bool, pub mobile: bool, pub line: String, pub bot: bool }
#[derive(Clone, Debug, Default)]
pub struct People { pub list: Vec<Person>, pub owner: String }

// ── State ────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct BoardKeys {
    keys: HashMap<i64, Key>,
    /// Generations only classical crypto vouches for: read, never sent with.
    classical: HashSet<i64>,
    latest: i64,
    rotate: bool,
    members: Vec<Json>,
    at: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ListState { Loading, None, Active, Replaced }

/// The server's signed member list and what this app remembers of it
/// (roster_app.go).
struct List { state: ListState, problem: String, r: Option<Roster>, entries: Vec<Entry>, last: i64, pin: Json, forks: HashSet<String>, fetch_bad: bool }

#[derive(Default, Clone)]
struct Device { status: String, game: String, since: String, custom: String, emoji: String, custom_at: String, call: bool, mobile: bool }

struct Live {
    no: u64,
    domain: String,
    me: String,
    http: Http,
    ws: Option<ws::Ws>,
    fetch: Sender<Fetch>,
    upload: Sender<Job>,
    sealed_presence: bool,
    boards: HashMap<String, BoardKeys>,
    /// Channels with messages that didn't open → how many keys it had then.
    locked: HashMap<String, usize>,
    tried: HashMap<String, Instant>,
    cur: String,
    known: HashMap<String, (String, String)>, // message → (board, author)
    files: HashMap<String, Vec<Json>>,        // message → its encrypted files, for edits
    published: bool,
    list: List,
    suspects: Vec<(String, String)>, // (who, head their message carried that isn't known here)
    users: Json,
    devices: HashMap<String, HashMap<String, (String, Option<Device>)>>, // user → device → (blob, opened)
    first_seen: HashMap<String, Instant>,
    share_at: Option<Instant>,
    list_at: Option<Instant>,
    people_at: Option<Instant>,
    presence_at: Instant,
    tick_at: Instant,
    retry: u32,
    back_at: Option<Instant>,
}

pub struct Core {
    rx: Receiver<Cmd>,
    tx: Sender<Cmd>,
    ui: Box<dyn Fn(Ev) + Send>,
    id: Option<Identity>,
    pins: Pins,
    live: Option<Live>,
    presence: String,
    /// What you're playing, and since when.
    game: (String, String),
    next_no: u64,
}

pub fn start(ui: Box<dyn Fn(Ev) + Send>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let mut core = Core { rx, tx: tx.clone(), ui, id: None, pins: Pins::load(), live: None, presence: "online".into(), game: Default::default(), next_no: 0 };
    std::thread::Builder::new().name("core".into()).spawn(move || core.run()).expect("no thread");
    tx
}

const LOCKED: &str = "🔒 Encrypted message — waiting for someone in this channel to share its key with you";
const BROKEN: &str = "🔒 This message couldn’t be decrypted";
const NO_KEY: &str = "couldn't encrypt the message: ";

impl Core {
    fn ui(&self, e: Ev) { (self.ui)(e) }
    fn accounts(&self) { self.ui(Ev::Accounts { list: account::list(), active: account::active() }) }

    fn run(&mut self) {
        self.accounts();
        loop {
            let wait = self.live.as_ref().and_then(|l| [l.share_at, l.list_at, l.people_at, l.back_at, Some(l.tick_at), Some(l.presence_at)].into_iter().flatten().min())
                .map_or(Duration::from_secs(3600), |t| t.saturating_duration_since(Instant::now()));
            match self.rx.recv_timeout(wait) {
                Ok(c) => self.cmd(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.due();
        }
    }

    fn cmd(&mut self, c: Cmd) {
        match c {
            Cmd::Unlock { slug, pass } => { let r = account::unlock(&slug, &pass); self.signed_in(r) }
            Cmd::Create { name, pass } => { let r = account::create(&name, &pass); self.signed_in(r) }
            Cmd::LogOut => { self.live = None; self.id = None; self.ui(Ev::LoggedOut); self.accounts(); }
            Cmd::Connect { domain, key } => {
                self.ui(Ev::Connecting(domain.clone()));
                if let Err(e) = self.connect(&domain, &key) { self.ui(Ev::ConnectFailed(e.msg)); }
            }
            Cmd::Disconnect => { self.live = None; self.ui(Ev::Left); self.ui(Ev::Servers(account::servers())); }
            Cmd::RemoveServer(d) => { account::remove_server(&d); self.ui(Ev::Servers(account::servers())); }
            Cmd::Game(g) => {
                self.game = (g, util::rfc3339(util::now()));
                let sealed = self.live.as_ref().is_some_and(|l| l.sealed_presence);
                if sealed { self.live.as_mut().unwrap().presence_at = Instant::now() + Duration::from_millis(700); } else { let _ = self.send(jobj! { "type": "set_activity", "game": &self.game.0 }); }
            }
            Cmd::Say(j) => { if let Err(e) = self.send(j) { self.ui(Ev::Toast(capital(&e))); } }
            Cmd::Renamed(n) => if let Some(id) = &mut self.id { id.username = n; },
            Cmd::EditServer { old, domain, key, name } => {
                let got = account::edit_server(&old, &domain, &key, &name).map(|_| Json::Null);
                self.ui(Ev::Servers(account::servers()));
                self.ui(Ev::Answer { what: "edit-server", note: old, got });
            }
            Cmd::Bots(what, a) => if let Some(id) = &self.id {
                // (Revoking asks every server, so not on this thread.)
                let id = Identity::new(&id.username, id.seed);
                std::thread::spawn(move || {
                    let key = a.s("key");
                    let got = match what {
                        "bot-new" => bots::create(&id, &a.s("name"), &a.s("about"), a.i("perms")).map(|(b, t)| jobj! { "link": bots::add_link(&b), "bot": b, "token": t }),
                        "bot-forget" => bots::forget(&id.id[..16], &key).map(|_| Json::Null),
                        _ => bots::revoke(&id, &key).map(Json::from),
                    };
                    emit(Ev::Answer { what, note: String::new(), got });
                });
            },
            Cmd::Online(what, a) => if let Some(id) = &self.id {
                let id = Identity::new(&id.username, id.seed);
                std::thread::spawn(move || emit(Ev::Answer { what: "online", note: what.into(), got: cloud::go(&id, what, &a) }));
            },
            Cmd::Presence(p) => { self.presence = p; if let Some(l) = &mut self.live { l.presence_at = Instant::now() + Duration::from_millis(500 + crypto::random_n::<1>()[0] as u64 * 8); } }
            Cmd::Ws(no, ev) => {
                if self.live.as_ref().is_none_or(|l| l.no != no) { return; } // a server switched away from
                match ev {
                    ws::Event::Text(t) => if let Some(j) = Json::parse(&t) { self.message(&j) },
                    ws::Event::Closed => self.dropped(),
                }
            }
            Cmd::Send { tag, board, text, reply, files } => {
                let r = self.send_message(&board, &text, &reply, files);
                self.ui(match r { Ok(()) => Ev::Sent(tag), Err(e) => Ev::SendFailed { tag, why: capital(&e) } });
            }
            Cmd::Upload { id, name, src, stop } => match &self.live {
                Some(l) if l.ws.is_some() => { let _ = l.upload.send(Job { id, name, src, stop }); }
                _ => self.ui(Ev::UploadFailed { id, short: "No connection", why: "Not connected".into() }),
            },
            c => if let Err(e) = self.on_server(c) { self.ui(Ev::Toast(capital(&e))); }
        }
    }

    fn signed_in(&mut self, r: Res<Identity>) {
        match r {
            Ok(id) => { self.ui(Ev::Slug(id.id.clone())); self.ui(Ev::Unlocked(id.username.clone())); self.ui(Ev::Servers(account::servers())); self.id = Some(id); }
            Err(e) => self.ui(Ev::Failed(capital(&e))),
        }
    }

    /// Timers that have come due.
    fn due(&mut self) {
        let Some(l) = &mut self.live else { return };
        let t = Instant::now();
        let hit = |x: &mut Option<Instant>| x.is_some_and(|a| a <= t).then(|| *x = None).is_some();
        if hit(&mut l.back_at) { return self.reconnect(); }
        if l.ws.is_none() { l.tick_at = t + Duration::from_secs(60); l.presence_at = l.tick_at; (l.share_at, l.list_at) = (None, None); return; }
        let (share, list, people) = (hit(&mut l.share_at), hit(&mut l.list_at), hit(&mut l.people_at));
        let tick = l.tick_at <= t;
        if tick { l.tick_at = t + Duration::from_secs(60); }
        let presence = l.presence_at <= t;
        if presence { l.presence_at = t + Duration::from_secs(60); }
        if list { self.refresh_list(); }
        if share || tick { self.share_keys(); }
        if share { self.retry_locked(); }
        if presence { self.publish_presence(); }
        if people { self.show_people(); }
    }

    // ── Connecting ───────────────────────────────────────────────────────────

    /// The address an explicit connect uses: https wherever the server has
    /// it, plain HTTP only when asked for with http:// and never after the
    /// server's been reached securely.
    fn secure_base(&self, domain: &str) -> Result<String, NetErr> {
        let base = net::normalise(domain);
        let Some(rest) = base.get(7..).filter(|_| base.to_lowercase().starts_with("http://")) else { return Ok(base) };
        let a = net::Addr::parse(&base).ok_or(NetErr::new(Kind::Network, "that isn't a server address"))?;
        let mut tries = vec![format!("https://{rest}")];
        if a.port == 80 && !rest.contains(":80") { tries.insert(0, format!("https://{rest}:80")); }
        for t in &tries { if tls::pinned(&net::host_port(t)).is_some() { return Ok(t.clone()); } }
        for t in &tries {
            match Http::new(t, "").get("/api/info") {
                Ok(_) => return Ok(t.clone()),
                Err(e) if e.kind == Kind::CertUnknown || e.status() != 0 => return Ok(t.clone()),
                Err(e) if e.kind == Kind::CertBad => return Err(e),
                Err(e) => log!("tls: {t}: {e}"),
            }
        }
        Ok(base)
    }

    fn connect(&mut self, domain: &str, key: &str) -> Result<(), NetErr> {
        let Some(id) = &self.id else { return Err(NetErr::new(Kind::Network, "no account unlocked")) };
        let _pin = tls::allow_pinning(&net::host_port(domain));
        let base = self.secure_base(domain)?;
        let _pin2 = tls::allow_pinning(&net::host_port(&base));
        let mut domain = domain.trim().trim_end_matches('/').to_string();
        if !base.eq_ignore_ascii_case(&net::normalise(&domain)) { account::rename_server(&domain, &base); domain = base.clone(); }

        let mut http = Http::new(&base, "");
        let mut username = id.username.clone();
        let mut renamed = false;
        let joined = loop {
            let nonce = http.json("POST", "/api/challenge", Some(&jobj! { "public_key": &id.id }))?.s("nonce");
            if unhex(&nonce).is_none_or(|n| n.len() < 16) { return Err(NetErr::new(Kind::Network, "server sent a malformed nonce")); }
            // Signed: that this is a sign-in, to this server's certificate,
            // with this nonce — never the server's bytes on their own.
            let binding = tls::join_binding(&base)?;
            let sig = id.sign(format!("chriscord-join-v2\0{binding}\0{}\0{}", nonce.to_lowercase(), id.id).as_bytes());
            let mut b = jobj! { "username": &username, "public_key": &id.id, "nonce": nonce, "signature": sig, "sig_v": 2i64, "binding": binding };
            if !key.is_empty() { b.set("server_key", key); }
            match http.json("POST", "/api/join", Some(&b)) {
                Ok(j) => break j,
                Err(e) => match registered_as(&e.msg).filter(|n| !renamed && *n != username) {
                    Some(n) => { username = n; renamed = true; } // it knows this key by an older name
                    None => return Err(e),
                },
            }
        };
        let (token, me) = (joined.s("token"), joined.s("username"));
        let info = http.get("/api/info").unwrap_or_default();
        let name = Some(info.s("name")).filter(|n| !n.is_empty()).unwrap_or(domain.clone());
        let sealed_presence = joined.b("encrypted_presence");
        http.token = token.clone();

        self.next_no += 1;
        let (no, tx) = (self.next_no, self.tx.clone());
        let status = if sealed_presence { "online" } else { &self.presence };
        let sock = ws::open(&base, &format!("/ws?token={}&status={}", pct(&token), pct(status)), move |e| { let _ = tx.send(Cmd::Ws(no, e)); })?;

        self.pins.note_server(&domain, info.b("pq_sigs"));
        account::note_server(&domain, key, &name, &me);
        let scope = format!("{domain}|{}", id.id);
        let t = Instant::now();
        // Back on the same server: what's already open stays.
        let old = self.live.take().filter(|l| l.domain == domain);
        let (boards, cur, known, files, list) = match old {
            Some(l) => (l.boards, l.cur, l.known, l.files, l.list),
            None => (HashMap::new(), String::new(), HashMap::new(), HashMap::new(), List { state: ListState::Loading, problem: "checking the member list".into(), r: None, entries: vec![], last: 0, pin: list_pins().get(&scope).clone(), forks: HashSet::new(), fetch_bad: false }),
        };
        let title = account::servers().into_iter().find(|s| s.domain == domain).map(|s| s.name).unwrap_or(name);
        self.live = Some(Live {
            no, domain: domain.clone(), me: me.clone(), fetch: fetcher(&base, &token), upload: uploader(&base, &token, info.i("max_upload_mb").clamp(0, 1 << 30) as u64 * 1024 * 1024), http, ws: Some(sock), sealed_presence, boards, locked: HashMap::new(), tried: HashMap::new(),
            cur, known, files, published: false, list, suspects: vec![], users: Json::Null, devices: HashMap::new(), first_seen: HashMap::new(),
            share_at: None, list_at: None, people_at: None, presence_at: t + Duration::from_millis(300), tick_at: t + Duration::from_secs(60), retry: 0, back_at: None,
        });
        self.ui(Ev::Servers(account::servers()));
        self.ui(Ev::Connected { domain, name: title, me });
        self.ui(Ev::Info(info));
        self.announce();
        self.refresh_list();
        self.publish_key();
        self.rooms();
        self.emojis();
        let cur = self.live.as_ref().map(|l| l.cur.clone()).unwrap_or_default();
        if !cur.is_empty() { self.subscribe(&cur); }
        self.share_keys();
        Ok(())
    }

    /// Tells the server how new your picture and profile are; it asks for
    /// them if it has older ones.
    fn announce(&self) {
        let Some(id) = &self.id else { return };
        let m = account::meta(&id.id[..16]);
        if m.i("pfp_updated_at") > 0 { let _ = self.send(jobj! { "type": "pfp_info", "pfp_updated_at": m.i("pfp_updated_at") }); }
        if m.i("profile_updated_at") > 0 { let _ = self.send(jobj! { "type": "profile_info", "profile_updated_at": m.i("profile_updated_at") }); }
        if !self.game.0.is_empty() && self.live.as_ref().is_some_and(|l| !l.sealed_presence) { let _ = self.send(jobj! { "type": "set_activity", "game": &self.game.0 }); }
    }
    fn give(&self, what: &str) {
        let Some(id) = &self.id else { return };
        let (m, dir) = (account::meta(&id.id[..16]), prefs::account_dir(&id.id[..16]));
        let read = |n: &str| std::fs::read(dir.join(n)).ok().filter(|d| d.len() <= 8 << 20).map(|d| b64(&d)).unwrap_or_default();
        let _ = if what == "pfp" {
            let d = read("pfp.png");
            if d.is_empty() { return; }
            self.send(jobj! { "type": "pfp_upload", "pfp_data": d, "pfp_updated_at": m.i("pfp_updated_at") })
        } else {
            if m.i("profile_updated_at") == 0 { return; }
            self.send(jobj! { "type": "profile_upload", "profile_updated_at": m.i("profile_updated_at"), "bio": m.s("bio"), "tint": m.s("tint"), "nickname": m.s("nickname"), "banner_data": read("banner.png") })
        };
    }

    fn dropped(&mut self) {
        let Some(l) = &mut self.live else { return };
        l.ws = None;
        l.back_at = Some(Instant::now() + Duration::from_millis(800));
        self.ui(Ev::Dropped);
    }

    fn reconnect(&mut self) {
        let Some(l) = &self.live else { return };
        let (domain, retry) = (l.domain.clone(), l.retry + 1);
        let key = account::servers().into_iter().find(|s| s.domain == domain).map(|s| s.key).unwrap_or_default();
        if let Err(e) = self.connect(&domain, &key) {
            log!("reconnecting: {e}");
            if e.kind == Kind::CertBad || matches!(e.status(), 401 | 403) { self.live = None; self.ui(Ev::ConnectFailed(e.msg)); return; }
            if let Some(l) = &mut self.live { l.retry = retry; l.back_at = Some(Instant::now() + Duration::from_secs([2, 4, 8, 15, 30][retry.min(5) as usize - 1])); }
        }
    }

    fn send(&self, j: Json) -> Res<()> {
        match self.live.as_ref().and_then(|l| l.ws.as_ref()) { Some(w) => { w.send(j.to_string()); Ok(()) } None => Err("not connected".into()) }
    }
    fn subscribe(&mut self, board: &str) { let _ = self.send(jobj! { "type": "subscribe", "board_id": board }); }

    fn rooms(&mut self) {
        let Some(l) = &mut self.live else { return };
        let Ok(r) = l.http.get("/api/rooms") else { return };
        let mut out = vec![];
        for r in r.arr() {
            let boards = l.http.get(&format!("/api/rooms/{}/boards", pct(r.get("id").str()))).unwrap_or_default();
            out.push(Room { id: r.s("id"), name: r.s("name"), voice: r.get("room_type").str() == "voice",
                boards: boards.arr().iter().map(|b| Board { id: b.s("id"), name: b.s("name"), private: b.b("is_private") }).collect() });
        }
        self.ui(Ev::Rooms(out));
    }

    fn emojis(&mut self) {
        let Some(l) = &mut self.live else { return };
        let Ok(j) = l.http.get("/api/emojis") else { return }; // an older server has none
        let ok = |id: &str| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        self.ui(Ev::Emoji(j.arr().iter().map(|e| Emoji { id: e.s("id").to_lowercase(), name: e.s("name"), animated: e.b("animated"), hidden: e.b("hidden") }).filter(|e| ok(&e.id)).collect()));
    }

    fn send_message(&mut self, board: &str, text: &str, reply: &str, files: Vec<Json>) -> Res<()> {
        if self.live.as_ref().is_none_or(|l| l.ws.is_none()) { return Err("not connected".into()); }
        // The server sees where each file is (to delete it with the message),
        // and nothing else about it.
        let plain: Vec<Json> = files.iter().map(|f| jobj! { "url": f.s("u"), "name": "encrypted", "mime": "application/octet-stream" }).collect();
        let content = self.seal(board, text, files)?;
        let mut m = jobj! { "type": "message", "board_id": board, "content": content, "attachments": plain };
        if !reply.is_empty() { m.set("reply_to", reply); }
        self.send(m)
    }

    // ── Things the window asks for ───────────────────────────────────────────

    fn on_server(&mut self, c: Cmd) -> Res<()> {
        let Some(l) = &mut self.live else { return Err("not connected".into()) };
        match c {
            Cmd::Open(b) => { l.cur = b.clone(); self.subscribe(&b); }
            Cmd::Older { board, before } => {
                let r = l.http.get(&format!("/api/boards/{}/messages?before={}", pct(&board), pct(&before)));
                let msgs = r.as_ref().map(|r| r.arr().iter().map(|m| self.open_msg(m)).collect()).unwrap_or_default();
                self.ui(Ev::Older { board, msgs });
                self.check_suspects();
                r?;
            }
            Cmd::Edit { id, board, text } => {
                let files = l.files.get(&id).cloned().unwrap_or_default();
                let content = self.seal(&board, &text, files)?;
                self.live.as_mut().unwrap().http.json("PATCH", &format!("/api/messages/{}", pct(&id)), Some(&jobj! { "content": content }))?;
            }
            Cmd::Delete(id) => { l.http.json("DELETE", &format!("/api/messages/{}", pct(&id)), None)?; }
            Cmd::React { id, emoji, on } => { l.http.json("POST", &format!("/api/messages/{}/reactions", pct(&id)), Some(&jobj! { "emoji": emoji, "on": on }))?; }
            Cmd::Api { what, note, method, path, body } => {
                let got = l.http.json(method, &path, body.as_ref()).map_err(|e| if e.status() == 404 && e.msg == "HTTP 404" { "this server needs updating for that".into() } else { e.msg });
                self.ui(Ev::Answer { what, note, got });
            }
            Cmd::Blob { what, note, path } => { let _ = l.fetch.send(Fetch::Blob(what, note, path)); }
            Cmd::Zip(v) => { let _ = l.fetch.send(Fetch::Zip(v)); }
            Cmd::Typing(on) => if !(on && self.presence == "invisible") { let _ = self.send(jobj! { "type": "typing", "typing": on }); },
            Cmd::EmojiPicture(id) => { let _ = l.fetch.send(Fetch::Emoji(id)); }
            Cmd::Picture(u) => { let _ = l.fetch.send(Fetch::Picture(u, 0)); }
            Cmd::File { id, meta, save } => { let _ = l.fetch.send(Fetch::File(id, meta, save)); }
            _ => {}
        }
        Ok(())
    }

    // ── What the server sends ────────────────────────────────────────────────

    fn message(&mut self, j: &Json) {
        let l = self.live.as_mut().unwrap();
        l.retry = 0;
        let soon = |ms| Some(Instant::now() + Duration::from_millis(ms));
        match j.get("type").str() {
            "message" => { let m = self.open_msg(j.get("data")); self.ui(Ev::Message(m)); self.check_suspects(); }
            "history" => {
                let msgs = j.get("messages").arr().iter().map(|m| self.open_msg(m)).collect();
                self.ui(Ev::History { board: j.s("board_id"), msgs });
                self.check_suspects();
            }
            "message_edit" => {
                let (id, board) = (j.s("id"), j.s("board_id"));
                let author = l.known.get(&id).map(|k| k.1.clone()).unwrap_or_default();
                let o = self.open(&board, &author, "", j.get("content").str());
                if o.state == State::Ok { self.live.as_mut().unwrap().files.insert(id.clone(), o.files); }
                self.ui(Ev::Edited { id, text: o.text, state: o.state });
            }
            "message_delete" => self.ui(Ev::Deleted(j.s("id"))),
            "message_reaction" => self.ui(Ev::Reaction { id: j.s("id"), emoji: j.s("emoji"), user: j.s("username"), on: j.b("on") }),
            "message_pin" => self.ui(Ev::Pinned(j.s("id"), j.b("pinned"))),
            "typing" => if j.get("username").str() != l.me { self.ui(Ev::Typing(j.s("username"), j.b("typing"))); },
            "e2ee_changed" => l.share_at = soon(1500),
            "roles_updated" | "roles_changed" => { if j.get("type").str() == "roles_updated" { l.share_at = soon(1500); } self.ui(Ev::Answer { what: "roles-changed", note: String::new(), got: Ok(Json::Null) }) }
            "rooms_updated" => { l.share_at = soon(1500); self.rooms(); }
            "emojis_updated" => self.emojis(),
            "roster_changed" => l.list_at = soon(300),
            "history_changed" => { let (b, cur) = (j.s("board_id"), l.cur.clone()); if !cur.is_empty() && (b.is_empty() || b == cur) { self.subscribe(&cur); } }
            "users" => {
                l.users = j.clone();
                if l.sealed_presence {
                    let t = Instant::now();
                    let online: HashSet<&str> = j.get("online").arr().iter().map(|u| u.str()).collect();
                    l.first_seen.retain(|u, _| online.contains(u.as_str()));
                    for u in &online { l.first_seen.entry(u.to_string()).or_insert(t); }
                    let mut have: HashMap<String, HashMap<String, String>> = HashMap::new();
                    for (u, ds) in j.get("presence_devices").fields() { for (d, b) in ds.fields() { have.entry(u.clone()).or_default().insert(d.clone(), b.str().into()); } }
                    if j.get("presence_devices").is_null() { for (u, b) in j.get("presence_blobs").fields() { have.entry(u.clone()).or_default().insert(String::new(), b.str().into()); } }
                    let old = std::mem::take(&mut l.devices);
                    for (u, ds) in have { for (d, blob) in ds {
                        // Opened once already, and unchanged: kept.
                        match old.get(&u).and_then(|o| o.get(&d)).filter(|o| o.0 == blob && o.1.is_some()) {
                            Some(o) => { self.live.as_mut().unwrap().devices.entry(u.clone()).or_default().insert(d, o.clone()); }
                            None => self.open_presence(&u, &d, &blob),
                        }
                    } }
                }
                self.show_people();
            }
            "presence" => { self.open_presence(&j.s("username"), &j.i("conn").to_string(), j.get("blob").str()); self.show_people(); }
            "presence_gone" => { if let Some(d) = l.devices.get_mut(j.get("username").str()) { d.remove(&j.i("conn").to_string()); } self.show_people(); }
            "voice_state" => self.ui(Ev::Voice(j.get("channels").fields().iter().map(|(b, u)| (b.clone(), u.arr().iter().map(|x| x.str().into()).collect())).collect())),
            "pfp_request" => self.give("pfp"),
            "profile_request" => self.give("profile"),
            "profile_updated" => self.ui(Ev::Profile(j.s("username"))),
            "server_updated" | "theme_updated" => if let Ok(i) = l.http.get("/api/info") { self.ui(Ev::Info(i)); },
            "pfp_updated" => { let _ = l.fetch.send(Fetch::Picture(j.s("username"), j.i("updated_at").max(1))); }
            "action_denied" => { let m = j.s("message"); self.ui(Ev::Toast(if m.is_empty() { "You don’t have permission to do that".into() } else { m })); }
            "rate_limited" => self.ui(Ev::Toast("You're sending too fast — wait a second".into())),
            "kicked" => {
                let why = j.s("reason");
                self.live = None;
                self.ui(Ev::ConnectFailed(format!("You were {} this server{}", if j.b("banned") { "banned from" } else { "removed from" }, if why.is_empty() { String::new() } else { format!(": {why}") })));
            }
            _ => {} // voice, plugins, emojis…: not in this client yet
        }
    }

    fn open_msg(&mut self, j: &Json) -> Msg {
        let (id, board, user, created) = (j.s("id"), j.s("board_id"), j.s("username"), j.s("created_at"));
        self.live.as_mut().unwrap().known.insert(id.clone(), (board.clone(), user.clone()));
        let o = self.open(&board, &user, j.get("imported_from").str(), j.get("content").str());
        let at = parse_time(&created).unwrap_or(0);
        let l = self.live.as_mut().unwrap();
        let list = l.list.r.as_ref().filter(|_| l.list.state == ListState::Active);
        if let Some(r) = list.filter(|_| o.state == State::Ok && !o.unsigned && !o.head.is_empty()) {
            // Sent while looking at a member list this app has never had?
            // (Not for messages from before the list, or from before this app
            // moved to the current rules: those prove nothing.)
            if !r.heads.contains(&o.head) && at > r.started_at + 120 && at > l.list.pin.i("rules_at") + 120 { l.suspects.push((user.clone(), o.head.clone())); }
        }
        let unverified = o.unsigned && o.state == State::Ok && list.is_some_and(|r| at > r.started_at + 600);
        let mut atts: Vec<Att> = j.get("attachments").arr().iter()
            .filter(|a| !(a.get("mime").str() == "application/octet-stream" && a.get("url").str().ends_with(".e2ee")))
            .map(|a| Att { url: a.s("url"), name: a.s("name"), mime: a.s("mime"), spoiler: a.b("spoiler"), ..Default::default() }).collect();
        if matches!(o.state, State::Ok | State::Forged) {
            atts.extend(o.files.iter().map(|f| Att { url: f.s("u"), name: f.s("n"), mime: f.s("m"), size: f.i("z"), key: util::unb64(f.get("k").str()).and_then(|k| k.try_into().ok()), spoiler: f.b("s"), missing: f.b("x"), w: f.i("w"), h: f.i("h") }));
            l.files.insert(id.clone(), o.files);
        }
        let reply = Some(j.get("reply")).filter(|r| !r.is_null()).map(|r| {
            let text = self.open(&board, r.get("username").str(), r.get("imported_from").str(), r.get("content").str()).text;
            Reply { id: r.s("id"), user: r.s("username"), text: text.chars().take(200).collect(), files: r.i("attachments"), deleted: r.b("deleted") }
        });
        Msg {
            at, atts, reply, text: o.text, state: o.state, unverified, author_kind: o.kind, imported_name: o.imported,
            edited: j.b("edited"), pinned: j.b("pinned"), kind: j.s("kind"), reply_to: j.s("reply_to"), id, board, user,
            reactions: j.get("reactions").arr().iter().map(|r| (r.s("emoji"), r.i("count"), r.get("users").arr().iter().map(|u| u.str().into()).collect())).collect(),
        }
    }

    // ── Opening messages ─────────────────────────────────────────────────────

    fn open(&mut self, board: &str, author: &str, imported: &str, content: &str) -> Opened {
        let plain = |text: String, state| Opened { text, state, ..Default::default() };
        let Some((gen, blob)) = e2ee::parse_text(content) else { return plain(content.into(), State::Plain) };
        let find = |l: &Live| l.boards.get(board).and_then(|b| b.keys.get(&gen)).copied();
        let l = self.live.as_mut().unwrap();
        let mut key = find(l);
        if key.is_none() {
            // Ask the server again — every few seconds at most, unless it's a
            // generation newer than any seen (someone just started one).
            let newer = l.boards.get(board).is_none_or(|b| gen > b.latest);
            if newer || l.tried.get(board).is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                l.tried.insert(board.into(), Instant::now());
                if let Err(e) = self.fetch_keys(board) { log!("e2ee: fetching keys for {board}: {e}"); }
                key = find(self.live.as_ref().unwrap());
            }
        }
        let l = self.live.as_mut().unwrap();
        let Some(key) = key else { let n = l.boards.get(board).map_or(0, |b| b.keys.len()); l.locked.insert(board.into(), n); return plain(LOCKED.into(), State::Locked) };
        let Some(p) = e2ee::open_text(&key, board, gen, &blob) else { return plain(BROKEN.into(), State::Broken) };
        let mut o = Opened { text: p.s("t"), state: State::Ok, files: p.get("a").arr().to_vec(), head: p.s("rh"), ..Default::default() };
        let (writer, i) = (p.get("u").str(), p.get("i"));
        if !i.is_null() {
            o.imported = i.s("n");
            o.head.clear();
            if !imported.eq_ignore_ascii_case(&format!("{}:{}", i.get("s").str(), i.get("id").str())) {
                o.text = format!("⚠ Imported as {}'s, but not shown as theirs: {}", o.imported, o.text);
                o.state = State::Forged;
            }
            return o;
        }
        let forged = |mut o: Opened, why: String| { o.text = format!("⚠ {why}: {}", o.text); o.state = State::Forged; o };
        if !author.is_empty() && writer != author { return forged(o, format!("Written by {writer}, not {author}")); }
        let (k, s) = (p.s("k").to_lowercase(), p.get("s").str());
        if k.is_empty() || s.is_empty() { o.unsigned = true; return o; }
        let claims = |why: &str| format!("Claims to be from {writer}, but {why}");
        let ok = unhex(&k).zip(unhex(s)).is_some_and(|(k, s)| crypto::ed25519_verify(&k, &e2ee::msg_sig_message(board, gen, &p), &s));
        if !ok { return forged(o, claims("its signature doesn't check out")); }
        let known = l.boards.get(board).and_then(|b| b.members.iter().find(|m| m.get("username").str() == writer)).map(|m| m.s("public_key").to_lowercase());
        if known.is_some_and(|n| n != k) { return forged(o, claims("it was signed by someone else's key")); }
        if let Some(r) = l.list.r.as_ref().filter(|_| l.list.state == ListState::Active) {
            match r.members.get(&k) {
                None if !r.ever.contains(&k) => return forged(o, claims("its writer has never been on the signed member list")),
                Some(m) if m.kind != "member" => o.kind = m.kind.clone(),
                _ => {}
            }
        }
        o
    }

    /// Someone's published X25519 key, if their identity key signed it.
    fn member_x(&mut self, m: &Json) -> Option<Key> {
        let id = m.s("public_key").to_lowercase();
        let (p, x, sig) = (unhex_n::<32>(&id)?, unhex_n::<32>(m.get("enc_key").str())?, unhex(m.get("sig").str())?);
        if !crypto::ed25519_verify(&p, &e2ee::enc_key_message(&x), &sig) { return None; }
        let (user, domain) = (m.s("username"), self.live.as_ref()?.domain.clone());
        if !user.is_empty() && self.pins.person(&domain, &user, &id).is_some() {
            self.ui(Ev::Toast(format!("{user}'s identity key is different from the one seen before on this server")));
        }
        Some(x)
    }

    /// And their ML-KEM key, checked with it: only then may a key be sealed
    /// for them.
    fn member_keys(&mut self, m: &Json) -> Option<(Key, crypto::mlkem::Ek)> {
        let x = self.member_x(m)?;
        let id = m.s("public_key").to_lowercase();
        let (ek, sig) = (unhex(m.get("pq_key").str())?, unhex(m.get("pq_sig").str())?);
        if !crypto::ed25519_verify(&unhex(&id)?, &e2ee::enc_bundle_message(&x, &ek), &sig) || !self.pins.check_member(&id, m, &x, &ek) { return None; }
        Some((x, crypto::mlkem::Ek::new(&ek)?))
    }

    /// A channel's keys from the server: opens every generation sealed for
    /// this account.
    fn fetch_keys(&mut self, board: &str) -> Result<(), NetErr> {
        let l = self.live.as_mut().unwrap();
        let domain = l.domain.clone();
        let r = l.http.get(&format!("/api/boards/{}/keys", pct(board)))?;
        let latest = r.i("latest");
        let mut bk = BoardKeys { latest, rotate: r.b("rotate"), members: r.get("members").arr().to_vec(), at: Some(Instant::now()), ..Default::default() };
        for b in r.get("boxes").arr() {
            let (gen, sealed, s) = (b.i("generation"), b.get("box").str(), b.get("sender"));
            if let Some(k) = self.live.as_ref().unwrap().boards.get(board).and_then(|o| o.keys.get(&gen).filter(|_| !o.classical.contains(&gen))) { bk.keys.insert(gen, *k); continue; }
            let from = s.s("public_key").to_lowercase();
            let Some(x) = self.member_x(s) else { log!("e2ee: a key for {board} from {from} isn't signed properly — ignored"); continue };
            let _ = self.member_keys(s); // pins their ML-DSA key, if they've published one
            let me = self.id.as_ref().unwrap();
            let mut pq_ok = false;
            if let (Some(sig), Some(pk)) = (b.get("pq").opt_str().filter(|s| !s.is_empty()), self.pins.pinned(&from).map(String::from)) {
                pq_ok = self.pins.dsa_verify(&pk, &e2ee::box_sig_message(board, gen, &from, &me.id, sealed), sig);
                if !pq_ok { log!("e2ee: a key for {board} (generation {gen}) has a bad quantum-safe signature — ignored"); continue; }
            }
            if !sealed.starts_with("pq1:") && !self.pins.classical_allowed(&domain, board, latest, gen) { log!("e2ee: an X25519-only key for {board} (generation {gen}) is newer than any app makes them — refused"); continue; }
            let Some((key, classical)) = e2ee::open_box(me, &from, &x, board, gen, sealed) else { log!("e2ee: a key for {board} (generation {gen}) didn't open"); continue };
            bk.keys.insert(gen, key);
            if classical || (!pq_ok && from != me.id && self.pins.server_pq) { bk.classical.insert(gen); }
        }
        let l = self.live.as_mut().unwrap();
        if let Some(o) = l.boards.remove(board) {
            for (g, k) in o.keys { if !bk.keys.contains_key(&g) { bk.keys.insert(g, k); if o.classical.contains(&g) { bk.classical.insert(g); } } }
        }
        l.boards.insert(board.into(), bk);
        Ok(())
    }

    /// Puts this account's encryption keys on the server, each vouched for by
    /// its identity key and its ML-DSA key.
    fn publish_key(&mut self) {
        let (Some(id), Some(l)) = (&self.id, &mut self.live) else { return };
        if l.published { return; }
        let (ed, ek) = (unhex(&id.id).unwrap(), &id.kem.ek.bytes);
        let pq_id = util::b64(&id.dsa.pk);
        let b = jobj! {
            "enc_key": hex(&id.enc_pub), "sig": id.sign(&e2ee::enc_key_message(&id.enc_pub)),
            "pq_key": hex(ek), "pq_sig": id.sign(&e2ee::enc_bundle_message(&id.enc_pub, ek)),
            "pq_id": &pq_id, "pq_id_bind": id.sign(&pins::bind_message(&ed, &id.dsa.pk)),
            "pq_id_sig": pins::dsa_sign(id, &pins::bundle_message(&ed, &id.dsa.pk, &id.enc_pub, ek)),
        };
        if let Err(e) = self.pins.pin(&id.id, &pq_id) { log!("pq: {e}"); }
        match l.http.json("PUT", "/api/e2ee/enc-key", Some(&b)) { Ok(_) => l.published = true, Err(e) => log!("e2ee: publishing this account's encryption key: {e}") }
    }

    // ── Sealing ──────────────────────────────────────────────────────────────

    /// Whether the signed member list lets `key` have board's keys. Without
    /// a list that checks out, nobody gets any.
    fn allows(&self, key: &str, board: &str) -> bool {
        let Some(l) = &self.live else { return false };
        let Some(r) = l.list.r.as_ref().filter(|_| l.list.state == ListState::Active) else { return false };
        let key = key.to_lowercase();
        if board == PRESENCE { r.members.get(&key).is_some_and(|m| m.kind != "plugin") } else { r.can_read(&key, board) }
    }

    fn seal_for(&mut self, m: &Json, board: &str, gen: i64, key: &Key) -> Option<Json> {
        let (x, ek) = self.member_keys(m)?;
        let (me, to) = (self.id.as_ref()?, m.s("public_key").to_lowercase());
        let b = e2ee::seal_box(me, &to, &x, &ek, board, gen, key)?;
        let pq = pins::dsa_sign(me, &e2ee::box_sig_message(board, gen, &me.id, &to, &b));
        Some(jobj! { "recipient": to, "box": b, "pq": pq })
    }

    /// The channel's next key, sealed for everyone the list lets read it.
    fn new_generation(&mut self, board: &str) -> Result<(), NetErr> {
        let bk = &self.live.as_ref().unwrap().boards[board];
        let (gen, members) = (bk.latest + 1, bk.members.clone());
        let key: Key = crypto::random_n();
        let my = self.id.as_ref().unwrap().id.clone();
        let mut boxes = vec![];
        for m in members.iter().filter(|m| m.s("public_key").to_lowercase() != my) {
            if self.allows(m.get("public_key").str(), board) { boxes.extend(self.seal_for(m, board, gen, &key)); }
        }
        let me = self.id.as_ref().unwrap();
        let b = e2ee::seal_box(me, &my, &me.enc_pub, &me.kem.ek, board, gen, &key).ok_or(NetErr::new(Kind::Network, "couldn't seal the key"))?;
        let pq = pins::dsa_sign(me, &e2ee::box_sig_message(board, gen, &my, &my, &b));
        boxes.push(jobj! { "recipient": &my, "box": b, "pq": pq });
        let n = boxes.len();
        let l = self.live.as_mut().unwrap();
        l.http.json("POST", &format!("/api/boards/{}/keys", pct(board)), Some(&jobj! { "generation": gen, "boxes": boxes }))?;
        let bk = l.boards.get_mut(board).unwrap();
        bk.keys.insert(gen, key);
        bk.classical.remove(&gen);
        (bk.latest, bk.rotate) = (gen, false);
        if l.list.pin.get("rotate").b(board) { l.list.pin.at("rotate").remove(board); self.save_list_pin(); }
        log!("e2ee: new key (generation {gen}) for {board}, for {n} member(s)");
        Ok(())
    }

    /// Brings board's key up to date and gives the generation to send with:
    /// a new one if someone lost access, or the newest isn't fit to use.
    fn sending_key(&mut self, board: &str) -> Res<(i64, Key)> {
        self.publish_key();
        let l = &self.live.as_ref().ok_or("not connected")?.list;
        let why = match l.state {
            ListState::Active => "",
            ListState::None if l.problem.is_empty() => "this server doesn't have its signed member list yet — nobody's app shares keys until the owner sets it up",
            ListState::Loading => "still checking this server's signed member list",
            _ => &l.problem,
        };
        if !why.is_empty() { return Err(format!("{NO_KEY}{why}")); }
        let my = self.id.as_ref().ok_or("not signed in")?.id.clone();
        if !self.allows(&my, board) { return Err(format!("{NO_KEY}the server's signed member list doesn't (yet) say you may read this channel — an approver has to approve it")); }
        for attempt in 0.. {
            self.fetch_keys(board).map_err(|e| format!("{NO_KEY}{e}"))?; // fresh: whether someone just lost access matters here
            let l = self.live.as_ref().unwrap();
            let bk = &l.boards[board];
            if bk.latest == 0 || bk.rotate || !bk.keys.contains_key(&bk.latest) || bk.classical.contains(&bk.latest) || l.list.pin.get("rotate").b(board) {
                match self.new_generation(board) {
                    Err(e) if e.status() == 409 && attempt < 2 => continue, // someone else just made it: use theirs
                    r => r.map_err(|e| format!("{NO_KEY}{e}"))?,
                }
            }
            let bk = &self.live.as_ref().unwrap().boards[board];
            return Ok((bk.latest, bk.keys[&bk.latest]));
        }
        unreachable!()
    }

    fn seal(&mut self, board: &str, text: &str, files: Vec<Json>) -> Res<String> {
        if text.is_empty() && files.is_empty() { return Ok(String::new()); }
        let (gen, key) = self.sending_key(board)?;
        let (id, l) = (self.id.as_ref().unwrap(), self.live.as_ref().unwrap());
        let mut p = jobj! { "u": &l.me, "t": text };
        if !files.is_empty() { p.set("a", files); }
        if let Some(r) = &l.list.r { p.set("rh", roster::prefix(&r.head)); }
        let sig = id.sign(&e2ee::msg_sig_message(board, gen, &p));
        p.set("k", &id.id).set("s", sig);
        Ok(e2ee::seal_text(&key, board, gen, &p))
    }

    /// Seals keys this account holds for members who may have them but don't
    /// yet (newcomers), so they can read the history.
    fn share_keys(&mut self) {
        let Some(l) = &mut self.live else { return };
        let Ok(r) = l.http.get("/api/e2ee/pending") else { return };
        let (mut fetched, mut boxes) = (HashSet::new(), vec![]);
        for p in r.get("pending").arr() {
            let (board, gen, to) = (p.s("board_id"), p.i("generation"), p.get("recipient"));
            if !self.allows(to.get("public_key").str(), &board) { continue; }
            let has = |l: &Live| l.boards.get(&board).and_then(|b| b.keys.get(&gen)).copied();
            let mut key = has(self.live.as_ref().unwrap());
            if key.is_none() && fetched.insert(board.clone()) { let _ = self.fetch_keys(&board); key = has(self.live.as_ref().unwrap()); }
            let Some(key) = key else { continue };
            if let Some(mut b) = self.seal_for(to, &board, gen, &key) { b.set("board_id", &board).set("generation", gen); boxes.push(b); }
        }
        if boxes.is_empty() { return; }
        let n = boxes.len();
        match self.live.as_mut().unwrap().http.json("POST", "/api/e2ee/boxes", Some(&jobj! { "boxes": boxes })) {
            Ok(_) => log!("e2ee: shared {n} channel key(s) with members who needed them"),
            Err(e) => log!("e2ee: sharing keys: {e}"),
        }
    }

    fn retry_locked(&mut self) {
        let Some(l) = &self.live else { return };
        for (b, before) in l.locked.clone() {
            if self.fetch_keys(&b).is_err() || self.live.as_ref().unwrap().boards[&b].keys.len() == before { continue; }
            let l = self.live.as_mut().unwrap();
            l.locked.remove(&b);
            if b == PRESENCE {
                let waiting: Vec<_> = l.devices.iter().flat_map(|(u, ds)| ds.iter().filter(|(_, d)| d.1.is_none()).map(|(d, x)| (u.clone(), d.clone(), x.0.clone())).collect::<Vec<_>>()).collect();
                for (u, d, blob) in waiting { self.open_presence(&u, &d, &blob); }
                self.show_people();
                self.publish_presence(); // and now this app can say what its own is
            } else if l.cur == b { self.subscribe(&b); } // the history again, now readable
        }
    }

    // ── Statuses ─────────────────────────────────────────────────────────────

    /// Your status, sealed for the members, always the same size and about
    /// once a minute — so the server can't tell a change from a routine one.
    fn publish_presence(&mut self) {
        // Without a member list that checks out, the old key isn't used either.
        if self.live.as_ref().is_none_or(|l| !l.sealed_presence || l.list.state != ListState::Active) { return; }
        let l = self.live.as_ref().unwrap();
        let fresh = l.boards.get(PRESENCE).filter(|b| !b.rotate && b.latest > 0 && b.at.is_some_and(|a| a.elapsed() < Duration::from_secs(300))).and_then(|b| Some((b.latest, *b.keys.get(&b.latest)?)));
        let Some((gen, key)) = fresh.or_else(|| self.sending_key(PRESENCE).ok()) else { return };
        let me = self.live.as_ref().unwrap().me.clone();
        let mut t = jobj! { "s": &self.presence };
        if !self.game.0.is_empty() { t.set("g", &self.game.0).set("t", &self.game.1); }
        // A status you've set (in the Go client, for now) goes out from here too.
        let cs = prefs::window().get("custom_status").clone();
        if cs.get("expires").opt_str().filter(|e| !e.is_empty()).and_then(parse_time).is_none_or(|e| e > util::now()) { for (k, n) in [("c", "text"), ("e", "emoji"), ("k", "set_at")] { if !cs.get(n).str().is_empty() { t.set(k, cs.s(n)); } } }
        let wrap = |pad: usize| { let mut t = t.clone(); t.set("p", " ".repeat(pad)); jobj! { "u": &me, "t": t.to_string() } };
        let p = wrap(2800usize.saturating_sub(wrap(0).to_string().len()));
        let _ = self.send(jobj! { "type": "presence", "blob": e2ee::seal_text(&key, PRESENCE, gen, &p) });
    }

    fn open_presence(&mut self, user: &str, device: &str, blob: &str) {
        let o = self.open(PRESENCE, user, "", blob);
        let d = Json::parse(&o.text).filter(|_| o.state == State::Ok).map(|p| Device {
            status: match p.get("s").str() { s @ ("idle" | "invisible") => s, _ => "online" }.into(),
            game: clean(p.get("g").str()), since: p.s("t"), custom: clean(p.get("c").str()), emoji: clean(p.get("e").str()), custom_at: p.s("k"), call: p.b("v"), mobile: p.b("m"),
        });
        let slot = self.live.as_mut().unwrap().devices.entry(user.into()).or_default().entry(device.into()).or_default();
        slot.0 = blob.into();
        if d.is_some() { slot.1 = d; }
    }

    fn show_people(&mut self) {
        let Some(l) = &mut self.live else { return };
        if l.users.is_null() { return; }
        let u = &l.users;
        let online: Vec<&str> = u.get("online").arr().iter().map(|x| x.str()).collect();
        let nick = |n: &str| [u.get("nicknames").get(n), u.get("global_nicknames").get(n)].iter().map(|x| x.str()).find(|s| !s.is_empty()).unwrap_or("").to_string();
        let mut seen = HashSet::new();
        let mut list = vec![];
        let mut waiting = false;
        for n in online.iter().copied().chain(u.get("all").arr().iter().map(|x| x.str())) {
            if n.is_empty() || !seen.insert(n) { continue; }
            let mut p = Person { user: n.into(), nick: nick(n), server_nick: u.get("nicknames").s(n), bot: !u.get("bots").get(n).is_null(), online: online.contains(&n), ..Default::default() };
            if p.online && l.sealed_presence {
                let ds: Vec<&Device> = l.devices.get(n).into_iter().flatten().filter_map(|(_, d)| d.1.as_ref()).collect();
                if ds.is_empty() {
                    // Just connected: held back until their status arrives, so
                    // an invisible person doesn't flash up as online.
                    if n != l.me && l.first_seen.get(n).is_some_and(|t| t.elapsed() < Duration::from_secs(3)) { waiting = true; p.online = false; }
                } else { merge(&ds, &mut p); }
            } else if p.online { p.idle = u.get("presence").get(n).str() == "idle"; p.line = activity(u.get("activities").get(n).get("name").str()); }
            list.push(p);
        }
        if waiting { l.people_at = Some(Instant::now() + Duration::from_millis(1000)); }
        let owner = u.s("owner");
        self.ui(Ev::People(People { list, owner }));
    }

    // ── The signed member list ───────────────────────────────────────────────

    fn save_list_pin(&self) {
        let (Some(l), Some(id)) = (&self.live, &self.id) else { return };
        let mut all = list_pins();
        all.set(&format!("{}|{}", l.domain, id.id), l.list.pin.clone());
        if let Err(e) = util::write_atomic(&list_pins_path(), all.pretty().as_bytes()) { log!("roster: WARNING: couldn't save what this app knows of the member list: {e}"); }
    }

    /// Fetches what's new in the list and works it in — all of it or, if the
    /// fetch fails, none.
    fn refresh_list(&mut self) {
        let Some(l) = &mut self.live else { return };
        let (mut fresh, mut after, mut id) = (vec![], l.list.last, String::new());
        let mut old_server = false;
        for _ in 0..100 {
            let r = match l.http.get(&format!("/api/roster?after={after}")) {
                Ok(r) => r,
                Err(e) if e.status() == 404 => { old_server = true; Json::Null }
                Err(e) => { log!("roster: fetching: {e}"); l.list.fetch_bad = true; return; }
            };
            id = r.s("id");
            if l.list.r.as_ref().is_some_and(|k| k.id != id) { // started over: from the beginning
                (l.list.r, l.list.last, after) = (None, 0, 0);
                l.list.entries.clear();
                fresh.clear();
                continue;
            }
            fresh.extend(r.get("entries").arr().iter().map(Entry::from_json));
            after = fresh.last().map_or(after, |e: &Entry| e.seq);
            if !r.b("more") { break; }
        }
        let _ = id;
        l.list.fetch_bad = false;
        self.work_in(fresh, after);
        let l = self.live.as_mut().unwrap();
        if old_server { l.list.problem = "this server is too old for signed member lists — it needs updating before anyone's app shares keys there".into(); }
        l.share_at = Some(Instant::now() + Duration::from_millis(200));
        let (warn, state) = (l.list.problem.clone(), l.list.state);
        log!("roster: {state:?}{}{}", if warn.is_empty() { "" } else { ": " }, warn);
        self.ui(Ev::Warning(if state == ListState::Replaced { capital(&warn) } else { String::new() }));
    }

    fn work_in(&mut self, fresh: Vec<Entry>, last: i64) {
        let pins = &mut self.pins;
        let s = &mut self.live.as_mut().unwrap().list;
        let set = |s: &mut List, st, why: String| { s.state = st; s.problem = why; };
        let start = s.entries.len();
        s.entries.extend(fresh);
        s.last = last;
        let (pin_id, pin_applied) = (s.pin.s("id"), s.pin.i("applied"));
        if s.entries.is_empty() {
            s.r = None;
            return if pin_id.is_empty() { set(s, ListState::None, String::new()) } else { set(s, ListState::Replaced, "this server's member list is gone — it was started over, or the server is hiding it".into()) };
        }
        let mut from = start;
        if s.r.is_none() {
            let n = s.entries.len();
            from = if pin_applied > 0 && (pin_applied as usize) < n { pin_applied as usize } else { n };
            let r = match Roster::build(&s.entries[..from], pins) { Ok(r) => r, Err(e) => return set(s, ListState::Replaced, format!("the member list doesn't check out: {e}")) };
            if pin_id == r.id && pin_applied > 0 {
                // It has to hold at least what this app already worked through.
                let head = s.pin.s("head");
                let why = if pin_applied as usize > n { format!("is missing changes this app has already seen (it has {n}, this app had {pin_applied}) — it was rolled back, or is hiding some") }
                    else if !head.is_empty() && roster::prefix(&r.head) != head && s.pin.i("rules") >= roster::RULES_HEADS { "isn't the one this app saw before: changes it had seen were altered".into() }
                    else { String::new() };
                if !why.is_empty() { s.entries.clear(); s.last = 0; return set(s, ListState::Replaced, format!("the server's member list {why}")); }
            }
            s.r = Some(r);
        }
        let notice = pin_id == s.r.as_ref().unwrap().id || start > 0;
        for x in s.entries[from..].to_vec() {
            let r = s.r.as_mut().unwrap();
            let losing = if notice { losing_access(r, &x) } else { vec![] };
            if r.add(&x, pins) { for b in losing { s.pin.at("rotate").set(&b, true); } }
        }
        let r = s.r.as_ref().unwrap();
        let (head, applied) = (roster::prefix(&r.head), r.applied + r.rejected);
        if pin_id.is_empty() {
            let id = r.id.clone();
            s.pin.set("id", id).set("rules_at", now());
        } else if pin_id != r.id {
            return set(s, ListState::Replaced, "this server's member list was started over — check with the owner before accepting the new one".into());
        } else if s.pin.i("rules") < roster::RULES_HEADS { s.pin.set("rules_at", now()); }
        let rules = s.pin.i("rules").max(roster::RULES);
        s.pin.set("applied", applied).set("head", head).set("rules", rules);
        set(s, ListState::Active, String::new());
        self.save_list_pin();
    }

    /// Messages sent with a list this app has never had: fetch it again, and
    /// if it's still unknown, their app is being shown a different one.
    fn check_suspects(&mut self) {
        if self.live.as_ref().is_none_or(|l| l.suspects.is_empty()) { return; }
        self.refresh_list();
        let l = self.live.as_mut().unwrap();
        if l.list.fetch_bad { return; } // proves nothing yet: the next fetch decides
        let sus = std::mem::take(&mut l.suspects);
        let Some(r) = l.list.r.as_ref().filter(|_| l.list.state == ListState::Active) else { return };
        let who: Vec<String> = sus.into_iter().filter(|(u, h)| !r.heads.contains(h) && !l.list.forks.contains(u)).map(|x| x.0).collect();
        for u in who {
            if !self.live.as_mut().unwrap().list.forks.insert(u.clone()) { continue; }
            log!("roster: WARNING: {u}'s message was sent with a member list this app has never seen");
            self.ui(Ev::Warning(format!("{u}'s app sees a different member list for this server than yours — the server may be showing people different lists")));
        }
    }
}

#[derive(Default)]
struct Opened { text: String, state: State, files: Vec<Json>, imported: String, head: String, kind: String, unsigned: bool }

/// The channels an entry would take someone's access to away from.
fn losing_access(r: &Roster, x: &Entry) -> Vec<String> {
    let Ok(op) = Op::read(&x.body) else { return vec![] };
    match op.op.as_str() {
        "remove" => r.boards().into_iter().filter(|b| r.can_read(&op.key, b)).chain([PRESENCE.to_string()]).collect(),
        "access" if !op.remove.is_empty() || (op.all == Some(false) && r.open_to_all(&op.board)) => vec![op.board],
        _ => vec![],
    }
}

fn list_pins_path() -> std::path::PathBuf { util::config_dir().join("chriscord_roster_pins.json") }
fn list_pins() -> Json {
    let p = list_pins_path();
    let Ok(s) = std::fs::read_to_string(&p) else { return Json::obj() };
    Json::parse(&s).unwrap_or_else(|| {
        // Damaged: moved aside, not written over as if there had been none.
        let to = p.with_extension(format!("damaged-{}", now()));
        log!("roster: WARNING: {} is damaged — moved to {}", p.display(), to.display());
        let _ = std::fs::rename(&p, to);
        Json::obj()
    })
}

fn registered_as(m: &str) -> Option<String> {
    let rest = m.split_once("This key is registered as '")?.1;
    rest.find("'. ").or(rest.rfind('\'')).filter(|i| *i > 0).map(|i| rest[..i].into())
}
fn clean(s: &str) -> String { s.trim().chars().filter(|c| !c.is_control()).take(128).collect::<String>().trim().into() }
fn capital(s: &str) -> String { let mut c = s.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str()) }
fn activity(g: &str) -> String { if g.is_empty() { String::new() } else { format!("Playing {g}") } }

/// One status out of someone's devices (presence.go: mergeDevices).
fn merge(ds: &[&Device], p: &mut Person) {
    if ds.iter().any(|d| d.status == "invisible") { p.online = false; return; }
    p.idle = !ds.iter().any(|d| d.status == "online");
    let now = if p.idle { "idle" } else { "online" };
    p.mobile = ds.iter().any(|d| d.mobile && d.status == now) && !ds.iter().any(|d| d.call);
    let best = ds.iter().max_by_key(|d| (!d.game.is_empty() as u8 * 2 + d.call as u8, std::cmp::Reverse(d.since.clone()))).unwrap();
    let custom = ds.iter().filter(|d| !d.custom.is_empty() || !d.emoji.is_empty()).max_by(|a, b| a.custom_at.cmp(&b.custom_at));
    p.line = match custom { Some(c) => format!("{} {}", c.emoji, c.custom).trim().into(), None => activity(&best.game) };
}

// ── Pictures and files, on their own thread ──────────────────────────────────

enum Fetch { Picture(String, i64), Emoji(String), File(String, Att, bool), Blob(&'static str, String, String), Zip(Vec<Att>) }

fn fetcher(base: &str, token: &str) -> Sender<Fetch> {
    let (tx, rx) = channel();
    let mut http = Http::new(base, token);
    let (base, token) = (http.base.clone(), token.to_string());
    let _ = std::thread::Builder::new().name("files".into()).spawn(move || {
        let mut versions: Option<BTreeMap<String, (String, i64)>> = None;
        for f in rx {
            match f {
                Fetch::Picture(user, updated) => {
                    let v = versions.get_or_insert_with(|| http.get("/api/pfps").map(|j| j.get("users").arr().iter().map(|u| (u.s("username"), (u.s("key"), u.i("pfp")))).collect()).unwrap_or_default());
                    if updated > 0 { if let Some(x) = v.get_mut(&user) { x.1 = updated; } }
                    let Some((key, at)) = v.get(&user).cloned().filter(|x| x.1 > 0 && x.0.bytes().all(|b| b.is_ascii_hexdigit())) else { continue };
                    // Kept on disk until a newer one is uploaded.
                    let dir = util::cache_dir().join("pfp");
                    let name = format!("{key}-{at}");
                    let data = std::fs::read(dir.join(&name)).ok().or_else(|| {
                        let r = http.raw("GET", &format!("/api/pfp/{}", pct(&user)), None).ok().filter(|r| r.status == 200)?;
                        for old in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{key}-"))) { let _ = std::fs::remove_file(old.path()); }
                        let _ = util::write_atomic(&dir.join(&name), &r.body);
                        Some(r.body)
                    });
                    if let Some(d) = data { emit(Ev::Picture(user, d)); }
                }
                Fetch::Blob(what, note, path) => { let data = http.raw("GET", &path, None).ok().filter(|r| r.status == 200).map(|r| r.body).unwrap_or_default(); emit(Ev::Blob { what, note, data }); }
                Fetch::Zip(v) => {
                    let (base, token) = (base.clone(), token.clone());
                    let _ = std::thread::Builder::new().name("save".into()).spawn(move || {
                        let dir = util::cache_dir().join(format!("zip-{}", hex(&crypto::random_n::<6>())));
                        let r = save_place("attachments.zip").and_then(|p| {
                            let mut parts = vec![];
                            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                            for (i, a) in v.iter().enumerate() { let f = dir.join(i.to_string()); files::download(&base, &token, &a.url, a.key.as_ref(), a.size.max(0) as u64, &f).map_err(|e| format!("{}: {e}", a.name))?; parts.push((a.name.clone(), f)); }
                            files::zip(&parts, &p).map(|_| p.display().to_string()).inspect_err(|_| { let _ = std::fs::remove_file(&p); })
                        });
                        let _ = std::fs::remove_dir_all(&dir);
                        match r { Ok(p) => emit(Ev::Toast(format!("Saved to {p}"))), Err(e) if e.is_empty() => {} Err(e) => emit(Ev::Toast(format!("Couldn't save them: {e}"))) }
                    });
                }
                Fetch::Emoji(id) => {
                    // An emoji's picture never changes, so a kept one is good for ever.
                    let p = util::cache_dir().join("emoji").join(&id);
                    let data = std::fs::read(&p).ok().or_else(|| {
                        let r = http.raw("GET", &format!("/api/emojis/{}", pct(&id)), None).ok().filter(|r| r.status == 200)?;
                        let _ = util::write_atomic(&p, &r.body);
                        Some(r.body)
                    });
                    if let Some(d) = data { emit(Ev::EmojiPicture(id, d)); }
                }
                Fetch::File(_, a, true) => {
                    // On its own thread: a big one doesn't hold up pictures.
                    let (base, token) = (base.clone(), token.clone());
                    let _ = std::thread::Builder::new().name("save".into()).spawn(move || {
                        let r = save_place(&a.name).and_then(|p| files::download(&base, &token, &a.url, a.key.as_ref(), a.size.max(0) as u64, &p).map(|_| p.display().to_string()).inspect_err(|_| { let _ = std::fs::remove_file(&p); }));
                        match r { Ok(p) => emit(Ev::Toast(format!("Saved to {p}"))), Err(e) if e.is_empty() => {} Err(e) => emit(Ev::Toast(format!("Couldn't download {}: {e}", a.name))) } // (empty: you closed the window that asks where)
                    });
                }
                Fetch::File(id, a, false) => {
                    let stored = a.url.rsplit('/').next().unwrap_or("");
                    if !a.url.starts_with("/api/files/") || stored.is_empty() { continue; }
                    let got = http.raw("GET", &format!("/api/files/{}", pct(stored)), None).map_err(|e| e.msg).and_then(|r| if r.status == 200 { Ok(r.body) } else { Err(format!("HTTP {}", r.status)) });
                    match got.and_then(|b| match &a.key { None => Ok(b), Some(k) => e2ee::open_file(k, a.size.max(0) as usize, &b).ok_or("it didn't decrypt (tampered with?)".into()) }) { Ok(d) => emit(Ev::File(id, d)), Err(e) => log!("file {}: {e}", a.name) }
                }
            }
        }
    });
    tx
}

/// Files being sent go one after another, on their own thread.
fn uploader(base: &str, token: &str, limit: u64) -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    let (base, token) = (net::normalise(base), token.to_string());
    let _ = std::thread::Builder::new().name("upload".into()).spawn(move || for j in rx {
        if j.stop.load(std::sync::atomic::Ordering::Relaxed) { continue; }
        let id = j.id;
        let (mut j, mut temp) = (j, None);
        if let (Source::File(p), true) = (&j.src, files::mime_of(&j.name).starts_with("video/") || j.name.to_lowercase().ends_with(".mkv")) {
            match video::convert(p, &j.stop, &|p| emit(Ev::Converting(id, p))) {
                Ok(None) => {}
                Ok(Some(p)) => { j.name = p.file_name().unwrap_or_default().to_string_lossy().into(); temp = p.parent().map(|d| d.to_path_buf()); j.src = Source::File(p); }
                Err(e) if e == "cancelled" => continue,
                Err(e) => log!("video: {e}; sent as it is"),
            }
        }
        let r = files::upload(&base, &token, &j, limit, &|p| emit(Ev::Progress(id, p)));
        if let Some(d) = temp { let _ = std::fs::remove_dir_all(d); }
        emit(match r {
            Ok(m) => Ev::Uploaded(id, m),
            Err(f) => Ev::UploadFailed { id, short: f.short, why: if f.why.starts_with('“') { f.why } else { format!("“{}” didn't upload: {}", j.name, f.why) } },
        });
    });
    tx
}

/// Where the other threads' events go (set once, by the window).
pub static EMIT: std::sync::OnceLock<Box<dyn Fn(Ev) + Send + Sync>> = std::sync::OnceLock::new();
fn emit(e: Ev) { if let Some(f) = EMIT.get() { f(e) } }

/// A new, empty file in Downloads to save `name` as.
fn save_place(name: &str) -> Res<std::path::PathBuf> {
    let dir = prefs::downloads().0;
    // Only ever a plain file name in that folder, and never over another file.
    let name: String = name.chars().map(|c| if c == '/' || c == '\0' || c.is_control() { '_' } else { c }).collect();
    let name = name.trim_start_matches('.').trim();
    let name = if name.is_empty() { "file" } else { name };
    if prefs::ask_where() { return crate::ui::pick::save(&dir, name)?.ok_or(String::new()); }
    let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) if !s.is_empty() => (s, format!(".{e}")), _ => (name, String::new()) };
    for n in 0..1000 {
        let p = dir.join(if n == 0 { name.to_string() } else { format!("{stem} ({n}){ext}") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(_) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("too many files with that name".into())
}
