mod atlas;
mod plan;
mod raster;
mod sr;
use super::keys::raster::Raster;
use atlas::Atlas;
pub use atlas::cursor_preview;
use mio_core::{
    camera::{Point, PointerTrack, Pose},
    clock::Clip,
    cursor::{
        EditedPointer, Style, TypingFade,
        icons::{Asset, Icon, IconTrack, Image, Origin},
    },
};
use mio_gpu::{CursorSweep, FrameSize, GpuCanvas, Rect};
use mio_pointer::PointerTrack as Full;
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Render a captured PNG at the compositor's regular Mitchell density.
/// The returned bytes use the same premultiplied BGRA convention as the
/// built-in inspector artwork.
pub fn cursor_captured(
    png: &[u8],
    width: u32,
    height: u32,
    sharpness: f32,
    shadow: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    cursor_replacement(png, width, height, sharpness, shadow, 0)
}

/// For a replacement, supply the recorded pointer's original long edge.
/// Zero uses the long edge of the input itself.
pub fn cursor_replacement(
    png: &[u8],
    width: u32,
    height: u32,
    sharpness: f32,
    shadow: bool,
    source_edge: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    if !(1..=512).contains(&width)
        || !(1..=512).contains(&height)
        || source_edge > 512
        || !sharpness.is_finite()
        || !(57..=2 * 1024 * 1024).contains(&png.len())
        || !png.starts_with(b"\x89PNG\r\n\x1a\n")
    {
        return Err("无效的光标图像".into());
    }
    let asset = Asset {
        width: width as i32,
        height: height as i32,
        hot_x: 0,
        hot_y: 0,
        png: Image {
            png: Arc::from(png),
            fingerprint: format!("{:X}", Sha256::digest(png)),
        },
    };
    let strength = (sharpness * 24.).round_ties_even().clamp(0., 24.) / 24.;
    let art =
        raster::make(&asset, strength, source_edge as i32, shadow)?.ok_or("无效的光标图像")?;
    Ok((art.width as u32, art.height as u32, art.bytes))
}
// Cursor artwork and all click effects share the same crop and camera transform.
fn frame_point(p: Point, frame: Rect, pose: Pose) -> Point {
    let crop = pose.crop;
    [
        frame.left + (p[0] - crop.left) / crop.width() * (frame.right - frame.left),
        frame.top + (p[1] - crop.top) / crop.height() * (frame.bottom - frame.top),
    ]
}

fn screen_point(p: Point, pose: Pose, resolution: FrameSize) -> Point {
    [
        pose.offset[0] * resolution.width() as f32 + p[0] * pose.scale,
        pose.offset[1] * resolution.height() as f32 + p[1] * pose.scale,
    ]
}

/// Stored in output pixels. Camera motion and crop may differ between the
/// first and last frames, and a seek can land on the last frame first.
struct LoopBack {
    target: Point,
    start: f64,
    finish: f64,
}

impl LoopBack {
    fn new(
        scene: &super::Scene,
        motion: &EditedPointer,
        size: FrameSize,
        look: &super::Look,
    ) -> Result<Option<Self>, String> {
        let Some((first, _)) = motion.visible_position(0.) else { return Ok(None) };
        let model = scene.model();
        let frame = mio_core::camera::Rect::frame_from_model(
            model, size.width() as u32, size.height() as u32,
        )?;
        let pose = scene.camera.at(0., frame);
        if !pose.crop.contains(first) {
            return Ok(None);
        }
        let pixels = super::fitted_pixels(model, size, look);
        let target = screen_point(frame_point(first, pixels, pose), pose, size);
        let duration = model.timeline.duration();
        // A movie ends at i/fps, never at duration. Cover even the last
        // 10 Hz GIF frame, and proportionally shorten the move for tiny cuts.
        let finish = duration - (duration * 0.5).min(0.100001);
        let start = finish - (duration * 0.4).min(0.42);
        Ok(Some(Self { target, start, finish }))
    }

    // Quintic easing and its derivative, with zero speed at both ends.
    fn blend(&self, time: f64) -> (f32, f32) {
        let span = self.finish - self.start;
        let u = ((time - self.start) / span).clamp(0., 1.);
        let weight = u * u * u * (10. + u * (6. * u - 15.));
        let rate = 30. * u * u * (1. - u) * (1. - u) / span;
        (weight as f32, rate as f32)
    }
}

struct Projected {
    canvas: Point,
    center: Point,
    original: f32,
    return_velocity: Point,
}

pub(super) struct Cursor {
    style: Style,
    motion: EditedPointer,
    loop_back: Option<LoopBack>,
    typing: TypingFade,
    source: Arc<Full>,
    shapes: IconTrack,
    current: Option<Clip>,
    changes: Vec<(f64, Option<Icon>)>,
    atlas: Atlas,
    feedback: Raster,
}
impl Cursor {
    pub fn new(
        scene: &super::Scene,
        pointer: &PointerTrack,
        source: Arc<Full>,
        size: FrameSize,
        look: &super::Look,
    ) -> Result<Option<Self>, String> {
        let model = scene.model();
        source.validate()?;
        let style = Style::from_model(model)?;
        if source.samples.len() != pointer.samples.len()
            || source.clicks.len() != pointer.clicks.len()
        {
            return Err("光标轨迹与运动投影不匹配".into());
        }
        if !style.visible || source.samples.is_empty() {
            return Ok(None);
        }
        let motion = EditedPointer::from_model(model, pointer)?;
        let loop_back = if style.loop_cursor {
            LoopBack::new(scene, &motion, size, look)?
        } else {
            None
        };
        let typing = if style.hide_while_typing {
            TypingFade::new(&model.timeline, pointer, model.width, model.height)?
        } else {
            TypingFade::default()
        };
        let shapes = IconTrack::from_parts(
            source
                .samples
                .iter()
                .map(|s| (s.time, s.x, s.y, s.shape.as_ref(), s.down, s.asset)),
            pointer.clicks.clone(),
            source
                .assets
                .iter()
                .map(|p| {
                    Arc::new(Asset {
                        width: p.width as i32,
                        height: p.height as i32,
                        hot_x: p.hot_x as i32,
                        hot_y: p.hot_y as i32,
                        png: Image {
                            png: Arc::from(p.png.as_slice()),
                            fingerprint: format!("{:X}", Sha256::digest(&p.png)),
                        },
                    })
                })
                .collect(),
        )?;
        Ok(Some(Self {
            style,
            motion,
            loop_back,
            typing,
            source,
            shapes,
            current: None,
            changes: vec![],
            atlas: Atlas::new(model.metadata["CursorSR"] == true),
            feedback: Raster::default(),
        }))
    }
    pub fn set_sr_mode(&mut self, export: bool, interactive: bool) {
        self.atlas.set_sr_mode(export, interactive);
    }
    fn icon(&mut self, t: f64, clip: Clip) -> Option<Icon> {
        if !self.style.filter_changes {
            return self.shapes.compile(&self.style, clip).at(t);
        }
        if self.current != Some(clip) {
            self.changes = self
                .shapes
                .compile(&self.style, clip)
                .into_owned()
                .unwrap_or_default();
            self.current = Some(clip);
        }
        let index = self.changes.partition_point(|p| p.0 <= t).saturating_sub(1);
        self.changes.get(index).and_then(|p| p.1.clone())
    }

    /// Use the same projected hotspot for the pointer and each click edge.
    fn project(&self, time: f64, pose: Pose, frame: Rect, size: FrameSize) -> Option<Projected> {
        let p = self.motion.position(time);
        let canvas = frame_point(p, frame, pose);
        let center = screen_point(canvas, pose, size);
        let Some(plan) = self.loop_back.as_ref().filter(|plan| time > plan.start) else {
            return pose.crop.contains(p).then_some(Projected {
                canvas, center, original: 1., return_velocity: [0.; 2],
            });
        };
        let (weight, rate) = plan.blend(time);
        let original = 1. - weight;
        let return_velocity = std::array::from_fn(|i| (plan.target[i] - center[i]) * rate / pose.scale);
        let center = std::array::from_fn(|i| original * center[i] + weight * plan.target[i]);
        if !pose.crop.contains(p) {
            let min = screen_point([frame.left, frame.top], pose, size);
            let max = screen_point([frame.right, frame.bottom], pose, size);
            if (0..2).any(|i| center[i] < min[i] || center[i] >= max[i]) {
                return None;
            }
        }
        Some(Projected { canvas, center, original, return_velocity })
    }

    /// Refract the background before the pointer, camera and text overlays.
    pub fn optical_clicks(
        &self, gpu: &mut GpuCanvas, time: f64, pose: Pose, frame: Rect, resolution: FrameSize,
        lenses: &[mio_gpu::Optic],
    ) -> Result<(), String> {
        let strength = self.style.optical_strength;
        if self.style.effect != "optical" || strength == 0. {
            return Ok(());
        }
        let (clip, t) = self.motion.continuity().locate(time);
        let w = frame.right - frame.left;
        let h = frame.bottom - frame.top;
        // Cap overlapping waves, including coincident events in imported tracks.
        for trigger in self.motion.path().optical_triggers(t, clip).take(4) {
            let age = (t - trigger) / clip.speed;
            if age >= f64::from(GpuCanvas::OPTICAL_CLICK_LIFE) {
                break;
            }
            if !self.motion.path().visible(trigger) {
                continue;
            }
            let Some(hit) = self.project(time - age, pose, frame, resolution) else { continue };
            let center = hit.center;
            gpu.optical_click(center, w.min(h) / 1080., age as f32, strength, self.style.optical_range, lenses)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn draw(
        &mut self,
        gpu: &mut GpuCanvas,
        time: f64,
        pose: Pose,
        frame: Rect,
        resolution: FrameSize,
        sweep: Option<CursorSweep>,
        suppress_blur: bool,
    ) -> Result<(), String> {
        let (clip, t) = self.motion.continuity().locate(time);
        let w = frame.right - frame.left;
        let h = frame.bottom - frame.top;
        let unit = w / 1920.;
        let mut size = unit * self.style.size.clamp(0.5, 10.);
        let crop = pose.crop;
        if matches!(self.style.effect.as_str(), "ripple" | "halo") {
            let end = self.source.clicks.partition_point(|c| c.time <= t);
            for hit in self.source.clicks[..end].iter().rev() {
                let age = (t - hit.time) / clip.speed;
                if age >= 0.6 || hit.time < clip.input {
                    break;
                }
                let Some(hit) = self.project(time - age, pose, frame, resolution) else { continue };
                let f = (age / 0.6) as f32;
                let fade = (1. - f).powf(3.);
                let halo = self.style.effect == "halo";
                let alpha = ((if halo { 105. } else { 153. }) * fade) as u8;
                let radius =
                    (28. * size * if halo { 0.45 + f } else { 1.95 * (1. - fade) }).max(0.5);
                let width = if halo {
                    0.
                } else {
                    (2. * fade).max(1.) * pose.scale
                };
                if alpha == 0 {
                    continue;
                }
                // Keep the same sub-pixel stroke coverage as the inspector,
                // including strokes wider than the initial radius. Only the
                // small mask is uploaded; the backing frame stays resident.
                let center = hit.center;
                let radius = radius * pose.scale;
                let reach = radius + width * 0.5;
                let area =
                    Rect::from_xywh(center[0] - reach, center[1] - reach, 2. * reach, 2. * reach);
                self.feedback.rounded(gpu, area, resolution, 1., |c| {
                    c.paint([235, 99, 37, alpha], width, 0.)?;
                    c.circle(center, radius);
                    Ok(())
                })?;
            }
        }
        let opacity = self.typing.opacity(time);
        if opacity == 0. {
            return Ok(());
        }
        let Some(icon) = self.icon(t, clip) else {
            return Ok(());
        };
        let Some(point) = self.project(time, pose, frame, resolution) else {
            return Ok(());
        };
        if icon.asset.is_some() && icon.origin != Origin::Library {
            size *= 1.4;
        }
        let (sprite, rect) = self
            .atlas
            .get(gpu, &icon, self.style.sharpness, self.style.shadow)?;
        let roll = self
            .motion
            .tilt(time, [w, h], [crop.width(), crop.height()]) * point.original;
        // The paused override is per frame. Do not mutate the saved style,
        // which is also used on resume and for the movie's normal exposure.
        let shutter = if suppress_blur {
            0.
        } else {
            0.080 * self.style.blur.clamp(0., 2.)
        };
        let scale = |time| size * self.motion.scale_at_source(time, clip);
        let middle = scale(t);
        let mut pair = [middle, middle];
        let mut a = [0.; 2];
        let mut b = [0.; 2];
        if shutter > 0. {
            if self.style.press > 0. && middle != size {
                let r = 0.032_f64.min(shutter as f64 * 0.5) * clip.speed;
                let left = middle - scale((t - r).max(clip.input));
                let right = scale((t + r).min(clip.out.next_down())) - middle;
                if left * right > 0. {
                    let span = left.abs().min(right.abs()).copysign(left);
                    pair = [middle - span, middle + span];
                }
            }
            let half = 0.012_f64.max(shutter as f64) * 0.5;
            a = self.motion.velocity(time, half, true);
            b = self.motion.velocity(time + half, half, true);
            if a != b && (a == [0.; 2] || b == [0.; 2]) {
                a = self.motion.velocity(time, half * 2., false);
                b = a;
            }
            for (j, d) in [w / crop.width(), h / crop.height()]
                .into_iter()
                .enumerate()
            {
                a[j] = d * a[j] * shutter * 0.5;
                b[j] = d * b[j] * shutter * 0.5;
            }
        }
        if let Some(s) = sweep {
            let v = s.at(point.canvas);
            for j in 0..2 {
                a[j] += v[j] * 0.5;
                b[j] += v[j] * 0.5;
            }
        }
        if point.original < 1. {
            // Derivative of the screen-space blend, in pre-zoom shutter units.
            // At rest neither the old path nor camera exposure can leave a trail.
            for j in 0..2 {
                let travel = point.return_velocity[j] * shutter * 0.5;
                a[j] = a[j] * point.original + travel;
                b[j] = b[j] * point.original + travel;
            }
        }
        let plan = plan::Plan {
            rect,
            center: point.center,
            roll,
            zoom: pose.scale,
            size: pair,
        };
        let (mut first, second) = plan.stamps(a, b);
        // Fade the whole sprite, including shadow and both exposure weights.
        first.output.opacity *= opacity;
        if let Some(mut second) = second {
            second.output.opacity *= opacity;
            gpu.stamp(sprite, &[first, second])
        } else {
            gpu.stamp(sprite, &[first])
        }
        .map_err(|e| e.to_string())
    }
}
