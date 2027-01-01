//! Share only the reconstructed pixels. Hotspots, shadows and strength
//! belong to the individual cursor and stay in the device-local atlas.
use super::super::images;
use mio_core::cursor::icons::{Asset, Icon, Origin};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock, mpsc},
};

type Pixels = Arc<Vec<u8>>;
type Slot = Arc<OnceLock<Option<Pixels>>>;
type Job = (Arc<Asset>, Slot);
const BYTE_LIMIT: usize = 8 << 20;
const ENTRY_LIMIT: usize = 64;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Off,
    Scrub,
    Preview,
    Export,
}

struct Entry {
    hash: String,
    size: [usize; 2],
    result: Slot,
}

fn reconstruct(asset: &Asset) -> Option<Pixels> {
    let (w, h) = (asset.width as usize, asset.height as usize);
    // WIC returns tightly packed GUID_WICPixelFormat32bppPBGRA.
    let src = images::decode_cursor(&asset.png.png, w, h)?;
    let pixels = mio_gpu::sr::upscale_cursor(&src, w, h)?;
    (pixels.len() == w * h * 16).then(|| Arc::new(pixels))
}

fn enqueue(job: Job) -> bool {
    static WORK: OnceLock<mpsc::SyncSender<Job>> = OnceLock::new();
    let sender = WORK.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(4);
        // If spawning fails rx drops and try_send reports disconnection.
        let _ = std::thread::Builder::new()
            .name("cursor-sr".into())
            .spawn(move || {
                while let Ok((asset, slot)) = rx.recv() {
                    slot.get_or_init(|| reconstruct(&asset));
                    mio_gpu::sr::changed();
                }
            });
        tx
    });
    sender.try_send(job).is_ok()
}

fn reserve(cache: &mut VecDeque<Entry>, entry: Entry) {
    let bytes = |e: &Entry| e.size[0] * e.size[1] * 16;
    let mut total = bytes(&entry) + cache.iter().map(bytes).sum::<usize>();
    while cache.len() >= ENTRY_LIMIT || total > BYTE_LIMIT {
        let Some(old) = cache.pop_front() else { return };
        total -= bytes(&old);
    }
    cache.push_back(entry);
}

impl Mode {
    pub fn request(self, icon: &Icon) -> Option<Pixels> {
        if self == Self::Off || icon.origin == Origin::Library {
            return None;
        }
        let asset = icon.asset.as_ref()?;
        let size = [asset.width as usize, asset.height as usize];
        if !size.iter().all(|v| (1..=256).contains(v)) || !mio_gpu::sr::ready() {
            return None;
        }

        static CACHE: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
        let mut cache = if self == Self::Export {
            CACHE.lock().ok()?
        } else {
            CACHE.try_lock().ok()?
        };
        let slot = if let Some(entry) = cache
            .iter()
            .find(|e| e.hash == asset.png.fingerprint && e.size == size)
        {
            entry.result.clone()
        } else {
            if self == Self::Scrub {
                return None;
            }
            let slot = Slot::default();
            if self == Self::Preview && !enqueue((asset.clone(), slot.clone())) {
                return None;
            }
            reserve(
                &mut cache,
                Entry {
                    hash: asset.png.fingerprint.clone(),
                    size,
                    result: slot.clone(),
                },
            );
            slot
        };
        drop(cache);
        // Export may claim queued work itself. Preview never waits for the
        // worker, for another export or for a free queue slot.
        if self == Self::Export {
            slot.get_or_init(|| reconstruct(asset)).clone()
        } else {
            slot.get()?.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the pinned MIO_SR_FIXTURE model on disk"]
    fn cursor_sr_async_capture_export_reuse_and_geometry() {
        let weight_file = std::env::var_os("MIO_SR_FIXTURE").unwrap();
        mio_gpu::sr::install_verified(&std::fs::read(weight_file).unwrap()).unwrap();
        let ff = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(ff.parent().unwrap()).unwrap();
        // Synthetic non-square transparent PNG with a red diagonal,
        // a half-alpha diagonal and a white bar.
        let png = concat!(
            "iVBORw0KGgoAAAANSUhEUgAAABgAAAAQCAYAAAAMJL+VAAAAAXNSR0IArs4c6QAAAARn",
            "QU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAAAzSURBVDhPY2AYBaSCDx4K",
            "/9HFkMF/IgG6PjhocFBoIGQJxWDUEpLAqCUkgeFlCbrY8AUA1LVM/8oei68AAAAASUVORK5CYII="
        );
        let capture = |hot_x| {
            let data = serde_json::json!({
                "Width":24, "Height":16, "HotX":hot_x, "HotY":3, "Png":png
            });
            Icon {
                origin: Origin::Captured,
                shape: "custom",
                style: "png",
                source_edge: 0,
                asset: Some(Arc::new(serde_json::from_value(data).unwrap())),
            }
        };
        let icon = capture(4);
        let asset = icon.asset.as_ref().unwrap();
        let input = images::decode_cursor(&asset.png.png, 24, 16).unwrap();
        let at = 4 * (3 * 24 + 4);
        assert_eq!(input[at..at + 4], [32, 72, 240, 255]);
        assert_eq!(input[at + 96..at + 100], [16, 32, 64, 128]);
        assert!(Mode::Off.request(&icon).is_none());
        assert!(Mode::Scrub.request(&icon).is_none());
        let mut preview = Mode::Preview.request(&icon);
        for _ in 0..500 {
            if preview.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            preview = Mode::Scrub.request(&icon);
        }
        let result = preview.expect("background SR should populate the scrub cache");
        assert_eq!(result.len(), 48 * 32 * 4);
        assert!(
            result
                .chunks_exact(4)
                .all(|p| p[..3].iter().all(|v| *v <= p[3]))
        );
        assert!(Arc::ptr_eq(
            &result,
            &Mode::Export.request(&capture(13)).unwrap()
        ));
        let replacement = Icon {
            origin: Origin::Library,
            ..icon.clone()
        };
        assert!(Mode::Export.request(&replacement).is_none());
        for shadow in [false, true] {
            let old = super::super::raster::make(asset, 0.5, 0, shadow)
                .unwrap()
                .unwrap();
            let new = super::super::raster::render(asset, 0.5, 0, shadow, &result, 2).unwrap();
            assert_eq!((old.width, old.height), (new.width, new.height));
            assert_eq!(old.rect, new.rect);
            assert!(old.bytes != new.bytes);
        }
    }

    #[test]
    fn cursor_sr_cache_has_both_byte_and_entry_limits() {
        for (edge, count) in [(256, 8), (48, 64)] {
            let mut cache = VecDeque::new();
            for n in 0..100 {
                reserve(
                    &mut cache,
                    Entry {
                        hash: n.to_string(),
                        size: [edge; 2],
                        result: Slot::default(),
                    },
                );
            }
            assert_eq!(cache.len(), count);
            assert_eq!(cache.back().unwrap().hash, "99");
        }
    }
}
