//! Builds RNNoise (rnnoise/: noise suppression, with its trained model)
//! from its own C source.
fn main() {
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
