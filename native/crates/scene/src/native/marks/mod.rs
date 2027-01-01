//! Region effects use the original resident video. Ink, shadow and glow
//! follow the camera together, then the shutter sees the completed scene.
mod defocus;
mod light;
use super::{
    captions::layout::{Block, Regular},
    color,
    keys::raster::{Raster, union},
};
use light::{Lighting, spread};
use mio_core::model::{Cue, Model};
use mio_core::preferences::drawing;
use mio_gpu::{CameraPose, FrameSize, GpuCanvas, Rect};
use mio_skia::Canvas;
use std::sync::Arc;

fn value(c: &Cue, key: &str, default: f32) -> f32 {
    c.detail[key].as_f64().map_or(default, |v| v as f32)
}
fn bounds(c: &Cue, w: f32, h: f32) -> Rect {
    let a = value(c, "Width", 0.25);
    let b = value(c, "Height", 0.18);
    Rect::from_xywh(
        w * (value(c, "X", 0.5) - a * 0.5),
        h * (value(c, "Y", 0.5) - b * 0.5),
        w * a,
        h * b,
    )
}
fn w(r: Rect) -> f32 {
    r.right - r.left
}
fn h(r: Rect) -> f32 {
    r.bottom - r.top
}
fn x(r: Rect) -> f32 {
    (r.left + r.right) * 0.5
}
fn y(r: Rect) -> f32 {
    (r.top + r.bottom) * 0.5
}
fn expand(r: Rect, p: f32) -> Rect {
    Rect {
        left: r.left - p,
        top: r.top - p,
        right: r.right + p,
        bottom: r.bottom + p,
    }
}
fn corners(r: Rect) -> [f32; 4] {
    [r.left, r.top, r.right, r.bottom]
}
fn kind(c: &Cue) -> &str {
    c.detail["Kind"].as_str().unwrap_or("")
}
fn rgba(c: &Cue) -> [u8; 4] {
    color(c.detail["Color"].as_str().unwrap_or("#FFCE53"), [255; 4])
}
fn supported(what: &str) -> bool {
    matches!(
        what,
        "rect" | "ellipse" | "dashed" | "line" | "arrow" | "text"
    )
}

pub(super) struct BlurRegion {
    pub bounds: Rect,
    pub radius: f32,
    pub strength: f32,
}
pub(super) struct Regions {
    pub magnify: Vec<(Rect, [u8; 4])>,
    pub blur: Vec<BlurRegion>,
    pub ink: bool,
}
impl Regions {
    pub fn from(model: &Model, active: &[usize], size: FrameSize) -> Result<Self, String> {
        let mut plan = Self {
            magnify: vec![],
            blur: vec![],
            ink: false,
        };
        for &i in active {
            let c = &model.visual[2][i];
            let r = bounds(c, size.width() as f32, size.height() as f32);
            match kind(c) {
                "magnify" => plan.magnify.push((r, rgba(c))),
                "blur" => plan.blur.push(BlurRegion {
                    bounds: r,
                    radius: drawing::corner_radius(&c.detail),
                    strength: drawing::blur_strength(&c.detail),
                }),
                "spotlight" | "loupe" => {}
                k if supported(k) => plan.ink = true,
                _ => return Err("原生合成不支持此标注类型".into()),
            }
        }
        Ok(plan)
    }
    pub fn any(&self) -> bool {
        !self.blur.is_empty() || !self.magnify.is_empty()
    }
}
#[derive(Clone, Copy, Debug)]
struct Appearance {
    scale: f32,
    opacity: f32,
    blur: f32,
}
impl Appearance {
    fn at(c: &Cue, time: f64) -> Self {
        let t = if c.detail["Animate"] == false {
            1.
        } else {
            let ramp = 0.24_f64.min((c.end - c.start) * 0.4);
            let edge = (time - c.start).min(c.end - time);
            let q = (edge / ramp).clamp(0., 1.) as f32;
            q * q * (3. - 2. * q)
        };
        Self {
            scale: 0.92f32 + (1. - 0.92f32) * t,
            opacity: t,
            blur: (1. - t) * 12.,
        }
    }
}
#[derive(Clone, PartialEq)]
struct Outline {
    kind: String,
    width: f32,
    height: f32,
    size: f32,
    radius: f32,
    rx: bool,
    ry: bool,
    label: Option<Arc<Block>>,
}
impl Outline {
    fn draw(
        &self,
        c: &mut Canvas<'_>,
        r: Rect,
        ink: [u8; 4],
        text: &mut Option<Regular>,
    ) -> Result<(), String> {
        if let Some(label) = &self.label {
            return text.as_mut().unwrap().ink(c, label, r, ink, 0);
        }
        c.paint(ink, self.size, 0.)?;
        c.round_pen();
        match self.kind.as_str() {
            "rect" | "dashed" => {
                c.box_outline_radius(corners(r), self.radius, self.kind == "dashed")?
            }
            "ellipse" => c.ellipse(corners(r)),
            "line" | "arrow" => {
                let start = [
                    if self.rx { r.right } else { r.left },
                    if self.ry { r.top } else { r.bottom },
                ];
                let dx = if self.rx { -w(r) } else { w(r) };
                let dy = if self.ry { h(r) } else { -h(r) };
                let end = [start[0] + dx, start[1] + dy];
                c.line(start, end);
                if self.kind == "arrow" {
                    let state = c.save();
                    c.translate(end[0], end[1]);
                    c.rotate_radians(dy.atan2(dx));
                    let tip = (self.size * 4.5).min(w(r).max(h(r)) * 0.44);
                    c.line([0., 0.], [-tip, tip * 0.56]);
                    c.line([0., 0.], [-tip, -tip * 0.56]);
                    c.restore(state);
                }
            }
            _ => return Err("无效的标注轮廓".into()),
        }
        Ok(())
    }
}
struct Mark {
    box_rect: Rect,
    shape: Outline,
    color: [u8; 4],
    shadow: f32,
    glow: f32,
    softness: f32,
    distance: f32,
    region: Rect,
    motion: Appearance,
}
impl Mark {
    fn prepare(
        c: &Cue,
        time: f64,
        width: f32,
        height: f32,
        text: &mut Option<Regular>,
    ) -> Result<Option<Self>, String> {
        let what = kind(c);
        if !supported(what) {
            return Ok(None);
        }
        let motion = Appearance::at(c, time);
        let mut r = bounds(c, width, height);
        if motion.opacity <= 0. || w(r) <= 0. || h(r) <= 0. {
            return Ok(None);
        }
        let font = what == "text";
        let size = value(c, "Size", 0.);
        let size = if size != 0. {
            size
        } else if font {
            56.
        } else {
            2.
        };
        let stroke = size.clamp(1., 48.);
        let label = if font {
            let s = c.detail["Text"].as_str().unwrap_or("");
            if s.trim().is_empty() {
                return Ok(None);
            }
            if text.is_none() {
                *text = Some(Regular::new()?);
            }
            let (block, area) = text.as_mut().unwrap().measure(s, size, r, width, height);
            r = area;
            Some(block)
        } else {
            None
        };
        let size = label.as_ref().map_or(stroke, |t| t.size);
        let dimension = |v: f32| ((v * 64.).round_ties_even() / 64.).max(0.0001);
        let shape = Outline {
            kind: what.into(),
            size,
            width: label.as_ref().map_or_else(|| dimension(w(r)), |t| t.width),
            height: label.as_ref().map_or_else(|| dimension(h(r)), |t| t.height),
            radius: drawing::corner_radius(&c.detail),
            rx: c.detail["ReverseX"] == true,
            ry: c.detail["ReverseY"] == true,
            label,
        };
        let mut color = rgba(c);
        color[3] = 255;
        let shadow = value(c, "Shadow", 0.5);
        let glow = value(c, "Glow", 0.2);
        let distance = value(c, "ShadowDistance", 3.).clamp(0., 64.);
        let softness = value(c, "ShadowSoftness", 3.).clamp(0., 32.);
        let pad = (if what == "arrow" { 3.2 } else { 1. }) * (if font { 0. } else { stroke })
            + 4. * motion.blur
            + 4.;
        let mut region = expand(r, pad + if glow > 0. { 3.5 * spread(size) } else { 0. });
        if shadow > 0. {
            let mut other = expand(r, pad + 3.5 * softness);
            other.left += distance / 6.;
            other.right += distance / 6.;
            other.top += distance;
            other.bottom += distance;
            region = union(region, other);
        }
        Ok(Some(Self {
            box_rect: r,
            shape,
            color,
            shadow,
            glow,
            softness,
            distance,
            region,
            motion,
        }))
    }
    fn paint(
        &self,
        c: &mut Canvas<'_>,
        lights: &mut Lighting,
        text: &mut Option<Regular>,
    ) -> Result<(), String> {
        let r = self.box_rect;
        let state = c.save();
        if self.motion.scale != 1. {
            c.translate(x(r), y(r));
            c.scale(self.motion.scale, self.motion.scale);
            c.translate(-x(r), -y(r));
        }
        if self.motion.opacity < 1. {
            c.clip(corners(self.region));
            c.paint(
                [
                    255,
                    255,
                    255,
                    (255. * self.motion.opacity).round_ties_even() as u8,
                ],
                0.,
                0.,
            )?;
            let sigma = if self.motion.blur < 0.05 {
                0.
            } else {
                self.motion.blur
            };
            c.blur_layer(sigma, sigma)?;
        }
        lights.paint(c, self, text)?;
        self.shape.draw(c, r, self.color, text)?;
        c.restore(state);
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct Track {
    text: Option<Regular>,
    lights: Lighting,
    raster: Raster,
    #[cfg(test)]
    reference: bool,
}
impl Track {
    pub fn draw(
        &mut self,
        gpu: &mut GpuCanvas,
        model: &Model,
        active: &[usize],
        time: f64,
        size: FrameSize,
        pose: CameraPose,
    ) -> Result<(), String> {
        self.lights.frame += 1;
        let (width, height) = (size.width() as f32, size.height() as f32);
        let unit = width.min(height) / 1080.;
        let offset = [pose.offset[0] * width, pose.offset[1] * height];
        let scale = pose.scale * unit;
        let mut items = Vec::new();
        let mut region = None;
        for &i in active {
            let Some(mark) = Mark::prepare(
                &model.visual[2][i],
                time,
                width / unit,
                height / unit,
                &mut self.text,
            )?
            else {
                continue;
            };
            let r = mark.region;
            let area = Rect {
                left: r.left * scale + offset[0],
                top: r.top * scale + offset[1],
                right: r.right * scale + offset[0],
                bottom: r.bottom * scale + offset[1],
            };
            if area.left >= width || area.top >= height || area.right <= 0. || area.bottom <= 0. {
                continue;
            }
            region = Some(region.map_or(area, |prior| union(prior, area)));
            items.push(mark);
        }
        #[cfg(test)]
        let reference = self.reference;
        #[cfg(not(test))]
        let reference = false;
        if let Some(area) = region
            && !reference
            && w(area) * h(area) > 256. * 1024.
            && items.iter().any(|m| m.motion.opacity < 1.)
            && items.iter().all(|m| {
                m.motion.opacity == 1.
                    || (0.0..=64.).contains(&(m.motion.blur * m.motion.scale * scale))
            })
        {
            return self.animate(gpu, &items, size, pose, unit, offset);
        }
        if let Some(area) = region
            && items.iter().all(|m| m.motion.opacity == 1.)
            && w(area) * h(area) > 256. * 1024.
        {
            for m in &items {
                self.lights.stamp(gpu, m, &mut self.text, scale, offset)?;
                let target = area;
                let paint = |c: &mut Canvas<'_>| {
                    c.translate(offset[0], offset[1]);
                    c.scale(pose.scale, pose.scale);
                    c.scale(unit, unit);
                    m.shape.draw(c, m.box_rect, m.color, &mut self.text)
                };
                if reference {
                    self.raster.direct(gpu, target, size, 1., paint)?;
                } else {
                    self.raster.ink_tiles(gpu, target, size, paint)?;
                }
            }
            return Ok(());
        }
        if let Some(area) = region {
            self.raster.direct(gpu, area, size, 1., |c| {
                c.translate(offset[0], offset[1]);
                c.scale(pose.scale, pose.scale);
                c.scale(unit, unit);
                for mark in &items {
                    mark.paint(c, &mut self.lights, &mut self.text)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_opacity_scale_and_defocus() {
        let root =
            std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
        let data: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(root.join("marks.json")).unwrap()).unwrap();
        let mut count = 0;
        for row in data {
            let m = Model::parse(row["model"].clone()).unwrap();
            for frame in row["frames"].as_array().unwrap() {
                let t = frame["time"].as_f64().unwrap();
                for (i, cue) in m.visual[2].iter().enumerate() {
                    let a = Appearance::at(cue, t);
                    let expected: [f32; 3] =
                        serde_json::from_value(frame["poses"][i].clone()).unwrap();
                    assert_eq!(
                        [a.scale, a.opacity, a.blur],
                        expected,
                        "{} {t}",
                        row["name"]
                    );
                    count += 1;
                }
            }
        }
        println!("{count} exact animation poses");
    }
}

#[cfg(test)]
mod tiles;
