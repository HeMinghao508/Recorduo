use super::{FRAME_BYTES, Stereo};
use mio_media::Codecs;
use std::{
    io::{ErrorKind, Read},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn number(n: f64) -> String {
    format!("{n:.8}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

pub fn timing_filters(mut speed: f64) -> Result<String, String> {
    if !(0.0625..=20.).contains(&speed) {
        return Err("音频速度无效".into());
    }
    let mut value = "aresample=async=1:first_pts=0".to_owned();
    while speed > 2. {
        value.push_str(",atempo=2");
        speed /= 2.;
    }
    while speed < 0.5 {
        value.push_str(",atempo=0.5");
        speed *= 2.;
    }
    if speed != 1. {
        value.push_str(",atempo=");
        value.push_str(&number(speed));
    }
    Ok(value)
}

type Handle = Arc<Mutex<Child>>;
#[derive(Default)]
struct Group {
    cancelled: AtomicBool,
    children: Mutex<Vec<Weak<Mutex<Child>>>>,
}
#[derive(Default, Clone)]
pub struct Cancel(Arc<Group>);
impl Cancel {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        for child in self
            .0
            .children
            .lock()
            .unwrap()
            .iter()
            .filter_map(Weak::upgrade)
        {
            let _ = child.lock().unwrap().kill();
        }
    }
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.0.cancelled.load(Ordering::Acquire) {
            Err("音频任务已取消".into())
        } else {
            Ok(())
        }
    }
    fn register(&self, child: &Handle) -> Result<(), String> {
        let mut list = self.0.children.lock().unwrap();
        self.check()?;
        list.retain(|c| c.strong_count() > 0);
        list.push(Arc::downgrade(child));
        Ok(())
    }
}

/// Retain the read-only leases on the verified codec binaries.
#[derive(Clone)]
pub struct AudioRuntime {
    codecs: Codecs,
}
impl AudioRuntime {
    pub fn open(dir: &Path) -> Result<Self, String> {
        Codecs::open(dir).map(Self::from_verified)
    }
    pub fn from_verified(codecs: Codecs) -> Self {
        Self { codecs }
    }
    pub(crate) fn decoder(
        &self,
        path: &Path,
        at: f64,
        span: f64,
        speed: f64,
        volume: Option<f64>,
        cancel: &Cancel,
    ) -> Result<Decoder, String> {
        cancel.check()?;
        let mut filter = timing_filters(speed)?;
        if let Some(g) = volume {
            filter.push_str(",volume=");
            filter.push_str(&number(g));
        }
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
                || path.as_os_str().as_encoded_bytes()[2..].contains(&b':')
            {
                return Err("需要本地音频文件".into());
            }
        }
        if !path.is_absolute() || !path.is_file() {
            return Err("缺少本地音频文件".into());
        }
        let mut cmd = self.codecs.ffmpeg_command()?;
        cmd.args([
            "-ss",
            &number(at),
            "-t",
            &number(span.max(0.0001)),
            "-threads",
            "1",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(path)
        .args([
            "-vn",
            "-map",
            "0:a:0",
            "-filter_threads",
            "1",
            "-af",
            &filter,
            "-ac",
            "2",
            "-ar",
            "48000",
            "-f",
            "f32le",
            "pipe:1",
        ]);
        Decoder::start(&mut cmd, cancel)
    }
}

pub(crate) struct Decoder {
    child: Handle,
    pipe: ChildStdout,
    errors: Option<JoinHandle<String>>,
}
impl Decoder {
    fn start(cmd: &mut Command, cancel: &Cancel) -> Result<Self, String> {
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let pipe = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let mut reader = Self {
            child: Arc::new(Mutex::new(child)),
            pipe,
            errors: None,
        };
        cancel.register(&reader.child)?;
        reader.errors = Some(
            thread::Builder::new()
                .spawn(move || {
                    let mut tail = vec![];
                    let mut block = [0u8; 4096];
                    while let Ok(n) = stderr.read(&mut block) {
                        if n == 0 {
                            break;
                        }
                        tail.extend_from_slice(&block[..n]);
                        if tail.len() > 16384 {
                            tail.drain(..tail.len() - 16384);
                        }
                    }
                    let text = String::from_utf8_lossy(&tail);
                    let pos = text.char_indices().rev().nth(4095).map_or(0, |v| v.0);
                    text[pos..].trim().to_owned()
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(reader)
    }
    pub(crate) fn read(&mut self, dst: &mut [Stereo], cancel: &Cancel) -> Result<usize, String> {
        // SAFETY: [f32;2] is exactly eight contiguous initialized bytes.
        // Every bit pattern is valid, and this borrow ends before inspection.
        #[cfg(target_endian = "little")]
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                dst.as_mut_ptr().cast::<u8>(),
                std::mem::size_of_val(dst),
            )
        };
        #[cfg(not(target_endian = "little"))]
        compile_error!("The PCM adapter targets Windows x64.");
        let n = read_frames(&mut self.pipe, bytes, cancel)?;
        if n < dst.len() {
            self.finish(cancel)?;
        }
        Ok(n)
    }
    fn finish(&mut self, cancel: &Cancel) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(5);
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
                    .and_then(|t| t.join().ok())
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
            if Instant::now() >= deadline {
                return Err("音频解码退出超时".into());
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
}
fn read_frames(reader: &mut impl Read, bytes: &mut [u8], cancel: &Cancel) -> Result<usize, String> {
    let mut n = 0;
    while n < bytes.len() {
        cancel.check()?;
        match reader.read(&mut bytes[n..]) {
            Ok(0) => break,
            Ok(count) => n += count,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                cancel.check()?;
                return Err(e.to_string());
            }
        }
    }
    cancel.check()?;
    if n % FRAME_BYTES != 0 {
        return Err("立体声音频帧不完整".into());
    }
    Ok(n / FRAME_BYTES)
}
impl Drop for Decoder {
    fn drop(&mut self) {
        {
            let mut child = self.child.lock().unwrap();
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(t) = self.errors.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_partial_stereo_frame() {
        let c = Cancel::default();
        assert_eq!(
            read_frames(&mut &[0u8; 8][..], &mut [1; 16], &c).unwrap(),
            1
        );
        assert!(read_frames(&mut &[0u8; 9][..], &mut [1; 16], &c).is_err());
    }
}
