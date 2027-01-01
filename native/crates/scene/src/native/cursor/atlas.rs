use super::{raster, sr::Mode};
use flate2::read::DeflateDecoder;
use mio_core::cursor::icons::Icon;
use mio_gpu::{Bgra, GpuCanvas, Rect, Sprite};
use serde::Deserialize;
use std::{collections::VecDeque, io::Read, sync::OnceLock};

const INDEX: &str = include_str!("../../../assets/cursor-atlas.json");
const DATA: &[u8] = include_bytes!("../../../assets/cursor-atlas.deflate");
#[derive(Deserialize)]
struct Entry {
    style: String,
    shape: String,
    shadow: bool,
    offset: usize,
    length: usize,
    w: usize,
    h: usize,
    rect: [f32; 4],
    sha256: String,
}
#[derive(Deserialize)]
struct Index {
    sprites: Vec<Entry>,
}
pub(super) struct Artwork {
    pub width: usize,
    pub height: usize,
    pub rect: Rect,
    pub bytes: Vec<u8>,
}
impl Entry {
    fn decode(&self) -> Result<Artwork, String> {
        use sha2::{Digest, Sha256};
        let data = DATA
            .get(self.offset..self.offset + self.length)
            .ok_or("光标图集索引无效")?;
        let count = self.w * self.h * 4;
        let mut bytes = Vec::with_capacity(count);
        DeflateDecoder::new(data)
            .take((count + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() != count || format!("{:X}", Sha256::digest(&bytes)) != self.sha256 {
            return Err("光标资源校验失败".into());
        }
        let [left, top, right, bottom] = self.rect;
        Ok(Artwork {
            width: self.w,
            height: self.h,
            rect: Rect {
                left,
                top,
                right,
                bottom,
            },
            bytes,
        })
    }
}
fn builtin(style: &str, shape: &str, shadow: bool) -> Result<Artwork, String> {
    static CACHE: OnceLock<Index> = OnceLock::new();
    CACHE
        .get_or_init(|| serde_json::from_str(INDEX).expect("built-in cursor atlas index"))
        .sprites
        .iter()
        .find(|e| e.style == style && e.shape == shape && e.shadow == shadow)
        .ok_or("未找到内置光标")?
        .decode()
}

/// The same verified atlas as the compositor. The tightly packed bytes are
/// premultiplied BGRA and the returned dimensions include transparent padding.
pub fn cursor_preview(
    style: &str,
    shape: &str,
    shadow: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    let data = builtin(style, shape, shadow)?;
    Ok((data.width as u32, data.height as u32, data.bytes))
}
struct Item {
    key: Icon,
    shadow: bool,
    detail: u8,
    resolved: bool,
    sprite: Sprite,
    rect: Rect,
}
#[derive(Default)]
pub(super) struct Atlas {
    queue: VecDeque<Item>,
    mode: Mode,
}
fn upload(gpu: &GpuCanvas, art: Artwork) -> Result<(Sprite, Rect), String> {
    let sprite = gpu
        .sprite(Bgra {
            width: art.width,
            height: art.height,
            pixels: &art.bytes,
            pitch: art.width * 4,
        })
        .map_err(|e| e.to_string())?;
    Ok((sprite, art.rect))
}
impl Atlas {
    pub fn new(enabled: bool) -> Self {
        Self {
            mode: if enabled { Mode::Preview } else { Mode::Off },
            queue: VecDeque::new(),
        }
    }
    pub fn set_sr_mode(&mut self, export: bool, interactive: bool) {
        if self.mode != Mode::Off {
            self.mode = if export {
                Mode::Export
            } else if interactive {
                Mode::Scrub
            } else {
                Mode::Preview
            };
        }
    }
    pub fn get<'a>(
        &'a mut self,
        gpu: &GpuCanvas,
        icon: &Icon,
        sharpness: f32,
        shadow: bool,
    ) -> Result<(&'a Sprite, Rect), String> {
        let detail = if icon.asset.is_none() {
            0
        } else {
            (sharpness * 24.).round_ties_even().clamp(0., 24.) as u8
        };
        let hit = self
            .queue
            .iter()
            .position(|item| item.key == *icon && item.shadow == shadow && item.detail == detail);
        let strength = detail as f32 / 24.;
        let enhanced = || {
            let asset = icon.asset.as_ref()?;
            let data = self.mode.request(icon)?;
            let result = raster::render(asset, strength, icon.source_edge, shadow, &data, 2)
                .and_then(|art| upload(gpu, art));
            Some(result)
        };
        if let Some(i) = hit {
            let item = &mut self.queue[i];
            if !item.resolved
                && self.mode != Mode::Scrub
                && let Some(result) = enhanced()
            {
                // Keep the original if this device has no room for the SR sprite.
                if let Ok((sprite, rect)) = result {
                    item.sprite = sprite;
                    item.rect = rect;
                }
                item.resolved = true;
            }
            return Ok((&item.sprite, item.rect));
        }
        if self.queue.len() >= 36 {
            self.queue.pop_front();
        }
        let restored = enhanced();
        let resolved = self.mode == Mode::Off || icon.asset.is_none() || restored.is_some();
        let (sprite, rect) = match restored {
            Some(Ok(pair)) => pair,
            _ => upload(gpu, Self::original(icon, strength, shadow)?)?,
        };
        self.queue.push_back(Item {
            key: icon.clone(),
            shadow,
            detail,
            resolved,
            sprite,
            rect,
        });
        Ok((&self.queue.back().unwrap().sprite, rect))
    }
    fn original(icon: &Icon, strength: f32, shadow: bool) -> Result<Artwork, String> {
        let custom = icon
            .asset
            .as_ref()
            .map(|asset| raster::make(asset, strength, icon.source_edge, shadow))
            .transpose()?
            .flatten();
        if let Some(custom) = custom {
            Ok(custom)
        } else {
            let style = match icon.style {
                "png" | "system" => "tahoe",
                other => other,
            };
            let shape = if icon.shape == "custom" {
                "arrow"
            } else {
                icon.shape
            };
            builtin(style, shape, shadow)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    #[test]
    fn compiled_atlas_matches_original_geometry_and_all_sprite_hashes() {
        let meta: serde_json::Value = serde_json::from_str(INDEX).unwrap();
        assert_eq!(meta["sha256"], format!("{:X}", Sha256::digest(DATA)));
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/original/src/MioStudio/Rendering");
        for source in meta["sources"].as_array().unwrap() {
            let bytes = std::fs::read(root.join(source["name"].as_str().unwrap())).unwrap();
            assert_eq!(source["sha256"], format!("{:X}", Sha256::digest(bytes)));
        }
        let index: Index = serde_json::from_str(INDEX).unwrap();
        let mut keys = std::collections::HashSet::new();
        for e in &index.sprites {
            assert!(keys.insert((&e.style, &e.shape, e.shadow)));
            let art = e.decode().unwrap();
            let (w, h, raw) = cursor_preview(&e.style, &e.shape, e.shadow).unwrap();
            assert!((w as usize, h as usize) == (art.width, art.height) && raw == art.bytes);
            assert!(((art.rect.right - art.rect.left) * 8. - art.width as f32).abs() < 0.0001);
            assert!(((art.rect.bottom - art.rect.top) * 8. - art.height as f32).abs() < 0.0001);
        }
        assert_eq!(keys.len(), 120);
    }

    #[test]
    fn exact_mitchell_sharpness_shadow_and_fifo() {
        use mio_core::cursor::icons::{Asset, Origin};
        use mio_gpu::{Border, CameraPose, CanvasStyle, Fill, FrameSize, Placement, Stamp};
        use std::{fs, path::PathBuf, sync::Arc};
        let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(base.parent().unwrap()).unwrap();
        let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("cursor-detail.json")).unwrap()).unwrap();
        let asset: Arc<Asset> = Arc::new(serde_json::from_value(raw["asset"].clone()).unwrap());
        let repl: Arc<Asset> = Arc::new(serde_json::from_value(raw["repl"].clone()).unwrap());
        let mut bad: Asset = serde_json::from_value(raw["asset"].clone()).unwrap();
        for dimension in [-1, 0, 40, 512, 513, i32::MAX] {
            bad.width = dimension;
            assert!(raster::make(&bad, 1., 0, false).unwrap().is_none());
        }
        let mut gpu = GpuCanvas::new(FrameSize::new(160, 160).unwrap()).unwrap();
        let mut atlas = Atlas::default();
        let mut cache = VecDeque::new();
        let base = vec![255u8; 160 * 160 * 4];
        gpu.set_backdrop(
            CanvasStyle {
                frame: Rect::from_xywh(0., 0., 160., 160.),
                crop: Rect::from_xywh(0., 0., 1., 1.),
                fill: Fill::Solid,
                base: [0; 4],
                accent: [0; 4],
                radius: 0.,
                strength: 0.,
                physical: false,
                angle: 0.,
                softness: 1.,
                length: 0.,
                border: Border {
                    color: [0; 4],
                    width: 0.,
                },
            },
            None,
        )
        .unwrap();
        let render = |gpu: &mut GpuCanvas, atlas: &mut Atlas, icon: &Icon| {
            let mut pixels = base.clone();
            gpu.compose(
                Bgra {
                    width: 160,
                    height: 160,
                    pitch: 640,
                    pixels: &base,
                },
                CameraPose {
                    scale: 1.,
                    offset: [0., 0.],
                },
                &[],
            )
            .unwrap();
            let (sprite, rect) = atlas.get(gpu, icon, 0., false).unwrap();
            gpu.stamp(
                sprite,
                &[Stamp {
                    output: Placement {
                        rect,
                        center: [65., 80.],
                        angle: 0.,
                        axes: [1.; 2],
                        scale: [2.; 2],
                        taps: 1,
                        opacity: 1.,
                    },
                    strip: None,
                }],
            )
            .unwrap();
            gpu.read_bgra(&mut pixels, 640).unwrap();
            assert!(pixels != base);
            pixels
        };
        let mut start = None;
        let mut count = 0;
        for row in raw["grades"].as_array().unwrap() {
            let step = row["step"].as_u64().unwrap() as u8;
            let shadow = row["shadow"] == true;
            let edge = row["edge"].as_i64().unwrap() as i32;
            let icon = Icon {
                origin: if edge > 0 {
                    Origin::Library
                } else {
                    Origin::Captured
                },
                style: "png",
                shape: "custom",
                asset: Some(if edge > 0 {
                    repl.clone()
                } else {
                    asset.clone()
                }),
                source_edge: edge,
            };
            let v = step as f32 / 24.;
            let art = raster::make(icon.asset.as_ref().unwrap(), v, edge, shadow)
                .unwrap()
                .unwrap();
            let r = art.rect;
            assert_eq!(row["Width"], art.width);
            assert_eq!(row["Height"], art.height);
            assert_eq!(
                serde_json::from_value::<[f32; 4]>(row["rect"].clone()).unwrap(),
                [r.left, r.top, r.right, r.bottom]
            );
            assert_eq!(
                row["hash"],
                format!("{:X}", Sha256::digest(&art.bytes)),
                "{step} {shadow} {edge}"
            );
            let item = icon.asset.as_ref().unwrap();
            let w = item.width as u32;
            let h = item.height as u32;
            let preview = if edge == 0 {
                super::super::cursor_captured(&item.png.png, w, h, v, shadow)
            } else {
                super::super::cursor_replacement(&item.png.png, w, h, v, shadow, edge as u32)
            }
            .unwrap();
            assert_eq!(
                (preview.0, preview.1),
                (art.width as u32, art.height as u32)
            );
            assert!(preview.2 == art.bytes);
            let (_, cached) = atlas.get(&gpu, &icon, v, shadow).unwrap();
            assert_eq!(cached, r);
            cache.push_back((icon.clone(), step, shadow));
            if cache.len() > 36 {
                cache.pop_front();
            }
            if start.is_none() {
                start = Some((icon.clone(), render(&mut gpu, &mut atlas, &icon)))
            }
            // A cache hit must not reorder the queue.
            let (first, detail, flag) = cache.front().unwrap();
            atlas.get(&gpu, first, *detail as f32 / 24., *flag).unwrap();
            assert_eq!(cache.len(), atlas.queue.len());
            for (expected, actual) in cache.iter().zip(atlas.queue.iter()) {
                assert_eq!(
                    expected,
                    &(actual.key.clone(), actual.detail, actual.shadow)
                );
            }
            count += 1;
        }
        let (icon, pixels) = start.unwrap();
        assert!(!atlas.queue.iter().any(|entry| entry.key == icon));
        assert!(render(&mut gpu, &mut atlas, &icon) == pixels);
        assert_eq!(count, 100);
        println!("{count} exact PNG derivatives, FIFO cold rebuild exact");
    }
}
