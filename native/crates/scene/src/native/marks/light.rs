//! Match the bounded per-renderer annotation lighting cache. Only a
//! single outline keeps its editable alpha planes.
use super::*;
use mio_skia::{Alpha, Image, Mask};
pub(super) fn spread(size: f32) -> f32 {
    (size * 0.65).clamp(6., 18.)
}
const CAPACITY: usize = 24 * 1024 * 1024;
struct Masks {
    shape: Outline,
    alpha: Mask,
    density: f32,
    far: f32,
    near: f32,
    planes: [Option<(f32, Arc<Alpha>)>; 3],
}
impl Masks {
    fn new(shape: &Outline, text: &mut Option<Regular>) -> Result<Self, String> {
        let pad = match shape.kind.as_str() {
            "text" => 4. + shape.size * 0.15,
            "arrow" => 3.2 * shape.size + 3.,
            _ => shape.size + 3.,
        };
        let width = shape.width + 2. * pad;
        let height = shape.height + 2. * pad;
        let density = (if shape.label.is_some() {
            0.625_f32
        } else {
            0.75
        })
        .min(768. / width)
        .min(432. / height);
        let sw = (width * density).ceil() as usize;
        let sh = (height * density).ceil() as usize;
        let alpha = Mask::draw(sw, sh, |c| {
            c.scale(density, density);
            let rect = Rect::from_xywh(
                (sw as f32 / density - shape.width) * 0.5,
                (sh as f32 / density - shape.height) * 0.5,
                shape.width,
                shape.height,
            );
            shape.draw(c, rect, [255; 4], text)
        })?;
        let far = spread(shape.size);
        Ok(Self {
            shape: shape.clone(),
            alpha,
            density,
            far,
            near: if shape.label.is_some() {
                6.
            } else {
                far * 0.35
            },
            planes: Default::default(),
        })
    }
    fn plane(&mut self, sigma: f32) -> Result<Arc<Alpha>, String> {
        let i = if sigma == self.far {
            0
        } else if sigma == self.near {
            1
        } else {
            2
        };
        if let Some((s, p)) = &self.planes[i]
            && *s == sigma
        {
            return Ok(p.clone());
        }
        let p = Arc::new(self.alpha.soften(sigma * self.density)?);
        self.planes[i] = Some((sigma, p.clone()));
        Ok(p)
    }
    fn tile(&mut self, style: &Key) -> Result<Tile, String> {
        let glow = (style.glow[3] > 0)
            .then(|| self.plane(self.far))
            .transpose()?;
        let shadow = (style.shadow > 0)
            .then(|| self.plane(style.softness))
            .transpose()?;
        let dy = style.distance * self.density;
        let dx = dy / 6.;
        let w = glow
            .as_ref()
            .map_or(0, |p| p.width())
            .max(shadow.as_ref().map_or(0, |p| p.width()) + 2 * dx.ceil() as usize)
            + 2;
        let h = glow
            .as_ref()
            .map_or(0, |p| p.height())
            .max(shadow.as_ref().map_or(0, |p| p.height()) + 2 * dy.ceil() as usize)
            + 2;
        let mut pixels = vec![0; w * h * 4];
        {
            let mut c = Canvas::new(&mut pixels, w, h)?;
            let mut stamp = |p: &Alpha, color, x: f32, y: f32| {
                c.tint(
                    p,
                    color,
                    (w as f32 - p.width() as f32) * 0.5 + x,
                    (h as f32 - p.height() as f32) * 0.5 + y,
                )
            };
            if let Some(alpha) = shadow {
                stamp(&alpha, [0, 0, 0, style.shadow], dx, dy)?;
            }
            if let Some(alpha) = glow {
                stamp(&alpha, style.glow, 0., 0.)?;
                stamp(self.plane(self.near)?.as_ref(), style.glow, 0., 0.)?;
            }
        }
        Ok(Tile {
            pixels,
            raster: [w, h],
            gpu: None,
            width: w as f32 / self.density,
            height: h as f32 / self.density,
            bytes: w * h * 4,
        })
    }
}
#[derive(PartialEq)]
struct Key {
    outline: Outline,
    glow: [u8; 4],
    shadow: u8,
    softness: f32,
    distance: f32,
}
struct Tile {
    pixels: Vec<u8>,
    raster: [usize; 2],
    gpu: Option<mio_gpu::Sprite>,
    width: f32,
    height: f32,
    bytes: usize,
}
impl Tile {
    fn area(&self, r: Rect) -> Rect {
        let dest = Rect::from_xywh(
            x(r) - self.width * 0.5,
            y(r) - self.height * 0.5,
            self.width,
            self.height,
        );
        dest
    }
    fn draw(&self, c: &mut Canvas<'_>, r: Rect) -> Result<(), String> {
        let image = Image::copy(&self.pixels, self.raster[0], self.raster[1], false)?;
        c.image(&image, None, corners(self.area(r)), 1., 0., false)
    }
    fn stamp(
        &mut self,
        gpu: &mut GpuCanvas,
        rect: Rect,
        ink: Option<&mut mio_gpu::Sprite>,
        scale: f32,
        offset: [f32; 2],
    ) -> Result<(), String> {
        let [w, h] = self.raster;
        if self.gpu.is_none() {
            self.gpu = Some(
                gpu.sprite(mio_gpu::Bgra {
                    width: w,
                    height: h,
                    pitch: w * 4,
                    pixels: &self.pixels,
                })
                .map_err(|e| e.to_string())?,
            );
        }
        let output = mio_gpu::Placement {
            rect: self.area(rect),
            center: offset,
            axes: [scale, scale],
            scale: [1., 1.],
            angle: 0.,
            opacity: 1.,
            taps: 1,
        };
        if let Some(ink) = ink {
            return gpu
                .backlight(ink, self.gpu.as_ref().unwrap(), output)
                .map_err(|e| e.to_string());
        }
        gpu.stamp(
            self.gpu.as_ref().unwrap(),
            &[mio_gpu::Stamp {
                output,
                strip: None,
            }],
        )
        .map_err(|e| e.to_string())
    }
}
struct Entry {
    key: Key,
    tile: Tile,
    used: u64,
}
#[derive(Default)]
pub(super) struct Lighting {
    pub frame: u64,
    bytes: usize,
    entries: Vec<Entry>,
    editing: Option<Masks>,
}
impl Lighting {
    fn reserve(&mut self, bytes: usize) -> bool {
        while self.bytes + bytes > CAPACITY || self.entries.len() >= 128 {
            let Some((i, old)) = self.entries.iter().enumerate().min_by_key(|(_, p)| p.used) else {
                return false;
            };
            if old.used >= self.frame.saturating_sub(1) {
                return false;
            }
            self.bytes -= self.entries.remove(i).tile.bytes;
        }
        true
    }
    pub fn paint(
        &mut self,
        c: &mut Canvas<'_>,
        mark: &Mark,
        text: &mut Option<Regular>,
    ) -> Result<(), String> {
        self.with_tile(mark, text, |tile| tile.draw(c, mark.box_rect))
    }
    pub fn stamp(
        &mut self,
        gpu: &mut GpuCanvas,
        mark: &Mark,
        text: &mut Option<Regular>,
        scale: f32,
        offset: [f32; 2],
    ) -> Result<(), String> {
        self.with_tile(mark, text, |tile| {
            tile.stamp(gpu, mark.box_rect, None, scale, offset)
        })
    }
    pub fn backlight(
        &mut self,
        gpu: &mut GpuCanvas,
        ink: &mut mio_gpu::Sprite,
        mark: &Mark,
        text: &mut Option<Regular>,
        scale: f32,
        offset: [f32; 2],
    ) -> Result<(), String> {
        self.with_tile(mark, text, |tile| {
            tile.stamp(gpu, mark.box_rect, Some(ink), scale, offset)
        })
    }
    fn with_tile(
        &mut self,
        mark: &Mark,
        text: &mut Option<Regular>,
        apply: impl FnOnce(&mut Tile) -> Result<(), String>,
    ) -> Result<(), String> {
        let shadow = (235. * mark.shadow.clamp(0., 1.)) as u8;
        let alpha = (255. * mark.glow.clamp(0., 1.)) as u8;
        if alpha == 0 && shadow == 0 {
            return Ok(());
        }
        let mut glow = if alpha == 0 { [0; 4] } else { mark.color };
        glow[3] = alpha;
        let key = Key {
            outline: mark.shape.clone(),
            glow,
            shadow,
            softness: if shadow > 0 { mark.softness } else { 0. },
            distance: if shadow > 0 { mark.distance } else { 0. },
        };
        if let Some(old) = self.entries.iter_mut().find(|v| v.key == key) {
            old.used = self.frame;
            return apply(&mut old.tile);
        }
        if self.editing.as_ref().is_none_or(|m| m.shape != mark.shape) {
            self.editing = Some(Masks::new(&mark.shape, text)?);
        }
        let mut tile = self.editing.as_mut().unwrap().tile(&key)?;
        apply(&mut tile)?;
        if self.reserve(tile.bytes) {
            self.bytes += tile.bytes;
            self.entries.push(Entry {
                key,
                tile,
                used: self.frame,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(width: f32, height: f32, expected: Option<usize>) {
        let mut light = Lighting {
            frame: 1,
            ..Default::default()
        };
        let mut pixels = vec![0; 320 * 180 * 4];
        let mut text = None;
        let make = |i, position: f32| {
            let c = Cue {
                start: 0.,
                end: 3.,
                detail: Arc::new(serde_json::json!({
                    "Kind":"rect","Color":format!("#{i:06X}"),"X":position,
                    "Width":width,"Height":height,"Size":4.0,"ShadowDistance":19.0
                })),
            };
            Mark::prepare(&c, 1., 1920., 1080., &mut None)
                .unwrap()
                .unwrap()
        };
        let mut draw = |light: &mut Lighting, i, position| {
            pixels.fill(0);
            let mut canvas = Canvas::new(&mut pixels, 320, 180).unwrap();
            canvas.scale(1. / 6., 1. / 6.);
            light
                .paint(&mut canvas, &make(i, position), &mut text)
                .unwrap();
            drop(canvas);
            pixels.clone()
        };
        let first = draw(&mut light, 0, 0.5);
        assert!(first.iter().any(|&n| n > 0));
        let shifted = draw(&mut light, 0, 0.6);
        assert!(first != shifted);
        assert_eq!(light.entries.len(), 1);
        let mut i = 1;
        loop {
            let old = light.entries.len();
            draw(&mut light, i, 0.5);
            assert!(light.bytes <= CAPACITY && light.entries.len() <= 128);
            if light.entries.len() == old {
                break;
            }
            i += 1;
            assert!(i <= 128);
        }
        if let Some(count) = expected {
            assert_eq!(light.entries.len(), count);
        } else {
            assert!(light.bytes > CAPACITY * 8 / 10);
        }
        let bytes = light.bytes;
        let cnt = light.entries.len();
        light.frame = 2;
        draw(&mut light, i + 1, 0.5);
        assert_eq!(light.bytes, bytes);
        assert_eq!(light.entries[0].used, 1);
        light.frame = 3;
        draw(&mut light, i + 2, 0.5);
        assert!(light.entries.last().unwrap().used == 3);
        assert_eq!(light.entries.len(), cnt);
        let rebuilt = draw(&mut light, 0, 0.5);
        assert!(first == rebuilt);
        println!("{cnt} retained light tiles {bytes} bytes, re-rendered identically");
    }
    #[test]
    fn bounded_colorized_lighting_and_exact_eviction() {
        let dir = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(dir.parent().unwrap()).unwrap();
        run(0.04, 0.05, Some(128));
        run(0.85, 0.8, None);
    }
}
