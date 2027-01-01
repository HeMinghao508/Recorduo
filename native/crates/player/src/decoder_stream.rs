//! Overlap a bounded number of complete frames with playback. Exact grid indexing,
//! seeking and retirement stay on the decoder owner. There is never a second
//! reader on this stream, including when a break or seek cancels a blocked read.
use super::{File, JoinHandle, Pool, Result, read_frame};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
type Delivery = Result<Option<Vec<u8>>>;
struct Pending {
    schedule: Option<SyncSender<Vec<u8>>>,
    arrive: Receiver<Delivery>,
    thread: Option<JoinHandle<()>>,
    busy: usize,
}
impl Pending {
    fn open(mut file: File, depth: usize) -> std::io::Result<Self> {
        let (tx, rx) = sync_channel::<Vec<u8>>(depth);
        let (done, arrive) = sync_channel(depth);
        let thread = std::thread::Builder::new()
            .name("video-frame".into())
            .spawn(move || {
                while let Ok(mut pixels) = rx.recv() {
                    let result =
                        read_frame(&mut file, &mut pixels).map(|full| full.then_some(pixels));
                    if done.send(result).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            schedule: Some(tx),
            arrive,
            thread: Some(thread),
            busy: 0,
        })
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        // Pipe owns the FFmpeg Job before this field, so a blocked ReadFile
        // has already been interrupted even if the consumer was dropped.
        self.schedule.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
pub(super) struct Stream {
    file: File,
    pending: Option<Pending>,
    depth: usize,
}
impl Stream {
    pub fn new(file: File, depth: usize) -> Self {
        Self {
            file,
            pending: None,
            depth,
        }
    }
    pub fn prefetch(&mut self, pool: &Pool, remaining: u64) {
        if self.pending.is_none() {
            self.pending = self
                .file
                .try_clone()
                .and_then(|f| Pending::open(f, self.depth))
                .ok();
        }
        if let Some(p) = &mut self.pending {
            // Idle slots plus scheduled, decoding and delivered work never
            // exceed depth. A ready frame can wait during a long GPU dispatch
            // without stalling ffmpeg's next output.
            while p.busy < remaining.min(self.depth as u64) as usize {
                if p.schedule.as_ref().unwrap().send(pool.rent()).is_err() {
                    break;
                }
                p.busy += 1;
            }
        }
    }

    pub fn read(&mut self, pool: &Pool, frame: &mut Option<Vec<u8>>) -> Result<bool> {
        if let Some(p) = &mut self.pending
            && p.busy != 0
        {
            p.busy -= 1;
            if let Some(bytes) = p
                .arrive
                .recv()
                .map_err(|_| "视频流意外终止".to_string())??
            {
                if let Some(old) = frame.replace(bytes) {
                    pool.retire(std::sync::Arc::new(old));
                }
                return Ok(true);
            }
            return Ok(false);
        }
        if let Some(pixels) = frame.as_mut() {
            return read_frame(&mut self.file, pixels);
        }
        let mut bytes = pool.rent();
        if !read_frame(&mut self.file, &mut bytes)? {
            return Ok(false);
        }
        *frame = Some(bytes);
        Ok(true)
    }
}
