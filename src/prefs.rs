//! Settings kept in files. Most are the Go client's own, so both programs
//! agree: window.json and downloads.json (this computer's) and
//! client-settings.json (the account's). What that one keeps in its page's
//! storage instead — devices, keybinds — is in chriscord_rust.json here.

use crate::json::Json;
use crate::util::{self, config_dir, Res};
use crate::jobj;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());
fn read(p: &Path) -> Json { std::fs::read_to_string(p).ok().and_then(|s| Json::parse(&s)).filter(|j| matches!(j, Json::Obj(_))).unwrap_or(Json::obj()) }
/// Changes one file, keeping everything in it this program doesn't know.
fn change(p: &Path, f: impl FnOnce(&mut Json)) -> Res<()> {
    let _l = LOCK.lock();
    let mut j = read(p);
    f(&mut j);
    util::write_atomic(p, j.pretty().as_bytes())
}

fn file(name: &str) -> PathBuf { config_dir().join(name) }
pub fn window() -> Json { read(&file("window.json")) }
pub fn change_window(f: impl FnOnce(&mut Json)) -> Res<()> { change(&file("window.json"), f) }
pub fn own() -> Json { read(&file("chriscord_rust.json")) }
pub fn change_own(f: impl FnOnce(&mut Json)) -> Res<()> { change(&file("chriscord_rust.json"), f) }

pub fn account_dir(slug: &str) -> PathBuf { config_dir().join("accounts").join(slug) }
/// The account's look and choices, with the Go client's defaults filled in.
pub fn client(slug: &str) -> Json {
    let mut j = read(&account_dir(slug).join("client-settings.json"));
    let mut or = |k: &str, v: Json| if j.get(k).is_null() { j.set(k, v); };
    or("v", 1i64.into());
    or("appearance", jobj! { "base": Json::Null, "accent": Json::Null, "image": "", "blur": 30i64, "dim": 40i64 });
    or("appearanceOverride", false.into());
    or("elasticScroll", true.into());
    or("ringStyle", "fade".into());
    or("sounds", jobj! { "voice": true, "mention": true, "volume": 70i64 });
    or("spellcheck", true.into());
    or("spellWords", Json::Arr(vec![]));
    or("videoConvert", true.into());
    or("performance", jobj! { "cpu": 100i64, "lowPriority": true, "gpu": true });
    or("linkPreviews", true.into());
    j
}
pub fn save_client(slug: &str, j: &Json) -> Res<()> {
    let p = account_dir(slug).join("client-settings.json");
    let s = j.to_string();
    if std::fs::read_to_string(&p).is_ok_and(|o| o == s) { return Ok(()); } // unchanged: not a newer edit to sync
    util::write_atomic(&p, s.as_bytes())
}

// ── Downloads ────────────────────────────────────────────────────────────────

pub fn ask_where() -> bool { read(&file("downloads.json")).b("ask") }
pub fn set_ask_where(on: bool) -> Res<()> { change(&file("downloads.json"), |j| { j.set("ask", on); }) }
/// Where files go, and whether that's the system's own downloads folder.
pub fn downloads() -> (PathBuf, bool) {
    let mine = PathBuf::from(read(&file("downloads.json")).s("folder"));
    if mine.is_absolute() && mine.is_dir() { return (mine, false); }
    let home = util::home();
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let named = std::fs::read_to_string(cfg.join("user-dirs.dirs")).ok().and_then(|s| {
        let v = s.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?.trim_matches('"').replacen("$HOME", &home.to_string_lossy(), 1);
        Some(PathBuf::from(v)).filter(|p| p.is_absolute() && p.is_dir())
    });
    (named.unwrap_or_else(|| { let d = home.join("Downloads"); if d.is_dir() { d } else { home } }), true)
}
pub fn set_downloads(dir: Option<&Path>) -> Res<()> { change(&file("downloads.json"), |j| match dir { Some(d) => { j.set("folder", d.to_string_lossy().into_owned()); } None => j.remove("folder") }) }

// ── Opening at sign-in ───────────────────────────────────────────────────────

/// The launcher that installed this copy and keeps it up to date, if one did:
/// …/app/<this>, next to …/Chriscord and …/state.json. Started at sign-in
/// instead of this, it's up to date when it opens. (The Go client's layout.)
pub fn launcher() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.canonicalize().unwrap_or(exe.clone()).parent()?.to_path_buf();
    if !dir.file_name()?.eq_ignore_ascii_case("app") { return None; }
    // (As it was started: Windows' own long form of a path isn't for showing.)
    let up = exe.parent()?.parent()?;
    let l = up.join(if cfg!(windows) { "Chriscord.exe" } else { "Chriscord" });
    (l.is_file() && up.join("state.json").is_file()).then_some(l)
}
/// What to start at sign-in, and whether it can be told that's what it's for.
fn target() -> Res<(PathBuf, bool)> { match launcher() { Some(l) => Ok((l, false)), None => Ok((std::env::current_exe().map_err(|e| e.to_string())?, true)) } }

#[cfg(windows)]
mod startup {
    use super::*;
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where Task Manager keeps what's been switched off there: its first byte is odd.
    const OFF: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const NAME: &str = "Chriscord Rust";
    const USER: isize = 0x80000001u32 as i32 as isize;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(k: isize, sub: *const u16, name: *const u16, f: u32, kind: *mut u32, d: *mut u8, n: *mut u32) -> i32;
        fn RegSetKeyValueW(k: isize, sub: *const u16, name: *const u16, kind: u32, d: *const u8, n: u32) -> i32;
        fn RegDeleteKeyValueW(k: isize, sub: *const u16, name: *const u16) -> i32;
    }
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
    /// The start of a value: 2 is text, 8 is bytes.
    fn get(key: &str, f: u32) -> Option<Vec<u8>> {
        let (mut b, mut n) = (vec![0u8; 4096], 4096);
        if unsafe { RegGetValueW(USER, wide(key).as_ptr(), wide(NAME).as_ptr(), f, std::ptr::null_mut(), b.as_mut_ptr(), &mut n) } != 0 { return None; }
        b.truncate(n as usize);
        Some(b)
    }
    fn drop_(key: &str) -> i32 { unsafe { RegDeleteKeyValueW(USER, wide(key).as_ptr(), wide(NAME).as_ptr()) } }
    pub fn starts_up() -> bool { get(RUN, 2).is_some() && !get(OFF, 8).is_some_and(|b| b.first().is_some_and(|b| b & 1 == 1)) }
    pub fn set_starts_up(on: bool) -> Res<()> {
        let e = if on {
            let (exe, say) = target()?;
            let v = wide(&format!("\"{}\"{}", exe.display(), if say { " --startup" } else { "" }));
            unsafe { RegSetKeyValueW(USER, wide(RUN).as_ptr(), wide(NAME).as_ptr(), 1, v.as_ptr() as *const u8, (v.len() * 2) as u32) }
        } else { drop_(RUN) };
        drop_(OFF);
        // (2: there wasn't one.)
        if e == 0 || !on && e == 2 { Ok(()) } else { Err(format!("Windows didn't take that ({})", std::io::Error::from_raw_os_error(e))) }
    }
}
#[cfg(target_os = "macos")]
mod startup {
    use super::*;
    fn file() -> PathBuf { util::home().join("Library/LaunchAgents/app.chriscord.rust.plist") }
    pub fn starts_up() -> bool { file().exists() }
    pub fn set_starts_up(on: bool) -> Res<()> {
        if !on { return match std::fs::remove_file(file()) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()), _ => Ok(()) }; }
        let (exe, say) = target()?;
        let exe = exe.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;") + if say { "</string><string>--startup" } else { "" };
        util::write_atomic(&file(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>app.chriscord.rust</string><key>ProgramArguments</key><array><string>{exe}</string></array><key>RunAtLoad</key><true/></dict></plist>\n").as_bytes())
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
mod startup {
    use super::*;
    // Its own entry, next to the Go client's: they're two programs.
    fn autostart() -> PathBuf { std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| util::home().join(".config"), PathBuf::from).join("autostart/chriscord-rust.desktop") }
    pub fn starts_up() -> bool {
        let Ok(s) = std::fs::read_to_string(autostart()) else { return false };
        !s.lines().filter_map(|l| l.split_once('=')).any(|(k, v)| matches!((k.trim(), v.trim().to_lowercase().as_str()), ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false")))
    }
    pub fn set_starts_up(on: bool) -> Res<()> {
        if !on { return match std::fs::remove_file(autostart()) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()), _ => Ok(()) }; }
        let (exe, say) = target()?;
        // Escaped twice: once for the Exec line, once for the file.
        let mut q = String::from("\"");
        for c in exe.to_string_lossy().chars() { match c { '\\' => q += r"\\\\", '"' | '`' | '$' => { q += r"\\"; q.push(c); } '%' => q += "%%", c => q.push(c) } }
        q.push('"');
        if say { q += " --startup"; }
        util::write_atomic(&autostart(), format!("[Desktop Entry]\nType=Application\nName=Chriscord Rust\nComment=Voice and text chat\nExec={q}\nIcon=chriscord\nStartupWMClass=chriscord-rust\nTerminal=false\nX-GNOME-Autostart-enabled=true\n").as_bytes())
    }
}
pub use startup::*;

// ── What this program is using ───────────────────────────────────────────────

/// Memory that's its own in bytes, and processor time so far in ticks
/// (1/100 s), for this process.
#[cfg(target_os = "linux")]
pub fn usage() -> (u64, u64) {
    let kb: u64 = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default().lines().filter(|l| l.starts_with("Private_Clean:") || l.starts_with("Private_Dirty:")).filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).sum();
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let f: Vec<&str> = stat.rsplit(')').next().unwrap_or("").split_whitespace().collect();
    let t = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
    (kb * 1024, t(11) + t(12))
}
#[cfg(windows)]
pub fn usage() -> (u64, u64) {
    #[repr(C)]
    #[derive(Default)]
    struct Mem { size: u32, faults: u32, n: [usize; 8], private: usize }
    #[link(name = "kernel32")]
    extern "system" { fn GetCurrentProcess() -> isize; fn K32GetProcessMemoryInfo(p: isize, m: *mut Mem, size: u32) -> i32; fn GetProcessTimes(p: isize, made: *mut u64, ended: *mut u64, kernel: *mut u64, user: *mut u64) -> i32; }
    let (mut m, mut t) = (Mem::default(), [0u64; 4]);
    m.size = std::mem::size_of::<Mem>() as u32;
    unsafe { let p = GetCurrentProcess(); K32GetProcessMemoryInfo(p, &mut m, m.size); let [a, b, c, d] = &mut t; GetProcessTimes(p, a, b, c, d); }
    (m.private as u64, (t[2] + t[3]) / 100_000) // (given in 100 ns)
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn usage() -> (u64, u64) {
    let o = std::process::Command::new("ps").args(["-o", "rss=,time=", "-p", &std::process::id().to_string()]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut f = o.split_whitespace();
    let kb: u64 = f.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let secs = f.next().unwrap_or("").split(':').fold(0.0, |a, x| a * 60.0 + x.parse::<f64>().unwrap_or(0.0));
    (kb * 1024, (secs * 100.0) as u64)
}
