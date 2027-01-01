//! Clocked PCM preparation. No device is opened by this crate.
mod actions;
mod decoder;
mod envelope;
mod mixer;
mod voice;
pub use voice::VoiceProcessor;
pub mod microphone;
pub mod playback;
pub use actions::{ActionTrack, Sounds};
pub use decoder::{AudioRuntime, Cancel, timing_filters};
pub use envelope::{Ducking, Envelope, VoiceRegion};
pub use mixer::{MixMode, Mixer, SourceSegment, source_segments};

pub const RATE: i64 = 48_000;
pub type Stereo = [f32; 2];
pub const FRAME_BYTES: usize = std::mem::size_of::<Stereo>();

/// Always round absolute positions, never independently rounded clip lengths.
pub fn frame(seconds: f64) -> i64 {
    (seconds * RATE as f64).round_ties_even() as i64
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    (a as f64 * (1. - t) as f64 + (b * t) as f64) as f32
}

pub fn f32le(block: &[Stereo], bytes: &mut Vec<u8>) {
    bytes.clear();
    bytes.reserve(block.len() * FRAME_BYTES);
    for pair in block {
        bytes.extend_from_slice(&pair[0].to_le_bytes());
        bytes.extend_from_slice(&pair[1].to_le_bytes());
    }
}
