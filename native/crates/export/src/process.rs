//! Cancellation owns access to process handles even when the worker is blocked
//! writing stdin. No child is waited on while holding the cancellation gate.
use super::Result;
use std::{
    io::Write,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(super) type Handle = Arc<Mutex<Child>>;
#[derive(Default)]
struct State {
    cancelled: AtomicBool,
    children: Mutex<Vec<Weak<Mutex<Child>>>>,
    audio: mio_audio::Cancel,
    media: mio_media::Cancellation,
}
#[derive(Clone, Default)]
pub struct Cancel(Arc<State>);
impl Cancel {
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    pub fn cancel(&self) {
        let list = self.0.children.lock().unwrap();
        self.0.cancelled.store(true, Ordering::Release);
        self.0.media.cancel();
        self.0.audio.cancel();
        for child in list.iter().filter_map(Weak::upgrade) {
            abort(&child);
        }
    }
    pub fn media(&self) -> mio_media::Cancellation {
        self.0.media.clone()
    }
    pub(super) fn audio(&self) -> mio_audio::Cancel {
        self.0.audio.clone()
    }
    pub(super) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err("导出已取消".into())
        } else {
            Ok(())
        }
    }
    pub(super) fn error(&self, error: String) -> String {
        self.check().err().unwrap_or(error)
    }
    pub(super) fn commit(&self, replace: impl FnOnce() -> Result<()>) -> Result<()> {
        let _gate = self.0.children.lock().unwrap();
        self.check()?;
        replace()
    }
    fn register(&self, child: &Handle) -> Result<()> {
        let mut list = self.0.children.lock().unwrap();
        self.check()?;
        list.retain(|h| h.strong_count() != 0);
        list.push(Arc::downgrade(child));
        Ok(())
    }
}
pub(super) fn command(dir: &Path) -> Command {
    let mut cmd = Command::new(dir.join("ffmpeg.exe"));
    cmd.current_dir(dir)
        .args(["-v", "error", "-nostdin"])
        .env_remove("FFREPORT");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}
pub(super) fn abort(handle: &Handle) {
    let _ = handle.lock().unwrap().kill();
}

use mio_media::diagnostics;

pub(super) struct Encoder {
    pub(super) child: Handle,
    errors: Option<JoinHandle<String>>,
    input: Option<Box<dyn Write + Send>>,
}
impl Encoder {
    pub(super) fn spawn(cmd: &mut Command, write: bool, cancel: &Cancel) -> Result<Self> {
        cancel.check()?;
        let mut child = cmd
            .stdin(if write { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let error = child.stderr.take().unwrap();
        let input = child
            .stdin
            .take()
            .map(|v| Box::new(v) as Box<dyn Write + Send>);
        let mut result = Self {
            child: Arc::new(Mutex::new(child)),
            errors: None,
            input,
        };
        cancel.register(&result.child)?;
        result.errors = Some(
            thread::Builder::new()
                .name("mio-encoder-log".into())
                .spawn(move || diagnostics(error))
                .map_err(|e| e.to_string())?,
        );
        Ok(result)
    }
    pub(super) fn video(
        bytes: usize,
        cancel: &Cancel,
        mut build: impl FnMut(&str) -> Command,
    ) -> Result<Self> {
        #[cfg(windows)]
        if let Some(pipe) = mio_media::VideoPipe::create(bytes, true) {
            let mut encoder = Self::spawn(&mut build(pipe.name()), false, cancel)?;
            let pid = encoder.child.lock().unwrap().id();
            let channel = pipe.connect(pid, || {
                !cancel.is_cancelled()
                    && matches!(encoder.child.lock().unwrap().try_wait(), Ok(None))
            });
            if let Ok(file) = channel {
                cancel.check()?;
                encoder.input = Some(Box::new(file));
                return Ok(encoder);
            }
            drop(encoder);
            cancel.check()?;
        }
        Self::spawn(&mut build("pipe:0"), true, cancel)
    }
    /// Transfer the pipe exactly once to either the synchronous or async writer.
    pub(super) fn input(&mut self) -> Box<dyn Write + Send> {
        self.input.take().expect("encoder input already taken")
    }
    pub(super) fn finish(&mut self, cancel: &Cancel, until: Option<Instant>) -> Result<()> {
        drop(self.input.take());
        loop {
            cancel.check()?;
            let status = self
                .child
                .lock()
                .unwrap()
                .try_wait()
                .map_err(|e| e.to_string())?;
            if let Some(exit) = status {
                let tail = self
                    .errors
                    .take()
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                cancel.check()?;
                return if exit.success() {
                    Ok(())
                } else if tail.is_empty() {
                    Err(format!("FFmpeg {exit}"))
                } else {
                    Err(tail)
                };
            }
            if until.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err("硬件编码器探测超时".into());
            }
            thread::sleep(Duration::from_millis(3));
        }
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        abort(&self.child);
        drop(self.input.take());
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::{
                IO::CancelSynchronousIo, Threading::WaitForSingleObject,
            };
            // Only the waited process is registered. Keep the cancellation
            // gate available while waiting for the child to release the pipe.
            let process = self.child.lock().unwrap().as_raw_handle();
            // SAFETY: the Arc lives to the end of Drop and owns the process.
            unsafe {
                WaitForSingleObject(process, 1500);
            }
            if self
                .child
                .lock()
                .unwrap()
                .try_wait()
                .ok()
                .flatten()
                .is_none()
            {
                if let Some(reader) = &self.errors {
                    unsafe {
                        CancelSynchronousIo(reader.as_raw_handle());
                    }
                }
                // This reader owns its stderr and bounded local allocation.
                // A stuck driver must not delay the release of the encoder.
                return;
            }
        }
        #[cfg(not(windows))]
        let _ = self.child.lock().unwrap().wait();
        if let Some(handle) = self.errors.take() {
            let _ = handle.join();
        }
    }
}
