//! One copy at a time for each folder of accounts. Starting another brings
//! the window that's open to the front (out of the tray too) and leaves
//! with status 0, so a launcher doesn't take it for a failed start.
//!
//! A lock on a file says which is first: it's let go of by itself when the
//! program ends, however that happens. The word is passed over a socket next
//! to it, or on Windows to the tray's hidden window (ui/tray.rs).

use crate::util;
use std::fs::File;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Kept for as long as this copy runs.
static HELD: std::sync::OnceLock<File> = std::sync::OnceLock::new();

fn lock(dir: &Path) -> Option<File> {
    let _ = std::fs::create_dir_all(dir);
    let f = File::options().create(true).truncate(false).write(true).open(dir.join("chriscord_rust.lock")).ok()?;
    f.try_lock().ok().map(|_| f)
}
/// True if one's open already, and has been told to show itself. If it
/// doesn't answer (it hangs, or it's closing), this one opens after all.
pub fn other() -> bool {
    let dir = util::config_dir();
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(f) = lock(&dir) { let _ = HELD.set(f); return false; }
        if tell(&dir) { return true; }
        if Instant::now() > until { return false; }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What the hidden window's called: something else for each folder.
pub fn name(dir: &Path) -> String { format!("Chriscord Rust {}", &util::hex(&crate::crypto::sha256(dir.to_string_lossy().as_bytes()))[..16]) }
#[cfg(windows)]
fn tell(dir: &Path) -> bool { crate::ui::tray::show_other(&name(dir)) }

// (A path too long for a socket goes where those belong.)
#[cfg(unix)]
fn socket(dir: &Path) -> PathBuf {
    let p = dir.join("chriscord_rust.sock");
    if p.as_os_str().len() < 100 { return p; }
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join(format!("{}.sock", name(dir).replace(' ', "-").to_lowercase()))
}
#[cfg(unix)]
fn tell(dir: &Path) -> bool {
    use std::io::{Read, Write};
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(socket(dir)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    s.write_all(b"show\n").is_ok() && s.read(&mut [0; 8]).is_ok_and(|n| n > 0)
}
/// Calls that when another copy's been started. (On Windows the tray's
/// window hears it.)
#[cfg(unix)]
pub fn listen(show: impl Fn() + Send + 'static) {
    use std::io::{Read, Write};
    if HELD.get().is_none() { return; }
    let p = socket(&util::config_dir());
    let _ = std::fs::remove_file(&p); // (one left from before: the lock says nobody's using it)
    let Ok(l) = std::os::unix::net::UnixListener::bind(&p) else { return };
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)); }
    std::thread::spawn(move || for s in l.incoming() {
        let Ok(mut s) = s else { std::thread::sleep(Duration::from_secs(1)); continue };
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let mut b = [0; 8];
        if s.read(&mut b).is_ok_and(|n| b[..n].starts_with(b"show")) { show(); let _ = s.write_all(b"ok\n"); }
    });
}

/// Whether it was started by "Open Chriscord when you sign in". The entry
/// says so; one that goes through a launcher can't, so on Windows it's also
/// taken for that within three minutes of the desktop, as in the Go client.
pub fn at_sign_in() -> bool {
    if std::env::args().skip(1).any(|a| a == "--startup") { return true; }
    #[cfg(windows)]
    { crate::ui::tray::since_desktop().is_some_and(|s| s < 180) && crate::prefs::starts_up() }
    #[cfg(not(windows))]
    false
}

#[cfg(all(test, unix))]
#[test]
fn one_at_a_time() {
    let d = std::env::temp_dir().join(format!("chriscord-once-{}", std::process::id()));
    let a = lock(&d).unwrap();
    assert!(lock(&d).is_none() && !tell(&d), "nobody listens yet");
    drop(a);
    assert!(lock(&d).is_some());
    assert!(socket(&d.join("x".repeat(120))).as_os_str().len() < 108);
    assert_ne!(name(&d), name(Path::new("/")));
    let _ = std::fs::remove_dir_all(&d);
}
