//! Making videos playable for everyone before they're sent (transcode.go),
//! with the FFmpeg inside the app (player/tool.rs), doing as little as it can: an MP4 with
//! H.264 and AAC goes as it is, H.264 in anything else is only repackaged,
//! and the rest is converted.

use crate::json::Json;
use crate::util::Res;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Settings › Performance, handed over by the window.
pub struct How { pub on: bool, pub cpu: i64, pub low: bool, pub gpu: bool }
pub static HOW: Mutex<How> = Mutex::new(How { on: true, cpu: 100, low: true, gpu: true });
pub fn set(client: &Json) { let p = client.get("performance"); *HOW.lock().unwrap() = How { on: client.b("videoConvert"), cpu: p.i("cpu"), low: p.b("lowPriority"), gpu: p.b("gpu") }; }

pub fn cores() -> usize { std::thread::available_parallelism().map_or(1, |n| n.get()) }
pub fn threads(cpu: i64) -> Option<usize> { (1..100).contains(&cpu).then(|| ((cores() as i64 * cpu + 50) / 100).max(1) as usize) }

fn ask(args: &[&str]) -> Option<(bool, String)> {
    let o = crate::util::quiet(&mut Command::new(crate::player::ffmpeg()?)).args(["-hide_banner", "-nostdin"]).args(args).stdin(Stdio::null()).output().ok()?;
    Some((o.status.success(), String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned()))
}

/// The graphics card's encoder: Ok(true) if it works, Ok(false) if this
/// computer has none, Err with why not. Tried once, with a second of black.
pub fn nvenc(again: bool) -> Result<bool, String> {
    static KNOWN: Mutex<Option<Result<bool, String>>> = Mutex::new(None);
    let mut k = KNOWN.lock().unwrap();
    if let (Some(r), false) = (&*k, again) { return r.clone(); }
    let r = match ask(&["-encoders"]) {
        None => Err("FFmpeg isn't installed, so videos are sent as they are.".into()),
        Some((_, l)) if !l.contains(" h264_nvenc ") => Ok(false),
        Some(_) if cfg!(target_os = "linux") && !Path::new("/proc/driver/nvidia").exists() => Ok(false),
        Some(_) => match ask(&["-loglevel", "error", "-filter_complex", "color=c=black:s=640x360:r=30:d=1[v]", "-map", "[v]", "-c:v", "h264_nvenc", "-b:v", "2M", "-f", "null", "-"]) {
            Some((true, _)) => Ok(true),
            Some((_, e)) if e.contains("required nvenc API version") => Err("Your NVIDIA driver is older than this FFmpeg needs for its encoder. Updating the driver fixes it.".into()),
            Some((_, e)) => Err(format!("NVIDIA's encoder didn't work: {}", e.trim().lines().next().unwrap_or("no reason given"))),
            None => Ok(false),
        },
    };
    *k = Some(r.clone());
    r
}
pub fn has_ffmpeg() -> bool { ask(&["-version"]).is_some() }

#[derive(Debug, PartialEq, Default)]
struct Info { container: String, secs: f64, video: String, pix: String, size: (i64, i64), audio: String }

fn read_info(t: &str) -> Option<Info> {
    let mut i = Info { container: t.lines().find_map(|l| l.trim().strip_prefix("Input #0, ")?.split(", from ").next().map(String::from))?, ..Default::default() };
    for l in t.lines().map(str::trim) {
        if let Some(d) = l.strip_prefix("Duration: ") { i.secs = d.split(',').next().unwrap_or("").split(':').filter_map(|x| x.parse::<f64>().ok()).fold(0.0, |a, x| a * 60.0 + x); }
        if let (Some((_, v)), true, false) = (l.split_once(": Video: "), i.video.is_empty(), l.contains("attached pic")) {
            let word = |s: &str| s.trim().split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("").to_string();
            // Commas inside brackets aren't between fields.
            let mut depth = 0;
            let f: Vec<&str> = v.split(|c| { match c { '(' | '[' => depth += 1, ')' | ']' => depth -= 1, _ => {} } c == ',' && depth == 0 }).collect();
            i.video = word(f[0]);
            i.pix = f.get(1).map(|x| word(x)).unwrap_or_default();
            i.size = f.iter().find_map(|x| { let (w, h) = x.trim().split(' ').next()?.split_once('x')?; Some((w.parse().ok()?, h.parse().ok()?)) }).unwrap_or_default();
        }
        if let (Some((_, a)), true) = (l.split_once(": Audio: "), i.audio.is_empty()) { i.audio = a.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("").into(); }
    }
    (!i.video.is_empty()).then_some(i)
}
/// (leave the picture alone, leave the sound alone), or None: send as it is.
fn plan(i: &Info) -> Option<(bool, bool)> {
    let v = i.video == "h264" && matches!(i.pix.as_str(), "yuv420p" | "yuvj420p");
    let a = matches!(i.audio.as_str(), "" | "aac" | "mp3");
    (!(i.container.contains("mp4") && v && a)).then_some((v, a))
}

/// The converted copy in a folder of its own (the caller deletes it), or
/// None if the video can go as it is.
pub fn convert(p: &Path, stop: &AtomicBool, progress: &dyn Fn(u8)) -> Res<Option<PathBuf>> {
    let (cpu, low, gpu) = { let h = HOW.lock().unwrap(); if !h.on { return Ok(None); } (h.cpu, h.low, h.gpu) };
    let path = p.to_string_lossy().into_owned();
    let input = format!("file:{path}"); // never an option or an address, whatever it's called
    let Some(i) = ask(&["-i", &input]).and_then(|(_, t)| read_info(&t)) else { return Ok(None) };
    let Some((keep_v, keep_a)) = plan(&i) else { return Ok(None) };
    progress(0);
    let dir = crate::util::cache_dir().join("convert").join(crate::util::hex(&crate::crypto::random_n::<8>()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join(format!("{}.mp4", p.file_stem().unwrap_or_default().to_string_lossy()));
    let Some(f) = crate::player::ffmpeg() else { return Ok(None) };
    let mut c = if low && cfg!(unix) { let mut c = Command::new("nice"); c.args(["-n", "15"]).arg(f); c } else { Command::new(f) };
    crate::util::quiet(&mut c);
    c.args(["-hide_banner", "-nostdin", "-y"]);
    let n = threads(cpu).map(|n| n.to_string());
    if let Some(n) = &n { c.args(["-threads", n]); }
    c.args(["-i", &input, "-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn", "-map_metadata", "0"]);
    if let Some(n) = &n { c.args(["-threads", n, "-filter_threads", n]); }
    if keep_v { c.args(["-c:v", "copy"]); } else {
        c.args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p"]);
        let px = i.size.0 * i.size.1;
        let rate = [(3840 * 2160, "20M"), (2560 * 1440, "12M"), (1920 * 1080, "8M"), (1280 * 720, "5M")].iter().find(|r| px >= r.0 * 9 / 10).map_or("4M", |r| r.1);
        if gpu && nvenc(false) == Ok(true) { c.args(["-c:v", "h264_nvenc", "-b:v", rate, "-maxrate", rate]); } else { c.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"]); }
    }
    if keep_a { c.args(["-c:a", "copy"]); } else { c.args(["-c:a", "aac", "-b:a", "192k", "-ac", "2"]); }
    c.args(["-movflags", "+faststart", "-progress", "pipe:1", "-nostats", "-loglevel", "error"]).arg(format!("file:{}", out.display()));
    let gone = |e: String| { let _ = std::fs::remove_dir_all(&dir); e };
    let mut k = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| gone(e.to_string()))?;
    let mut err = k.stderr.take().unwrap();
    let errs = std::thread::spawn(move || { let mut s = String::new(); let _ = err.by_ref().take(1 << 16).read_to_string(&mut s); s });
    let mut last = Instant::now();
    for l in BufReader::new(k.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if stop.load(Ordering::Relaxed) { let _ = k.kill(); let _ = k.wait(); return Err(gone("cancelled".into())); }
        if let (Some(us), true) = (l.strip_prefix("out_time_us=").and_then(|x| x.parse::<f64>().ok()), i.secs > 0.0 && last.elapsed() > Duration::from_millis(250)) { last = Instant::now(); progress((us / 1e4 / i.secs).clamp(0.0, 99.0) as u8); }
    }
    let ok = k.wait().is_ok_and(|s| s.success());
    let e = errs.join().unwrap_or_default();
    if !ok { return Err(gone(format!("it couldn't be converted: {}", e.trim().lines().last().unwrap_or("FFmpeg stopped")))); }
    Ok(Some(out))
}

#[cfg(test)]
#[test]
fn what_videos_need() {
    let t = |c: &str, v: &str, a: &str| read_info(&format!("Input #0, {c}, from 'x':\n  Duration: 00:01:02.50, start: 0.0\n  Stream #0:0[0x1](und): Video: {v}, 1920x1080 [SAR 1:1 DAR 16:9], 30 fps\n{}", if a.is_empty() { String::new() } else { format!("  Stream #0:1(eng): Audio: {a}, 48000 Hz") })).unwrap();
    let i = t("mov,mp4,m4a,3gp,3g2,mj2", "h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive)", "aac (LC)");
    assert_eq!((i.secs, i.size, i.pix.as_str(), plan(&i)), (62.5, (1920, 1080), "yuv420p", None));
    assert_eq!(plan(&t("matroska,webm", "h264 (High), yuv420p", "ac3")), Some((true, false)));
    assert_eq!(plan(&t("mov,mp4,m4a", "hevc (Main 10), yuv420p10le(tv)", "")), Some((false, true)));
    assert_eq!(read_info("x: No such file"), None);
}
