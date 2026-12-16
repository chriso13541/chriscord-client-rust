//! Messages waiting on their files, kept on this computer until they're
//! sent or deleted: `<config>/outbox/<server+account>/<id>.json`, as the Go
//! client keeps them, so either can send what the other couldn't.

use crate::json::Json;
use crate::{jobj, util};
use std::path::{Path, PathBuf};

/// One of a message's files: where it is, and what it was when it was
/// picked. `stashed`: it was pasted, and that's our own copy of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece { pub path: PathBuf, pub name: String, pub size: i64, pub at: i64, pub spoiler: bool, pub convert: bool, pub stashed: bool }
/// `content` is as it's sent, `typed` as it was written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry { pub id: String, pub board: String, pub content: String, pub typed: String, pub reply: String, pub files: Vec<Piece>, pub at: i64 }

/// One server and account's outbox.
#[derive(Clone)]
pub struct Outbox(PathBuf);

pub fn new_id() -> String { format!("ob-{}", util::hex(&crate::crypto::random_n::<8>())) }
fn good(id: &str) -> bool { (6..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') }

pub enum Is { Same, Changed, Missing }
/// Whether a file's still what it was when it was picked.
pub fn look(p: &Piece) -> Is {
    match about(&p.path) { None => Is::Missing, Some((n, t)) => if p.size > 0 && (n != p.size || p.at > 0 && t != p.at) { Is::Changed } else { Is::Same } }
}
/// A file's size, and when it was last written (in ms).
pub fn about(p: &Path) -> Option<(i64, i64)> {
    let m = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
    Some((m.len() as i64, m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_millis() as i64)))
}

impl Outbox {
    pub fn of(domain: &str, user: &str) -> Outbox {
        let h = util::hex(&crate::crypto::sha256(format!("{}\0{user}", domain.to_lowercase()).as_bytes()));
        Outbox(util::config_dir().join("outbox").join(&h[..24]))
    }
    pub fn save(&self, e: &Entry) -> util::Res<()> {
        if !good(&e.id) { return Err("bad outbox id".into()); }
        let files: Vec<Json> = e.files.iter().map(|f| {
            let mut j = jobj! { "path": f.path.to_string_lossy().as_ref(), "name": &f.name, "size": f.size, "mtime": f.at };
            for (k, on) in [("spoiler", f.spoiler), ("convert", f.convert), ("stashed", f.stashed)] { if on { j.set(k, true); } }
            j
        }).collect();
        let mut j = jobj! { "id": &e.id, "board": &e.board, "content": &e.content, "files": files, "created": e.at };
        if !e.typed.is_empty() { j.set("display", &e.typed); }
        if !e.reply.is_empty() { j.set("replyTo", &e.reply); }
        util::write_atomic(&self.0.join(format!("{}.json", e.id)), j.to_string().as_bytes()).map_err(|e| e.to_string())
    }
    fn read(&self, p: &Path) -> Option<Entry> {
        let j = Json::parse(&std::fs::read_to_string(p).ok()?)?;
        let files = j.get("files").arr().iter().map(|f| Piece { path: f.s("path").into(), name: f.s("name"), size: f.i("size"), at: f.i("mtime"), spoiler: f.b("spoiler"), convert: f.b("convert"), stashed: f.b("stashed") }).collect();
        Some(Entry { id: j.s("id"), board: j.s("board"), content: j.s("content"), typed: j.s("display"), reply: j.s("replyTo"), files, at: j.i("created") }).filter(|e| good(&e.id))
    }
    /// What's waiting, the oldest first.
    pub fn list(&self) -> Vec<Entry> {
        let mut v: Vec<Entry> = std::fs::read_dir(&self.0).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).filter_map(|p| self.read(&p)).collect();
        v.sort_by_key(|e| e.at);
        v
    }
    /// Sent, or deleted: forgets it, and our copies of what was pasted.
    pub fn remove(&self, id: &str) {
        if !good(id) { return; }
        let p = self.0.join(format!("{id}.json"));
        if let Some(e) = self.read(&p) { for f in e.files.iter().filter(|f| f.stashed) { self.unstash(&f.path); } }
        let _ = std::fs::remove_file(p);
    }
    /// Keeps something that was pasted, which is nowhere else.
    pub fn stash(&self, name: &str, data: &[u8]) -> Option<PathBuf> {
        let name = name.replace('\\', "/").rsplit('/').next().unwrap_or("").trim_start_matches('.').to_string();
        // (In a folder of its own, so it's sent under its own name.)
        let p = self.0.join("files").join(util::hex(&crate::crypto::random_n::<6>())).join(if name.is_empty() { "pasted-file" } else { &name });
        util::write_atomic(&p, data).ok()?;
        Some(p)
    }
    pub fn unstash(&self, p: &Path) {
        let ours = self.0.join("files");
        // Only ever one of our own: <outbox>/files/<folder>/<name>.
        if p.parent().and_then(Path::parent) != Some(&ours) || p.components().any(|c| c == std::path::Component::ParentDir) { return; }
        let _ = std::fs::remove_file(p);
        let _ = std::fs::remove_dir(p.parent().unwrap());
    }
}

#[cfg(test)]
#[test]
fn kept() {
    let dir = std::env::temp_dir().join(format!("chriscord-outbox-{}", std::process::id()));
    let o = Outbox(dir.clone());
    let p = o.stash("../../.sneaky name.png", b"123").unwrap();
    assert!(p.starts_with(dir.join("files")) && p.ends_with("sneaky name.png"));
    let outside = dir.join("mine.txt");
    std::fs::write(&outside, b"x").unwrap();
    let (size, at) = about(&p).unwrap();
    let e = Entry { id: new_id(), board: "b".into(), content: "<@k>".into(), typed: "@me".into(), reply: "r".into(), at: 5, files: vec![Piece { path: p.clone(), name: "n".into(), size, at, spoiler: true, stashed: true, ..Default::default() }, Piece { path: outside.clone(), name: "m".into(), stashed: true, ..Default::default() }] };
    o.save(&e).unwrap();
    o.save(&Entry { id: new_id(), at: 2, ..Default::default() }).unwrap();
    assert!(o.save(&Entry { id: "../evil".into(), ..Default::default() }).is_err());
    let v = o.list();
    assert_eq!((v.len(), v[0].at, &v[1]), (2, 2, &e));
    assert!(matches!(look(&e.files[0]), Is::Same) && matches!(look(&Piece { size: 9, ..e.files[0].clone() }), Is::Changed) && matches!(look(&Piece { path: "/nowhere".into(), ..Default::default() }), Is::Missing));
    o.remove(&e.id);
    assert!(!p.exists() && outside.exists() && o.list().len() == 1);
    let _ = std::fs::remove_dir_all(dir);
}
