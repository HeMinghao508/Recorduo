use super::{
    Cancel, Encoder, Failure, Session, prefetch,
    process::{Handle, abort},
};
use std::{
    io::Write,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread::{self, JoinHandle},
};

type Result<T> = std::result::Result<T, Failure>;
type Frame = Vec<u8>;
/// Exactly one frame may be in flight. A buffer is returned to the producer
/// only after write_all has consumed it. No per-frame thread creation.
struct Writer {
    child: Handle,
    tx: Option<SyncSender<Frame>>,
    rx: Receiver<super::Result<Frame>>,
    task: Option<JoinHandle<()>>,
}
impl Writer {
    fn start(mut pipe: impl Write + Send + 'static, child: Handle) -> Result<Self> {
        let (tx, frames) = sync_channel::<Frame>(1);
        let (ready, rx) = sync_channel(1);
        let task = thread::Builder::new()
            .name("mio-encoder-writer".into())
            .spawn(move || {
                while let Ok(frame) = frames.recv() {
                    match pipe.write_all(&frame) {
                        Ok(()) => {
                            if ready.send(Ok(frame)).is_err() {
                                return;
                            }
                        }
                        Err(e) => {
                            let _ = ready.send(Err(e.to_string()));
                            return;
                        }
                    }
                }
            })
            .map_err(|e| Failure::Caller(e.to_string()))?;
        Ok(Self {
            child,
            tx: Some(tx),
            rx,
            task: Some(task),
        })
    }
    fn submit(&self, frame: Frame) -> Result<()> {
        self.tx
            .as_ref()
            .unwrap()
            .send(frame)
            .map_err(|_| Failure::Codec("编码写入线程已退出".into()))
    }
    fn wait(&self) -> Result<Frame> {
        self.rx
            .recv()
            .map_err(|_| Failure::Codec("编码管道断开".into()))?
            .map_err(Failure::Codec)
    }
    fn done(mut self) -> Result<()> {
        self.wait()?;
        self.tx.take();
        self.task
            .take()
            .unwrap()
            .join()
            .map_err(|_| Failure::Caller("编码写入线程异常".into()))
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            // Unblock a write *before* joining, even if the renderer panicked.
            abort(&self.child);
            self.tx.take();
            let _ = task.join();
        }
    }
}
pub(super) fn run(
    encoder: &mut Encoder,
    cancel: &Cancel,
    s: Session,
    count: u64,
    mut render: impl FnMut(u64, f64, &mut [u8]) -> super::Result<()>,
    mut report: impl FnMut(f64) -> super::Result<()>,
) -> Result<()> {
    let bytes = s.width as usize * s.height as usize * 4;
    let mut frame = vec![0; bytes];
    let mut pipe = Some(encoder.input());
    let writer = if prefetch(s.width, s.height) {
        Some(Writer::start(pipe.take().unwrap(), encoder.child.clone())?)
    } else {
        None
    };
    let mut spare = writer.as_ref().map(|_| vec![0; bytes]);
    for i in 0..count {
        cancel.check().map_err(Failure::Caller)?;
        render(i, i as f64 / s.fps as f64, &mut frame).map_err(Failure::Caller)?;
        cancel.check().map_err(Failure::Caller)?;
        if let Some(writer) = &writer {
            let next = if let Some(first) = spare.take() {
                first
            } else {
                writer.wait()?
            };
            writer.submit(frame)?;
            frame = next;
        } else {
            pipe.as_mut()
                .unwrap()
                .write_all(&frame)
                .map_err(|e| Failure::Codec(e.to_string()))?;
        }
        report((i + 1) as f64 / count as f64).map_err(Failure::Caller)?;
    }
    if let Some(writer) = writer {
        writer.done()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn interrupt_in_flight_write_and_keep_original_error() {
        let dir = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let _lease = mio_media::Codecs::open(&dir).unwrap();
        let session = Session {
            width: 1920,
            height: 1080,
            fps: 60,
            quality: 1,
        };
        for failure in 0..3 {
            let cancel = Cancel::default();
            let mut cmd = crate::process::command(&dir);
            if failure == 2 {
                cmd.arg("-not-an-encoder-option");
            } else {
                // The child consumes its synthetic source in real time, never stdin.
                // Writing one HD surface must block until the child is interrupted.
                cmd.args([
                    "-re",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=size=32x32",
                    "-t",
                    "30",
                    "-f",
                    "null",
                    "-",
                ]);
            }
            let start = Instant::now();
            let mut enc = Encoder::spawn(&mut cmd, true, &cancel).unwrap();
            let child = enc.child.clone();
            let token = cancel.clone();
            let stopper = (failure == 1).then(|| {
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    token.cancel();
                })
            });
            let result = run(
                &mut enc,
                &cancel,
                session,
                3,
                |i, _, _| {
                    if failure == 0 && i == 1 {
                        std::thread::sleep(Duration::from_millis(60));
                        return Err("render failure".into());
                    }
                    Ok(())
                },
                |_| Ok(()),
            );
            match (failure, result) {
                (0, Err(Failure::Caller(s))) => assert_eq!(s, "render failure"),
                (1, Err(_)) => assert!(cancel.is_cancelled()),
                (2, Err(Failure::Codec(_))) => {}
                _ => panic!("unexpected encoder completion"),
            }
            if let Some(thread) = stopper {
                thread.join().unwrap();
            }
            drop(enc);
            assert!(child.lock().unwrap().try_wait().unwrap().is_some());
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }
}
