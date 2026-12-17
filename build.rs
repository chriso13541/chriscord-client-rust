//! Builds RNNoise (rnnoise/: noise suppression, with its trained model)
//! from its own C source.
fn main() {
    ffmpeg();
    capture();
    icon();
    println!("cargo:rerun-if-changed=rnnoise");
    let c = ["celt_lpc", "denoise", "kiss_fft", "nnet", "nnet_default", "parse_lpcnet_weights", "pitch", "rnn", "rnnoise_data", "rnnoise_tables"];
    // (It's part of what's heard every 10 ms: never unoptimised.)
    let mut b = cc::Build::new();
    // MSVC has to be told it's C11 (for `restrict`), and that every 64-bit
    // PC has SSE2.
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc") {
        b.std("c11");
        if std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "x86_64") { b.define("OPUS_X86_MAY_HAVE_SSE2", None); }
    }
    b.files(c.map(|f| format!("rnnoise/{f}.c"))).include("rnnoise").define("RNNOISE_BUILD", None).opt_level(2).warnings(false).compile("rnnoise");
}

/// What capturing a screen needs that isn't FFmpeg's: the Go client's own C.
/// (PipeWire's headers are in capture/include, and it's opened when it's used:
/// nothing to install for building, or for running without Wayland.)
fn capture() {
    println!("cargo:rerun-if-changed=capture");
    match std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default().as_str() {
        "windows" => {
            cc::Build::new().files(["nv12", "screen_gdi_windows", "screen_dxgi_windows", "sysaudio_windows"].map(|f| format!("capture/{f}.c"))).flag_if_supported("/utf-8").warnings(false).compile("capture");
            for l in ["gdi32", "user32", "ole32"] { println!("cargo:rustc-link-lib={l}"); }
        }
        "linux" => cc::Build::new().files(["capture/nv12.c", "capture/pwcapture_linux.c"]).include("capture/include").define("_REENTRANT", None).opt_level(2).warnings(false).compile("capture"),
        _ => {}
    }
}

/// Chriscord's icon in the Windows program: what Explorer, the taskbar and
/// Task Manager show. Without the tool for that it's built without.
fn icon() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "windows") {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        if let Err(e) = embed_resource::compile("assets/windows.rc", embed_resource::NONE).manifest_optional() { println!("cargo:warning=no icon in the program: {e}"); }
    }
}

/// The FFmpeg in ffmpeg/ for what's being built, if there is one, goes in the app.
fn ffmpeg() {
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    println!("cargo:rustc-check-cfg=cfg(ffmpeg_inside)");
    println!("cargo:rerun-if-changed=ffmpeg/windows");
    println!("cargo:rerun-if-changed=ffmpeg/linux");
    if var("CARGO_CFG_TARGET_ARCH") != "x86_64" { return; }
    let p = match var("CARGO_CFG_TARGET_OS").as_str() { "windows" => "windows/ffmpeg.exe.gz", "linux" => "linux/ffmpeg.gz", _ => return };
    let p = std::path::Path::new(&var("CARGO_MANIFEST_DIR")).join("ffmpeg").join(p);
    if p.is_file() {
        println!("cargo:rustc-cfg=ffmpeg_inside");
        println!("cargo:rustc-env=FFMPEG_INSIDE={}", p.display());
    }
}
