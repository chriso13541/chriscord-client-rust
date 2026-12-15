//! "Keep me signed in" (remember.go, remember_linux.go): the account key is
//! saved locked to this computer's user, so the next start needn't ask for
//! the passphrase. The same file as the Go client's, so staying signed in in
//! one is staying signed in in both. Logging out deletes it.
//!
//! On Linux what locks it is a random key kept in the desktop's keyring
//! (GNOME Keyring, KWallet, KeePassXC…), or where there's none, in a file only
//! you can read. On Windows it's Windows' own (DPAPI).

use crate::account::{self, Identity};
use crate::util::{write_atomic, Res};
use crate::{crypto, log, prefs};

fn path(slug: &str) -> std::path::PathBuf { prefs::account_dir(slug).join("remember.bin") }
/// Ties a saved key to its account: one's can't stand in for another's.
fn entropy(slug: &str) -> Vec<u8> { format!("chriscord-remember-me:{slug}").into_bytes() }

/// Why a saved sign-in couldn't be used.
pub enum No { /** Nothing's saved. */ None, /** Not right now (the keyring's locked, say): it's kept. */ Later(String), /** Never again: it's deleted. */ Bad(String) }

pub fn has(slug: &str) -> bool { path(slug).is_file() }
pub fn forget(slug: &str) { if !slug.is_empty() { let _ = std::fs::remove_file(path(slug)); } }
pub fn save(id: &Identity) -> Res<()> {
    let slug = &id.id[..16];
    let b = os::protect(&id.seed, &entropy(slug)).map_err(|e| format!("couldn't save your sign-in: {e}"))?;
    write_atomic(&path(slug), &b)
}
/// Signs in with what's saved — checked against the account's public key, so
/// a wrong or damaged file never signs in as anyone.
pub fn load(slug: &str) -> Result<Identity, No> {
    let b = std::fs::read(path(slug)).map_err(|_| No::None)?;
    let mut seed = os::unprotect(&b, &entropy(slug)).inspect_err(|e| match e { No::Bad(w) => { log!("remember: {w}"); forget(slug) } No::Later(w) => log!("remember: {w}"), _ => {} })?;
    let got = <[u8; 32]>::try_from(seed.as_slice()).map_err(|_| "the saved sign-in is damaged".to_string()).and_then(|s| account::from_seed(slug, s));
    crypto::wipe(&mut seed);
    got.map_err(|e| { forget(slug); No::Bad(e) })
}
/// Where the key is, for the box's explanation.
pub fn about() -> &'static str { os::about() }

#[cfg(not(windows))]
mod os {
    use super::*;
    const MAGIC: &[u8] = b"CCR1";
    const KEYRING: u8 = 1;
    const FILE: u8 = 2;
    const WRONG: &str = "not a saved sign-in this version understands";

    pub fn about() -> &'static str { if keyring::there() { "Your account key is saved encrypted, with its key in your desktop's keyring. Log out to undo." } else { "Your account key is saved encrypted on this computer, with its key in a file only you can read. Log out to undo." } }

    pub fn protect(data: &[u8], aad: &[u8]) -> Res<Vec<u8>> {
        let (src, mut key) = match keyring::key(true) { Ok(k) => (KEYRING, k), Err(e) => { if let No::Later(w) | No::Bad(w) = e { log!("remember: using a key file: {w}"); } (FILE, file_key(true)?) } };
        let mut out = [MAGIC, &[src]].concat();
        out.extend(crypto::xseal(&key, aad, data));
        crypto::wipe(&mut key);
        Ok(out)
    }
    pub fn unprotect(b: &[u8], aad: &[u8]) -> Result<Vec<u8>, No> {
        let Some((src, rest)) = b.strip_prefix(MAGIC).and_then(|b| b.split_first()) else { return Err(No::Bad(WRONG.into())) };
        let mut key = match *src { KEYRING => keyring::key(false)?, FILE => file_key(false).map_err(No::Bad)?, _ => return Err(No::Bad(WRONG.into())) };
        let r = crypto::xopen(&key, aad, rest);
        crypto::wipe(&mut key);
        r.ok_or(No::Bad("it doesn't match the key it was saved with".into()))
    }

    fn file_key(make: bool) -> Res<[u8; 32]> {
        let p = crate::util::config_dir().join("remember.key");
        match std::fs::read(&p) {
            Ok(k) => {
                // Loosened by someone: only its owner's again.
                #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; if std::fs::metadata(&p).is_ok_and(|m| m.permissions().mode() & 0o77 != 0) { let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)); } }
                k.try_into().map_err(|_| "remember.key is damaged".into())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && make => { let k = crypto::random_n(); write_atomic(&p, &k)?; Ok(k) }
            Err(e) => Err(e.to_string()),
        }
    }

    #[cfg(not(target_os = "linux"))]
    mod keyring { use super::*; pub fn there() -> bool { false } pub fn key(_: bool) -> Result<[u8; 32], No> { Err(No::Bad("no keyring here yet".into())) } }

    /// The desktop's keyring, through the freedesktop Secret Service on D-Bus.
    #[cfg(target_os = "linux")]
    mod keyring {
        use super::*;
        use std::collections::HashMap;
        use zbus::blocking::{Connection, Proxy};
        use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
        type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);
        const DEST: &str = "org.freedesktop.secrets";
        const ROOT: &str = "/org/freedesktop/secrets";
        const IF: &str = "org.freedesktop.Secret.";

        fn later(e: impl std::fmt::Display) -> No { No::Later(format!("the keyring isn't answering: {e}")) }
        fn attrs() -> HashMap<&'static str, &'static str> { HashMap::from([("application", "chriscord"), ("xdg:schema", "app.chriscord.RememberKey")]) }
        fn bus() -> Result<Connection, No> {
            // Only if a session bus is clearly there: never start one.
            let there = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|v| !v.is_empty()) || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("bus").exists());
            if !there { return Err(No::Later("no D-Bus session".into())); }
            zbus::blocking::connection::Builder::session().map_err(later)?.method_timeout(std::time::Duration::from_secs(5)).build().map_err(later)
        }
        fn at<'a>(c: &Connection, path: &'a str, i: &str) -> Result<Proxy<'a>, No> { Proxy::new(c, DEST, path, format!("{IF}{i}")).map_err(later) }
        fn session(c: &Connection) -> Result<OwnedObjectPath, No> { let (_, s): (OwnedValue, OwnedObjectPath) = at(c, ROOT, "Service")?.call("OpenSession", &("plain", Value::from(""))).map_err(later)?; Ok(s) }
        pub fn there() -> bool { bus().and_then(|c| session(&c)).is_ok() }

        /// Shows the keyring's own window and waits for the answer.
        fn prompt(c: &Connection, p: &OwnedObjectPath) -> Result<(), No> {
            if p.as_str() == "/" { return Ok(()); }
            let x = at(c, p.as_str(), "Prompt")?;
            let mut done = x.receive_signal("Completed").map_err(later)?;
            let _: () = x.call("Prompt", &("",)).map_err(later)?;
            let Some(m) = done.next() else { return Err(No::Later("the keyring didn't answer".into())) };
            let (no, _): (bool, OwnedValue) = m.body().deserialize().map_err(later)?;
            if no { Err(No::Later("the keyring wasn't unlocked".into())) } else { Ok(()) }
        }
        fn unlock(c: &Connection, p: &[OwnedObjectPath]) -> Result<(), No> {
            let v: Vec<&ObjectPath> = p.iter().map(|p| &**p).collect();
            let (_, ask): (Vec<OwnedObjectPath>, OwnedObjectPath) = at(c, ROOT, "Service")?.call("Unlock", &(v,)).map_err(later)?;
            prompt(c, &ask)
        }

        /// Chriscord's key in the keyring, made first if there's none.
        pub fn key(make: bool) -> Result<[u8; 32], No> {
            let c = bus()?;
            let s = session(&c)?;
            let (mut open, shut): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = at(&c, ROOT, "Service")?.call("SearchItems", &(attrs(),)).map_err(later)?;
            if open.is_empty() && !shut.is_empty() { unlock(&c, &shut[..1])?; open = shut; }
            // (One in the "session" collection is gone at the next sign-in.)
            if let Some(i) = open.iter().find(|p| !p.as_str().contains("/collection/session/")) {
                let (_, _, v, _): Secret = at(&c, i.as_str(), "Item")?.call("GetSecret", &(&*s,)).map_err(later)?;
                return v.try_into().map_err(|_| No::Bad("the Chriscord key in the keyring is damaged".into()));
            }
            if !make { return Err(No::Bad("there's no Chriscord key in the keyring any more".into())); }
            let home: OwnedObjectPath = at(&c, ROOT, "Service")?.call("ReadAlias", &("default",)).map_err(later)?;
            if home.as_str() == "/" || home.as_str().ends_with("/collection/session") { return Err(No::Later("the keyring has nowhere lasting to keep it".into())); }
            unlock(&c, std::slice::from_ref(&home))?;
            let k: [u8; 32] = crypto::random_n();
            let props: HashMap<String, Value> = HashMap::from([(format!("{IF}Item.Label"), Value::from("Chriscord sign-in key")), (format!("{IF}Item.Attributes"), Value::from(attrs()))]);
            let (_, ask): (OwnedObjectPath, OwnedObjectPath) = at(&c, home.as_str(), "Collection")?.call("CreateItem", &(props, (&*s, Vec::<u8>::new(), k.to_vec(), "application/octet-stream"), true)).map_err(later)?;
            prompt(&c, &ask)?;
            Ok(k)
        }
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    #[repr(C)]
    struct Blob { n: u32, p: *mut u8 }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(i: *const Blob, name: *const u16, e: *const Blob, r: usize, p: usize, f: u32, o: *mut Blob) -> i32;
        fn CryptUnprotectData(i: *const Blob, name: usize, e: *const Blob, r: usize, p: usize, f: u32, o: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" { fn LocalFree(p: *mut u8) -> *mut u8; }
    pub fn about() -> &'static str { "Your account key is saved encrypted by Windows, for your Windows sign-in only. Log out to undo." }
    fn blob(b: &[u8]) -> Blob { Blob { n: b.len() as u32, p: b.as_ptr() as *mut u8 } }
    fn take(ok: i32, o: Blob) -> Res<Vec<u8>> {
        if ok == 0 { return Err(std::io::Error::last_os_error().to_string()); }
        let v = unsafe { std::slice::from_raw_parts(o.p, o.n as usize) }.to_vec();
        unsafe { LocalFree(o.p) };
        Ok(v)
    }
    pub fn protect(data: &[u8], aad: &[u8]) -> Res<Vec<u8>> { let mut o = Blob { n: 0, p: std::ptr::null_mut() }; let ok = unsafe { CryptProtectData(&blob(data), std::ptr::null(), &blob(aad), 0, 0, 1, &mut o) }; take(ok, o) }
    pub fn unprotect(b: &[u8], aad: &[u8]) -> Result<Vec<u8>, No> { let mut o = Blob { n: 0, p: std::ptr::null_mut() }; let ok = unsafe { CryptUnprotectData(&blob(b), 0, &blob(aad), 0, 0, 1, &mut o) }; take(ok, o).map_err(No::Bad) }
}

#[cfg(test)]
#[test]
fn round_trip() {
    let d = std::env::temp_dir().join(format!("chriscord-remember-{}", std::process::id()));
    std::env::set_var("CHRISCORD_CONFIG", &d);
    std::env::remove_var("DBUS_SESSION_BUS_ADDRESS");
    std::env::remove_var("XDG_RUNTIME_DIR");
    let id = account::create("rem", "pass").unwrap();
    let slug = id.id[..16].to_string();
    save(&id).unwrap();
    assert!(load(&slug).is_ok_and(|x| x.id == id.id && x.username == "rem"));
    // Another account's file opens nothing, and is thrown away.
    let two = account::create("two", "pass").unwrap();
    std::fs::copy(path(&slug), path(&two.id[..16])).unwrap();
    assert!(matches!(load(&two.id[..16]), Err(No::Bad(_))) && !has(&two.id[..16]));
    forget(&slug);
    assert!(matches!(load(&slug), Err(No::None)));
    let _ = std::fs::remove_dir_all(d);
}
