//! Opus, and RNNoise (rnnoise/, BSD licence): the only unsafe code calls have.

use unsafe_libopus as o;

/// One sound frame: 20 ms at 48 kHz.
pub const FRAME: usize = 960;

pub struct Encoder(*mut o::OpusEncoder);
unsafe impl Send for Encoder {}
impl Encoder {
    /// For one voice.
    pub fn new() -> Option<Encoder> { Encoder::of(1, o::OPUS_APPLICATION_VOIP) }
    /// For whatever a computer's playing, in stereo.
    pub fn stereo() -> Option<Encoder> { let e = Encoder::of(2, o::OPUS_APPLICATION_AUDIO)?; unsafe { o::opus_encoder_ctl!(e.0, o::OPUS_SET_BITRATE_REQUEST, 128000) }; Some(e) }
    fn of(channels: i32, what: i32) -> Option<Encoder> {
        let mut e = 0;
        let p = unsafe { o::opus_encoder_create(48000, channels, what, &mut e) };
        (e == 0 && !p.is_null()).then_some(Encoder(p))
    }
    /// 20 ms of it: left and right side by side, if it's stereo.
    pub fn encode(&mut self, pcm: &[i16]) -> Option<Vec<u8>> {
        let mut out = vec![0u8; 4000];
        let n = unsafe { o::opus_encode(self.0, pcm.as_ptr(), FRAME as i32, out.as_mut_ptr(), out.len() as i32) };
        (n > 0).then(|| { out.truncate(n as usize); out })
    }
}
impl Drop for Encoder { fn drop(&mut self) { unsafe { o::opus_encoder_destroy(self.0) } } }

pub struct Decoder(*mut o::OpusDecoder, pub usize);
unsafe impl Send for Decoder {}
impl Decoder {
    pub fn new(channels: usize) -> Option<Decoder> {
        let mut e = 0;
        let p = unsafe { o::opus_decoder_create(48000, channels as i32, &mut e) };
        (e == 0 && !p.is_null()).then_some(Decoder(p, channels))
    }
    /// The sound in a packet, channels side by side; with none, a guess at
    /// 20 ms that went missing.
    pub fn decode(&mut self, packet: Option<&[u8]>) -> Option<Vec<i16>> {
        let most = if packet.is_some() { 5760 } else { FRAME }; // (120 ms: the longest there are)
        let mut out = vec![0i16; most * self.1];
        let (p, n) = packet.map_or((std::ptr::null(), 0), |d| (d.as_ptr(), d.len() as i32));
        if packet.is_some() && n == 0 { return None; }
        let n = unsafe { o::opus_decode(self.0, p, n, out.as_mut_ptr(), most as i32, 0) };
        (n > 0).then(|| { out.truncate(n as usize * self.1); out })
    }
}
impl Drop for Decoder { fn drop(&mut self) { unsafe { o::opus_decoder_destroy(self.0) } } }

#[repr(C)]
struct DenoiseState { _p: [u8; 0] }
extern "C" {
    fn rnnoise_create(model: *mut u8) -> *mut DenoiseState;
    fn rnnoise_destroy(s: *mut DenoiseState);
    fn rnnoise_process_frame(s: *mut DenoiseState, out: *mut f32, inp: *const f32) -> f32;
    #[cfg(test)]
    fn rnnoise_get_frame_size() -> i32;
}
/// Takes the noise out of one microphone's sound (it learns the noise as it
/// listens, so each has its own).
pub struct Denoiser(*mut DenoiseState);
unsafe impl Send for Denoiser {}
impl Denoiser {
    const N: usize = 480; // 10 ms
    pub fn new() -> Option<Denoiser> { let p = unsafe { rnnoise_create(std::ptr::null_mut()) }; (!p.is_null()).then_some(Denoiser(p)) }
    pub fn clean(&mut self, pcm: &mut [i16; FRAME]) {
        for f in pcm.chunks_exact_mut(Self::N) {
            let (mut x, mut y) = ([0f32; Self::N], [0f32; Self::N]);
            for (x, s) in x.iter_mut().zip(&*f) { *x = *s as f32; }
            unsafe { rnnoise_process_frame(self.0, y.as_mut_ptr(), x.as_ptr()); }
            for (s, y) in f.iter_mut().zip(y) { *s = y as i16; } // (stops at the ends by itself)
        }
    }
}
impl Drop for Denoiser { fn drop(&mut self) { unsafe { rnnoise_destroy(self.0) } } }

#[cfg(test)]
#[test]
fn sound_there_and_back() {
    assert_eq!(unsafe { rnnoise_get_frame_size() } as usize, Denoiser::N);
    let tone = |n: usize, hz: f64| -> [i16; FRAME] { std::array::from_fn(|i| (((n * FRAME + i) as f64 * hz * std::f64::consts::TAU / 48000.0).sin() * 8000.0) as i16) };
    let rms = |p: &[i16]| (p.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / p.len() as f64).sqrt();
    let (mut e, mut d) = (Encoder::new().unwrap(), Decoder::new(1).unwrap());
    let mut last = vec![];
    for n in 0..25 { let p = e.encode(&tone(n, 440.0)).unwrap(); assert!(p.len() < 400); last = d.decode(Some(&p)).unwrap(); assert_eq!(last.len(), FRAME); }
    assert!((rms(&last) / 5657.0 - 1.0).abs() < 0.15, "{}", rms(&last));
    assert!(d.decode(None).is_some_and(|p| p.len() == FRAME) && d.decode(Some(&[])).is_none());
    // Hiss goes, mostly.
    let (mut z, mut seed, mut left) = (Denoiser::new().unwrap(), 7u32, 0.0);
    for n in 0..150 {
        let mut f: [i16; FRAME] = std::array::from_fn(|_| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; (seed as i32 >> 20) as i16 });
        let was = rms(&f);
        z.clean(&mut f);
        if n >= 100 { left += rms(&f) / was / 50.0; }
    }
    assert!(left < 0.2, "{left} of the noise is left");
}
