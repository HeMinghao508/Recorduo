//! Local, blocking media operations. Keep Codecs in application state and run work
//! off the UI thread. Every request has its own child process and cancellation.
mod frames;
mod probe;
mod process;
mod runtime;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub use frames::Thumbnail;
pub use probe::{MediaInfo, RecordingScan};

#[derive(Clone)]
pub struct Codecs(Arc<runtime::Runtime>);

/// One request, including subordinate probes. Clones cancel the same request.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn check(&self) -> Result<(), String> {
        if self.0.load(Ordering::Acquire) {
            Err("Media request cancelled".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;

mod stream;
pub use stream::VideoRead;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
pub use pipe::VideoPipe;
pub use process::diagnostics;
