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
use crate::lanes::{Came, Lanes, Listed};
use crate::search::{Query, Want};
use crate::{bots, cloud, jobj, log, prefs, preview, remember, video};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod list;
mod voice;
pub use list::Page;
pub use crate::call::crypt::With;
pub use voice::{Calls, Now, Stage};

pub const HISTORY_PAGE: usize = 50;

// ── What goes back and forth ─────────────────────────────────────────────────

pub enum Cmd {
    Unlock { slug: String, pass: String, keep: bool },
    Create { name: String, pass: String, keep: bool },
    /// Brings an account in from its key (a file or a folder).
    Import { from: std::path::PathBuf, pass: String, keep: bool },
    /// Signing in with an online account: with its password, or its recovery
    /// key and a new one. `stop` gives up waiting for the email.
    Online_ { user: String, pass: String, recovery: String, keep: bool, stop: Arc<AtomicBool> },
    SignedIn(Box<Res<Identity>>, bool),
    /// Puts this account online: answered with Ev::Recovery.
    GoOnline { name: String, email: String, pass: String },
    /// Something that's synced has changed (or just sync).
    Sync,
    Synced(Res<cloud::Took>),
    LogOut,
    Connect { domain: String, key: String },
    Disconnect,
    RemoveServer(String),
    /// The servers in their new order, by address.
    OrderServers(Vec<String>),
    /// A picture for the server: its bytes as they are.
    Put { what: &'static str, note: String, path: String, mime: &'static str, body: Vec<u8> },
    /// The channels, again.
    Rooms,
    /// Leaves the server on screen for good.
    LeaveServer,
    /// Of the servers every account here shared: these are this one's (None: none are).
    OldServers(Option<Vec<String>>),
    Open(String),
    Older { board: String, before: String },
    /// Files are descriptions from Ev::Uploaded. Answered with Sent or
    /// SendFailed, with the same tag.
    Send { tag: u64, board: String, text: String, reply: String, files: Vec<Json> },
    /// A link preview for a message that's waiting for one.
    Previewed(u64, Option<Json>),
    Upload { id: u64, name: String, src: Source, stop: Arc<AtomicBool> },
    Edit { id: String, board: String, text: String },
    Delete(String),
    React { id: String, emoji: String, on: bool },
    Typing(bool),
    Presence(String),
    Picture(String),
    EmojiPicture(String),
    File { id: String, meta: Att },
    /// Just the first `most` bytes of one.
    Peek { id: String, meta: Att, most: u64 },
    /// Downloads a file: told about with Ev::Download.
    Save { id: u64, meta: Att, stop: Arc<AtomicBool> },
    /// Messages either side of one, the ones pinned, and the next ones.
    Around { board: String, id: String },
    Pins(String),
    /// Finds messages; each Ev::Found is a step, until there are `want`
    /// more or it's been through everything.
    Search { q: Query, want: usize },
    SearchMore(usize),
    SearchStop,
    SearchPage(u64, Result<Json, String>),
    /// Plugins: a command typed, a click in a panel, blocking one.
    Command { plugin: String, command: String, args: Json, board: String },
    Click { plugin: String, action: String, value: String, board: String },
    Block(String, bool),
    /// What's known of the key behind someone: Ev::Identity.
    Who(String),
    /// Your own status line: (text, emoji, when it ends or "").
    Custom(String, String, String),
    Sticker(String),
    /// A picture from the web, for a link to one.
    Web(String),
    Ws(u64, ws::Event),
    /// Makes an attached file readable here, for playing: answered with Ev::Media.
    Media { key: String, meta: Att },
    /// The connection's panel is open (or not): time the server more often.
    Watch(bool),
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
    /// Calls: join a channel's (leaving any other), leave, set (muted,
    /// deafened), which microphone and speakers, hear yourself.
    Join(String),
    Leave,
    /// (For the checks: a file of H.264, as your camera or screen.)
    SendFile(Vec<u8>, bool, f64),
    /// Someone's shared screen: at most this many lines, and pictures a second (0: as it's shared).
    WatchScreen { who: String, on: bool, most: (i64, i64) },
    Mute(bool, bool),
    /// Your camera, on (with these settings) or off; and only for you to see, in settings.
    Camera(Option<crate::call::camera::Want>), CameraLook(Option<crate::call::camera::Want>), CameraLooked(u64, crate::call::camera::State),
    /// Share your screen or a window, or stop; and its sound, on or off.
    Share(Option<crate::share::Want>), ShareSound(bool),
    Devices(String, String),
    MicTest(bool),
    /// The signed member list: look again, or do something about it
    /// (answered with Ev::Answer "list", with what it was as the note).
    Look,
    Viewed(u64, Json),
    List(&'static str, Json),
    Call(u64, crate::call::Ev),
}

pub enum Ev {
    Accounts { list: Vec<Summary>, active: Option<String> },
    Unlocked(String),
    Failed(String),
    LoggedOut,
    /// This account's, and those it's offered from the old list.
    Servers(Vec<Server>, Vec<Server>),
    Connecting(String),
    ConnectFailed(String),
    Connected { domain: String, name: String, me: String },
    Dropped,
    /// Where an attached file can be read, if it can.
    Media(String, Option<String>),
    /// How long the server took to answer (ms; None: it hasn't), and what protects the connection.
    Ping(Option<f64>), Secure(crate::net::tls::Security),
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
    Voice(Calls),
    List(Box<Page>),
    /// The call you're in, if you are; you're (muted, deafened); someone
    /// started or stopped talking; a moderator moved you.
    Call(Option<Now>),
    /// A new picture of someone's camera or screen (call/video.rs has it).
    Frame,
    /// Your camera's on, or off (and why, if it wasn't you); and the one in settings.
    Camera(crate::call::camera::State), CameraLook(crate::call::camera::State),
    /// How sharing your screen goes, and who's watching it.
    Share(crate::share::State), Viewers(Vec<String>),
    Mute(bool, bool),
    Speaking(String, bool),
    Moved { by: String, to: String },
    Sound(&'static str),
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
    /// An email has gone to (partly hidden) this address, to confirm a
    /// sign-in on a new computer.
    Waiting(String),
    /// The recovery key, to be shown once.
    Recovery(Res<String>),
    /// The account was synced: what changed here.
    Synced(Res<cloud::Took>),
    Around { board: String, id: String, msgs: Vec<Msg> },
    Pins { board: String, msgs: Vec<Msg> },
    Found(Found),
    Plugins(Json),
    /// A plugin's answer, just for you: (plugin, channel, text, an error).
    Reply(String, String, String, bool),
    Notice(Notice),
    Stickers(Vec<Emoji>),
    StickerPicture(String, Vec<u8>),
    Web(String, Vec<u8>),
    /// The start of a file (or all of it), and how big it is.
    Peeked(String, Att, Result<(Vec<u8>, u64), String>),
    Identity(String, Json),
    Download { id: u64, state: Load },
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

/// How a search is going.
#[derive(Default)]
pub struct Found { pub no: u64, pub msgs: Vec<Msg>, pub searched: usize, /** How many there are to go through (-1: the server can't say). */ pub total: i64, /** When the oldest so far was sent. */ pub oldest: i64, /** Whether it's still going, and whether that was everything. */ pub busy: bool, pub done: bool, pub problem: String }
/// Something a plugin said to a whole channel.
#[derive(Clone, Debug)]
pub struct Notice { pub plugin: String, pub board: String, pub id: String, pub text: String, pub at: i64 }
/// Where a download's got to.
#[derive(Clone, Debug, PartialEq)]
pub enum Load { Place(std::path::PathBuf), Got(u64, u64), Done, Failed(String), /** You closed the window that asks where. */ Dropped }
/// A link's preview, from inside the message that has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview { pub url: String, pub title: String, pub desc: String, pub site: String, pub kind: String, pub image: Option<Arc<Vec<u8>>> }

/// One of the server's own emoji (or stickers).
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
    pub preview: Option<Preview>,
}
impl Msg {
    /// Said by the server: someone's joined, or left.
    pub fn system(&self) -> bool { matches!(self.kind.as_str(), "join" | "leave") }
}

#[derive(Clone, Debug, Default)]
pub struct Person { /** The window they're sharing in a call, if they say. */ pub sharing: String, pub user: String, pub nick: String, /** The nickname set on this server, if any. */ pub server_nick: String, pub online: bool, pub idle: bool, pub mobile: bool, /** What they're doing: custom status (and its emoji), or the game. */ pub line: String, pub emoji: String, pub game: String, pub since: String, pub bot: bool }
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
struct List { state: ListState, problem: String, r: Option<Roster>, entries: Vec<Entry>, last: i64, pin: Json, forks: HashSet<String>, fetch_bad: bool, proposals: Vec<roster::Proposal> }

#[derive(Default, Clone)]
struct Device { status: String, game: String, since: String, custom: String, emoji: String, custom_at: String, call: bool, mobile: bool, sharing: String }

struct Live {
    no: u64,
    domain: String,
    me: String,
    http: Http,
    ws: Option<ws::Ws>,
    fetch: Sender<Fetch>,
    upload: Sender<Job>, /** The biggest file that may be sent. */ most: Arc<std::sync::atomic::AtomicU64>,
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
    lanes: Lanes,
    plugins_at: Option<Instant>,
    search: Option<Hunt>,
    web: String,
    calls: Calls,
    /// Channels' names, and whether they're for talking in.
    names: HashMap<String, (String, bool)>,
    owner: String,
    /// What the server says of who sees what, for the member list's page.
    view: list::View, view_at: Option<Instant>, tidied: HashSet<String>, want_strict: bool,
    /// Whether the server carries ML-DSA signatures.
    pq: bool,
    /// What came while another server was on screen.
    missed: Vec<Json>,
}

/// A search under way.
struct Hunt { no: u64, want: Want, filters: String, ask: Sender<String>, cursor: String, goal: usize, found: usize, searched: usize, total: i64, oldest: i64, stopped: bool, done: bool, asking: bool }

/// A message waiting its turn behind one whose link is being looked at.
struct Queued { tag: u64, /** The window's own number for it. */ ui: u64, board: String, text: String, reply: String, files: Vec<Json>, preview: Option<Option<Json>>, until: Instant }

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
    /// The window you're sharing, for your status.
    sharing: String,
    next_no: u64,
    /// Someone's looking at how quickly the server answers.
    watched: bool,
    queue: VecDeque<Queued>,
    sync_at: Option<Instant>,
    syncing: bool,
    /// People whose key has changed while this has been running.
    changed: HashSet<(String, String)>,
    voice: voice::Voice,
    /// The call's server, while another one's on screen. Whatever it needs
    /// is done with the two swapped (`behind`), and the window only hears of
    /// it what's about the call.
    away: Option<Live>,
    behind: bool,
}

/// An invite link, taken apart: https://server/invite/CODE, and after a "#"
/// (so it never reaches a server) the member list's secret and the server's
/// certificate.
#[derive(Debug, PartialEq, Default, Clone)]
pub struct Invite { pub base: String, pub code: String, pub secret: String, pub cert: String }
pub fn invite(t: &str) -> Option<Invite> {
    let t = t.trim();
    let head = t.get(..8).filter(|h| h.eq_ignore_ascii_case("https://")).map(|_| 8).or(t.get(..7).filter(|h| h.eq_ignore_ascii_case("http://")).map(|_| 7))?;
    let (host, rest) = t[head..].split_once('/')?;
    let (code, after) = rest.strip_prefix("invite/")?.split_once('#').unwrap_or((rest.strip_prefix("invite/")?, ""));
    let code = code.trim_end_matches('/');
    if host.is_empty() || host.contains(char::is_whitespace) || !(6..=32).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_alphanumeric()) { return None; }
    let mut i = Invite { base: format!("{}{host}", &t[..head]), code: code.into(), ..Default::default() };
    for kv in after.split('&').filter(|x| !x.is_empty()) {
        let (k, v) = kv.split_once('=')?;
        if v.len() != 43 || !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') { return None; }
        match k { "k" | "K" => i.secret = v.into(), "c" | "C" => i.cert = v.into(), _ => return None }
    }
    Some(i)
}
#[cfg(test)]
#[test]
fn invite_links() {
    let k = "a".repeat(42) + "_";
    let i = invite(&format!(" https://Chat.example.com:7070/invite/AbCd1234/#k={k}&c={k} ")).unwrap();
    assert_eq!((i.base.as_str(), i.code.as_str(), &i.secret, &i.cert), ("https://Chat.example.com:7070", "AbCd1234", &k, &k));
    assert!(invite("https://a/invite/abcdef").is_some_and(|i| i.secret.is_empty()));
    for t in ["https://a/invite/abc", "https://a/invites/abcdef", "ftp://a/invite/abcdef", "https://a/invite/abcdef#k=short", "a.example.com", "https:///invite/abcdef", "é"] { assert!(invite(t).is_none(), "{t}"); }
}

pub fn start(ui: Box<dyn Fn(Ev) + Send>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let mut core = Core { rx, tx: tx.clone(), ui, id: None, pins: Pins::load(), live: None, presence: "online".into(), game: Default::default(), sharing: String::new(), next_no: 0, watched: false, queue: VecDeque::new(), sync_at: None, syncing: false, changed: HashSet::new(), voice: Default::default(), away: None, behind: false };
    std::thread::Builder::new().name("core".into()).spawn(move || core.run()).expect("no thread");
    tx
}

const LOCKED: &str = "🔒 Encrypted message — waiting for someone in this channel to share its key with you";
const BROKEN: &str = "🔒 This message couldn’t be decrypted";
const NO_KEY: &str = "couldn't encrypt the message: ";

impl Core {
    fn ui(&self, e: Ev) { if !self.behind || matches!(e, Ev::Call(_) | Ev::Camera(_) | Ev::Share(_) | Ev::Viewers(_) | Ev::Mute(..) | Ev::Sound(_) | Ev::Toast(_) | Ev::Moved { .. }) { (self.ui)(e) } }
    fn accounts(&self) { self.ui(Ev::Accounts { list: account::list(), active: account::active() }) }

    // ── Two servers ──────────────────────────────────────────────────────────

    /// Does something as the call's server, which is off screen.
    fn behind<T>(&mut self, f: impl FnOnce(&mut Core) -> T) -> T {
        self.swap(true);
        let r = f(self);
        if self.live.is_none() && self.voice.in_one() {
            self.hang_up(false);
            self.ui(Ev::Toast("You were taken off the call's server, so you've left the call".into()));
        }
        self.swap(false);
        if !self.voice.in_one() { self.away = None; } // nothing to stay for
        r
    }
    fn swap(&mut self, behind: bool) {
        std::mem::swap(&mut self.live, &mut self.away);
        self.behind = behind;
        self.pins.server_pq = self.live.as_ref().is_some_and(|l| l.pq);
    }
    /// Does something as whichever server the call's on.
    fn on_call(&mut self, f: impl FnOnce(&mut Core)) { if self.away.is_some() { self.behind(f) } else { f(self) } }
    /// Whether the call, if there is one, is on the server being dealt with.
    fn call_is_here(&self) -> bool { self.behind || self.away.is_none() }

    /// Another server's been picked: the one with the call is kept, off
    /// screen. False if it's the call's own server, which is simply shown
    /// again.
    fn step_away(&mut self, to: &str) -> bool {
        let same = |l: &Live| net::host_port(&net::normalise(&l.domain)).eq_ignore_ascii_case(&net::host_port(&net::normalise(to)));
        if self.away.as_ref().is_some_and(same) { self.come_back(); return false; }
        if self.away.is_none() && self.voice.in_one() {
            if self.live.as_ref().is_some_and(same) { self.hang_up(true); } else { self.away = self.live.take(); }
        }
        true
    }
    /// Shows the call's server again. It's been connected all along: there's
    /// no signing in, only what wasn't kept up with to fetch.
    fn come_back(&mut self) {
        self.live = self.away.take();
        let Some(l) = &mut self.live else { return };
        self.pins.server_pq = l.pq;
        l.cur.clear();
        let (domain, me, off, missed) = (l.domain.clone(), l.me.clone(), l.ws.is_none(), std::mem::take(&mut l.missed));
        let info = l.http.get("/api/info").unwrap_or_default();
        l.plugins_at = Some(Instant::now() + Duration::from_millis(200));
        let name = account::servers(self.slug()).into_iter().find(|s| s.domain == domain).map(|s| s.name).unwrap_or(domain.clone());
        self.ui(Ev::Connected { domain, name, me });
        self.secure();
        self.ui(Ev::Info(info));
        self.rooms();
        self.emojis();
        self.stickers();
        self.show_people();
        let l = self.live.as_ref().unwrap();
        self.ui(Ev::Voice(l.calls.clone()));
        if l.list.state == ListState::Replaced { self.ui(Ev::Warning(capital(&l.list.problem))); }
        self.call_shown_again();
        for j in missed { self.message(&j); }
        if off { self.ui(Ev::Dropped); }
    }

    fn run(&mut self) {
        self.accounts();
        if let Some(s) = account::active() { match remember::load(&s) {
            Ok(id) => self.signed_in(Ok(id), true),
            Err(remember::No::Later(w)) => self.ui(Ev::Toast(format!("You're asked for your passphrase this once: {w}"))),
            Err(_) => {}
        } }
        loop {
            let live = [&self.live, &self.away].into_iter().flatten().flat_map(|l| [l.share_at, l.list_at, l.people_at, l.back_at, l.plugins_at, l.view_at, Some(l.tick_at), Some(l.presence_at)]).flatten().min();
            let wait = [live, self.sync_at, self.queue.front().map(|q| q.until), self.call_due()].into_iter().flatten().min().map_or(Duration::from_secs(3600), |t| t.saturating_duration_since(Instant::now()));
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
            Cmd::Unlock { slug, pass, keep } => { let r = account::unlock(&slug, &pass); self.signed_in(r, keep) }
            Cmd::Import { from, pass, keep } => { let r = account::import(&from, &pass); if r.is_ok() { self.accounts(); } self.signed_in(r, keep) }
            Cmd::Create { name, pass, keep } => { let r = account::create(&name, &pass); self.signed_in(r, keep) }
            Cmd::Online_ { user, pass, recovery, keep, stop } => {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let r = if recovery.is_empty() { cloud::sign_in(&user, &pass, &|e| emit(Ev::Waiting(e.into())), &|| stop.load(Relaxed)) } else { cloud::recover(&user, &recovery, &pass).map(|(id, key)| { emit(Ev::Recovery(Ok(key))); id }) };
                    let _ = tx.send(Cmd::SignedIn(Box::new(r), keep));
                });
            }
            Cmd::SignedIn(r, keep) => { self.accounts(); self.signed_in(*r, keep) }
            Cmd::GoOnline { name, email, pass } => if let Some(id) = &self.id {
                let (id, tx) = (Identity::new(&id.username, id.seed), self.tx.clone());
                std::thread::spawn(move || { let r = cloud::link(&id, &name, &email, &pass); emit(Ev::Recovery(r.map_err(|e| capital(&e)))); let _ = tx.send(Cmd::Sync); });
            },
            Cmd::Sync => if self.id.as_ref().is_some_and(|i| !cloud::state(&i.id[..16]).is_null()) { self.sync_at = Some(Instant::now() + Duration::from_secs(4)); },
            Cmd::Synced(r) => {
                self.syncing = false;
                match &r {
                    Ok(t) => {
                        if t.name { if let Some(id) = &mut self.id { id.username = account::meta(&id.id[..16]).s("username"); } }
                        if t.servers { self.show_servers(); }
                        if t.pfp || t.profile { self.announce(); }
                        self.sync_at = self.sync_at.or(Some(Instant::now() + Duration::from_secs(300))); // what other computers change
                    }
                    Err(e) => { log!("cloud: {e}"); self.sync_at = Some(Instant::now() + Duration::from_secs(300)); }
                }
                self.ui(Ev::Synced(r));
            }
            Cmd::LogOut => {
                self.on_call(|s| s.hang_up(true));
                if let Some(id) = &self.id { remember::forget(&id.id[..16]); }
                self.live = None; self.id = None; self.sync_at = None; self.queue.clear();
                self.ui(Ev::LoggedOut); self.accounts();
            }
            Cmd::Custom(text, emoji, expires) => {
                let (t, e) = (clean(&text), emoji.trim().to_string());
                let r = prefs::change_window(|j| if t.is_empty() && e.is_empty() { j.remove("custom_status") } else { j.set("custom_status", jobj! { "text": t, "emoji": e, "expires": expires, "set_at": util::rfc3339(now()) }); });
                if let Err(e) = r { self.ui(Ev::Toast(format!("Couldn't save that: {e}"))); }
                if let Some(l) = &mut self.live { l.presence_at = Instant::now() + Duration::from_millis(400); }
            }
            Cmd::Previewed(tag, p) => { if let Some(q) = self.queue.iter_mut().find(|q| q.tag == tag) { q.preview = Some(p); } self.flush(); }
            Cmd::Connect { domain, key } => {
                let inv = invite(&domain);
                let shown = self.live.is_some();
                if !self.step_away(inv.as_ref().map_or(&domain, |i| &i.base)) { return; }
                self.ui(Ev::Connecting(domain.clone()));
                let r = match &inv { Some(i) => { tls::expect(&i.base, &i.cert); self.connect(&i.base, "", &i.code) } None => self.connect(&domain, &key, "") };
                match r { Err(e) => { self.ui(Ev::ConnectFailed(e.msg)); if shown && self.live.is_none() && self.away.is_some() { self.come_back(); } } Ok(()) => if let Some(i) = inv.filter(|i| !i.secret.is_empty()) { self.join_list(i.secret) } }
            }
            Cmd::Disconnect => { if self.in_call() && self.away.is_none() { self.away = self.live.take(); } self.live = None; self.ui(Ev::Left); self.show_servers(); }
            Cmd::OldServers(which) => {
                match which { Some(v) => account::take_old_servers(self.slug(), &v), None => account::no_old_servers(self.slug()) }
                self.show_servers();
                self.cmd(Cmd::Sync);
            }
            Cmd::LeaveServer => {
                let Some(l) = &mut self.live else { return };
                let domain = l.domain.clone();
                if let Err(e) = l.http.json("POST", "/api/leave", Some(&jobj! {})) {
                    let why = if e.status() == 404 { "this server needs updating before you can leave it — you can still remove it from your list".into() } else { e.msg };
                    return self.ui(Ev::Answer { what: "leave-server", note: domain, got: Err(capital(&why)) });
                }
                // (It says we've been taken off, too, but by then it's gone from here.)
                if self.in_call() { self.hang_up(false); }
                self.live = None;
                account::remove_server(self.slug(), &domain);
                self.ui(Ev::Answer { what: "leave-server", note: domain, got: Ok(Json::Null) });
                self.ui(Ev::Left);
                self.show_servers();
                self.cmd(Cmd::Sync);
            }
            Cmd::OrderServers(v) => { account::order_servers(self.slug(), &v); self.show_servers(); self.cmd(Cmd::Sync); }
            Cmd::RemoveServer(d) => { account::remove_server(self.slug(), &d); self.show_servers(); self.cmd(Cmd::Sync); }
            Cmd::Game(g) => {
                self.game = (g, util::rfc3339(util::now()));
                let sealed = self.live.as_ref().is_some_and(|l| l.sealed_presence);
                if sealed { self.live.as_mut().unwrap().presence_at = Instant::now() + Duration::from_millis(700); } else { let _ = self.send(jobj! { "type": "set_activity", "game": &self.game.0 }); }
            }
            Cmd::Watch(on) => { self.watched = on; self.watch(); }
            Cmd::Say(j) => { if let Err(e) = self.send(j) { self.ui(Ev::Toast(capital(&e))); } }
            Cmd::Renamed(n) => if let Some(id) = &mut self.id { id.username = n; },
            Cmd::EditServer { old, domain, key, name } => {
                let got = account::edit_server(self.slug(), &old, &domain, &key, &name).map(|_| Json::Null);
                self.show_servers();
                self.ui(Ev::Answer { what: "edit-server", note: old, got });
                self.cmd(Cmd::Sync);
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
            Cmd::Join(b) => if let Err(e) = self.join(&b) { self.ui(Ev::Toast(capital(&e))); },
            Cmd::Leave => self.on_call(|s| s.hang_up(true)),
            Cmd::SendFile(f, screen, fps) => { if let Some(c) = self.voice.call() { c.send_file(f, screen, fps); } }
            Cmd::WatchScreen { who, on, most } => self.on_call(|s| s.watch_screen(&who, on, most)),
            Cmd::Camera(w) => self.on_call(|s| s.camera(w)),
            Cmd::Share(w) => self.on_call(|s| s.share(w)),
            Cmd::ShareSound(on) => self.on_call(|s| s.share_sound(on)),
            Cmd::CameraLook(w) => self.camera_look(w),
            Cmd::CameraLooked(n, s) => self.camera_looked(n, s),
            Cmd::Mute(m, d) => self.on_call(|s| s.mute(m, d)),
            Cmd::Devices(m, s) => self.sound_devices(m, s),
            Cmd::MicTest(on) => self.mic_test(on),
            Cmd::Call(no, e) => self.on_call(|s| s.call_event(no, e)),
            Cmd::Look => { self.refresh_list(); self.look(); }
            Cmd::Viewed(no, j) => self.view_came(no, &j),
            Cmd::List(what, a) => { let got = self.list_do(what, &a).map_err(|e| capital(&e)); self.ui(Ev::Answer { what: "list", note: what.into(), got }); self.look(); }
            Cmd::Presence(p) => { self.presence = p; if let Some(l) = &mut self.live { l.presence_at = Instant::now() + Duration::from_millis(500 + crypto::random_n::<1>()[0] as u64 * 8); } }
            Cmd::Ws(no, ev) => {
                if self.away.as_ref().is_some_and(|l| l.no == no) { return self.behind(|s| match ev { ws::Event::Text(t) => if let Some(j) = Json::parse(&t) { s.message(&j) }, ws::Event::Pong(_) => {} ws::Event::Closed => s.dropped() }); }
                if self.live.as_ref().is_none_or(|l| l.no != no) { return; } // a server switched away from
                match ev {
                    ws::Event::Text(t) => if let Some(j) = Json::parse(&t) { self.message(&j) },
                    ws::Event::Pong(ms) => self.ui(Ev::Ping(ms)),
                    ws::Event::Closed => self.dropped(),
                }
            }
            Cmd::Send { tag, board, text, reply, files } => {
                // A link's page is looked at first (from here: the server
                // never sees it), and whatever's sent meanwhile waits its turn.
                let link = crate::ui::find_links(&text).into_iter().next().map(|l| l.1).filter(|u| self.live.as_ref().is_some_and(|l| l.ws.is_some() && !u.starts_with(&l.web)) && !u.contains("/invite/"));
                let on = link.is_some() && self.id.as_ref().is_some_and(|i| prefs::client(&i.id[..16]).b("linkPreviews"));
                self.next_no += 1;
                let no = self.next_no;
                if on { let tx = self.tx.clone(); std::thread::spawn(move || { let _ = tx.send(Cmd::Previewed(no, preview::make(&link.unwrap()))); }); }
                self.queue.push_back(Queued { tag: no, ui: tag, board, text, reply, files, preview: if on { None } else { Some(None) }, until: Instant::now() + Duration::from_secs(if on { 6 } else { 0 }) });
                self.flush();
            }
            Cmd::Upload { id, name, src, stop } => match &self.live {
                Some(l) if l.ws.is_some() => { let _ = l.upload.send(Job { id, name, src, stop }); }
                _ => self.ui(Ev::UploadFailed { id, short: "No connection", why: "Not connected".into() }),
            },
            c => if let Err(e) = self.on_server(c) { self.ui(Ev::Toast(capital(&e))); }
        }
    }

    /// Sends what's ready, in the order it was written.
    fn flush(&mut self) {
        while self.queue.front().is_some_and(|q| q.preview.is_some() || q.until <= Instant::now()) {
            let q = self.queue.pop_front().unwrap();
            let r = self.send_message(&q.board, &q.text, &q.reply, q.files, q.preview.flatten());
            self.ui(match r { Ok(()) => Ev::Sent(q.ui), Err(e) => Ev::SendFailed { tag: q.ui, why: capital(&e) } });
        }
    }

    /// The account that's signed in ("": none).
    fn slug(&self) -> &str { self.id.as_ref().map_or("", |i| &i.id[..16]) }
    fn show_servers(&self) { let s = self.slug(); self.ui(Ev::Servers(account::servers(s), account::old_servers(s))); }

    fn signed_in(&mut self, r: Res<Identity>, keep: bool) {
        match r {
            Ok(id) => {
                if !keep { remember::forget(&id.id[..16]); } else if !remember::has(&id.id[..16]) { if let Err(e) = remember::save(&id) { self.ui(Ev::Toast(capital(&e))); } }
                if !cloud::state(&id.id[..16]).is_null() { self.sync_at = Some(Instant::now()); }
                self.ui(Ev::Slug(id.id.clone())); self.ui(Ev::Unlocked(id.username.clone())); self.id = Some(id); self.show_servers(); }
            Err(e) => self.ui(Ev::Failed(capital(&e))),
        }
    }

    /// Timers that have come due.
    fn due(&mut self) {
        self.flush();
        self.on_call(Core::call_timers);
        if !self.syncing && self.sync_at.is_some_and(|t| t <= Instant::now()) {
            self.sync_at = None;
            if let Some(id) = &self.id {
                self.syncing = true;
                let (id, tx) = (Identity::new(&id.username, id.seed), self.tx.clone());
                std::thread::spawn(move || { let _ = tx.send(Cmd::Synced(cloud::sync(&id))); });
            }
        }
        self.live_due();
        if self.away.is_some() { self.behind(Core::live_due); }
    }
    fn live_due(&mut self) {
        let Some(l) = &mut self.live else { return };
        let t = Instant::now();
        let hit = |x: &mut Option<Instant>| x.is_some_and(|a| a <= t).then(|| *x = None).is_some();
        if hit(&mut l.back_at) { return self.reconnect(); }
        if l.ws.is_none() { l.tick_at = t + Duration::from_secs(60); l.presence_at = l.tick_at; (l.share_at, l.list_at) = (None, None); return; }
        let (share, list, people, plugins, view) = (hit(&mut l.share_at), hit(&mut l.list_at), hit(&mut l.people_at), hit(&mut l.plugins_at), hit(&mut l.view_at));
        let tick = l.tick_at <= t;
        if tick { l.tick_at = t + Duration::from_secs(60); }
        let presence = l.presence_at <= t;
        if presence { l.presence_at = t + Duration::from_secs(60); }
        if list { self.refresh_list(); }
        if share || tick { self.share_keys(); }
        if share { self.retry_locked(); }
        if presence { self.publish_presence(); }
        if people { self.show_people(); }
        if view { self.look(); }
        if plugins { self.plugins(); }
        if tick { let v = self.live.as_mut().map(|l| l.lanes.pings()).unwrap_or_default(); for m in v { let _ = self.send(m); } }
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

    fn connect(&mut self, domain: &str, key: &str, code: &str) -> Result<(), NetErr> {
        let Some(id) = &self.id else { return Err(NetErr::new(Kind::Network, "no account unlocked")) };
        let _pin = tls::allow_pinning(&net::host_port(domain));
        let base = self.secure_base(domain)?;
        let _pin2 = tls::allow_pinning(&net::host_port(&base));
        let mut domain = domain.trim().trim_end_matches('/').to_string();
        if !base.eq_ignore_ascii_case(&net::normalise(&domain)) { account::rename_server(self.slug(), &domain, &base); domain = base.clone(); }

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
            if !code.is_empty() { b.set("invite", code); }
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
        let pq = self.pins.server_pq;
        account::note_server(self.slug(), &domain, key, &name, &me);
        let scope = format!("{domain}|{}", id.id);
        let t = Instant::now();
        // Back on the same server: what's already open stays.
        let old = self.live.take().filter(|l| l.domain == domain);
        self.next_no += 1;
        let mut lanes = Lanes::new(&domain);
        if let Some(o) = &old { lanes.plugins = o.lanes.plugins.clone(); lanes.plugins.iter_mut().for_each(|p| { p.set("connected", false); }); }
        let (calls, names, missed) = old.as_ref().map(|o| (o.calls.clone(), o.names.clone(), o.missed.clone())).unwrap_or_default();
        let (boards, cur, known, files, list) = match old {
            Some(l) => (l.boards, l.cur, l.known, l.files, l.list),
            None => (HashMap::new(), String::new(), HashMap::new(), HashMap::new(), List { state: ListState::Loading, problem: "checking the member list".into(), r: None, entries: vec![], last: 0, pin: list_pins().get(&scope).clone(), forks: HashSet::new(), fetch_bad: false, proposals: vec![] }),
        };
        let title = account::servers(self.slug()).into_iter().find(|s| s.domain == domain).map(|s| s.name).unwrap_or(name);
        let most = Arc::new(std::sync::atomic::AtomicU64::new(upload_limit(&info)));
        self.live = Some(Live {
            no, domain: domain.clone(), me: me.clone(), fetch: fetcher(&base, &token), upload: uploader(&base, &token, most.clone()), most, http, ws: Some(sock), sealed_presence, boards, locked: HashMap::new(), tried: HashMap::new(),
            cur, known, files, published: false, list, suspects: vec![], users: Json::Null, devices: HashMap::new(), first_seen: HashMap::new(),
            share_at: None, list_at: None, people_at: None, presence_at: t + Duration::from_millis(300), tick_at: t + Duration::from_secs(60), retry: 0, back_at: None, lanes, plugins_at: Some(t + Duration::from_millis(400)), search: None, web: base.clone(), calls, names, owner: info.s("owner"), view: Default::default(), view_at: None, tidied: HashSet::new(), want_strict: info.b("require_join_v2"), pq, missed,
        });
        self.show_servers();
        self.ui(Ev::Connected { domain, name: title, me });
        self.secure();
        self.ui(Ev::Info(info));
        self.announce();
        self.refresh_list();
        self.publish_key();
        self.rooms();
        self.emojis();
        self.stickers();
        let cur = self.live.as_ref().map(|l| l.cur.clone()).unwrap_or_default();
        if !cur.is_empty() { self.subscribe(&cur); }
        self.call_again();
        self.share_keys();
        Ok(())
    }

    fn secure(&self) { if let Some(w) = self.live.as_ref().and_then(|l| l.ws.as_ref()) { self.ui(Ev::Secure(w.1.clone())); } self.watch(); }
    fn watch(&self) { if let Some(w) = self.live.as_ref().and_then(|l| l.ws.as_ref()) { w.often(self.watched); } if let Some(w) = self.away.as_ref().and_then(|l| l.ws.as_ref()) { w.often(false); } }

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
        self.call_lost();
    }

    fn reconnect(&mut self) {
        let Some(l) = &self.live else { return };
        let (domain, retry) = (l.domain.clone(), l.retry + 1);
        let key = account::servers(self.slug()).into_iter().find(|s| s.domain == domain).map(|s| s.key).unwrap_or_default();
        if let Err(e) = self.connect(&domain, &key, "") {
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
        l.names = out.iter().flat_map(|r: &Room| r.boards.iter().map(|b| (b.id.clone(), (b.name.clone(), r.voice)))).collect();
        self.ui(Ev::Rooms(out));
        self.show_list();
        self.look_soon();
    }

    fn emojis(&mut self) {
        let Some(l) = &mut self.live else { return };
        let Ok(j) = l.http.get("/api/emojis") else { return }; // an older server has none
        let ok = |id: &str| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        self.ui(Ev::Emoji(j.arr().iter().map(|e| Emoji { id: e.s("id").to_lowercase(), name: e.s("name"), animated: e.b("animated"), hidden: e.b("hidden") }).filter(|e| ok(&e.id)).collect()));
    }

    fn stickers(&mut self) {
        let Some(l) = &mut self.live else { return };
        let Ok(j) = l.http.get("/api/stickers") else { return };
        let ok = |id: &str| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        self.ui(Ev::Stickers(j.arr().iter().map(|e| Emoji { id: e.s("id").to_lowercase(), name: e.s("name"), animated: e.b("animated"), hidden: e.b("hidden") }).filter(|e| ok(&e.id)).collect()));
    }

    // ── Plugins ──────────────────────────────────────────────────────────────

    fn plugins(&mut self) {
        let Some(l) = &mut self.live else { return };
        let Ok(j) = l.http.get("/api/plugins") else { return }; // an older server has none
        for id in l.lanes.listed(&j) { if let Err(e) = self.lane(&id) { log!("lanes: {id}: {e}"); } }
        self.show_plugins();
    }
    fn show_plugins(&self) { if let Some(l) = &self.live { self.ui(Ev::Plugins(l.lanes.shown())); } }
    /// Makes sure there's a lane to a plugin.
    fn lane(&mut self, id: &str) -> Res<()> {
        let (Some(l), Some(me)) = (&mut self.live, &self.id) else { return Err("not connected".into()) };
        let p = l.lanes.get(id).clone();
        if p.s("enc_key").is_empty() { // listed before it had published its key: look again
            if let Ok(j) = l.http.get("/api/plugins") { l.lanes.listed(&j); }
        }
        let p = l.lanes.get(id).clone();
        if !self.pins.lane_pq(p.get("public_key").str(), !p.s("pq_key").is_empty()) { return Err(format!("{}: its quantum-safe key is missing (it had one before) — not opening a lane", l.lanes.name(id))); }
        let (list, name) = (&l.list, l.me.clone());
        let m = l.lanes.lane(me, &name, id, |k| match list.state {
            ListState::Active => if list.r.as_ref().is_some_and(|r| r.members.get(k).is_some_and(|m| m.kind == "plugin")) { Listed::Plugin } else { Listed::NotPlugin },
            ListState::None => Listed::NoList, ListState::Loading => Listed::Loading, ListState::Replaced => Listed::Bad,
        })?;
        if let Some(m) = m { self.send(m)?; }
        Ok(())
    }
    /// Sends a command or click: sealed for a plugin that takes lanes.
    fn to_plugin(&mut self, id: &str, sealed: Json, open: Json, board: &str) -> Res<()> {
        if !self.live.as_ref().ok_or("not connected")?.lanes.uses(id)? { return self.send(open); }
        self.lane(id)?;
        let m = self.live.as_mut().unwrap().lanes.send(id, sealed, board).ok_or("the plugin isn't answering")?;
        self.send(m)
    }
    fn on_lane(&mut self, j: &Json) {
        for c in self.live.as_mut().unwrap().lanes.incoming(j) { match c {
            Came::Nothing => {}
            Came::Panel => self.show_plugins(),
            Came::Reply(p, b, t, e) => self.ui(Ev::Reply(p, b, t, e)),
            Came::Notice(plugin, board, id, text, at) => self.ui(Ev::Notice(Notice { plugin, board, id, text, at: if at > 0 { (at / 1000).min(now()) } else { now() } })),
            Came::Again(id, last) => match self.lane(&id) {
                Ok(()) => if let Some(m) = last.and_then(|t| self.live.as_mut().unwrap().lanes.send_raw(&id, t, true)) { let _ = self.send(m); },
                Err(e) => self.ui(Ev::Reply(id, String::new(), capital(&e), true)),
            },
        } }
    }

    // ── Searching ────────────────────────────────────────────────────────────

    fn search(&mut self, q: Query, goal: usize) {
        self.next_no += 1;
        let no = self.next_no;
        let Some(l) = &mut self.live else { return };
        let mut filters = String::new();
        let mut add = |k: &str, v: &str| if !v.is_empty() { filters += &format!("&{k}={}", pct(v)); };
        add("from", &q.from);
        add("has", &q.has.join(","));
        add("in", &q.channel);
        for (k, t) in [("after", q.after), ("before", q.before)] { if let Some(t) = t { add(k, &util::rfc3339(t)); } }
        // The pages come on a thread of their own; they're opened here.
        let (ask, asked) = channel::<String>();
        let (mut http, tx) = (Http::new(&l.http.base, &l.http.token), self.tx.clone());
        let _ = std::thread::Builder::new().name("search".into()).spawn(move || for p in asked { if tx.send(Cmd::SearchPage(no, http.get(&p).map_err(|e| e.msg))).is_err() { return; } });
        l.search = Some(Hunt { no, want: Want::new(&q), filters, ask, cursor: String::new(), goal, found: 0, searched: 0, total: -1, oldest: 0, stopped: false, done: false, asking: false });
        self.search_on();
    }
    /// Asks for the next page, if there's a reason to.
    fn search_on(&mut self) {
        let Some(h) = self.live.as_mut().and_then(|l| l.search.as_mut()) else { return };
        if h.asking || h.done || h.stopped || h.found >= h.goal { return; }
        h.asking = true;
        let first = h.cursor.is_empty();
        let _ = h.ask.send(format!("/api/search/scan?limit={}{}{}{}", if first { 100 } else { 500 }, h.filters, if first { "&count=1".into() } else { format!("&cursor={}", pct(&h.cursor)) }, ""));
    }
    fn search_page(&mut self, no: u64, r: Result<Json, String>) {
        let Some(h) = self.live.as_mut().and_then(|l| l.search.as_mut()).filter(|h| h.no == no) else { return }; // one that's been replaced
        h.asking = false;
        let j = match r { Ok(j) => j, Err(e) => { h.stopped = true; let f = Found { no, searched: h.searched, total: h.total, oldest: h.oldest, problem: e, ..Default::default() }; return self.ui(Ev::Found(f)); } };
        if !j.get("total").is_null() { h.total = j.i("total"); }
        let want = std::mem::replace(&mut h.want, Want::new(&Query::default()));
        let mut hits = vec![];
        let mut oldest = h.oldest;
        for m in j.get("messages").arr() {
            let id = m.s("id");
            let had = self.live.as_ref().unwrap().known.contains_key(&id);
            let o = self.open_msg(m);
            oldest = o.at;
            if want.finds(&o) { hits.push(o); } else if !had { let l = self.live.as_mut().unwrap(); l.known.remove(&id); l.files.remove(&id); } // a search through years of them doesn't keep them all
        }
        self.live.as_mut().unwrap().suspects.clear(); // (old messages, looked at out of order, prove nothing)
        let h = self.live.as_mut().unwrap().search.as_mut().unwrap();
        (h.want, h.oldest) = (want, oldest);
        h.searched += j.get("messages").arr().len();
        h.found += hits.len();
        h.cursor = j.s("next");
        h.done = h.cursor.is_empty() || j.get("messages").arr().is_empty();
        let busy = !h.done && !h.stopped && h.found < h.goal;
        let f = Found { no, msgs: hits, searched: h.searched, total: if h.done { h.searched as i64 } else { h.total }, oldest, busy, done: h.done, problem: String::new() };
        self.ui(Ev::Found(f));
        self.search_on();
    }

    fn send_message(&mut self, board: &str, text: &str, reply: &str, files: Vec<Json>, link: Option<Json>) -> Res<()> {
        if self.live.as_ref().is_none_or(|l| l.ws.is_none()) { return Err("not connected".into()); }
        // The server sees where each file is (to delete it with the message),
        // and nothing else about it.
        let plain: Vec<Json> = files.iter().map(|f| jobj! { "url": f.s("u"), "name": "encrypted", "mime": "application/octet-stream" }).collect();
        let content = self.seal(board, text, files, link)?;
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
                let content = self.seal(&board, &text, files, None)?;
                self.live.as_mut().unwrap().http.json("PATCH", &format!("/api/messages/{}", pct(&id)), Some(&jobj! { "content": content }))?;
            }
            Cmd::Delete(id) => { l.http.json("DELETE", &format!("/api/messages/{}", pct(&id)), None)?; }
            Cmd::React { id, emoji, on } => { l.http.json("POST", &format!("/api/messages/{}/reactions", pct(&id)), Some(&jobj! { "emoji": emoji, "on": on }))?; }
            Cmd::Api { what, note, method, path, body } => {
                let got = l.http.json(method, &path, body.as_ref()).map_err(|e| if e.status() == 404 && e.msg == "HTTP 404" { "this server needs updating for that".into() } else { e.msg });
                self.ui(Ev::Answer { what, note, got });
            }
            Cmd::Put { what, note, path, mime, body } => {
                let got = l.http.raw("POST", &path, Some((mime, &body))).map_err(|e| e.msg).and_then(|r| {
                    let j = Json::parse(&String::from_utf8_lossy(&r.body)).unwrap_or_default();
                    if r.status < 400 { Ok(j) } else if r.status == 404 && j.s("error").is_empty() { Err("this server needs updating for that".into()) } else if r.status == 413 { Err("the picture’s too big for this server".into()) } else { Err(Some(j.s("error")).filter(|e| !e.is_empty()).unwrap_or(format!("HTTP {}", r.status))) }
                });
                self.ui(Ev::Answer { what, note, got });
            }
            Cmd::Rooms => self.rooms(),
            Cmd::Blob { what, note, path } => { let _ = l.fetch.send(Fetch::Blob(what, note, path)); }
            Cmd::Zip(v) => { let _ = l.fetch.send(Fetch::Zip(v)); }
            Cmd::Typing(on) => if !(on && self.presence == "invisible") { let _ = self.send(jobj! { "type": "typing", "typing": on }); },
            Cmd::EmojiPicture(id) => { let _ = l.fetch.send(Fetch::Emoji(id)); }
            Cmd::Picture(u) => { let _ = l.fetch.send(Fetch::Picture(u, 0)); }
            Cmd::File { id, meta } => { let _ = l.fetch.send(Fetch::File(id, meta)); }
            Cmd::Peek { id, meta, most } => {
                let (base, token) = (l.http.base.clone(), l.http.token.clone());
                std::thread::spawn(move || {
                    // (One at a time, a channel can have dozens; the big ones apart.)
                    static ROOM: [std::sync::Mutex<()>; 2] = [const { std::sync::Mutex::new(()) }; 2];
                    let _one = ROOM[(most > 1 << 20) as usize].lock().unwrap_or_else(|e| e.into_inner());
                    let r = files::peek(&base, &token, &meta.url, meta.key.as_ref(), meta.size.max(0) as u64, most);
                    if let Err(e) = &r { log!("file {}: {e}", meta.name); }
                    emit(Ev::Peeked(id, meta, r));
                });
            }
            Cmd::Media { key, meta } => {
                let f = crate::player::serve::Remote { base: l.http.base.clone(), token: l.http.token.clone(), url: meta.url.clone(), key: meta.key, size: meta.size.max(0) as u64 };
                self.ui(Ev::Media(key, meta.url.starts_with("/api/files/").then(|| crate::player::serve::offer(f)).flatten()));
            }
            Cmd::Save { id, meta, stop } => { let _ = l.fetch.send(Fetch::Save(id, meta, stop)); }
            Cmd::Sticker(id) => { let _ = l.fetch.send(Fetch::Sticker(id)); }
            Cmd::Web(u) => { std::thread::spawn(move || { let d = preview::fetch(&u, "Mozilla/5.0", Instant::now() + Duration::from_secs(20)).map(|r| r.1.body).unwrap_or_default(); emit(Ev::Web(u, d)); }); }
            Cmd::Around { board, id } => {
                let r = l.http.get(&format!("/api/boards/{}/messages/around/{}", pct(&board), pct(&id)));
                let msgs: Vec<Msg> = r.as_ref().map(|r| r.arr().iter().map(|m| self.open_msg(m)).collect()).unwrap_or_default();
                if msgs.is_empty() && r.is_ok() { return Err("that part of the conversation couldn't be loaded".into()); }
                r?;
                self.ui(Ev::Around { board, id, msgs });
            }
            Cmd::Pins(board) => {
                let r = l.http.get(&format!("/api/boards/{}/pins", pct(&board)));
                let msgs = r.as_ref().map(|r| r.arr().iter().map(|m| self.open_msg(m)).collect()).unwrap_or_default();
                self.ui(Ev::Pins { board, msgs });
                r?;
            }
            Cmd::Search { q, want } => self.search(q, want),
            Cmd::SearchMore(n) => { if let Some(h) = &mut l.search { h.goal = h.found + n; h.stopped = false; } self.search_on(); }
            Cmd::SearchStop => l.search = None,
            Cmd::SearchPage(no, r) => self.search_page(no, r),
            Cmd::Command { plugin, command, args, board } => self.to_plugin(&plugin, jobj! { "t": "command", "command": &command, "args": args.clone() }, jobj! { "type": "plugin_command", "plugin": &plugin, "command": &command, "data": args, "board_id": &board }, &board).map_err(|e| { self.ui(Ev::Reply(plugin, board, capital(&e), true)); String::new() })?,
            Cmd::Click { plugin, action, value, board } => {
                let mut open = jobj! { "type": "plugin_action", "plugin": &plugin, "action": &action };
                for (k, v) in [("value", &value), ("board_id", &board)] { if !v.is_empty() { open.set(k, v); } }
                self.to_plugin(&plugin, jobj! { "t": "action", "action": &action, "value": &value }, open, &board)?;
            }
            Cmd::Block(id, on) => { l.lanes.block(&id, on); if !on && l.lanes.get(&id).b("lanes") && l.lanes.get(&id).b("connected") { let _ = self.lane(&id); } self.show_plugins(); }
            Cmd::Who(u) => {
                let Some(me) = &self.id else { return Ok(()) };
                let own = u == l.me;
                let key = if own { Some(me.id.clone()) } else { self.pins.key_of(&l.domain, &u).or_else(|| l.boards.values().flat_map(|b| &b.members).find(|m| m.get("username").str() == u).map(|m| m.s("public_key").to_lowercase())) };
                let Some(key) = key else { return Ok(()) };
                let (slug, changed) = (me.id[..16].to_string(), self.changed.contains(&(l.domain.clone(), u.clone())));
                let kind = l.list.r.as_ref().and_then(|r| r.members.get(&key)).map(|m| m.kind.clone()).unwrap_or_default();
                std::thread::spawn(move || { let mut j = cloud::whose(&slug, &key); j.set("key", cloud::fingerprint(&key)).set("self", own).set("changed", changed).set("kind", kind); emit(Ev::Identity(u, j)); });
            }
            _ => {}
        }
        Ok(())
    }

    // ── What the server sends ────────────────────────────────────────────────

    fn message(&mut self, j: &Json) {
        let l = self.live.as_mut().unwrap();
        l.retry = 0;
        let t = j.get("type").str();
        if self.behind {
            // Off screen: only what the call needs, and what keeps the rest
            // true for when it's back.
            if t == "message" && l.missed.len() < 300 { l.missed.push(j.clone()); }
            if !(t.starts_with("voice_") || matches!(t, "roster_changed" | "e2ee_changed" | "users" | "presence" | "presence_gone" | "kicked" | "rooms_updated" | "action_denied" | "pfp_request" | "profile_request")) { return; }
        }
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
            "bots_updated" => self.look_soon(),
            "e2ee_changed" => { l.share_at = soon(1500); if l.view_at.is_none() { l.view_at = l.list.r.as_ref().and_then(|_| soon(2500)); } if l.lanes.plugins.iter().any(|p| p.b("connected") && p.b("lanes") && p.s("enc_key").is_empty()) { l.plugins_at = soon(1000); } }
            "plugins_updated" => l.plugins_at = soon(100),
            "plugin_lane" | "plugin_lane_gone" => self.on_lane(j),
            "plugin_reply" => self.ui(Ev::Reply(j.s("plugin"), j.s("board_id"), j.s("content"), j.b("error"))),
            "plugin_panel" => {
                // From a plugin that doesn't take lanes.
                let id = j.s("plugin");
                if l.lanes.get(&id).b("lanes") { return; }
                if let Some(p) = l.lanes.plugins.iter_mut().find(|p| p.get("id").str() == id) {
                    let b = j.s("board_id");
                    let mut v: Vec<Json> = p.get("panels").arr().iter().filter(|x| x.s("board_id") != b).cloned().collect();
                    if matches!(j.get("panel"), Json::Obj(_)) { v.push(jobj! { "board_id": b, "panel": j.get("panel").clone() }); p.set("connected", true); }
                    p.set("panels", v);
                }
                self.show_plugins();
            }
            "stickers_updated" => self.stickers(),
            "roles_updated" | "roles_changed" => { if j.get("type").str() == "roles_updated" { l.share_at = soon(1500); } self.look_soon(); self.ui(Ev::Answer { what: "roles-changed", note: String::new(), got: Ok(Json::Null) }) }
            "rooms_updated" => { l.share_at = soon(1500); self.rooms(); }
            "emojis_updated" => self.emojis(),
            "roster_changed" => l.list_at = soon(300),
            "history_changed" => { let (b, cur) = (j.s("board_id"), l.cur.clone()); if !cur.is_empty() && (b.is_empty() || b == cur) { self.subscribe(&cur); } }
            "users" => {
                // A plugin started or stopped: its lane with it.
                let on = |p: &Json| j.get("online").arr().iter().any(|u| u.str() == p.get("username").str());
                if l.lanes.plugins.iter().any(|p| on(p) != p.b("connected")) { l.plugins_at = soon(500); }
                l.users = j.clone();
                if !j.get("owner").str().is_empty() { l.owner = j.s("owner"); }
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
            t if t.starts_with("voice_") => self.voice_message(j),
            "pfp_request" => self.give("pfp"),
            "profile_request" => self.give("profile"),
            "profile_updated" => self.ui(Ev::Profile(j.s("username"))),
            "server_updated" | "theme_updated" => if let Ok(i) = l.http.get("/api/info") {
                l.most.store(upload_limit(&i), std::sync::atomic::Ordering::Relaxed);
                // Its name may be another now: in the list too.
                let (d, n) = (l.domain.clone(), i.s("name"));
                if !n.is_empty() && account::call_server(self.slug(), &d, &n) { self.show_servers(); }
                self.ui(Ev::Info(i));
            },
            "pfp_updated" => { let _ = l.fetch.send(Fetch::Picture(j.s("username"), j.i("updated_at").max(1))); }
            "action_denied" => { self.call_denied(); let m = j.s("message"); self.ui(Ev::Toast(if m.is_empty() { "You don’t have permission to do that".into() } else { m })); }
            "rate_limited" => self.ui(Ev::Toast("You're sending too fast — wait a second".into())),
            "kicked" => {
                let why = j.s("reason");
                self.live = None;
                if j.b("left") { return self.ui(Ev::ConnectFailed("You left this server on another computer".into())); }
                self.ui(Ev::ConnectFailed(format!("You were {} this server{}", if j.b("banned") { "banned from" } else { "removed from" }, if why.is_empty() { String::new() } else { format!(": {why}") })));
            }
            _ => {}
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
        let p = &o.link;
        let preview = (!p.is_null()).then(|| Preview { url: p.s("u"), title: p.s("t"), desc: p.s("d"), site: p.s("s"), kind: p.s("k"), image: p.get("i").str().strip_prefix("data:image/jpeg;base64,").and_then(util::unb64).map(Arc::new) });
        Msg {
            preview, at, atts, reply, text: o.text, state: o.state, unverified, author_kind: o.kind, imported_name: o.imported,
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
        let mut o = Opened { text: p.s("t"), state: State::Ok, files: p.get("a").arr().to_vec(), link: p.get("l").clone(), head: p.s("rh"), ..Default::default() };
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
            self.changed.insert((domain, user.clone()));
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

    fn seal(&mut self, board: &str, text: &str, files: Vec<Json>, link: Option<Json>) -> Res<String> {
        if text.is_empty() && files.is_empty() { return Ok(String::new()); }
        let (gen, key) = self.sending_key(board)?;
        let (id, l) = (self.id.as_ref().unwrap(), self.live.as_ref().unwrap());
        let mut p = jobj! { "u": &l.me, "t": text };
        if !files.is_empty() { p.set("a", files); }
        if let Some(r) = &l.list.r { p.set("rh", roster::prefix(&r.head)); }
        if let Some(l) = link { p.set("l", l); }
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
        if self.in_call() { t.set("v", true); if !self.sharing.is_empty() { t.set("w", clean(&self.sharing)); } }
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
            game: clean(p.get("g").str()), since: p.s("t"), custom: clean(p.get("c").str()), emoji: clean(p.get("e").str()), custom_at: p.s("k"), call: p.b("v"), sharing: clean(p.get("w").str()), mobile: p.b("m"),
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
            } else if p.online { p.idle = u.get("presence").get(n).str() == "idle"; p.game = u.get("activities").get(n).s("name"); p.since = u.get("activities").get(n).s("since"); p.line = activity(&p.game); }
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

    /// An invite's secret for the signed list: kept until it's been used (the
    /// invite itself may still be waiting for approval).
    fn join_list(&mut self, secret: String) {
        let Some(l) = &mut self.live else { return };
        let mut v = l.list.pin.get("joins").arr().to_vec();
        if !v.iter().any(|x| x.str() == secret) { v.push(secret.into()); }
        if l.list.pin.is_null() { l.list.pin = Json::obj(); }
        l.list.pin.set("joins", v);
        self.save_list_pin();
        self.use_invites();
    }
    fn use_invites(&mut self) {
        let (Some(l), Some(me)) = (&mut self.live, &self.id) else { return };
        let v = l.list.pin.get("joins").arr().to_vec();
        let (false, ListState::Active, Some(r)) = (v.is_empty(), l.list.state, &l.list.r) else { return };
        if r.members.contains_key(&me.id) { l.list.pin.remove("joins"); return self.save_list_pin(); }
        for s in v {
            let Some(seed) = util::unb64(&(s.str().replace('-', "+").replace('_', "/") + "=")).and_then(|b| <[u8; 32]>::try_from(b).ok()) else { continue };
            let inv = Identity::new("", seed);
            if !r.invite_usable(&inv.id, now()) { continue; } // not approved yet, or over: waits
            match l.http.json("POST", "/api/roster", Some(&Entry::join(&r.id, &inv, me, &l.me).to_json())) {
                Ok(_) => { log!("roster: joined this server's member list with an invite"); l.list_at = Some(Instant::now() + Duration::from_millis(200)); return; }
                Err(e) => log!("roster: joining: {}", e.msg),
            }
        }
    }

    /// Fetches what's new in the list and works it in — all of it or, if the
    /// fetch fails, none.
    fn refresh_list(&mut self) {
        let Some(l) = &mut self.live else { return };
        let (mut fresh, mut after, mut id) = (vec![], l.list.last, String::new());
        let (mut old_server, mut waiting) = (false, vec![]);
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
            waiting = r.get("proposals").arr().iter().map(roster::Proposal::from_json).collect();
            if !r.b("more") { break; }
        }
        let _ = id;
        l.list.fetch_bad = false;
        l.list.proposals = waiting;
        let before = l.list.r.as_ref().map(|r| r.head.clone());
        self.work_in(fresh, after);
        let changed = self.live.as_ref().and_then(|l| l.list.r.as_ref()).map(|r| r.head.clone()) != before;
        let l = self.live.as_mut().unwrap();
        if old_server { l.list.problem = "this server is too old for signed member lists — it needs updating before anyone's app shares keys there".into(); }
        l.share_at = Some(Instant::now() + Duration::from_millis(200));
        let (warn, state) = (l.list.problem.clone(), l.list.state);
        log!("roster: {state:?}{}{}", if warn.is_empty() { "" } else { ": " }, warn);
        self.ui(Ev::Warning(if state == ListState::Replaced { capital(&warn) } else { String::new() }));
        self.use_invites();
        // Whoever's off the list mustn't keep the call's key.
        if changed { self.call_list_changed(); }
        self.show_list();
        self.look_soon();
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
struct Opened { text: String, state: State, files: Vec<Json>, link: Json, imported: String, head: String, kind: String, unsigned: bool }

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
    (p.game, p.since) = (best.game.clone(), best.since.clone());
    p.sharing = ds.iter().map(|d| &d.sharing).find(|s| !s.is_empty()).cloned().unwrap_or_default();
    p.line = match custom { Some(c) => { p.emoji = c.emoji.clone(); format!("{} {}", c.emoji, c.custom).trim().into() } None => activity(&best.game) };
}

// ── Pictures and files, on their own thread ──────────────────────────────────

enum Fetch { Picture(String, i64), Emoji(String), Sticker(String), File(String, Att), Save(u64, Att, Arc<AtomicBool>), Blob(&'static str, String, String), Zip(Vec<Att>) }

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
                            for (i, a) in v.iter().enumerate() { let f = dir.join(i.to_string()); files::download(&base, &token, &a.url, a.key.as_ref(), a.size.max(0) as u64, &f, &mut |_, _| true).map_err(|e| format!("{}: {e}", a.name))?; parts.push((a.name.clone(), f)); }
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
                Fetch::Sticker(id) => {
                    let p = util::cache_dir().join("stickers").join(&id);
                    let data = std::fs::read(&p).ok().or_else(|| {
                        let r = http.raw("GET", &format!("/api/stickers/{}", pct(&id)), None).ok().filter(|r| r.status == 200)?;
                        let _ = util::write_atomic(&p, &r.body);
                        Some(r.body)
                    });
                    emit(Ev::StickerPicture(id, data.unwrap_or_default()));
                }
                Fetch::Save(id, a, stop) => {
                    // On its own thread: a big one doesn't hold up pictures.
                    let (base, token) = (base.clone(), token.clone());
                    let _ = std::thread::Builder::new().name("save".into()).spawn(move || {
                        let say = |state| emit(Ev::Download { id, state });
                        let p = match save_place(&a.name) { Ok(p) => p, Err(e) => return say(if e.is_empty() { Load::Dropped } else { Load::Failed(capital(&e)) }) };
                        say(Load::Place(p.clone()));
                        let mut last = Instant::now();
                        let r = files::download(&base, &token, &a.url, a.key.as_ref(), a.size.max(0) as u64, &p, &mut |n, of| { if last.elapsed() > Duration::from_millis(120) { last = Instant::now(); say(Load::Got(n, of)); } !stop.load(Relaxed) });
                        if r.is_err() { let _ = std::fs::remove_file(&p); }
                        say(match r { Ok(()) => Load::Done, Err(_) if stop.load(Relaxed) => Load::Failed("Cancelled".into()), Err(e) => Load::Failed(capital(&e)) });
                    });
                }
                Fetch::File(id, a) => {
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
/// 0: none.
fn upload_limit(info: &Json) -> u64 { info.i("max_upload_mb").clamp(0, 1 << 30) as u64 * 1024 * 1024 }
fn uploader(base: &str, token: &str, most: Arc<std::sync::atomic::AtomicU64>) -> Sender<Job> {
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
        let r = files::upload(&base, &token, &j, most.load(std::sync::atomic::Ordering::Relaxed), &|p| emit(Ev::Progress(id, p)));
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
