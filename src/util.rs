//! Small things everything else uses: encodings, time, files, URLs.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Res<T> = Result<T, String>;

#[macro_export]
macro_rules! log {
    ($($a:tt)*) => { eprintln!("[chriscord] {}", format!($($a)*)) };
}

// ── Encodings ────────────────────────────────────────────────────────────────

pub fn hex(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(D[(x >> 4) as usize] as char);
        s.push(D[(x & 15) as usize] as char);
    }
    s
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    let d = |c: u8| (c as char).to_digit(16).map(|x| x as u8);
    b.chunks(2).map(|p| Some(d(p[0])? << 4 | d(p[1])?)).collect()
}

pub fn unhex_n<const N: usize>(s: &str) -> Option<[u8; N]> {
    unhex(s)?.try_into().ok()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// base64url without padding (certificate fingerprints).
pub fn b64url(b: &[u8]) -> String {
    b64(b).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// Standard padded base64, as strict about padding as Go's StdEncoding.
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let b: Vec<u8> = s.bytes().filter(|c| *c != b'\n' && *c != b'\r').collect();
    if b.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    let last = b.len() / 4;
    for (i, q) in b.chunks(4).enumerate() {
        let pad = q.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && i + 1 != last) {
            return None;
        }
        let mut n = 0u32;
        for c in &q[..4 - pad] {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            n = n << 6 | v as u32;
        }
        n <<= 6 * pad;
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

pub fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

// ── Time ─────────────────────────────────────────────────────────────────────

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Days since 1970-01-01 of a proleptic Gregorian date, and back
/// (Howard Hinnant's algorithms).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}

/// RFC 3339 (or the server's older "YYYY-MM-DD HH:MM:SS", UTC) → unix seconds.
pub fn parse_time(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || !s.is_ascii() {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s[r].parse::<i64>().ok();
    let t = days_from_civil(n(0..4)?, n(5..7)?, n(8..10)?) * 86400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?;
    let tail = s[19..].trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if let Some(sign) = tail.chars().next().filter(|c| *c == '+' || *c == '-') {
        let (h, m) = (tail.get(1..3)?.parse::<i64>().ok()?, tail.get(4..6)?.parse::<i64>().ok()?);
        return Some(if sign == '+' { t - h * 3600 - m * 60 } else { t + h * 3600 + m * 60 });
    }
    Some(t)
}

pub fn rfc3339(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

pub struct Local { pub y: i32, pub mon: usize, pub d: i32, pub h: i32, pub min: i32, /** Sunday is 0. */ pub wday: usize }

/// A moment on this computer's clock.
pub fn local(t: i64) -> Local {
    let o = time::OffsetDateTime::from_unix_timestamp(t).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let o = o.to_offset(offset(o));
    Local { y: o.year(), mon: o.month() as usize - 1, d: o.day() as i32, h: o.hour() as i32, min: o.minute() as i32, wday: o.weekday().number_days_from_sunday() as usize }
}
#[cfg(unix)]
fn offset(o: time::OffsetDateTime) -> time::UtcOffset {
    // localtime_r itself: `time` won't ask it in a program with threads.
    #[repr(C)]
    #[derive(Default)]
    struct Tm { sec: i32, min: i32, hour: i32, mday: i32, mon: i32, year: i32, wday: i32, yday: i32, isdst: i32, gmtoff: i64, zone: usize }
    extern "C" { fn localtime_r(t: *const i64, tm: *mut Tm) -> *mut Tm; }
    let mut tm = Tm::default();
    unsafe { localtime_r(&o.unix_timestamp(), &mut tm) };
    time::UtcOffset::from_whole_seconds(tm.gmtoff as i32).unwrap_or(time::UtcOffset::UTC)
}
#[cfg(not(unix))]
fn offset(o: time::OffsetDateTime) -> time::UtcOffset { time::UtcOffset::local_offset_at(o).unwrap_or(time::UtcOffset::UTC) }

/// Midnight on this computer's clock at the start of a day, `add` days on.
pub fn midnight(y: i64, m: i64, d: i64, add: i64) -> i64 {
    let utc = (days_from_civil(y, m, d) + add) * 86400;
    let off = |t: i64| offset(time::OffsetDateTime::from_unix_timestamp(t).unwrap_or(time::OffsetDateTime::UNIX_EPOCH)).whole_seconds() as i64;
    let t = utc - off(utc);
    utc - off(t) // (right on the day the clocks change, too)
}
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// "Mar 4, 2026"
pub fn short_date(t: i64) -> String { let l = local(t); format!("{} {}, {}", MONTHS[l.mon.min(11)], l.d, l.y) }

pub fn clock_time(t: i64) -> String {
    let l = local(t);
    format!("{:02}:{:02} {}", if l.h % 12 == 0 { 12 } else { l.h % 12 }, l.min, if l.h < 12 { "AM" } else { "PM" })
}

pub fn long_date(t: i64) -> String {
    const M: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let l = local(t);
    format!("{} {}, {}", M[l.mon.min(11)], l.d, l.y)
}

// ── Files ────────────────────────────────────────────────────────────────────

pub fn home() -> PathBuf { std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(|| ".".into()) }

/// The Go client's folder, so both use the same accounts, servers and pins.
/// CHRISCORD_CONFIG points it elsewhere (a copy to experiment on).
pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("CHRISCORD_CONFIG").filter(|d| !d.is_empty()) { return d.into(); }
    // (Where Go's os.UserConfigDir says.)
    if cfg!(windows) { var("APPDATA", "AppData/Roaming") } else if cfg!(target_os = "macos") { home().join("Library/Application Support") } else { var("XDG_CONFIG_HOME", ".config") }.join("chriscord")
}

pub fn cache_dir() -> PathBuf {
    if cfg!(windows) { var("LOCALAPPDATA", "AppData/Local") } else if cfg!(target_os = "macos") { home().join("Library/Caches") } else { var("XDG_CACHE_HOME", ".cache") }.join("chriscord-rust")
}

fn var(name: &str, sub: &str) -> PathBuf { std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(sub)) }

/// Opens a web address, file or folder with whatever the desktop uses for it.
/// On Windows, runs a program without a console window flashing up.
pub fn quiet(c: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c
}
pub fn open_outside(what: &str) -> Res<()> {
    use std::process::{Command, Stdio};
    let mut c = if cfg!(windows) { let mut c = Command::new("rundll32"); c.args(["url.dll,FileProtocolHandler", what]); c } else { let mut c = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }); c.arg(what); c };
    let mut k = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| if cfg!(target_os = "linux") { "xdg-open isn't installed".to_string() } else { e.to_string() })?;
    std::thread::spawn(move || k.wait());
    Ok(())
}

/// Private to the user, and replaced in one go: a crash leaves the old file.
pub fn write_atomic(path: &Path, data: &[u8]) -> Res<()> {
    use std::io::Write;
    let dir = path.parent().ok_or("no folder")?;
    let (mut mk, mut open) = (std::fs::DirBuilder::new(), std::fs::OpenOptions::new());
    #[cfg(unix)] { use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt}; mk.mode(0o700); open.mode(0o600); }
    mk.recursive(true).create(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut f = open.write(true).create(true).truncate(true).open(&tmp).map_err(|e| e.to_string())?;
    f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodings() {
        for n in 0..70 {
            let v: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(unb64(&b64(&v)).unwrap(), v);
            assert_eq!(unhex(&hex(&v)).unwrap(), v);
        }
        assert_eq!(b64(b"hello"), "aGVsbG8=");
        assert!(unb64("aGVsbG8").is_none() && unb64("a=Vs").is_none());
    }
    #[test]
    fn times() {
        assert_eq!(parse_time("2026-12-15T05:08:00Z"), Some(1797311280));
        assert_eq!(parse_time("2026-12-15T00:08:00.123456-05:00"), Some(1797311280));
        assert_eq!(parse_time("2026-12-15 05:08:00"), Some(1797311280));
        assert_eq!(rfc3339(1797311280), "2026-12-15T05:08:00Z");
    }
}
