//! Same-frame CPU work only. The renderer retains the D3D device. Each
//! request owns a private reply slot, so an abandoned draw cannot supply
//! pixels to a later seek, even when both have the same media timestamp.
use super::{Font, FrameSize, Keys, Track, island::Layer};
use std::{
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread::{Builder, JoinHandle},
};

type Reply = Result<(Option<Layer>, Vec<u8>), String>;
struct Job {
    i: usize,
    time: f64,
    size: FrameSize,
    suppress: bool,
    pixels: Vec<u8>,
    reply: SyncSender<Reply>,
}
pub(super) struct Worker {
    send: Option<SyncSender<Job>>,
    thread: Option<JoinHandle<()>>,
}
pub(in crate::native) struct Pending(Receiver<Reply>);
impl Worker {
    fn spawn(track: &Track) -> Option<Self> {
        let (send, receive) = sync_channel::<Job>(1);
        let (chords, cuts, style) = (
            track.chords.clone(),
            track.cuts.clone(),
            track.style.clone(),
        );
        let thread = Builder::new()
            .name("shortcut-island".into())
            .spawn(move || {
                let Ok(mut font) = Font::bold() else { return };
                font.size(36.);
                let track = Track {
                    chords,
                    cuts,
                    style,
                    font,
                };
                while let Ok(mut job) = receive.recv() {
                    let layout = track.layout(job.size, None);
                    let layer = track.island(
                        &mut job.pixels,
                        job.i,
                        job.time,
                        job.size,
                        &layout,
                        job.suppress,
                    );
                    let _ = job.reply.send(layer.map(|v| (v, job.pixels)));
                }
            })
            .ok()?;
        Some(Self {
            send: Some(send),
            thread: Some(thread),
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.send.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Keys {
    pub(in crate::native) fn begin(
        &mut self,
        time: f64,
        size: FrameSize,
        suppress: bool,
    ) -> Option<Pending> {
        // The center layout depends on the actual subtitle baseline. Leave
        // these draws at their original stage, after caption layout.
        if self.track.style.animation != "island" || self.track.style.position == "center" {
            return None;
        }
        let i = self.track.active(time)?;
        if self.worker.is_none() {
            self.worker = Worker::spawn(&self.track);
        }
        let send = self.worker.as_ref()?.send.as_ref()?;
        let (reply, receive) = sync_channel(1);
        let job = Job {
            i,
            time,
            size,
            suppress,
            pixels: std::mem::take(&mut self.raster.bytes),
            reply,
        };
        if let Err(e) = send.send(job) {
            self.raster.bytes = e.0.pixels;
            self.worker = None;
            return None;
        }
        Some(Pending(receive))
    }
}
impl Pending {
    // If a worker cannot initialize its font, retry with the renderer’s
    // own font and the exact same media position.
    pub(super) fn finish(self) -> Option<Reply> {
        self.0.recv().ok()
    }
}
