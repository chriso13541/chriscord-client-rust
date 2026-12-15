//! The online account at chriscord.app (cloud.go, cloudproto.go): asking
//! about it and changing it. The password never leaves this computer: it's
//! stretched here, and only a key made from it is sent.
//!
//! Making an account online and syncing it aren't here: that merges your
//! server list and settings across computers, and stays with the Go client.
//! Both programs share the account's folder, so it picks up changes made here.

use crate::account::Identity;
use crate::crypto::{self, argon2::argon2id, Aead};
use crate::json::Json;
use crate::net::{http::Http, Kind, NetErr};
use crate::util::{self, hex, unhex, unhex_n, Res};
use crate::{jobj, pins, prefs};

const PROTO: &str = "chriscord-cloud-v1";
type Key = [u8; 32];

fn kdf(secret: &[u8], label: &str) -> Key { crypto::hkdf(secret, format!("{PROTO}/{label}").as_bytes()) }
fn aad(id: &str, kind: &str) -> Vec<u8> { format!("{PROTO}/wrap\0{kind}\0{id}").into_bytes() }
fn wrap(k: &Key, account: &Key, id: &str, kind: &str) -> String { let n: [u8; 12] = crypto::random_n(); hex(&[&n[..], &Aead::Aes256Gcm.seal(k, &n, &aad(id, kind), account)].concat()) }
fn unwrap(k: &Key, w: &str, id: &str, kind: &str) -> Option<Key> { let w = unhex(w).filter(|w| w.len() == 60)?; Aead::Aes256Gcm.open(k, w[..12].try_into().ok()?, &aad(id, kind), &w[12..])?.try_into().ok() }

/// How a password is stretched, as the service keeps it.
struct Stretch { salt: Vec<u8>, time: i64, mem: i64, threads: i64 }
impl Stretch {
    fn new() -> Stretch { Stretch { salt: crypto::random_n::<16>().into(), time: 3, mem: 64 * 1024, threads: 4 } }
    fn read(j: &Json) -> Option<Stretch> {
        let s = Stretch { salt: unhex(j.get("salt").str())?, time: j.i("time"), mem: j.i("mem_kib"), threads: j.i("threads") };
        // Never weaker than this, whatever the service says.
        (j.get("alg").str() == "argon2id" && s.salt.len() == 16 && (1..=10).contains(&s.time) && (19 * 1024..=1024 * 1024).contains(&s.mem) && (1..=16).contains(&s.threads)).then_some(s)
    }
    fn json(&self) -> Json { jobj! { "alg": "argon2id", "salt": hex(&self.salt), "time": self.time, "mem_kib": self.mem, "threads": self.threads } }
    fn text(&self) -> String { format!("argon2id:{}:{}:{}:{}", hex(&self.salt), self.time, self.mem, self.threads) }
    /// (what's sent to sign in, what the account key is wrapped with)
    fn keys(&self, pass: &str) -> (Key, Key) {
        let mut m = [0; 32];
        argon2id(pass.as_bytes(), &self.salt, self.time as u32, self.mem as u32, self.threads as u32, &mut m);
        let r = (kdf(&m, "auth"), kdf(&m, "wrap"));
        crypto::wipe(&mut m);
        r
    }
}

pub fn state(slug: &str) -> Json { std::fs::read_to_string(prefs::account_dir(slug).join("cloud.json")).ok().and_then(|s| Json::parse(&s)).unwrap_or_default() }

fn device() -> (String, String) {
    let p = util::config_dir().join("chriscord_device.json");
    let old = std::fs::read_to_string(&p).ok().and_then(|s| Json::parse(&s)).map(|j| j.s("secret")).filter(|s| unhex_n::<32>(s).is_some());
    let secret = old.unwrap_or_else(|| { let s = hex(&crypto::random_n::<32>()); let _ = util::write_atomic(&p, jobj! { "secret": s.as_str() }.to_string().as_bytes()); s });
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string();
    (secret, if host.is_empty() { "A Linux computer".into() } else { format!("{host} (Linux)") })
}

pub struct Cloud<'a> { id: &'a Identity, slug: String, http: Http, account: Json, key: Option<Key> }

impl<'a> Cloud<'a> {
    /// Signs in with the account's own key.
    pub fn open(id: &'a Identity) -> Res<Cloud<'a>> {
        let slug = id.id[..16].to_string();
        let st = state(&slug);
        if st.is_null() { return Err("this account isn't online".into()); }
        let server = Some(st.s("server")).filter(|s| !s.is_empty()).unwrap_or("https://chriscord.app".into());
        if !server.starts_with("https://") && !server.starts_with("http://localhost") && !server.starts_with("http://127.0.0.1") { return Err("the account service's address isn't https".into()); }
        let mut c = Cloud { id, slug, http: Http::new(&server, ""), account: Json::Null, key: None };
        c.http.bearer = true;
        let (secret, name) = device();
        let mut b = c.signed("login", &[&id.id])?;
        b.set("public_key", &id.id).set("device", secret).set("device_name", name);
        let r = c.call("POST", "/login/key", Some(b)).map_err(|e| if e.starts_with("404") { "gone".to_string() } else { e })?;
        c.http.token = r.s("token");
        c.account = r.get("account").clone();
        c.key = unwrap(&kdf(&id.seed, "identity-wrap"), r.get("wrapped_key").str(), &id.id, "identity");
        Ok(c)
    }

    fn call(&mut self, method: &str, path: &str, body: Option<Json>) -> Res<Json> {
        self.http.json(method, &format!("/api/v1{path}"), body.as_ref()).map_err(|e: NetErr| match e.kind { Kind::Status(404) => format!("404 {}", e.msg), Kind::Network => "couldn't reach chriscord.app — check your connection".into(), _ => e.msg })
    }

    /// Proof this account is doing `action`: both signatures over a fresh number.
    fn signed(&mut self, action: &str, fields: &[&str]) -> Res<Json> {
        let nonce = self.call("POST", "/challenge", Some(jobj! { "public_key": &self.id.id }))?.s("nonce");
        if nonce.is_empty() { return Err("the account service sent no challenge".into()); }
        let mut m = format!("{PROTO}/{action}\0{nonce}");
        for f in fields { m.push('\0'); m += f; }
        Ok(jobj! { "nonce": nonce, "signature": self.id.sign(m.as_bytes()), "pq_signature": pins::dsa_sign(self.id, m.as_bytes()) })
    }

    fn password(&mut self, pass: &str) -> Res<String> {
        let user = self.account.s("username");
        let r = self.call("POST", "/prelogin", Some(jobj! { "username": user }))?;
        Ok(hex(&Stretch::read(r.get("kdf")).ok_or("the account service sent odd password settings")?.keys(pass).0))
    }
    fn key(&self) -> Res<Key> { self.key.ok_or("couldn't open the account key".into()) }

    fn run(&mut self, what: &str, a: &Json) -> Res<String> {
        let me = self.id.id.clone();
        match what {
            "status" => { self.account = self.call("GET", "/account", None)?; Ok(String::new()) }
            "devices.remove" => self.call("POST", "/account/devices/remove", Some(jobj! { "id": a.i("id") })).map(|_| String::new()),
            "resend" => self.call("POST", "/account/verify/resend", Some(Json::obj())).map(|_| "Sent it again. It can take a minute, and check your spam folder.".into()),
            "username" => {
                let n = a.s("name");
                if !(2..=32).contains(&n.len()) || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) || !n.as_bytes()[0].is_ascii_alphanumeric() { return Err("Usernames are 2–32 letters, numbers, _ . or -, starting with a letter or number".into()); }
                let mut b = self.signed("claim", &[&me, &n])?;
                b.set("username", &n);
                self.account = self.call("POST", "/account/username", Some(b))?;
                let n = Some(self.account.s("username")).filter(|x| !x.is_empty()).unwrap_or(n);
                crate::account::change_meta(&self.slug, |j| { j.set("username", &n); })?;
                let mut st = state(&self.slug);
                st.set("username", &n);
                util::write_atomic(&prefs::account_dir(&self.slug).join("cloud.json"), st.pretty().as_bytes())?;
                Ok(format!("You're now {n}."))
            }
            "email" => {
                let e = a.s("email").trim().to_lowercase();
                if !e.split_once('@').is_some_and(|(u, d)| !u.is_empty() && d.contains('.') && !d.ends_with('.')) || e.len() > 254 || e.contains(|c: char| c <= ' ' || "<>,;\"".contains(c)) { return Err("That email address doesn't look right".into()); }
                let mut b = self.signed("email", &[&me, &e])?;
                b.set("email", &e);
                self.call("POST", "/account/email", Some(b))?;
                Ok(format!("Sent a confirmation link to {e}."))
            }
            "password" => {
                let (old, new) = (a.s("old"), a.s("new"));
                if new.chars().count() < 10 { return Err("Use at least 10 characters for the new password.".into()); }
                let old = self.password(&old)?;
                let s = Stretch::new();
                let (auth, w) = s.keys(&new);
                let (auth, wrapped) = (hex(&auth), wrap(&w, &self.key()?, &me, "password"));
                let mut b = self.signed("password", &[&me, &s.text(), &auth, &wrapped])?;
                b.set("kdf", s.json()).set("auth_key", auth).set("wrapped_password", wrapped).set("old_auth_key", old);
                self.call("POST", "/account/password", Some(b))?;
                Ok("Password changed. Your other computers stay signed in; new ones need the new password.".into())
            }
            "recovery" => {
                let auth = self.password(&a.s("password"))?;
                let raw: Key = crypto::random_n();
                let (ra, rw) = (hex(&kdf(&raw, "recovery-auth")), wrap(&kdf(&raw, "recovery-wrap"), &self.key()?, &me, "recovery"));
                let mut b = self.signed("recovery", &[&me, &ra, &rw])?;
                b.set("auth_key", auth).set("recovery_auth", ra).set("wrapped_recovery", rw);
                self.call("POST", "/account/recovery", Some(b))?;
                Ok(base32(&raw).as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-"))
            }
            "delete" => {
                let auth = self.password(&a.s("password"))?;
                let mut b = self.signed("delete", &[&me])?;
                b.set("auth_key", auth);
                self.call("POST", "/account/delete", Some(b))?;
                let _ = std::fs::remove_file(prefs::account_dir(&self.slug).join("cloud.json"));
                Ok("Your online account was deleted. This account is offline again.".into())
            }
            _ => Err("not something the account service does".into()),
        }
    }
}

fn base32(b: &[u8]) -> String { let mut o = String::new(); let (mut v, mut n) = (0u32, 0); for x in b { v = v << 8 | *x as u32; n += 8; while n >= 5 { n -= 5; o.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[(v >> n & 31) as usize] as char); } } if n > 0 { o.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[(v << (5 - n) & 31) as usize] as char); } o }

/// Does one thing with the online account; gives {account, devices, said}.
pub fn go(id: &Identity, what: &str, args: &Json) -> Res<Json> {
    let mut c = Cloud::open(id)?;
    let said = c.run(what, args).map_err(|e| e.trim_start_matches("404 ").to_string())?;
    if what == "delete" { return Ok(jobj! { "said": said }); }
    let d = c.call("GET", "/account/devices", None).map(|d| d.get("devices").clone()).unwrap_or(Json::Arr(vec![]));
    Ok(jobj! { "account": c.account.clone(), "devices": d, "said": said })
}

#[cfg(test)]
#[test]
fn keys() {
    let (k, a) = ([7; 32], [9; 32]);
    let w = wrap(&k, &a, "ab", "password");
    assert_eq!(unwrap(&k, &w, "ab", "password"), Some(a));
    assert_eq!(unwrap(&k, &w, "ab", "recovery"), None);
    assert_eq!(base32(b"foobar"), "MZXW6YTBOI"); // RFC 4648
    assert!(Stretch::read(&jobj! { "alg": "argon2id", "salt": "00".repeat(16), "time": 1i64, "mem_kib": 8i64, "threads": 1i64 }).is_none(), "weak settings refused");
}
