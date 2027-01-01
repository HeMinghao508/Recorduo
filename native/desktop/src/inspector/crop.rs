//! Full-resolution source frame exclusively for the crop dialog.
use super::{Host, blocking};
use crate::commands::Response;
use mio_media::Cancellation;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

#[derive(Default)]
pub struct CropPreview {
    sequence: AtomicU64,
    active: Mutex<Option<(u64, Cancellation)>>,
    process: Mutex<()>,
}
impl CropPreview {
    pub fn cancel(&self, token: Option<u64>) {
        let mut current = self.active.lock().unwrap_or_else(|p| p.into_inner());
        if current
            .as_ref()
            .is_some_and(|(id, _)| token.is_none_or(|request| *id == request))
        {
            current.take().unwrap().1.cancel();
        }
    }
    // Reserve on the UI thread before queueing. A delayed media worker must
    // not revive a dismissed dialog or cancel a newer project's request.
    pub(crate) fn reserve(&self) -> u64 {
        let id = self
            .sequence
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        self.start(id);
        id
    }
    fn request(&self, id: u64) -> Result<Cancellation, String> {
        self.active
            .lock()
            .map_err(|_| "画面读取忙")?
            .as_ref()
            .filter(|(current, _)| *current == id)
            .map(|(_, request)| request.clone())
            .ok_or_else(|| "已取消读取画面".into())
    }
    fn start(&self, id: u64) -> Cancellation {
        let cancel = Cancellation::default();
        let mut current = self.active.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, older)) = current.replace((id, cancel.clone())) {
            older.cancel()
        }
        cancel
    }
}
impl Host {
    fn read_crop(
        &self,
        time: f64,
        revision: u64,
        id: u64,
        request: &Cancellation,
    ) -> Result<Vec<u8>, String> {
        let _process = self.crop.process.lock().map_err(|_| "画面读取忙")?;
        let result = (|| {
            let (file, source_time, recording) = self
                .editor
                .lock()
                .map_err(|_| "工程忙")?
                .as_ref()
                .ok_or("未打开工程")?
                .source(time, revision)?;
            self.codecs()?
                .frame_png_cancellable(&file, source_time, recording, request)
        })();
        let mut active = self.crop.active.lock().map_err(|_| "画面读取忙")?;
        if active.as_ref().map(|(current, _)| *current) != Some(id) {
            return Err("已取消读取画面".into());
        }
        active.take();
        result
    }
}
pub(crate) fn crop_frame(
    state: &crate::Shared,
    time: f64,
    revision: u64,
    token: u64,
) -> Result<Response, String> {
    let host = state.clone();
    let request = host.crop.request(token)?;
    blocking(move || {
        host.read_crop(time, revision, token, &request)
            .map(Response::new)
    })
}
pub(crate) fn crop_cancel(state: &crate::Shared, token: u64) {
    state.crop.cancel(Some(token))
}

#[cfg(test)]
mod tests {
    #[test]
    fn queued_crop_cannot_restart_after_close_or_supersede_newer_dialog() {
        let h = std::sync::Arc::new(crate::Host::default());
        let first = h.crop.reserve();
        h.crop.cancel(Some(first));
        assert!(super::crop_frame(&h, 0., 0, first).is_err());
        let old = h.crop.reserve();
        let current = h.crop.reserve();
        assert!(super::crop_frame(&h, 0., 0, old).is_err());
        assert!(h.crop.request(current).is_ok());
        assert!(super::crop_frame(&h, 0., 0, current).is_err());
        assert!(h.crop.request(current).is_err());
    }
    #[test]
    fn source_frame_is_full_size_cancelled_or_revision_guarded() {
        let host = crate::inspector::tests::fixture();
        let old = host.crop.start(1);
        let live = host.crop.start(2);
        host.crop.cancel(Some(1));
        assert!(host.read_crop(1.4, 1, 1, &old).is_err());
        let png = host.read_crop(1.4, 1, 2, &live).unwrap();
        assert_eq!(&png[..4], b"\x89PNG");
        let session = host.editor.lock().unwrap().as_ref().unwrap().session();
        for (key, start) in [("width", 16), ("height", 20)] {
            assert_eq!(
                u32::from_be_bytes(png[start..start + 4].try_into().unwrap()),
                session[key].as_u64().unwrap() as u32
            );
        }
        let last = host.crop.start(3);
        host.crop.cancel(Some(3));
        assert!(host.read_crop(1., 1, 3, &last).is_err());
        let expired = host.crop.start(4);
        assert!(host.read_crop(1., 0, 4, &expired).is_err());
    }
}
