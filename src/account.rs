//! Accounts on this computer, and the saved servers — the Go client's files
//! (account.go, storage.go), read and written in the same format:
//!
//!   accounts/<fingerprint>/identity.json   public key + the encrypted seed
//!   accounts/<fingerprint>/account.json    the username (not secret)
//!   active_account                         which one signs in
//!   accounts/<fingerprint>/servers.json    that account's saved servers
//!   chriscord_servers.json                 one list for every account, as it
//!                                          was before: only ever read now

use crate::crypto::{self, argon2::argon2id, mldsa, mlkem, Aead};
use crate::util::{self, config_dir, hex, unhex, unhex_n, Res};
use crate::{jobj, json::Json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Summary { pub slug: String, pub username: String, pub pfp: Option<PathBuf> }

/// An unlocked account: its identity and every key derived from its seed.
pub struct Identity {
    pub username: String,
    pub seed: [u8; 32],
    /// The identity (Ed25519) public key, hex: who this is, everywhere.
    pub id: String,
    pub enc_priv: [u8; 32],
    pub enc_pub: [u8; 32],
    pub kem: mlkem::Dk,
    pub dsa: mldsa::Sk,
}
impl Drop for Identity { fn drop(&mut self) { crypto::wipe(&mut self.seed); crypto::wipe(&mut self.enc_priv); } }

impl Identity {
    pub fn new(username: &str, seed: [u8; 32]) -> Identity {
        let enc_priv = crypto::hkdf(&seed, b"chriscord-e2ee-v1/x25519");
        Identity {
            username: username.into(),
            id: hex(&crypto::ed25519_public(&seed)),
            enc_pub: crypto::x25519_public(&enc_priv),
            enc_priv,
            kem: mlkem::Dk::from_seed(&crypto::hkdf(&seed, b"chriscord-e2ee-v2/mlkem768")),
            dsa: mldsa::Sk::from_seed(&crypto::hkdf(&seed, b"chriscord-pqsig-v1/mldsa65")),
            seed,
        }
    }
    pub fn sign(&self, msg: &[u8]) -> String { hex(&crypto::ed25519_sign(&self.seed, msg)) }
}

fn accounts_dir() -> PathBuf { config_dir().join("accounts") }
fn read_json(p: &Path) -> Option<Json> { Json::parse(&std::fs::read_to_string(p).ok()?) }

pub fn list() -> Vec<Summary> {
    let mut v: Vec<Summary> = std::fs::read_dir(accounts_dir()).into_iter().flatten().flatten()
        .filter(|e| e.path().join("identity.json").is_file())
        .map(|e| {
            let name = read_json(&e.path().join("account.json")).map(|j| j.s("username")).filter(|n| !n.is_empty());
            Summary { slug: e.file_name().to_string_lossy().into(), username: name.unwrap_or("unnamed".into()), pfp: Some(e.path().join("pfp.png")).filter(|p| p.is_file()) }
        }).collect();
    v.sort_by(|a, b| a.slug.cmp(&b.slug));
    v
}

/// account.json: the name and profile, none of it secret.
pub fn meta(slug: &str) -> Json { read_json(&accounts_dir().join(slug).join("account.json")).unwrap_or(Json::obj()) }
pub fn change_meta(slug: &str, f: impl FnOnce(&mut Json)) -> Res<()> {
    let mut j = meta(slug);
    if j.get("created_at").is_null() { j.set("created_at", util::rfc3339(util::now())); }
    f(&mut j);
    util::write_atomic(&accounts_dir().join(slug).join("account.json"), j.pretty().as_bytes())
}

pub fn active() -> Option<String> { std::fs::read_to_string(config_dir().join("active_account")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) }

fn lock_key(pass: &str, salt: &[u8], t: u32, m: u32, p: u32) -> [u8; 32] {
    let mut k = [0; 32];
    argon2id(pass.as_bytes(), salt, t, m, p, &mut k);
    k
}

pub fn unlock(slug: &str, pass: &str) -> Res<Identity> {
    let j = read_json(&accounts_dir().join(slug).join("identity.json")).ok_or("couldn't read this account's identity.json")?;
    let id = from_seed(slug, opened(&j, pass)?)?;
    set_active(slug)?;
    Ok(id)
}
/// The key inside an identity.json.
fn opened(j: &Json, pass: &str) -> Res<[u8; 32]> {
    let bad = |what: &str| format!("identity.json has a corrupt {what}");
    unhex_n::<32>(&j.s("public_key").to_lowercase()).ok_or(bad("public key"))?;
    let salt = unhex(j.get("kdf_salt").str()).ok_or(bad("salt"))?;
    let nonce = unhex_n::<12>(j.get("nonce").str()).ok_or(bad("nonce"))?;
    let ct = unhex(j.get("ciphertext").str()).ok_or(bad("ciphertext"))?;
    let (t, m, p) = (j.i("kdf_time"), j.i("kdf_memory_kib"), j.i("kdf_threads"));
    // Sane limits: the file could come from anyone's "account key".
    if !(1..=64).contains(&t) || !(8..=4 << 20).contains(&m) || !(1..=64).contains(&p) { return Err(bad("key setting")); }
    let mut key = lock_key(pass, &salt, t as u32, m as u32, p as u32);
    let seed = Aead::Aes256Gcm.open(&key, &nonce, b"", &ct);
    crypto::wipe(&mut key);
    seed.ok_or("incorrect passphrase")?.try_into().map_err(|_| bad("ciphertext"))
}

/// What's in an account key: a folder, a .zip, or the encrypted file the Go
/// client exports (the same .zip, locked with the account's passphrase).
fn bundle(from: &Path, pass: &str) -> Res<impl Fn(&str) -> Option<Vec<u8>>> {
    const MOST: u64 = 64 << 20;
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let want = |n: &str| ["identity.json", "account.json", "pfp.png", "banner.png", "client-settings.json", "servers.json"].contains(&n);
    if from.is_dir() {
        for f in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() { let n = f.file_name().to_string_lossy().into_owned(); if want(&n) { files.push((n, std::fs::read(f.path()).map_err(|e| e.to_string())?)); } }
    } else {
        if std::fs::metadata(from).map_err(|e| format!("couldn't read that: {e}"))?.len() > MOST { return Err("that's too large to be an account key".into()); }
        let mut d = std::fs::read(from).map_err(|e| format!("couldn't read that: {e}"))?;
        if let Some(x) = d.strip_prefix(b"CCAK1") {
            if x.len() < 28 { return Err("account key file is corrupt".into()); }
            let mut key = lock_key(pass, &x[..16], 3, 64 * 1024, 4);
            let open = Aead::Aes256Gcm.open(&key, x[16..28].try_into().unwrap(), b"", &x[28..]);
            crypto::wipe(&mut key);
            d = open.ok_or("incorrect passphrase")?;
        }
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(d)).map_err(|_| "that isn't an account key")?;
        for i in 0..z.len().min(1000) {
            let Ok(f) = z.by_index(i) else { continue };
            let Ok(n) = f.name().map(|n| n.rsplit(['/', '\\']).next().unwrap_or("").to_string()) else { continue };
            if !want(&n) { continue; }
            let mut b = vec![];
            std::io::Read::read_to_end(&mut std::io::Read::take(f, MOST), &mut b).map_err(|e| e.to_string())?;
            files.push((n, b));
        }
    }
    Ok(move |n: &str| files.iter().find(|f| f.0 == n).map(|f| f.1.clone()))
}

/// Brings an account in from its key. The passphrase is checked first, so a
/// wrong one changes nothing here.
pub fn import(from: &Path, pass: &str) -> Res<Identity> {
    let get = bundle(from, pass)?;
    let raw = get("identity.json").ok_or("there's no identity.json in that")?;
    let j = String::from_utf8(raw.clone()).ok().and_then(|t| Json::parse(&t)).ok_or("identity.json isn't valid")?;
    let seed = opened(&j, pass)?;
    let id = Identity::new("", seed);
    if id.id != j.s("public_key").to_lowercase() { return Err("identity.json is corrupt (key mismatch)".into()); }
    let slug = id.id[..16].to_string();
    let dir = accounts_dir().join(&slug);
    util::write_atomic(&dir.join("identity.json"), &raw)?;
    for n in ["account.json", "pfp.png", "banner.png", "client-settings.json"] { if let Some(d) = get(n) { util::write_atomic(&dir.join(n), &d)?; } }
    if !dir.join("account.json").exists() { util::write_atomic(&dir.join("account.json"), jobj! { "username": "unnamed" }.pretty().as_bytes())?; }
    // Servers you don't have here yet.
    if let Some(v) = get("servers.json").and_then(|d| String::from_utf8(d).ok()).and_then(|t| Json::parse(&t)) {
        let mut have = servers_json(&slug);
        for s in v.arr() { let d = s.s("domain"); if !d.is_empty() && !have.iter().any(|h| crate::net::host_port(h.get("domain").str()) == crate::net::host_port(&d)) { have.push(s.clone()); } }
        save_servers(&slug, have);
    }
    let id = from_seed(&slug, seed)?;
    set_active(&slug)?;
    Ok(id)
}

/// The account in a folder, given its key — if it's that account's key.
pub fn from_seed(slug: &str, seed: [u8; 32]) -> Res<Identity> {
    let dir = accounts_dir().join(slug);
    let public = read_json(&dir.join("identity.json")).ok_or("couldn't read this account's identity.json")?.s("public_key").to_lowercase();
    let name = read_json(&dir.join("account.json")).map(|j| j.s("username")).filter(|n| !n.is_empty()).unwrap_or("unnamed".into());
    let id = Identity::new(&name, seed);
    if id.id != public { return Err("identity.json is corrupt (key mismatch)".into()); }
    Ok(id)
}
pub fn set_active(slug: &str) -> Res<()> { util::write_atomic(&config_dir().join("active_account"), slug.as_bytes()) }

/// Keeps an account's key here, locked with a passphrase.
pub fn write_identity(id: &Identity, pass: &str) -> Res<()> {
    let (salt, nonce): ([u8; 16], [u8; 12]) = (crypto::random_n(), crypto::random_n());
    let mut key = lock_key(pass, &salt, 3, 64 * 1024, 4);
    let ct = Aead::Aes256Gcm.seal(&key, &nonce, b"", &id.seed);
    crypto::wipe(&mut key);
    let identity = jobj! {
        "public_key": &id.id, "kdf": "argon2id", "kdf_salt": hex(&salt), "kdf_time": 3i64, "kdf_memory_kib": 65536i64, "kdf_threads": 4i64,
        "cipher": "aes-256-gcm", "nonce": hex(&nonce), "ciphertext": hex(&ct), "created_at": util::rfc3339(util::now()),
    };
    util::write_atomic(&accounts_dir().join(&id.id[..16]).join("identity.json"), identity.pretty().as_bytes())
}

pub fn create(username: &str, pass: &str) -> Res<Identity> {
    let username = username.trim();
    if username.is_empty() || username.len() > 32 { return Err("a username is 1 to 32 characters".into()); }
    if pass.is_empty() { return Err("passphrase cannot be empty".into()); }
    let id = Identity::new(username, crypto::random_n());
    let slug = id.id[..16].to_string();
    write_identity(&id, pass)?;
    util::write_atomic(&accounts_dir().join(&slug).join("account.json"), jobj! { "username": username, "created_at": util::rfc3339(util::now()) }.pretty().as_bytes())?;
    set_active(&slug)?;
    Ok(id)
}

// ── Saved servers ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Server { pub domain: String, pub key: String, pub name: String, pub user: String, /** The server's own name, and yours for it. */ pub own: String, pub custom: String }

static FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn old_path() -> PathBuf { config_dir().join("chriscord_servers.json") }
/// (Not signed in, there's no list: it has to be someone's.)
fn servers_path(slug: &str) -> Option<PathBuf> { (!slug.is_empty() && ![".", ".."].contains(&slug) && !slug.contains(['/', '\\'])).then(|| accounts_dir().join(slug).join("servers.json")) }
fn write_servers(p: &Path, v: Vec<Json>) { if let Err(e) = util::write_atomic(p, Json::Arr(v).pretty().as_bytes()) { crate::log!("saving the server list: {e}"); } }

/// An account's own servers. The first time, they're taken from the old list
/// everyone here shared: those it last joined under its own name or, if it's
/// the only account here, all of them. That list's left as it was, and
/// what's still in it is offered (old_servers).
pub fn servers_json(slug: &str) -> Vec<Json> {
    let Some(p) = servers_path(slug) else { return vec![] };
    let _one = FILES.lock().unwrap_or_else(|e| e.into_inner());
    if p.exists() { return read_json(&p).map(|j| j.arr().to_vec()).unwrap_or_default(); }
    let (name, only) = (meta(slug).s("username").to_lowercase(), list().len() <= 1);
    let mine: Vec<Json> = old_json().into_iter().filter(|s| only || !name.is_empty() && s.s("last_username").trim().to_lowercase() == name).collect();
    write_servers(&p, mine.clone());
    crate::cloud::forget_servers(slug);
    mine
}
pub fn save_servers(slug: &str, v: Vec<Json>) { if let Some(p) = servers_path(slug) { let _one = FILES.lock().unwrap_or_else(|e| e.into_inner()); write_servers(&p, v); } }

fn old_json() -> Vec<Json> { read_json(&old_path()).map(|j| j.arr().to_vec()).unwrap_or_default() }
fn not_mine(slug: &str) -> PathBuf { accounts_dir().join(slug).join("old_servers_dismissed") }
fn old_left(slug: &str) -> Vec<Json> {
    if slug.is_empty() || not_mine(slug).exists() { return vec![]; }
    let key = |j: &Json| crate::cloud::server_key(j.get("domain").str());
    let mut have: std::collections::HashSet<String> = servers_json(slug).iter().map(key).collect();
    old_json().into_iter().filter(|s| !s.s("domain").is_empty() && have.insert(key(s))).collect()
}
/// What's in the old list and not in this account's, for it to choose from.
pub fn old_servers(slug: &str) -> Vec<Server> { old_left(slug).iter().map(|j| Server { key: String::new(), ..server(j) }).collect() }
/// Adds those of them that are this account's, join keys and all.
pub fn take_old_servers(slug: &str, which: &[String]) {
    let mut v = servers_json(slug);
    // (The name with one is of whoever last joined it, maybe not this account:
    // it's filled in on connecting.)
    v.extend(old_left(slug).into_iter().filter(|s| which.contains(&s.s("domain"))).map(|mut s| { s.set("last_username", ""); s }));
    save_servers(slug, v);
    no_old_servers(slug); // (those not chosen are some other account's)
}
/// None of the rest are: this account isn't asked again. Once none will be,
/// the old list goes: it has join keys in it, and no more use.
pub fn no_old_servers(slug: &str) {
    if servers_path(slug).is_none() || util::write_atomic(&not_mine(slug), b"1").is_err() { return; }
    if list().iter().all(|a| not_mine(&a.slug).exists()) { let _one = FILES.lock().unwrap_or_else(|e| e.into_inner()); let _ = std::fs::remove_file(old_path()); }
}

pub fn servers(slug: &str) -> Vec<Server> { servers_json(slug).iter().map(server).collect() }
fn server(j: &Json) -> Server {
    let name = [j.s("custom_name"), j.s("display_name"), j.s("domain")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    Server { domain: j.s("domain"), key: j.s("server_key"), name, user: j.s("last_username"), own: j.s("display_name"), custom: j.s("custom_name") }
}

/// Remembers a server just joined, keeping the name you gave it yourself.
pub fn note_server(slug: &str, domain: &str, key: &str, name: &str, user: &str) {
    let mut v = servers_json(slug);
    let i = v.iter().position(|j| j.get("domain").str() == domain).unwrap_or_else(|| { v.push(jobj! { "domain": domain }); v.len() - 1 });
    v[i].set("server_key", key).set("display_name", name).set("last_username", user);
    save_servers(slug, v);
}
pub fn rename_server(slug: &str, from: &str, to: &str) {
    let mut v = servers_json(slug);
    for j in &mut v { if j.get("domain").str() == from { j.set("domain", to); } }
    save_servers(slug, v);
}
/// Changes a saved server in its place in the list.
pub fn edit_server(slug: &str, old: &str, domain: &str, key: &str, name: &str) -> Res<()> {
    let domain = domain.trim().trim_end_matches('/');
    if domain.is_empty() { return Err("the address can't be empty".into()); }
    let mut v = servers_json(slug);
    if domain != old && v.iter().any(|j| j.get("domain").str() == domain) { return Err(format!("{domain} is already in your server list")); }
    let j = v.iter_mut().find(|j| j.get("domain").str() == old).ok_or("that server isn't in your list any more")?;
    j.set("domain", domain).set("server_key", key.trim());
    if name.trim().is_empty() { j.remove("custom_name"); } else { j.set("custom_name", name.trim()); }
    save_servers(slug, v);
    Ok(())
}
/// What a server calls itself now. True if that's new.
pub fn call_server(slug: &str, domain: &str, name: &str) -> bool {
    let mut v = servers_json(slug);
    let Some(j) = v.iter_mut().find(|j| j.get("domain").str() == domain && j.get("display_name").str() != name) else { return false };
    j.set("display_name", name);
    save_servers(slug, v);
    true
}
/// Puts the servers in this order; any it leaves out stay, after them.
pub fn order_servers(slug: &str, order: &[String]) {
    let mut v = servers_json(slug);
    v.sort_by_key(|j| order.iter().position(|d| d == j.get("domain").str()).unwrap_or(usize::MAX));
    save_servers(slug, v);
}
pub fn remove_server(slug: &str, domain: &str) { save_servers(slug, servers_json(slug).into_iter().filter(|j| j.get("domain").str() != domain).collect()); }

#[cfg(test)]
#[test]
fn own_lists() {
    // (The folder's the whole program's: nothing else here may use it.)
    let d = std::env::temp_dir().join(format!("chriscord-lists-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    unsafe { std::env::set_var("CHRISCORD_CONFIG", &d) };
    let acc = |slug: &str, name: &str| { util::write_atomic(&d.join("accounts").join(slug).join("identity.json"), b"{}").unwrap(); change_meta(slug, |j| { j.set("username", name); }).unwrap(); };
    let one = |d: &str, u: &str| jobj! { "domain": d, "server_key": format!("key-{d}"), "display_name": d, "last_username": u };
    let old = Json::Arr(vec![one("a.net", "Ann"), one("https://b.net", "bob"), one("c.net", ""), one("d.net", "ann ")]).pretty();
    util::write_atomic(&d.join("chriscord_servers.json"), old.as_bytes()).unwrap();
    let names = |v: Vec<Server>| v.iter().map(|s| s.domain.clone()).collect::<Vec<_>>().join(" ");
    acc("aaaa", "ann"); acc("bbbb", "bob");
    // What was synced before isn't taken for removed since.
    util::write_atomic(&d.join("accounts/aaaa/cloud.json"), br#"{"server":"x","vault_version":3,"base":{"servers":{"a.net":"h"},"settings":"s"}}"#).unwrap();
    assert_eq!((names(servers("aaaa")), names(old_servers("aaaa"))), ("a.net d.net".into(), "https://b.net c.net".into()));
    let st = crate::cloud::state("aaaa");
    assert!(st.get("base").get("servers").is_null() && st.get("base").s("settings") == "s" && st.i("vault_version") == 3);
    assert_eq!(names(servers("bbbb")), "https://b.net");
    assert!(old_servers("aaaa").iter().all(|s| s.key.is_empty()), "no join keys in what's offered");
    // One's are never the other's.
    note_server("aaaa", "new.net", "k", "New", "ann");
    remove_server("aaaa", "a.net");
    assert_eq!((names(servers("aaaa")), names(servers("bbbb"))), ("d.net new.net".into(), "https://b.net".into()));
    // Chosen from the old list: with its key. One that's there by another address isn't offered.
    take_old_servers("bbbb", &["c.net".into(), "nowhere".into()]);
    assert_eq!(servers("bbbb").iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["key-https://b.net", "key-c.net"]);
    note_server("aaaa", "http://C.net/", "k", "C", "ann");
    assert_eq!((names(old_servers("bbbb")), names(old_servers("aaaa"))), ("".into(), "a.net https://b.net".into()));
    // Nobody signed in: nothing, and nothing written.
    save_servers("", vec![one("x", "")]); save_servers("../x", vec![one("x", "")]);
    assert!(servers("").is_empty() && old_servers("").is_empty() && !d.join("servers.json").exists() && !d.join("x").exists());
    assert_eq!(std::fs::read_to_string(d.join("chriscord_servers.json")).unwrap(), old, "the old list's left alone");
    // …until they've all chosen.
    no_old_servers("aaaa");
    assert!(!d.join("chriscord_servers.json").exists());
    util::write_atomic(&d.join("chriscord_servers.json"), old.as_bytes()).unwrap();
    // The only account here: all of them are its own.
    std::fs::remove_dir_all(d.join("accounts")).unwrap(); acc("cccc", "cat");
    assert_eq!(servers("cccc").len(), 4);
    let _ = std::fs::remove_dir_all(&d);
}
