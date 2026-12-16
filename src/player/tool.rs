//! Finding an FFmpeg that can do this.

use crate::util::{cache_dir, quiet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const NAME: &str = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

/// It has to read from an address, and give back plain pictures and sound.
fn able(p: &Path) -> bool {
    let ask = |what: &str| quiet(&mut Command::new(p)).args(["-hide_banner", what]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    ask("-protocols").split_whitespace().any(|w| w == "http") && { let e = ask("-encoders"); e.contains(" rawvideo ") && e.contains(" pcm_s16le ") }
}

/// The one that came inside the app, unpacked into its cache folder (once).
fn inside() -> Option<PathBuf> {
    #[cfg(ffmpeg_inside)]
    {
        static GZ: &[u8] = include_bytes!(env!("FFMPEG_INSIDE"));
        match unpack(GZ, &cache_dir().join("ffmpeg")) { Ok(p) => return Some(p), Err(e) => crate::log!("player: couldn't unpack FFmpeg: {e}") }
    }
    None
}
#[cfg(any(ffmpeg_inside, test))]
fn unpack(gz: &[u8], to: &Path) -> std::io::Result<PathBuf> {
    let no = crate::util::hex(&crate::crypto::sha256(gz)[..8]);
    let p = to.join(&no).join(NAME);
    // (A .gz ends with how big it is unpacked.)
    let size = gz.last_chunk::<4>().map_or(0, |b| u32::from_le_bytes(*b) as u64);
    if std::fs::metadata(&p).is_ok_and(|m| m.len() == size) { return Ok(p); }
    std::fs::create_dir_all(p.parent().unwrap())?;
    let part = p.with_extension(format!("part{}", std::process::id()));
    let mut f = std::fs::File::create(&part)?;
    std::io::copy(&mut flate2::read::GzDecoder::new(gz), &mut f)?;
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; f.set_permissions(std::fs::Permissions::from_mode(0o755))?; }
    f.sync_all()?;
    drop(f);
    // (Another window of ours may have put it there just now, and be using it.)
    if let Err(e) = std::fs::rename(&part, &p) { let _ = std::fs::remove_file(&part); if !p.is_file() { return Err(e); } }
    // The ones from older versions of the app.
    for d in std::fs::read_dir(to)?.flatten() { if d.file_name() != no.as_str() { let _ = std::fs::remove_dir_all(d.path()); } }
    Ok(p)
}

/// One put next to the app, the one inside it, one that's installed, or the
/// Go client's (its Linux one will do). Looked for again every so often while
/// there's none: it may have been installed meanwhile.
pub fn ffmpeg() -> Option<PathBuf> {
    static KNOWN: Mutex<(Option<PathBuf>, Option<Instant>)> = Mutex::new((None, None));
    let mut k = KNOWN.lock().unwrap();
    if k.0.is_some() || k.1.is_some_and(|t| t.elapsed() < Duration::from_secs(15)) { return k.0.clone(); }
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(NAME)));
    let go = std::fs::read_dir(cache_dir().with_file_name("chriscord").join("ffmpeg")).into_iter().flatten().flatten().map(|d| d.path().join(NAME));
    k.0 = beside.into_iter().filter(|p| p.is_file()).chain(std::iter::once_with(inside).flatten()).chain([PathBuf::from(NAME)]).chain(go.filter(|p| p.is_file())).find(|p| able(p));
    k.1 = Some(Instant::now());
    if let Some(p) = &k.0 { crate::log!("player: using {}", p.display()); }
    k.0.clone()
}

#[cfg(test)]
#[test]
fn unpacking() {
    use std::io::Write;
    let to = std::env::temp_dir().join(format!("chriscord-unpack-{}", std::process::id()));
    let gz = |d: &[u8]| { let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()); e.write_all(d).unwrap(); e.finish().unwrap() };
    let a = unpack(&gz(b"one"), &to).unwrap();
    std::fs::write(&a, b"cut").unwrap(); // the same size: left alone
    assert_eq!(std::fs::read(unpack(&gz(b"one"), &to).unwrap()).unwrap(), b"cut");
    std::fs::write(&a, b"c").unwrap(); // cut short: put right
    assert_eq!(std::fs::read(unpack(&gz(b"one"), &to).unwrap()).unwrap(), b"one");
    let b = unpack(&gz(b"two!"), &to).unwrap();
    assert!(b.is_file() && !a.exists());
    std::fs::remove_dir_all(&to).unwrap();
}
