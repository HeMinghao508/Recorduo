//! Windows x64 recording core. Construction does not inspect any device.
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub type Result<T> = std::result::Result<T, String>;

#[derive(Default)]
struct Life {
    closed: AtomicBool,
    wake: Condvar,
    lock: Mutex<()>,
    probe: mio_media::Cancellation,
}
#[derive(Clone, Default)]
pub struct Cancel(Arc<Life>);
impl Cancel {
    pub fn cancel(&self) {
        let _lock = self.0.lock.lock().unwrap();
        self.0.closed.store(true, Ordering::Release);
        self.0.probe.cancel();
        self.0.wake.notify_all();
    }
    pub fn cancelled(&self) -> bool {
        self.0.closed.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        if self.cancelled() {
            Err("录制已取消".into())
        } else {
            Ok(())
        }
    }
    fn delay(&self, timeout: Duration) -> Result<()> {
        let guard = self.0.lock.lock().unwrap();
        let _result = self
            .0
            .wake
            .wait_timeout_while(guard, timeout, |_| !self.cancelled())
            .unwrap();
        self.check()
    }
}
pub mod camera;
pub mod device;
pub mod files;
pub mod microphone;
pub mod pointer;
pub mod protocol;
#[cfg(windows)]
pub mod screen;
pub mod session;
pub mod source;
mod wasapi;
pub mod worker;
