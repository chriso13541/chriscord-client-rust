#![allow(dead_code)]
#![cfg_attr(windows, windows_subsystem = "windows")] // no console behind the window

mod official; mod outbox; mod pdf; mod account; mod call; mod crypto; mod e2ee; mod bots;
mod cloud;
mod files;
mod games;
mod player;
mod prefs;
mod preview;
mod remember;
mod video; mod json; mod lanes; mod net; mod pins; mod roster; mod search; mod session; mod share; mod ui; mod util;
/// `--crypto-vectors`: one operation per line on stdin, its result on stdout
/// (tools/check_crypto.py compares them with independent implementations).
fn crypto_vectors() {
    use crypto::*; use util::*;
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let a: Vec<&str> = line.split(' ').collect();
        let x = |i: usize| unhex(a[i]).unwrap();
        let out = match a[0] {
            "argon2" => { let mut o = [0; 32]; argon2::argon2id(&x(1), &x(2), a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap(), &mut o); hex(&o) }
            "kem-ek" => hex(&mlkem::Dk::from_seed(&x(1).try_into().unwrap()).ek.bytes),
            "kem-dec" => hex(&mlkem::Dk::from_seed(&x(1).try_into().unwrap()).decapsulate(&x(2)).unwrap()),
            "kem-enc" => { let (s, c) = mlkem::Ek::new(&x(1)).unwrap().encapsulate(); format!("{} {}", hex(&s), hex(&c)) }
            "dsa-pk" => hex(&mldsa::Sk::from_seed(&x(1).try_into().unwrap()).pk),
            "dsa-sign" => hex(&mldsa::Sk::from_seed(&x(1).try_into().unwrap()).sign(&x(2), &x(3))),
            "dsa-verify" => mldsa::verify(&x(1), &x(2), &x(3), &x(4)).to_string(),
            _ => "?".into(),
        };
        println!("{out}");
    }
}

/// `--go-vectors`: checks this client against what the Go client's own code
/// made (one JSON object a line), then writes boxes and messages for it to open.
fn go_vectors() {
    use crypto::*; use util::*; use json::Json;
    let (mut n, mut lists) = (0, 0);
    let mut seal = vec![];
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let j = Json::parse(&line).expect("json");
        let h = |k: &str| unhex(j.get(k).str()).unwrap();
        if j.get("op").str() == "roster" {
            let es: Vec<roster::Entry> = j.get("entries").arr().iter().map(roster::Entry::from_json).collect();
            match roster::Roster::build(&es, &mut pins::Pins::load()) {
                Err(e) => assert!(j.b("bad"), "Go takes a list this refuses: {e}"),
                Ok(r) => {
                    let mut can: Vec<String> = ["b1", "b2", "b3"].iter().flat_map(|b| r.members.keys().filter(|k| r.can_read(k, b)).map(|k| format!("{b}{}", &k[..8])).collect::<Vec<_>>()).collect();
                    can.sort();
                    assert!(!j.b("bad"), "Go refuses a list this takes");
                    assert_eq!((r.head, r.applied, r.rejected, can.join(" "), r.owner, r.members.len() as i64), (j.s("head"), j.i("applied"), j.i("rejected"), j.s("can"), j.s("owner"), j.i("members")));
                }
            }
            lists += 1;
            continue;
        }
        let me = account::Identity::new("b", h("seed").try_into().unwrap());
        assert_eq!((hex(&me.enc_pub), hex(&me.kem.ek.bytes)), (j.s("me_x"), j.s("ek")));
        let (from, x, gen, key) = (j.s("from"), unhex_n(j.get("from_x").str()).unwrap(), j.i("gen"), unhex_n::<32>(j.get("key").str()).unwrap());
        let b = "bo\tard";
        assert_eq!(e2ee::open_box(&me, &from, &x, b, gen, j.get("box").str()), Some((key, false)));
        assert_eq!(e2ee::open_box(&me, &from, &x, b, gen, j.get("old").str()), Some((key, true)));
        let (g, blob) = e2ee::parse_text(j.get("text").str()).unwrap();
        let p = e2ee::open_text(&key, b, g, &blob).unwrap();
        assert_eq!(p.get("t"), j.get("want"));
        assert!(ed25519_verify(&unhex(p.get("k").str()).unwrap(), &e2ee::msg_sig_message(b, g, &p), &unhex(p.get("s").str()).unwrap()), "signature over {p}");
        assert_eq!(h("boxmsg"), e2ee::box_sig_message("b", 4, "AA", "bb", j.get("box").str()));
        assert!(e2ee::open_file(&unhex_n(j.get("fkey").str()).unwrap(), j.i("size") as usize, &h("file")).unwrap() == h("data"), "file");
        let a: [u8; 32] = random_n();
        let (ai, b) = (account::Identity::new("a", a), "board é");
        let sealed = e2ee::seal_box(&ai, &me.id, &me.enc_pub, &me.kem.ek, b, 7, &key).unwrap();
        let mut p = jobj! { "u": "a <&>", "t": "from rust 🦀 \n\u{2028}\"\\\u{1}", "a": vec![jobj! { "u": "/api/files/y.e2ee", "n": "ü", "m": "x/y", "z": 5i64, "k": "a2V5", "s": true }] };
        let sig = ai.sign(&e2ee::msg_sig_message(b, 7, &p));
        p.set("k", &ai.id).set("s", sig);
        seal.push(format!("{} {} {sealed} {} {} {}", hex(&a), hex(&me.seed), e2ee::seal_text(&key, b, 7, &p), hex(&files::seal_bytes(&key, &h("data"))), j.s("data")));
        n += 1;
    }
    for s in seal { println!("{s}"); }
    eprintln!("rust agrees with go on {n} sealed messages, boxes and files, and {lists} member lists");
}

/// `--cli`: the engine without a window, for testing. Commands on stdin
/// (connect/open/send/reply/edit/del/react/older/presence), events on stdout.
fn cli() {
    use session::*;
    let show = |m: &Msg| format!("{} {} {:?}{}{} files={} {:?}", m.id, m.user, m.state, if m.unverified { " UNVERIFIED" } else { "" }, if m.author_kind.is_empty() { String::new() } else { format!(" [{}]", m.author_kind) }, m.atts.len(), m.text);
    let out = move |e: Ev| match e {
        Ev::Accounts { list, .. } => println!("accounts {}", list.iter().map(|a| format!("{}={}", a.slug, a.username)).collect::<Vec<_>>().join(" ")),
        Ev::Unlocked(u) => println!("unlocked {u}"),
        Ev::Servers(s, old) => println!("servers {} | old {}", s.iter().map(|s| s.domain.as_str()).collect::<Vec<_>>().join(" "), old.iter().map(|s| s.domain.as_str()).collect::<Vec<_>>().join(" ")),
        Ev::Peeked(id, _, r) => println!("peeked {id} {}", match r { Ok((d, n)) => format!("{} of {n}: {}", d.len(), util::hex(&crypto::sha256(&d))), Err(e) => e }),
        Ev::Failed(w) | Ev::ConnectFailed(w) => println!("failed {w}"),
        Ev::Connected { domain, name, me } => println!("connected {domain} {name:?} as {me}"),
        Ev::Dropped => println!("dropped"),
        Ev::Media(k, u) => println!("media {k} {}", u.unwrap_or_default()),
        Ev::Frame => for (of, s) in call::video::all() { if let Some(p) = s.take() { println!("frame {} {} {}x{} of {:?} {:08x} at {:.0}", of.0, if of.1 { "screen" } else { "camera" }, p.w, p.h, *s.size.lock().unwrap(), p.px[p.px.len() / 2 + p.w / 2], call::video::now_ms()); } },
        Ev::Ping(ms) => println!("ping {}", ms.map_or("lost".into(), |v| format!("{v:.1}"))),
        Ev::Secure(s) => println!("secure {s:?}"),
        Ev::Rooms(r) => println!("rooms {}", r.iter().map(|r| format!("{}:{}", r.name, r.boards.iter().map(|b| b.id.as_str()).collect::<Vec<_>>().join(","))).collect::<Vec<_>>().join(" ")),
        Ev::History { board, msgs } => { println!("history {board} {}", msgs.len()); for m in &msgs[msgs.len().saturating_sub(4)..] { println!("  {}", show(m)); } println!("  locked={} ok={}", msgs.iter().filter(|m| m.state == State::Locked).count(), msgs.iter().filter(|m| m.state == State::Ok).count()); }
        Ev::Older { msgs, .. } => println!("older {} ok={}", msgs.len(), msgs.iter().filter(|m| m.state == State::Ok).count()),
        Ev::Message(m) => println!("message {}", show(&m)),
        Ev::Edited { id, text, state } => println!("edited {id} {state:?} {text:?}"),
        Ev::Deleted(id) => println!("deleted {id}"),
        Ev::Reaction { id, emoji, user, on } => println!("reaction {id} {emoji} {user} {on}"),
        Ev::People(p) => println!("people {}", p.list.iter().map(|p| format!("{}{}", p.user, if !p.online { "-" } else if p.idle { "~" } else { "+" })).collect::<Vec<_>>().join(" ")),
        Ev::Download { state, .. } => match state { Load::Place(p) => println!("saving {}", p.display()), Load::Done => println!("saved"), Load::Failed(e) => println!("notsaved {e}"), _ => {} },
        Ev::Waiting(e) => println!("waiting {e}"),
        Ev::Recovery(r) => println!("recovery {r:?}"),
        Ev::Synced(r) => println!("synced {r:?}"),
        Ev::Found(f) => { println!("found {} searched={}/{} busy={} done={} {}", f.msgs.len(), f.searched, f.total, f.busy, f.done, f.problem); for m in &f.msgs { println!("  {}", show(m)); } }
        Ev::Pins { msgs, .. } => println!("pins {}", msgs.len()),
        Ev::Around { id, msgs, .. } => println!("around {id} {}", msgs.len()),
        Ev::Plugins(j) => println!("plugins {j}"),
        Ev::Reply(p, b, t, e) => println!("reply {p} {b} {e} {t:?}"),
        Ev::Notice(n) => println!("notice {} {} {:?}", n.plugin, n.board, n.text),
        Ev::Identity(u, j) => println!("identity {u} {j}"),
        Ev::Stickers(v) => println!("stickers {}", v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(" ")),
        Ev::File(id, d) => println!("file {id} {} {}", d.len(), util::hex(&crypto::sha256(&d)[..8])),
        Ev::Picture(u, d) => println!("picture {u} {}", d.len()),
        Ev::Toast(t) => println!("toast {t}"),
        Ev::Warning(t) => println!("warning {t:?}"),
        Ev::SendFailed { why, .. } => println!("sendfailed {why}"),
        Ev::Emoji(e) => println!("emoji {}", e.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(" ")),
        Ev::EmojiPicture(id, d) => println!("emojipicture {id} {}", d.len()),
        Ev::Uploaded(id, m) => println!("uploaded {id} {m}"),
        Ev::UploadFailed { id, short, why } => println!("uploadfailed {id} {short}: {why}"),
        Ev::Answer { what, note, got } => match got { Ok(j) => println!("answer {what} {note} ok {j}"), Err(e) => println!("answer {what} {note} error {e}") },
        Ev::Blob { what, data, .. } => println!("blob {what} {}", data.len()),
        Ev::Info(j) => println!("info theme={}", j.get("theme")),
        Ev::Profile(u) => println!("profile {u}"),
        Ev::Slug(s) => println!("slug {s}"),
        Ev::Voice(v) => { let mut c: Vec<String> = v.channels.iter().map(|(b, u)| format!("{b}={}", u.iter().map(|u| format!("{u}{}{}{}", if v.back_soon.get(b).is_some_and(|r| r.contains(u)) { "?" } else { "" }, if v.mutes.get(u).is_some_and(|m| m.0) { "-" } else { "" }, if v.server.contains_key(u) { "!" } else { "" })).collect::<Vec<_>>().join(","))).collect(); c.sort(); println!("voice {}", c.join(" ")); }
        Ev::Call(None) => println!("call none"),
        Ev::Call(Some(c)) => println!("call {} {} on {} {:?} code={} {:?}", c.board, c.channel, c.server, c.stage, c.code.replace(' ', ""), c.with),
        Ev::Speaking(u, on) => println!("speaking {u} {on}"),
        Ev::Camera(s) => println!("cam {s:?}"),
        Ev::Share(s) => println!("share {s:?}"),
        Ev::Viewers(v) => println!("viewers {v:?}"),
        Ev::Mute(m, d) => println!("mute {m} {d}"),
        Ev::Moved { by, to } => println!("moved {to} by {by}"),
        Ev::List(p) => println!("list {} {} yours={} waiting={:?} diffs={:?} members={:?} history={:?}", p.state, p.code, p.yours, p.waiting, p.diffs, p.members.iter().map(|m| format!("{}{}{}", m.name, if m.owner { "*" } else if m.manager { "+" } else { "" }, if m.kind == "member" { "" } else { "~" })).collect::<Vec<_>>(), p.history.first()),
        Ev::Sound(s) => println!("sound {s}"),
        Ev::Game(g) => println!("game {g:?}"),
        _ => {}
    };
    let _ = EMIT.set(Box::new(out));
    let tx = session::start(Box::new(out));
    for l in std::io::stdin().lines().map_while(Result::ok) {
        let (c, a) = l.split_once(' ').unwrap_or((&l, ""));
        let mut p = a.splitn(3, ' ').map(String::from);
        let mut n = || p.next().unwrap_or_default();
        let _ = tx.send(match c { // ("create chris pass", "connect host:port"…)
            "create" => Cmd::Create { name: n(), pass: n(), keep: false },
            "import" => { let from = n(); Cmd::Import { from: from.into(), pass: n(), keep: true } }
            "unlock" => Cmd::Unlock { slug: n(), pass: n(), keep: false },
            "connect" => Cmd::Connect { domain: n(), key: n() },
            "open" => Cmd::Open(n()),
            "older" => Cmd::Older { board: n(), before: n() },
            "send" => Cmd::Send { tag: 0, board: n(), text: a.split_once(' ').map_or("", |x| x.1).into(), reply: String::new(), files: vec![] },
            // sendfiles <board> <json list from "uploaded"> <text>
            "sendfiles" => { let (board, f) = (n(), n()); Cmd::Send { tag: 0, board, text: n(), reply: String::new(), files: json::Json::parse(&f).map(|j| j.arr().to_vec()).unwrap_or_default() } }
            "upload" => { let p = std::path::PathBuf::from(a); Cmd::Upload { id: 1, name: p.file_name().unwrap_or_default().to_string_lossy().into(), src: files::Source::File(p), stop: Default::default() } }
            // api <method> <path> [json], say/online/bots/zip with json
            "api" => { let (m, path) = (n(), n()); let m = match m.as_str() { "GET" => "GET", "PUT" => "PUT", "POST" => "POST", "PATCH" => "PATCH", _ => "DELETE" }; Cmd::Api { what: "api", note: path.clone(), method: m, path, body: json::Json::parse(&n()) } }
            "say" => Cmd::Say(json::Json::parse(a).unwrap_or_default()),
            "online" => { let w = n(); let w = ["status", "devices.remove", "resend", "username", "email", "password", "recovery", "delete"].into_iter().find(|x| *x == w).unwrap_or("?"); Cmd::Online(w, json::Json::parse(a.split_once(' ').map_or("", |x| x.1)).unwrap_or_default()) }
            "bots" => { let w = n(); let w = ["bot-new", "bot-revoke", "bot-forget"].into_iter().find(|x| *x == w).unwrap_or("?"); Cmd::Bots(w, json::Json::parse(a.split_once(' ').map_or("", |x| x.1)).unwrap_or_default()) }
            "zip" => Cmd::Zip(json::Json::parse(a).unwrap_or_default().arr().iter().map(|j| Att { url: j.s("u"), name: j.s("n"), size: j.i("z"), key: util::unb64(j.get("k").str()).and_then(|k| k.try_into().ok()), ..Default::default() }).collect()),
            "editserver" => Cmd::EditServer { old: n(), domain: n(), key: String::new(), name: n() },
            "emojipicture" => Cmd::EmojiPicture(n()),
            "save" => { let j = json::Json::parse(a).unwrap_or_default(); Cmd::Save { id: 0, stop: Default::default(), meta: Att { url: j.s("u"), name: j.s("n"), size: j.i("z"), key: util::unb64(j.get("k").str()).and_then(|k| k.try_into().ok()), ..Default::default() } } }
            "search" => match search::parse(a) { Ok(q) => Cmd::Search { q, want: 25 }, Err(e) => { println!("badsearch {e}"); continue } },
            "searchmore" => Cmd::SearchMore(25),
            "pins" => Cmd::Pins(n()),
            "around" => Cmd::Around { board: n(), id: n() },
            "who" => Cmd::Who(a.into()),
            "custom" => Cmd::Custom(a.into(), String::new(), String::new()),
            // command <plugin> <command> {"board": …, "args": {…}}
            "command" => { let (p, c) = (n(), n()); let j = json::Json::parse(&n()).unwrap_or_default(); Cmd::Command { plugin: p, command: c, args: j.get("args").clone(), board: j.s("board") } }
            "signin" => Cmd::Online_ { user: n(), pass: n(), recovery: n(), keep: true, stop: Default::default() },
            "goonline" => Cmd::GoOnline { name: n(), email: n(), pass: n() },
            "sync" => Cmd::Sync,
            "oldservers" => { let v: Vec<String> = a.split_whitespace().map(String::from).collect(); Cmd::OldServers((!v.is_empty()).then_some(v)) }
            "leaveserver" => Cmd::LeaveServer,
            "logout" => Cmd::LogOut,
            "edit" => Cmd::Edit { board: n(), id: n(), text: n() },
            "del" => Cmd::Delete(n()),
            "react" => Cmd::React { id: n(), emoji: n(), on: true },
            "presence" => Cmd::Presence(n()),
            "picture" => Cmd::Picture(n()),
            "sleep" => { std::thread::sleep(std::time::Duration::from_millis(n().parse().unwrap_or(1000))); continue }
            // join <board>, mute <muted> <deafened> (1/0), devices <mic> <speakers>,
            // audio {"audio": …, "people": …} as the settings have them
            "join" => Cmd::Join(n()),
            // putpic <icon|banner> <file>
            "putpic" => { let (k, f) = (n(), n()); let icon = k == "icon"; match ui::cover(&std::fs::read(f).unwrap_or_default(), if icon { 256.0 } else { 990.0 }, if icon { 256.0 } else { 420.0 }) { Ok((body, mime)) => Cmd::Put { what: "manage-pic", note: k.clone(), path: format!("/api/manage/server/{k}"), mime, body }, Err(e) => { println!("{e}"); continue } } }
            "leave" => Cmd::Leave,
            "disconnect" => Cmd::Disconnect,
            // list <propose|approve|reject|withdraw|accept|start|invite> <json>
            "look" => Cmd::Look,
            "list" => { let w = n(); let w = ["propose", "approve", "reject", "withdraw", "accept", "start", "invite"].into_iter().find(|x| *x == w).unwrap_or("?"); Cmd::List(w, json::Json::parse(a.split_once(' ').map_or("", |x| x.1)).unwrap_or_default()) }
            "watch" => { let who = n(); let on = n() == "1"; call::video::show(&(who.clone(), true)).room(640, 360); let m = n(); Cmd::WatchScreen { who, on, most: m.split_once(' ').and_then(|(h, f)| Some((h.parse().ok()?, f.parse().ok()?))).unwrap_or((0, 0)) } }
            "camera" => { let who = n(); call::video::show(&(who, false)).room(640, 360); continue; }
// camera on [id [WxH [fps [encoder]]]], or off
            // share <id> <lines> <a second> [sound], or share off; sources
            "share" => { let (id, h, rest) = (n(), n(), n()); let mut w = rest.split(' '); let fps = w.next().and_then(|f| f.parse().ok()).unwrap_or(30); Cmd::Share((id != "off").then(|| share::Want { window: id.starts_with("xw:") || id.starts_with("w:"), name: id.clone(), id, height: h.parse().unwrap_or(0), fps, encoder: String::new(), sound: w.next() == Some("sound"), resume: true })) }
            "sources" => { match share::unavailable().map_or_else(share::list, Err) { Ok(v) => for s in v { println!("source {} {:?} {} {}x{} {} {}", s.id, s.name, s.app, s.w, s.h, s.note, s.look.map_or("-".into(), |l| format!("{}x{} {:08x}", l.1, l.2, l.0[l.0.len() / 2]))); }, Err(e) => println!("sources: {e}") } continue; }
            "cam" => { let on = n() == "on"; let (id, rest) = (n(), n()); let mut w = rest.split(' ').map(String::from); let (size, fps, encoder) = (w.next().unwrap_or_default(), w.next().unwrap_or_default(), w.next().unwrap_or_default()); Cmd::Camera(on.then(|| call::camera::Want { id, size: size.split_once('x').map_or((0, 0), |(w, h)| (w.parse().unwrap_or(0), h.parse().unwrap_or(0))), fps: fps.parse().unwrap_or(0), encoder, again: false })) }
            "sendfile" => { let (w, f) = (n(), n()); Cmd::SendFile(std::fs::read(f).unwrap_or_default(), w == "screen", n().parse().unwrap_or(30.0)) }
            "mute" => Cmd::Mute(n() == "1", n() == "1"),
            "devices" => Cmd::Devices(n(), n()),
            "mictest" => Cmd::MicTest(n() == "1"),
            "audio" => { call::audio::configure(&json::Json::parse(a).unwrap_or_default()); continue }
            "quit" => return,
            _ => { println!("?"); continue }
        });
    }
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--crypto-vectors") => crypto_vectors(),
        Some("--go-vectors") => go_vectors(),
        Some("--go-lane") => lanes::go_lane(),
        Some("--go-call") => call::crypt::go_call(),
        Some("--go-list") => roster::go_list(),
        Some("--cli") => cli(),
        Some("--pick-files") => std::process::exit(ui::pick::child(&std::env::args().skip(2).collect::<Vec<_>>())),
        Some("--draw-pdf") => pdf::helper(),
        Some("--version") => println!("chriscord-client-rust {}", env!("CARGO_PKG_VERSION")),
        Some(a) => { eprintln!("unknown option {a} (there's --cli and --version)"); std::process::exit(2) }
        None => if let Err(e) = ui::run() { eprintln!("{e}"); std::process::exit(1) },
    }
}
