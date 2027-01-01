//! Camera overlay in output coordinates, independent of the main exposure.
//! Only the local transparent tile is rasterized. Scene pixels stay on the GPU.
mod layout;
mod shadow;
mod worker;
use mio_core::{
    camera::{Camera, PointerTrack, Rect},
    cursor::{EditedPointer, Style},
    model::{Model, webcam::Track},
};
use mio_gpu::{Bgra, ExposurePlan, FrameSize, GpuCanvas, Placement, Stamp, filter_bgra};
use mio_skia::{Canvas, Contour, Image};
use std::sync::Arc;
use worker::Tile;
pub(super) use worker::Worker;
pub(super) fn placement_only(a: &Model, b: &Model) -> bool {
    if Arc::ptr_eq(&a.metadata,&b.metadata)
        || !std::ptr::eq(a.timeline.clips(),b.timeline.clips())
        || !Arc::ptr_eq(&a.music,&b.music)
        || a.visual.iter().zip(&b.visual).any(|(x,y)|!Arc::ptr_eq(x,y))
        || (a.source_duration,a.fps,a.width,a.height)!=(b.source_duration,b.fps,b.width,b.height) {
        return false;
    }
    fn except(a:&serde_json::Value,b:&serde_json::Value,keys:&[&str])->bool{
        let (Some(a),Some(b))=(a.as_object(),b.as_object()) else{return false};
        a.iter().all(|(k,v)| keys.contains(&k.as_str()) || b.get(k)==Some(v))
            && b.keys().all(|k|keys.contains(&k.as_str())||a.contains_key(k))
    }
    except(&a.metadata,&b.metadata,&["Webcam"])
        && except(&a.metadata["Webcam"],&b.metadata["Webcam"],&["Fixed","Size","Margin","AvoidCursor"])
}
const TILE: f32 = 384.;
type Bounds = [f32; 4];
type Result<T> = std::result::Result<T, String>;
fn ease(t: f64) -> f32 {
    let u = t.clamp(0., 1.) as f32;
    u * u * (3. - 2. * u)
}
pub(super) struct Inset {
    track: Track,
    pointer: EditedPointer,
    avoid: bool,
    contour: Contour,
    shadow: Option<(Image, Bounds)>,
    pixels: Option<Arc<Vec<u8>>>,
    image: Option<Image>,
    dims: [u32;2],
    tile: Vec<u8>,
    spare: Vec<u8>,
}
impl Inset {
    #[cfg(test)]
    fn new(m: &Model, p: &PointerTrack) -> Result<Option<Self>> {
        let Some(track) = Track::read(m)?.filter(|t| t.visible) else {
            return Ok(None);
        };
        let pointer = EditedPointer::from_model(m, p)?;
        let avoid = track.avoid_cursor && Style::from_model(m)?.visible && !p.samples.is_empty();
        Self::build(track, pointer, avoid).map(Some)
    }
    fn build(track: Track, pointer: EditedPointer, avoid: bool) -> Result<Self> {
        let contour = Contour::webcam(TILE, track.roundness)?;
        let shadow = shadow::make(&track, &contour)?;
        Ok(Self {
            track,
            pointer,
            avoid,
            contour,
            shadow,
            pixels: None,
            image: None,
            dims: [0;2],
            tile: vec![],
            spare: vec![],
        })
    }
    pub fn source(&mut self, pixels: Option<Arc<Vec<u8>>>, dims:[u32;2]) -> Result<()> {
        if dims == self.dims
            && self
                .pixels
                .as_ref()
                .zip(pixels.as_ref())
                .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
        {
            return Ok(());
        }
        self.image = pixels
            .as_ref()
            .map(|p| Image::copy(p, dims[0] as usize, dims[1] as usize, false))
            .transpose()?;
        self.dims = dims;
        self.pixels = pixels;
        Ok(())
    }
    fn opacity(&self, camera: &Camera, frame: Rect, t: f64, w: f32, h: f32) -> f32 {
        if !self.avoid {
            return 1.;
        }
        let first = ((t - 0.16 - 0.30) * 90.).ceil() as u64;
        let last = ((t + 0.18) * 90.).floor() as u64;
        let mut coverage = 0.;
        for i in (first..=last).rev() {
            let at = i as f64 / 90.;
            let age = t - at;
            let weight = if age < 0. {
                ease(1. + age / 0.18)
            } else {
                1. - ease((age - 0.16) / 0.30)
            };
            if weight <= coverage {
                continue;
            }
            let Some((xy, source)) = self.pointer.visible_position(at) else {
                continue;
            };
            let pose = camera.at(at, frame);
            let c = pose.crop;
            if !c.contains(xy) {
                continue;
            }
            let [x, y] = pose.to_screen([
                frame.left + (xy[0] - c.left) * frame.width() / c.width(),
                frame.top + (xy[1] - c.top) * frame.height() / c.height(),
            ]);
            if !(0.0..=1.).contains(&x) || !(0.0..=1.).contains(&y) {
                continue;
            }
            let p = self.track.at(source);
            let [l, u, r, b] = self.track.layout(w, h, p, pose.webcam_progress).bounds(p);
            let (x, y) = (x * w, y * h);
            if x >= l
                && x < r
                && y >= u
                && y < b
                && self
                    .contour
                    .contains((x - l) * TILE / (r - l), (y - u) * TILE / (b - u))
            {
                coverage = weight;
                if coverage >= 1. {
                    return 0.;
                }
            }
        }
        1. - coverage
    }
    fn render(
        &mut self,

        camera: &Camera,
        frame: Rect,

        time: f64,
        size: FrameSize,
        still: bool,
    ) -> Result<Option<Tile>> {
        let image = self.image.as_ref().ok_or("摄像头源未就绪")?;
        let (w, h) = (size.width() as f32, size.height() as f32);
        let opacity = self.opacity(camera, frame, time, w, h);
        if opacity <= 0. {
            return Ok(None);
        }
        let d = 1. - opacity;
        let track = &self.track;
        let (clip, src) = self.pointer.continuity().locate(time);
        let at = |t: f64| {
            let source = (src + (t - time) * clip.speed).clamp(clip.input, clip.out.next_down());
            let pos = track.at(source);
            let [l, u, r, b] = track
                .layout(w, h, pos, camera.at(t, frame).webcam_progress)
                .bounds(pos);
            let swell = (r - l) * 0.04 * d;
            [l - swell, u - swell, r + swell, b + swell]
        };
        let now = at(time);
        let half = if still { 0. } else { track.blur as f64 / 100. };
        let (a, b) = (at(time - half), at(time + half));
        let travel = (0..4).map(|i| (a[i] - b[i]).abs()).fold(0f32, f32::max);
        let moving = travel >= 0.85;
        let unit = w.min(h) / 1080.;
        let extent = |p: Bounds| {
            let Some((_, r)) = &self.shadow else { return p };
            let k = (p[2] - p[0]) / TILE;
            [
                p[0] + r[0] * k,
                p[1] + r[1] * k,
                p[0] + r[2] * k,
                p[1] + r[3] * k,
            ]
        };
        let mut bounds = extent(now);
        if moving || d > 0. {
            for other in [extent(a), extent(b)] {
                for i in 0..4 {
                    bounds[i] = if i < 2 {
                        bounds[i].min(other[i])
                    } else {
                        bounds[i].max(other[i])
                    }
                }
            }
        }
        let left = (bounds[0] - 5.).floor();
        let top = (bounds[1] - 5.).floor();
        let bucket = |v: f32| ((v.ceil() as usize + 64) & !63).max(64);
        let (tw, th) = (
            bucket(bounds[2] - bounds[0] + 10.),
            bucket(bounds[3] - bounds[1] + 10.),
        );
        let grid = FrameSize::new(tw, th).map_err(|e| e.to_string())?;
        let center = [now[0] - left, now[1] - top, now[2] - left, now[3] - top];
        // Static paths are rasterized at the original output coordinates.
        // Skia quantizes the inverse image matrix and coverage on the device grid.
        // Translating that grid by the tile origin changes thin mirrored edges.
        // Only dirty rows are touched and transferred, with their original pitch.
        let absolute = !moving && d == 0. && w * h <= 16_777_216.;
        let (pitch, rows, x, y, iw, ih) = if absolute {
            let (x, y) = (left.max(0.) as usize, top.max(0.) as usize);
            let r = (left + tw as f32).clamp(0., w) as usize;
            let b = (top + th as f32).clamp(0., h) as usize;
            if r <= x || b <= y {
                return Ok(None);
            }
            (w as usize, h as usize, x, y, r - x, b - y)
        } else {
            (tw, th, 0, 0, tw, th)
        };
        let box_ = if absolute { now } else { center };
        let side = box_[2] - box_[0];
        let offset = (y * pitch + x) * 4;
        if self.tile.len() < pitch * rows * 4 {
            self.tile = vec![0; pitch * rows * 4];
        } else {
            for row in self.tile[offset..].chunks_mut(pitch * 4).take(ih) {
                row[..iw * 4].fill(0);
            }
        }
        let mut canvas = Canvas::new(&mut self.tile, pitch, rows)?;
        canvas.translate(box_[0], box_[1]);
        canvas.scale(side / TILE, side / TILE);
        if let Some((shade, box_)) = &self.shadow {
            canvas.image(shade, None, *box_, track.shadow, 0., false)?;
        }
        canvas.clip_path(&self.contour);
        if track.mirror {
            canvas.translate(TILE, 0.);
            canvas.scale(-1., 1.)
        }
        let [sw,sh]=self.dims.map(|v|v as f32);
        let half=sw.min(sh)*0.5;
        let crop=(sw!=sh).then_some([sw*0.5-half,sh*0.5-half,sw*0.5+half,sh*0.5+half]);
        canvas.image(image, crop, [0., 0., TILE, TILE], 1., 0., false)?;
        if let Some(outline) = track
            .outline
            .as_ref()
            .filter(|o| o.enabled && o.opacity > 0.)
        {
            let mut c = super::color(&outline.color, [107, 103, 103, 255]);
            c[3] = (255. * outline.opacity).round_ties_even() as u8;
            canvas.paint(c, 2. * outline.width * unit * TILE / side, 0.)?;
            canvas.path(&self.contour);
        }
        drop(canvas);
        let plan = moving
            .then(|| ExposurePlan::inset(grid, a, b, center, travel))
            .transpose()
            .map_err(|e| e.to_string())?;
        let passes = plan.as_ref().map_or(&[][..], ExposurePlan::passes);
        let mut origin = if absolute {
            [x as f32, y as f32]
        } else {
            [left, top]
        };
        let mut dims = [iw, ih];
        if d == 0. {
            return Ok(Some(Tile {
                data: std::mem::take(&mut self.tile),
                offset,
                pitch: pitch * 4,
                dims,
                origin,
                plan,
                spare: false,
            }));
        } else {
            // The original defocus uses decal outside the transparent tile. Keep
            // the full 3-sigma support in the sprite even when its anchor is offscreen.
            self.spare.resize(tw * th * 4, 0);
            for pass in passes {
                filter_bgra(grid, &self.tile, tw * 4, &mut self.spare, tw * 4, *pass)
                    .map_err(|e| e.to_string())?;
                std::mem::swap(&mut self.tile, &mut self.spare);
            }
            let sigma = side * 0.043 * (6.75 * d * d * opacity);
            let sigma = if sigma < 0.1 { 0. } else { sigma };
            let pad = (3. * sigma).ceil() as usize;
            let (dw, dh) = (tw + 2 * pad, th + 2 * pad);
            FrameSize::new(dw, dh).map_err(|e| e.to_string())?;
            let snapshot = Image::copy(&self.tile, tw, th, false)?;
            self.spare.resize(dw * dh * 4, 0);
            self.spare.fill(0);
            let mut c = Canvas::new(&mut self.spare, dw, dh)?;
            c.image(
                &snapshot,
                None,
                [pad as f32, pad as f32, (tw + pad) as f32, (th + pad) as f32],
                opacity,
                sigma,
                false,
            )?;
            drop(c);
            origin = [left - pad as f32, top - pad as f32];
            dims = [dw, dh];
            Ok(Some(Tile {
                data: std::mem::take(&mut self.spare),
                offset: 0,
                pitch: dw * 4,
                dims,
                origin,
                plan: None,
                spare: true,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::{fs, path::PathBuf};
    fn dir() -> PathBuf {
        PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene")
    }
    #[test]
    fn inset_paths_and_pixels() {
        let files = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(files.parent().unwrap()).unwrap();
        let cases: Vec<Value> =
            serde_json::from_slice(&fs::read(dir().join("inset.json")).unwrap()).unwrap();
        let edge = 220;
        let pixels = Arc::new(fs::read(dir().join("inset.bgra")).unwrap());
        let source = [183u8, 112, 91, 255].repeat(640 * 360);
        let (w, h) = (640, 360);
        let mut worker: Option<crate::NativeRenderer> = None;
        for case in cases {
            let label = case["label"].as_str().unwrap();
            let model = Arc::new(Model::parse(case["model"].clone()).unwrap());
            let p: PointerTrack = serde_json::from_value(case["pointer"].clone()).unwrap();
            let full = Arc::new(serde_json::from_value(case["pointer"].clone()).unwrap());
            let frame = Rect::frame_from_model(&model, w, h).unwrap();
            let camera = Camera::from_model(&model, &p).unwrap();
            let inset = Inset::new(&model, &p).unwrap().unwrap();
            let mut max = [0f32; 5];
            for s in case["samples"].as_array().unwrap() {
                let t = s["t"].as_f64().unwrap();
                let pos = inset.track.at(model.timeline.locate(t).1);
                let progress = camera.at(t, frame).webcam_progress;
                let [l, u, r, b] = inset
                    .track
                    .layout(w as f32, h as f32, pos, progress)
                    .bounds(pos);
                let alpha = inset.opacity(&camera, frame, t, w as f32, h as f32);
                for (j, x) in [l, u, r, b, alpha].iter().enumerate() {
                    let d = (*x - s["values"][j].as_f64().unwrap() as f32).abs();
                    max[j] = max[j].max(d);
                }
            }
            println!("{label} positions {max:?}");
            assert!(max[..4].iter().all(|x| *x < 0.001) && max[4] < 0.000001);
            if let Some(r) = worker.as_mut() {
                r.replace_with_pointer(model, &p, full).unwrap()
            } else {
                worker =
                    Some(crate::NativeRenderer::new_with_pointer(model, &p, full, w, h).unwrap())
            }
            let r = worker.as_mut().unwrap();
            r.set_webcam(Some(pixels.clone()), edge).unwrap();
            let before = r.gpu().transfers();
            let mut total = 0u64;
            let mut peak = 0;
            let mut high = 0u64;
            for row in case["frames"].as_array().unwrap() {
                let name = row["name"].as_str().unwrap();
                let want = fs::read(dir().join(format!("{name}.bgra"))).unwrap();
                let mut out = vec![0; want.len()];
                r.render_bgra(
                    row["t"].as_f64().unwrap(),
                    &source,
                    w,
                    h,
                    w as usize * 4,
                    &mut out,
                    w as usize * 4,
                )
                .unwrap();
                for (i, (&a, &b)) in out.iter().zip(want.iter()).enumerate() {
                    if i % 4 == 3 {
                        continue;
                    }
                    let d = a.abs_diff(b);
                    peak = peak.max(d);
                    total += d as u64;
                    high += u64::from(d > 10);
                }
            }
            let count = case["frames"].as_array().unwrap().len();
            let after = r.gpu().transfers();
            let bytes = after.inset_upload_bytes - before.inset_upload_bytes;
            let full = after.inset_full_bytes - before.inset_full_bytes;
            let pools = after.inset_allocations - before.inset_allocations;
            assert!(bytes <= full);
            println!("{label} inset upload {bytes}/{full}, allocations {pools}");
            let mae = total as f64 / (count * w as usize * h as usize * 3) as f64;
            println!("{label} {count} frames mae {mae:.6} peak {peak} over10 {high}");
            let (limit, edge_limit) = match label {
                "stage" => (0.53, 4),
                "glass" | "glasses" => (0.08, 8),
                _ => (0.005, 3),
            };
            assert!(
                mae < limit && peak <= edge_limit && high == 0,
                "{label} max={peak} mean={mae}"
            );
        }
    }
}
