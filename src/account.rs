//! Accounts on this computer, and the saved servers — the Go client's files
//! (account.go, storage.go), read and written in the same format:
//!
//!   accounts/<fingerprint>/identity.json   public key + the encrypted seed
//!   accounts/<fingerprint>/account.json    the username (not secret)
//!   active_account                         which one signs in
//!   chriscord_servers.json                 saved servers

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
    let dir = accounts_dir().join(slug);
    let j = read_json(&dir.join("identity.json")).ok_or("couldn't read this account's identity.json")?;
    let bad = |what: &str| format!("identity.json has a corrupt {what}");
    let public = j.s("public_key").to_lowercase();
    unhex_n::<32>(&public).ok_or(bad("public key"))?;
    let salt = unhex(j.get("kdf_salt").str()).ok_or(bad("salt"))?;
    let nonce = unhex_n::<12>(j.get("nonce").str()).ok_or(bad("nonce"))?;
    let ct = unhex(j.get("ciphertext").str()).ok_or(bad("ciphertext"))?;
    let (t, m, p) = (j.i("kdf_time"), j.i("kdf_memory_kib"), j.i("kdf_threads"));
    // Sane limits: the file could come from anyone's "account key".
    if !(1..=64).contains(&t) || !(8..=4 << 20).contains(&m) || !(1..=64).contains(&p) { return Err(bad("key setting")); }
    let mut key = lock_key(pass, &salt, t as u32, m as u32, p as u32);
    let seed = Aead::Aes256Gcm.open(&key, &nonce, b"", &ct);
    crypto::wipe(&mut key);
    let seed: [u8; 32] = seed.ok_or("incorrect passphrase")?.try_into().map_err(|_| bad("ciphertext"))?;
    let name = read_json(&dir.join("account.json")).map(|j| j.s("username")).filter(|n| !n.is_empty()).unwrap_or("unnamed".into());
    let id = Identity::new(&name, seed);
    if id.id != public { return Err("identity.json is corrupt (key mismatch)".into()); }
    util::write_atomic(&config_dir().join("active_account"), slug.as_bytes())?;
    Ok(id)
}

pub fn create(username: &str, pass: &str) -> Res<Identity> {
    let username = username.trim();
    if username.is_empty() || username.len() > 32 { return Err("a username is 1 to 32 characters".into()); }
    if pass.is_empty() { return Err("passphrase cannot be empty".into()); }
    let id = Identity::new(username, crypto::random_n());
    let slug = id.id[..16].to_string();
    let dir = accounts_dir().join(&slug);
    let (salt, nonce): ([u8; 16], [u8; 12]) = (crypto::random_n(), crypto::random_n());
    let mut key = lock_key(pass, &salt, 3, 64 * 1024, 4);
    let ct = Aead::Aes256Gcm.seal(&key, &nonce, b"", &id.seed);
    crypto::wipe(&mut key);
    let at = util::rfc3339(util::now());
    let identity = jobj! {
        "public_key": &id.id, "kdf": "argon2id", "kdf_salt": hex(&salt), "kdf_time": 3i64, "kdf_memory_kib": 65536i64, "kdf_threads": 4i64,
        "cipher": "aes-256-gcm", "nonce": hex(&nonce), "ciphertext": hex(&ct), "created_at": at.as_str(),
    };
    util::write_atomic(&dir.join("identity.json"), identity.pretty().as_bytes())?;
    util::write_atomic(&dir.join("account.json"), jobj! { "username": username, "created_at": at }.pretty().as_bytes())?;
    util::write_atomic(&config_dir().join("active_account"), slug.as_bytes())?;
    Ok(id)
}

// ── Saved servers ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Server { pub domain: String, pub key: String, pub name: String, pub user: String, /** The server's own name, and yours for it. */ pub own: String, pub custom: String }

fn servers_path() -> PathBuf { config_dir().join("chriscord_servers.json") }
fn servers_json() -> Vec<Json> { read_json(&servers_path()).map(|j| j.arr().to_vec()).unwrap_or_default() }
fn save_servers(v: Vec<Json>) { if let Err(e) = util::write_atomic(&servers_path(), Json::Arr(v).pretty().as_bytes()) { crate::log!("saving the server list: {e}"); } }

pub fn servers() -> Vec<Server> {
    servers_json().iter().map(|j| {
        let name = [j.s("custom_name"), j.s("display_name"), j.s("domain")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
        Server { domain: j.s("domain"), key: j.s("server_key"), name, user: j.s("last_username"), own: j.s("display_name"), custom: j.s("custom_name") }
    }).collect()
}

/// Remembers a server just joined, keeping the name you gave it yourself.
pub fn note_server(domain: &str, key: &str, name: &str, user: &str) {
    let mut v = servers_json();
    let i = v.iter().position(|j| j.get("domain").str() == domain).unwrap_or_else(|| { v.push(jobj! { "domain": domain }); v.len() - 1 });
    v[i].set("server_key", key).set("display_name", name).set("last_username", user);
    save_servers(v);
}
pub fn rename_server(from: &str, to: &str) {
    let mut v = servers_json();
    for j in &mut v { if j.get("domain").str() == from { j.set("domain", to); } }
    save_servers(v);
}
/// Changes a saved server in its place in the list.
pub fn edit_server(old: &str, domain: &str, key: &str, name: &str) -> Res<()> {
    let domain = domain.trim().trim_end_matches('/');
    if domain.is_empty() { return Err("the address can't be empty".into()); }
    let mut v = servers_json();
    if domain != old && v.iter().any(|j| j.get("domain").str() == domain) { return Err(format!("{domain} is already in your server list")); }
    let j = v.iter_mut().find(|j| j.get("domain").str() == old).ok_or("that server isn't in your list any more")?;
    j.set("domain", domain).set("server_key", key.trim());
    if name.trim().is_empty() { j.remove("custom_name"); } else { j.set("custom_name", name.trim()); }
    save_servers(v);
    Ok(())
}
pub fn remove_server(domain: &str) { save_servers(servers_json().into_iter().filter(|j| j.get("domain").str() != domain).collect()); }
