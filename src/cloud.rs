//! The online account at chriscord.app (cloud.go, cloudproto.go): asking
//! about it and changing it. The password never leaves this computer: it's
//! stretched here, and only a key made from it is sent.
//!
//! Signing in on a new computer, making an account online and keeping it the
//! same everywhere are here too: your key, profile, pictures, appearance and
//! saved servers go to chriscord.app as one sealed file (the vault), merged
//! by the Go client's rules, so the two can take turns.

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
    let host = if cfg!(windows) { std::env::var("COMPUTERNAME").unwrap_or_default() } else { std::fs::read_to_string("/proc/sys/kernel/hostname").ok().or_else(|| std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into())).unwrap_or_default() }.trim().to_string();
    let os = if cfg!(windows) { "Windows" } else if cfg!(target_os = "macos") { "Mac" } else { "Linux" };
    (secret, if host.is_empty() { format!("A {os} computer") } else { format!("{host} ({os})") })
}

pub struct Cloud<'a> { id: &'a Identity, slug: String, http: Http, account: Json, key: Option<Key> }

impl<'a> Cloud<'a> {
    /// Signs in with the account's own key.
    pub fn open(id: &'a Identity) -> Res<Cloud<'a>> {
        let slug = id.id[..16].to_string();
        let st = state(&slug);
        if st.is_null() { return Err("this account isn't online".into()); }
        let server = safe(Some(st.s("server")).filter(|s| !s.is_empty()).unwrap_or("https://chriscord.app".into()))?;
        let mut c = Cloud { id, slug, http: Http::new(&server, ""), account: Json::Null, key: None };
        c.http.bearer = true;
        let (secret, name) = device();
        let mut b = c.signed("login", &[&id.id])?;
        b.set("public_key", &id.id).set("device", secret).set("device_name", name);
        let r = c.call("POST", "/login/key", Some(b)).map_err(|e| if e.starts_with("404") { "gone".to_string() } else { e })?;
        c.http.token = r.s("token");
        c.account = r.get("account").clone();
        c.key = unwrap(&kdf(&id.seed, "identity-wrap"), r.get("wrapped_key").str(), &id.id, "identity");
        c.add_pq();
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
                good_name(&n)?;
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
                let e = good_email(&a.s("email"))?;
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
                let (shown, ra, rw) = new_recovery(&self.key()?, &me);
                let mut b = self.signed("recovery", &[&me, &ra, &rw])?;
                b.set("auth_key", auth).set("recovery_auth", ra).set("wrapped_recovery", rw);
                self.call("POST", "/account/recovery", Some(b))?;
                Ok(shown)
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

fn safe(server: String) -> Res<String> {
    if server.starts_with("https://") || server.starts_with("http://localhost") || server.starts_with("http://127.0.0.1") { Ok(server) } else { Err("the account service's address isn't https".into()) }
}
/// chriscord.app, or CHRISCORD_CLOUD for testing against your own copy.
pub fn service() -> String { std::env::var("CHRISCORD_CLOUD").ok().map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty()).unwrap_or("https://chriscord.app".into()) }

pub fn good_name(n: &str) -> Res<()> { if (2..=32).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) && n.as_bytes()[0].is_ascii_alphanumeric() { Ok(()) } else { Err("Usernames are 2–32 letters, numbers, _ . or -, starting with a letter or number".into()) } }
fn good_email(e: &str) -> Res<String> {
    let e = e.trim().to_lowercase();
    if !e.split_once('@').is_some_and(|(u, d)| !u.is_empty() && d.contains('.') && !d.ends_with('.')) || e.len() > 254 || e.contains(|c: char| c <= ' ' || "<>,;\"".contains(c)) { return Err("That email address doesn't look right".into()); }
    Ok(e)
}
fn good_password(p: &str) -> Res<()> { if p.chars().count() < 10 { Err("Use at least 10 characters for the password.".into()) } else { Ok(()) } }

/// A new recovery key: (what to show, what proves it, the account key under it).
fn new_recovery(account: &Key, id: &str) -> (String, String, String) {
    let raw: Key = crypto::random_n();
    let shown = base32(&raw).as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-");
    (shown, hex(&kdf(&raw, "recovery-auth")), wrap(&kdf(&raw, "recovery-wrap"), account, id, "recovery"))
}
/// Reads a typed recovery key: any case, spaces or dashes anywhere, and the
/// usual look-alikes (0 and O, 1 and I, 8 and B) forgiven.
fn read_recovery(s: &str) -> Res<Vec<u8>> {
    let bad = "That doesn't look like a recovery key (it's 52 letters and numbers, like ABCD-EFGH-… — or 32 for one made before December 2026)";
    let (mut v, mut n, mut out) = (0u32, 0, vec![]);
    for c in s.to_uppercase().chars().filter(|c| *c != '-' && !c.is_whitespace()) {
        let c = match c { '0' => 'O', '1' => 'I', '8' => 'B', c => c };
        let d = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".find(c).ok_or(bad)? as u32;
        v = (v << 5 | d) & 0xfff;
        n += 5;
        if n >= 8 { n -= 8; out.push((v >> n) as u8); }
    }
    if out.len() == 32 || out.len() == 20 { Ok(out) } else { Err(bad.into()) }
}

// ── Signing in on this computer ──────────────────────────────────────────────

/// Without an account yet: a plain call to the service.
fn plain(http: &mut Http, path: &str, body: Json) -> Res<Json> {
    http.json("POST", &format!("/api/v1{path}"), Some(&body)).map_err(|e| if e.kind == Kind::Network { "Couldn't reach chriscord.app — check your connection".into() } else { e.msg })
}

/// Brings an online account to this computer with its password, which then
/// unlocks it here too. `wait` hears where the confirmation email went, the
/// first time on a computer; `stop` gives up waiting for it.
pub fn sign_in(user: &str, pass: &str, wait: &dyn Fn(&str), stop: &dyn Fn() -> bool) -> Res<Identity> {
    let mut http = Http::new(&safe(service())?, "");
    http.bearer = true;
    let k = plain(&mut http, "/prelogin", jobj! { "username": user.trim() })?;
    let (auth, w) = Stretch::read(k.get("kdf")).ok_or("the account service sent odd password settings")?.keys(pass);
    let (dev, dev_name) = device();
    let mut r = plain(&mut http, "/login", jobj! { "username": user.trim(), "auth_key": hex(&auth), "device": &dev, "device_name": dev_name })?;
    if !r.s("approval").is_empty() {
        wait(&r.s("email"));
        let (ask, until) = (r.s("approval"), std::time::Instant::now() + std::time::Duration::from_secs(r.i("expires_in").clamp(0, 3600) as u64 + 30));
        loop {
            for _ in 0..30 { if stop() { return Err("Sign-in cancelled".into()); } std::thread::sleep(std::time::Duration::from_millis(100)); }
            if std::time::Instant::now() > until { return Err("The email wasn't confirmed in time — sign in again for a new one".into()); }
            match http.json("POST", "/api/v1/login/approval", Some(&jobj! { "approval": &ask, "device": &dev })) {
                Ok(j) if !j.s("token").is_empty() => { r = j; break; }
                Err(e) if e.kind != Kind::Network => return Err(e.msg),
                _ => {} // not yet, or a blip
            }
        }
    }
    let id = r.get("account").s("public_key");
    let key = unwrap(&w, r.get("wrapped_key").str(), &id, "password").ok_or("Couldn't open the account key")?;
    let who = fetch_identity(&mut http, &r, &key)?;
    adopt(&who, r.get("account"), pass, false)?;
    Ok(who)
}

/// Signs in with the recovery key and sets a new password; gives the new
/// recovery key with it ("" if making one failed).
pub fn recover(user: &str, typed: &str, pass: &str) -> Res<(Identity, String)> {
    good_password(pass)?;
    let raw = read_recovery(typed)?;
    let (ra, rw) = (hex(&kdf(&raw, "recovery-auth")), kdf(&raw, "recovery-wrap"));
    let mut http = Http::new(&safe(service())?, "");
    http.bearer = true;
    let (dev, dev_name) = device();
    let r = plain(&mut http, "/login/recovery", jobj! { "username": user.trim(), "recovery_auth": &ra, "device": dev, "device_name": dev_name })?;
    let me = r.get("account").s("public_key");
    let key = unwrap(&rw, r.get("wrapped_key").str(), &me, "recovery").ok_or("Couldn't open the account key")?;
    let who = fetch_identity(&mut http, &r, &key)?;
    // A new password, approved by the account and proven by the recovery key.
    let s = Stretch::new();
    let (auth, w) = s.keys(pass);
    let (auth, wrapped) = (hex(&auth), wrap(&w, &key, &me, "password"));
    let shown = {
        let mut c = Cloud { id: &who, slug: me[..16].into(), http, account: r.get("account").clone(), key: Some(key) };
        let mut b = c.signed("password", &[&me, &s.text(), &auth, &wrapped])?;
        b.set("kdf", s.json()).set("auth_key", auth.as_str()).set("wrapped_password", wrapped).set("recovery_auth", ra);
        c.call("POST", "/account/password", Some(b))?;
        // The old recovery key's been used: a new one.
        let (shown, ra, rw) = new_recovery(&key, &me);
        c.signed("recovery", &[&me, &ra, &rw]).and_then(|mut b| { b.set("auth_key", auth).set("recovery_auth", ra).set("wrapped_recovery", rw); c.call("POST", "/account/recovery", Some(b)) }).map(|_| shown).unwrap_or_else(|e| { crate::log!("cloud: recovered, but making a new recovery key failed: {e}"); String::new() })
    };
    adopt(&who, r.get("account"), pass, true)?;
    Ok((who, shown))
}

/// The account inside the vault, checked against its public key.
fn fetch_identity(http: &mut Http, login: &Json, key: &Key) -> Res<Identity> {
    http.token = login.s("token");
    let id = login.get("account").s("public_key");
    if unhex_n::<32>(&id).is_none() { return Err("the account service sent no public key".into()); }
    let (v, blob) = get_vault(http)?;
    let vault = Vault::open(key, &id, v, &blob.ok_or("This account hasn't finished its first sync — sign in on the computer it was made on once more, then try again")?)?;
    let who = Identity::new(&login.get("account").s("username"), unhex_n(&vault.seed).ok_or("the synced copy has no usable account key")?);
    if who.id != id.to_lowercase() { return Err("The synced account key doesn't match this account — not using it".into()); }
    Ok(who)
}

/// Makes a fetched account one of this computer's. Its passphrase here is
/// the password, unless it's been here before with one of its own.
fn adopt(id: &Identity, acc: &Json, pass: &str, rekey: bool) -> Res<()> {
    let slug = &id.id[..16];
    let dir = prefs::account_dir(slug);
    if rekey || !dir.join("identity.json").is_file() { crate::account::write_identity(id, pass)?; if rekey { crate::remember::forget(slug); } }
    crate::account::change_meta(slug, |j| { if j.s("username").is_empty() { j.set("username", acc.s("username")); } })?;
    let mut st = state(slug);
    if st.is_null() || st.s("server") != service() { st = jobj! { "server": service(), "linked_at": util::rfc3339(util::now()), "vault_version": 0i64, "last_sync": "0001-01-01T00:00:00Z", "base": Json::obj() }; }
    st.set("username", acc.s("username"));
    save_state(slug, &st)?;
    crate::account::set_active(slug)
}

/// Its list's been started afresh, perhaps with fewer in it for now. What was
/// synced last time would make those look removed, here and then everywhere.
pub fn forget_servers(slug: &str) {
    let mut st = state(slug);
    if st.get("base").get("servers").is_null() { return; }
    st.at("base").remove("servers");
    if let Err(e) = save_state(slug, &st) { crate::log!("cloud: {e}"); }
}
fn save_state(slug: &str, st: &Json) -> Res<()> { util::write_atomic(&prefs::account_dir(slug).join("cloud.json"), st.pretty().as_bytes()) }

/// Makes an account online; gives its recovery key, to be shown once.
pub fn link(id: &Identity, name: &str, email: &str, pass: &str) -> Res<String> {
    let (slug, me, name) = (&id.id[..16], id.id.clone(), name.trim());
    if !state(slug).is_null() { return Err("This account is already online".into()); }
    good_name(name)?;
    let email = good_email(email)?;
    good_password(pass)?;
    let key: Key = crypto::random_n();
    let s = Stretch::new();
    let (auth, w) = s.keys(pass);
    let (auth, wp) = (hex(&auth), wrap(&w, &key, &me, "password"));
    let (shown, ra, wr) = new_recovery(&key, &me);
    let wi = wrap(&kdf(&id.seed, "identity-wrap"), &key, &me, "identity");
    let server = safe(service())?;
    let mut c = Cloud { id, slug: slug.into(), http: Http::new(&server, ""), account: Json::Null, key: Some(key) };
    c.http.bearer = true;
    let mut b = c.signed("register", &[name, &email, &me, &s.text(), &auth, &ra, &wp, &wr, &wi])?;
    let claim = id.sign(format!("{PROTO}/claim\0{}\0{me}\0{name}", b.s("nonce")).as_bytes());
    let (dev, dev_name) = device();
    b.set("username", name).set("email", email).set("public_key", me.as_str()).set("claim_signature", claim).set("kdf", s.json()).set("auth_key", auth).set("recovery_auth", ra)
        .set("wrapped_password", wp).set("wrapped_recovery", wr).set("wrapped_identity", wi).set("device", dev).set("device_name", dev_name)
        .set("pq_key", util::b64(&id.dsa.pk)).set("pq_bind", id.sign(&pins::bind_message(&unhex(&me).unwrap(), &id.dsa.pk)));
    let r = c.call("POST", "/register", Some(b))?;
    save_state(slug, &jobj! { "server": server, "username": r.get("account").s("username"), "linked_at": util::rfc3339(util::now()), "vault_version": 0i64, "last_sync": "0001-01-01T00:00:00Z", "base": Json::obj() })?;
    if let Err(e) = sync(id) { crate::log!("cloud: first upload failed (will retry): {e}"); }
    Ok(shown)
}

impl Cloud<'_> {
    /// Adds the account's ML-DSA key if it was put online before there was
    /// one; from then on the service wants both signatures.
    fn add_pq(&mut self) {
        if !self.account.s("pq_key").is_empty() { return; }
        let (me, key) = (self.id.id.clone(), util::b64(&self.id.dsa.pk));
        let r = self.signed("pqkey", &[&me, &key]).and_then(|mut b| { b.set("pq_key", key.as_str()).set("pq_bind", self.id.sign(&pins::bind_message(&unhex(&me).unwrap(), &self.id.dsa.pk))); self.call("POST", "/account/pq-key", Some(b)) });
        if let Err(e) = r { crate::log!("cloud: couldn't add the quantum-safe key: {e}"); } // an older service, or a hiccup: next time
    }
}

// ── Who a key belongs to ─────────────────────────────────────────────────────

/// What chriscord.app's directory says of a key (keycheck.go): {is: verified,
/// unlisted, problem, error or off, name, note, problem}. Nothing's asked
/// unless your own account is online.
pub fn whose(slug: &str, key: &str) -> Json {
    let st = state(slug);
    if st.is_null() { return jobj! { "is": "off" }; }
    let Ok(server) = safe(st.s("server")) else { return jobj! { "is": "off" } };
    let mut http = Http::new(&server, "");
    let mut ask = |k: &str| http.json("POST", "/api/v1/directory/lookup", Some(&jobj! { "keys": vec![Json::from(k)] })).map(|j| j.get("entries").get(k).clone());
    let Ok(e) = ask(key) else { return jobj! { "is": "error", "note": "couldn't reach chriscord.app" } };
    judge(key, &e, &mut |k| ask(k).ok())
}
/// Every entry in a key's history has to be signed by it, and the name it
/// has now be the last one it claimed.
fn history(key: &str, e: &Json) -> Res<()> {
    if !e.get("public_key").str().eq_ignore_ascii_case(key) { return Err("the directory answered about a different key".into()); }
    let k = unhex(key).unwrap_or_default();
    let mut last = String::new();
    for h in e.get("history").arr() {
        let signed = |m: String| unhex(h.get("signature").str()).is_some_and(|s| crypto::ed25519_verify(&k, m.as_bytes(), &s));
        match h.get("event").str() {
            "register" | "rename" => { if !signed(format!("{PROTO}/claim\0{}\0{key}\0{}", h.s("nonce"), h.s("username"))) { return Err("a name in its history isn't signed by the key".into()); } last = h.s("username"); }
            "delete" => { if !signed(format!("{PROTO}/delete\0{}\0{key}", h.s("nonce"))) { return Err("a deletion in its history isn't signed by the key".into()); } last.clear(); }
            "expired" => last.clear(),
            _ => {}
        }
    }
    if e.b("online") && e.s("username") != last { return Err("its current name isn't one the key claimed".into()); }
    Ok(())
}
fn judge(key: &str, e: &Json, ask: &mut dyn FnMut(&str) -> Option<Json>) -> Json {
    if e.is_null() { return jobj! { "is": "unlisted" }; }
    if let Err(p) = history(key, e) { return jobj! { "is": "problem", "problem": p }; }
    if !e.b("online") {
        let was = e.get("history").arr().iter().rev().map(|h| h.s("username")).find(|n| !n.is_empty());
        return was.map_or(jobj! { "is": "unlisted" }, |n| jobj! { "is": "unlisted", "note": format!("used to be chriscord.app user {n}"), "name": n });
    }
    let name = e.s("username");
    let mut v = jobj! { "is": "verified", "name": &name };
    if !e.b("email_verified") { v.set("note", "hasn't confirmed their email yet"); }
    // Keys never change: a name that's on another key than before is either
    // a new owner, after the old one gave it up, or someone pretending.
    let p = util::config_dir().join("chriscord_directory_names.json");
    let mut names = std::fs::read_to_string(&p).ok().and_then(|s| Json::parse(&s)).unwrap_or(Json::obj());
    let k = name.trim().to_lowercase();
    let old = names.s(&k);
    if old == key { return v; }
    if !old.is_empty() {
        let Some(o) = ask(&old) else { return jobj! { "is": "error", "note": "couldn't reach chriscord.app" } };
        if o.is_null() || o.b("online") || history(&old, &o).is_err() { return jobj! { "is": "problem", "name": &name, "problem": format!("chriscord.app now lists {name} under a different key than before. Keys never change, so this may be someone impersonating them.") }; }
        v.set("note", "this name belonged to someone else before (they deleted that account)");
    }
    names.set(&k, key);
    let _ = util::write_atomic(&p, names.pretty().as_bytes());
    v
}
/// The start of a key, for reading out: 32 characters in fours.
pub fn fingerprint(key: &str) -> String { key.as_bytes().chunks(4).take(8).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ") }

// ── The vault ────────────────────────────────────────────────────────────────

/// What's synced: the key, profile, pictures, appearance and servers.
#[derive(Clone, Default, PartialEq)]
struct Vault { seed: String, profile: Json, settings: String, settings_at: i64, servers: Vec<Json>, pfp: Vec<u8>, banner: Vec<u8> }

fn vault_aad(id: &str, v: i64) -> Vec<u8> { format!("{PROTO}/vault\0{id}\0{v}").into_bytes() }
impl Vault {
    fn open(key: &Key, id: &str, version: i64, blob: &[u8]) -> Res<Vault> {
        let b = blob.strip_prefix(b"CCV1").filter(|b| b.len() >= 28).ok_or("not a Chriscord vault")?;
        let plain = Aead::Aes256Gcm.open(key, b[..12].try_into().unwrap(), &vault_aad(id, version), &b[12..]).ok_or("the synced copy doesn't open (wrong key, or it was tampered with)")?;
        let corrupt = |e: &dyn std::fmt::Display| format!("the synced copy is corrupt: {e}");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(plain)).map_err(|e| corrupt(&e))?;
        let mut v = Vault::default();
        let mut found = false;
        for i in 0..z.len() {
            let f = z.by_index(i).map_err(|e| corrupt(&e))?;
            let name = f.name().map_err(|e| corrupt(&e))?.to_string();
            let mut d = vec![];
            std::io::Read::read_to_end(&mut std::io::Read::take(f, 64 << 20), &mut d).map_err(|e| corrupt(&e))?;
            match name.as_str() {
                "pfp.png" => v.pfp = d,
                "banner.png" => v.banner = d,
                "vault.json" => {
                    let s = String::from_utf8(d).map_err(|e| corrupt(&e))?;
                    let j = Json::parse(&s).ok_or("the synced copy is corrupt")?;
                    (v.seed, v.profile, v.settings_at, v.servers) = (j.s("seed"), j.get("profile").clone(), j.i("settings_at"), j.get("servers").arr().to_vec());
                    v.settings = Json::raw(&s, "settings").filter(|s| *s != "null").unwrap_or("").into();
                    found = true;
                }
                _ => {}
            }
        }
        if found { Ok(v) } else { Err("the synced copy is corrupt (no vault.json)".into()) }
    }
    fn seal(&self, key: &Key, id: &str, version: i64) -> Res<Vec<u8>> {
        let mut doc = format!("{{\"format\":1,\"seed\":{},\"profile\":{}", Json::from(&self.seed), self.profile);
        if !self.settings.trim().is_empty() { doc += &format!(",\"settings\":{}", self.settings); }
        if self.settings_at != 0 { doc += &format!(",\"settings_at\":{}", self.settings_at); }
        doc += &format!(",\"servers\":{}}}", Json::Arr(self.servers.clone()));
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (n, d) in [("vault.json", doc.as_bytes()), ("pfp.png", &self.pfp), ("banner.png", &self.banner)] {
            if d.is_empty() { continue; }
            z.start_file(n, zip::write::SimpleFileOptions::default()).map_err(|e| e.to_string())?;
            std::io::Write::write_all(&mut z, d).map_err(|e| e.to_string())?;
        }
        let plain = z.finish().map_err(|e| e.to_string())?.into_inner();
        let n: [u8; 12] = crypto::random_n();
        Ok([b"CCV1", &n[..], &Aead::Aes256Gcm.seal(key, &n, &vault_aad(id, version), &plain)].concat())
    }
    /// This computer's side.
    fn here(id: &Identity) -> Vault {
        let slug = &id.id[..16];
        let (m, dir) = (crate::account::meta(slug), prefs::account_dir(slug));
        let mut profile = jobj! { "created_at": Some(m.s("created_at")).filter(|s| !s.is_empty()).unwrap_or("0001-01-01T00:00:00Z".into()) };
        for k in ["pfp_updated_at", "bio", "tint", "nickname", "profile_updated_at"] { let v = m.get(k); if !v.is_null() && v.int() + v.str().len() as i64 != 0 { profile.set(k, v.clone()); } }
        let p = dir.join("client-settings.json");
        let settings = std::fs::read_to_string(&p).ok().filter(|s| Json::parse(s).is_some()).unwrap_or_default();
        let at = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap_or_default();
        Vault { seed: hex(&id.seed), profile, settings_at: if settings.is_empty() { 0 } else { at }, settings, servers: crate::account::servers_json(slug), pfp: read("pfp.png"), banner: read("banner.png") }
    }
}

/// Addresses compared without http(s):// or a trailing slash.
pub fn server_key(d: &str) -> String { let d = d.trim().trim_end_matches('/').to_lowercase(); d.strip_prefix("https://").or(d.strip_prefix("http://")).unwrap_or(&d).into() }
/// A saved server as the Go client hashes it: its fields, in its order.
fn server_hash(s: &Json) -> String {
    let mut j = jobj! { "domain": s.s("domain"), "server_key": s.s("server_key"), "display_name": s.s("display_name"), "last_username": s.s("last_username") };
    if !s.s("custom_name").is_empty() { j.set("custom_name", s.s("custom_name")); }
    hex(&crypto::sha256(j.go().as_bytes()))
}
fn settings_hash(s: &str) -> String { if s.trim().is_empty() { String::new() } else { hex(&crypto::sha256(s.as_bytes())) } }

/// What a merge took from elsewhere.
#[derive(Default, Debug, PartialEq, Clone, Copy)]
pub struct Took { pub profile: bool, pub pfp: bool, pub settings: bool, pub servers: bool, pub name: bool }

/// This computer's copy put together with the synced one (mergeVault).
/// `base` is what they last agreed on, which tells "removed here" from "added
/// elsewhere".
fn merge(local: &Vault, remote: &Vault, base: &Json) -> (Vault, Took) {
    let (mut m, mut t) = (local.clone(), Took::default());
    let (lp, rp) = (&local.profile, &remote.profile);
    if rp.i("profile_updated_at") > lp.i("profile_updated_at") {
        for k in ["bio", "tint", "nickname", "profile_updated_at"] { if rp.get(k).is_null() { m.profile.remove(k) } else { m.profile.set(k, rp.get(k).clone()); } }
        m.banner = remote.banner.clone();
        t.profile = true;
    }
    if rp.i("pfp_updated_at") > lp.i("pfp_updated_at") && !remote.pfp.is_empty() { m.profile.set("pfp_updated_at", rp.i("pfp_updated_at")); m.pfp = remote.pfp.clone(); t.pfp = true; }
    let when = |j: &Json| util::parse_time(j.get("created_at").str()).filter(|t| *t > -62_000_000_000);
    if when(rp).is_some_and(|r| when(lp).is_none_or(|l| r < l)) { m.profile.set("created_at", rp.s("created_at")); }
    // Appearance: whichever side changed since they agreed; both, the newer.
    let (lh, rh, bh) = (settings_hash(&local.settings), settings_hash(&remote.settings), base.s("settings"));
    if !rh.is_empty() && rh != lh && (lh.is_empty() || lh == bh || (rh != bh && remote.settings_at > local.settings_at)) { (m.settings, m.settings_at) = (remote.settings.clone(), remote.settings_at); t.settings = true; }
    // Servers, one at a time.
    let old = |k: &str| base.get("servers").get(k).opt_str();
    let mut seen: Vec<String> = vec![];
    let mut out = vec![];
    for l in &local.servers {
        let k = server_key(l.get("domain").str());
        if seen.contains(&k) { continue; }
        let lh = server_hash(l);
        match remote.servers.iter().rev().find(|r| server_key(r.get("domain").str()) == k) {
            Some(r) if server_hash(r) != lh && old(&k) == Some(&lh) => { out.push(r.clone()); t.servers = true; } // changed elsewhere only
            Some(_) => out.push(l.clone()),
            None if old(&k) == Some(&lh) => t.servers = true, // removed elsewhere, as it was here
            None => out.push(l.clone()),
        }
        seen.push(k);
    }
    for r in &remote.servers {
        let k = server_key(r.get("domain").str());
        if seen.contains(&k) || old(&k) == Some(&server_hash(r)) { seen.push(k); continue; } // there already, or removed here
        seen.push(k);
        out.push(r.clone());
        t.servers = true;
    }
    m.servers = out;
    (m, t)
}

fn get_vault(http: &mut Http) -> Res<(i64, Option<Vec<u8>>)> {
    let r = http.raw("GET", "/api/v1/vault", None).map_err(|_| "couldn't reach chriscord.app — check your connection".to_string())?;
    if r.status >= 400 { return Err(format!("couldn't download your synced data ({})", r.status)); }
    let v = r.header("x-vault-version").parse().unwrap_or(0);
    Ok((v, (r.status != 204).then_some(r.body)))
}

/// Fetches the vault, merges it with what's here, keeps whatever's new here
/// and uploads if anything's new there.
pub fn sync(id: &Identity) -> Res<Took> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock();
    let slug = &id.id[..16];
    crate::account::servers_json(slug); // (its own list from here on: that may change what's below)
    let mut st = state(slug);
    if st.is_null() { return Ok(Took::default()); }
    let mut c = Cloud::open(id)?;
    for _ in 0..4 {
        c.account = c.call("GET", "/account", None)?;
        let (version, blob) = get_vault(&mut c.http)?;
        let seen = st.i("vault_version");
        if version < seen { return Err(format!("chriscord.app sent an older copy of your data (version {version}, this computer has seen {seen}) — not syncing")); }
        let (key, local) = (c.key()?, Vault::here(id));
        let remote = match &blob { Some(b) => Vault::open(&key, &id.id, version, b)?, None => Vault::default() };
        if blob.is_some() && remote.seed != local.seed { return Err("the synced copy belongs to a different account key — not syncing".into()); }
        let (m, mut t) = merge(&local, &remote, st.get("base"));
        keep(slug, &m, t)?;
        let name = c.account.s("username");
        if !name.is_empty() && crate::account::meta(slug).s("username") != name { crate::account::change_meta(slug, |j| { j.set("username", &name); })?; t.name = true; }
        let mut now = version;
        if blob.is_none() || m != remote {
            let sealed = m.seal(&key, &id.id, version + 1)?;
            c.http.extra = vec![("X-Vault-Base", version.to_string())];
            let r = c.http.raw("PUT", "/api/v1/vault", Some(("application/octet-stream", &sealed)));
            c.http.extra.clear();
            let r = r.map_err(|_| "couldn't reach chriscord.app — check your connection".to_string())?;
            let j = std::str::from_utf8(&r.body).ok().and_then(Json::parse).unwrap_or_default();
            if r.status == 409 { st.set("vault_version", version); continue; } // another computer got there first: merge with that
            if r.status >= 400 { let e = j.s("error"); return Err(if e.is_empty() { format!("couldn't upload your synced data ({})", r.status) } else { e }); }
            now = j.i("version");
        }
        let mut servers = Json::obj();
        for s in &m.servers { servers.set(&server_key(s.get("domain").str()), server_hash(s)); }
        st.set("vault_version", now).set("last_sync", util::rfc3339(util::now())).set("username", name).set("base", jobj! { "servers": servers, "settings": settings_hash(&m.settings) });
        save_state(slug, &st)?;
        return Ok(t);
    }
    Err("your data kept changing on another computer — try again in a moment".into())
}

/// Writes what came from elsewhere.
fn keep(slug: &str, m: &Vault, t: Took) -> Res<()> {
    let dir = prefs::account_dir(slug);
    if t.profile {
        if m.banner.is_empty() { let _ = std::fs::remove_file(dir.join("banner.png")); } else { util::write_atomic(&dir.join("banner.png"), &m.banner)?; }
        crate::account::change_meta(slug, |j| for k in ["bio", "tint", "nickname", "profile_updated_at"] { if m.profile.get(k).is_null() { j.remove(k) } else { j.set(k, m.profile.get(k).clone()); } })?;
    }
    if t.pfp { util::write_atomic(&dir.join("pfp.png"), &m.pfp)?; crate::account::change_meta(slug, |j| { j.set("pfp_updated_at", m.profile.i("pfp_updated_at")); })?; }
    if t.settings {
        let p = dir.join("client-settings.json");
        util::write_atomic(&p, m.settings.as_bytes())?;
        // With the vault's time, so it isn't taken for a newer change of this computer's.
        if m.settings_at > 0 { if let Ok(f) = std::fs::File::options().write(true).open(&p) { let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(m.settings_at as u64)); } }
    }
    if t.servers { crate::account::save_servers(slug, m.servers.clone()); }
    Ok(())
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
    let (shown, auth, _) = new_recovery(&a, "ab");
    assert_eq!(hex(&kdf(&read_recovery(&shown.to_lowercase().replace('-', " ").replace('o', "0")).unwrap(), "recovery-auth")), auth);
    assert!(read_recovery("ABCD").is_err());
    assert!(Stretch::read(&jobj! { "alg": "argon2id", "salt": "00".repeat(16), "time": 1i64, "mem_kib": 8i64, "threads": 1i64 }).is_none(), "weak settings refused");
}

#[cfg(test)]
#[test]
fn merging() {
    let sv = |d: &str, n: &str| jobj! { "domain": d, "server_key": "", "display_name": n, "last_username": "me" };
    let v = |s: Vec<Json>| Vault { seed: "00".into(), profile: jobj! { "created_at": "2026-01-01T00:00:00Z" }, settings: "{\"a\":1}".into(), settings_at: 5, servers: s, ..Default::default() };
    let base = |v: &Vault| { let mut s = Json::obj(); for x in &v.servers { s.set(&server_key(x.get("domain").str()), server_hash(x)); } jobj! { "servers": s, "settings": settings_hash(&v.settings) } };
    let was = v(vec![sv("https://a", "A"), sv("b", "B"), sv("c", "C")]);
    // Here: B removed, D added. There: A renamed, C removed, E added, a new look.
    let here = v(vec![sv("https://a", "A"), sv("c", "C"), sv("d", "D")]);
    let mut there = v(vec![sv("a/", "A2"), sv("b", "B"), sv("e", "E")]);
    there.settings = "{\"a\":2}".into();
    let (m, t) = merge(&here, &there, &base(&was));
    assert_eq!(m.servers.iter().map(|s| s.s("display_name")).collect::<Vec<_>>(), ["A2", "D", "E"]);
    assert!(t.servers && t.settings && !t.profile && m.settings == "{\"a\":2}");
    assert_eq!(merge(&m, &m, &base(&m)).1, Took::default());
    let k = [3; 32];
    assert!(Vault::open(&k, "ab", 4, &m.seal(&k, "ab", 4).unwrap()).unwrap() == m && Vault::open(&k, "ab", 5, &m.seal(&k, "ab", 4).unwrap()).is_err());
    // json.Marshal(SavedServer{"https://a?x=<1>&b", "k", "N", "u", ""}) hashed by Go.
    assert_eq!(jobj! { "domain": "https://a?x=<1>&b" }.go(), r#"{"domain":"https://a?x=\u003c1\u003e\u0026b"}"#);
}
