//! Nothing to share with, on this system.
use super::*;
pub fn unavailable() -> Option<String> { Some("Sharing your screen doesn't work on this system yet".into()) }
pub fn list() -> Res<Vec<Source>> { Ok(vec![]) }
pub fn windows() -> bool { false }
pub fn sound_note(_: bool) -> &'static str { "" }
pub fn ways(_: &Want) -> Vec<Way> { vec![Way::Plain] }
pub fn notice(_: Way, _: &[String]) -> Option<String> { None }
pub fn input(_: &Want, _: usize, _: u32, _: Way, _: &Arc<Tee>, _: &Arc<AtomicBool>) -> Res<Input> { Err(unavailable().unwrap()) }
pub fn window(_: &Want) -> Option<&'static str> { None }
pub fn closed(_: &Want) -> bool { false }
pub fn boost(_: &Child) {}
pub fn choosing() {}
pub fn sound_start(_: &Want) -> Res<()> { Err("not on this system".into()) }
pub fn sound_stop() {}
pub fn sound_ready() -> usize { 0 }
pub fn sound_read(_: &mut [f32]) -> usize { 0 }
