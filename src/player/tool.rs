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

/// One next to the app, one that's installed, or the Go client's own (its
/// Linux one can; the Windows one can't). Looked for again every so often
/// while there's none: it may have been installed meanwhile.
pub fn ffmpeg() -> Option<PathBuf> {
    static KNOWN: Mutex<(Option<PathBuf>, Option<Instant>)> = Mutex::new((None, None));
    let mut k = KNOWN.lock().unwrap();
    if k.0.is_some() || k.1.is_some_and(|t| t.elapsed() < Duration::from_secs(15)) { return k.0.clone(); }
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(NAME)));
    let go = std::fs::read_dir(cache_dir().with_file_name("chriscord").join("ffmpeg")).into_iter().flatten().flatten().map(|d| d.path().join(NAME));
    k.0 = beside.into_iter().filter(|p| p.is_file()).chain([PathBuf::from(NAME)]).chain(go.filter(|p| p.is_file())).find(|p| able(p));
    k.1 = Some(Instant::now());
    if let Some(p) = &k.0 { crate::log!("player: using {}", p.display()); }
    k.0.clone()
}
