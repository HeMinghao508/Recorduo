//! Local speech pipeline. No model downloads or device access during construction.
pub mod activity;
pub mod models;
pub mod narration;
pub mod recognition;
pub mod review;
pub use mio_export::Cancel;
pub type Result<T> = std::result::Result<T, String>;
pub const RATE: usize = 16_000;
pub type Span = (f64, f64);
fn check(cancel: &Cancel) -> Result<()> {
    if cancel.is_cancelled() {
        Err("语音任务已取消".into())
    } else {
        Ok(())
    }
}
fn sample(t: f64) -> Result<u64> {
    let n = (t * RATE as f64).round_ties_even();
    if n.is_finite() && n >= 0. && n < i64::MAX as f64 {
        Ok(n as u64)
    } else {
        Err("语音时间超限".into())
    }
}
fn seconds(n: u64) -> f64 {
    n as f64 / RATE as f64
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod native;
mod wave;
