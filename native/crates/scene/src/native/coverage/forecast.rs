//! One predicted CPU mask. An exact miss never delays the requested frame.
use super::*;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
type Delivery = Result<(Option<(Axis, Axis)>, Vec<u8>), String>;
pub(super) struct Forecast {
    send: Option<SyncSender<(FrameSize, Key, Vec<u8>)>>,
    reply: Receiver<Delivery>,
    task: Option<std::thread::JoinHandle<()>>,
    expected: Option<Key>,
    data: Vec<u8>,
}
impl Forecast {
    pub fn new() -> Option<Self> {
        let (send, work) = sync_channel::<(FrameSize, Key, Vec<u8>)>(1);
        let (done, reply) = sync_channel(1);
        let task = std::thread::Builder::new()
            .name("mio-contour".into())
            .spawn(move || {
                let mut raster = Raster::default();
                while let Ok((size, key, bytes)) = work.recv() {
                    raster.rgba = bytes;
                    let result = raster
                        .draw(size, false, key, None)
                        .map(|axes| (axes, std::mem::take(&mut raster.rgba)));
                    if done.send(result).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            send: Some(send),
            reply,
            task: Some(task),
            expected: None,
            data: vec![],
        })
    }
    pub fn start(&mut self, size: FrameSize, key: Key) {
        if self.expected.is_some() {
            let Ok(stale) = self.reply.try_recv() else {
                return;
            };
            if let Ok((_, buf)) = stale {
                self.data = buf
            }
            self.expected = None;
        }
        if self
            .send
            .as_ref()
            .unwrap()
            .send((size, key, std::mem::take(&mut self.data)))
            .is_ok()
        {
            self.expected = Some(key)
        }
    }
    pub fn obtain(&mut self, key: Key) -> Option<(Option<(Axis, Axis)>, &[u8])> {
        if self.expected != Some(key) {
            return None;
        }
        self.expected = None;
        let (axes, data) = self.reply.recv().ok()?.ok()?;
        self.data = data;
        Some((axes, &self.data))
    }
}
impl Drop for Forecast {
    fn drop(&mut self) {
        self.send.take();
        if let Some(t) = self.task.take() {
            let _ = t.join();
        }
    }
}
