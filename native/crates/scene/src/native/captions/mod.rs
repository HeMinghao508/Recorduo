//! Regular captions use a 1080px short edge and reserve room for shortcuts.
pub(super) mod layout;
use super::{
    color,
    keys::raster::{Raster, union},
};
use layout::Regular;
use mio_core::{model::Model, preferences::parse_color};
use mio_gpu::{FrameSize, GpuCanvas, Rect};
use mio_skia::{Canvas, Font};
use serde_json::Value;

struct Look {
    size: f32,
    ink: [u8; 4],
    y: f32,
    fill: [u8; 4],
    shadow: u8,
}
impl Look {
    fn read(style: &Value) -> Self {
        let f = |key: &str, default| style[key].as_f64().map_or(default, |x| x as f32);
        let ink = style["Color"].as_str().map_or([255; 4], |c| color(c, [255; 4]));
        let default = [10, 8, 8, 255];
        let mut fill = style["BackgroundColor"]
            .as_str()
            .and_then(parse_color)
            .map_or(default, |hex| color(&hex, default));
        fill[3] = (255. * f("Background", 0.68).clamp(0., 1.)) as u8;
        // Skia colors are stored in BGRA order. Dark type on a light plate
        // needs less shadow, while transparent captions retain the original.
        let luma = |[b, g, r, _]: [u8; 4]| 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        let shadow = if fill[3] >= 128 && luma(fill) > 150. && luma(ink) < 110. {
            32
        } else {
            126
        };
        Self {
            size: f("Size", 42.),
            ink,
            y: f("Y", 0.88),
            fill,
            shadow,
        }
    }
}
fn inflate(r: Rect, dx: f32, dy: f32) -> Rect {
    Rect {
        left: r.left - dx,
        top: r.top - dy,
        right: r.right + dx,
        bottom: r.bottom + dy,
    }
}
fn corners(r: Rect) -> [f32; 4] {
    [r.left, r.top, r.right, r.bottom]
}
fn safe(mut hotkey: f32, r: Rect, gap: f32) -> f32 {
    if r.bottom > hotkey - 75. && r.top < hotkey + 75. {
        hotkey = (r.top - gap).max(75.);
    }
    hotkey
}

struct View {
    size: FrameSize,
    w: f32,
    h: f32,
    u: f32,
}
impl View {
    fn new(size: FrameSize) -> Self {
        let u = size.width().min(size.height()) as f32 / 1080.;
        Self {
            size,
            u,
            w: size.width() as f32 / u,
            h: size.height() as f32 / u,
        }
    }
}
pub(super) struct Captions {
    style: Look,
    text: Regular,
    raster: Raster,
}
impl Captions {
    pub fn new(model: &Model) -> Result<Option<Self>, String> {
        if model.visual[1].is_empty() {
            return Ok(None);
        }
        // Preserve legacy animation settings in the document, but render
        // the complete cue using its regular style for the whole interval.
        Ok(Some(Self {
            style: Look::read(&model.metadata["CaptionStyle"]),
            text: Regular::new()?,
            raster: Raster::default(),
        }))
    }
    pub fn draw(
        &mut self,
        gpu: &mut GpuCanvas,
        model: &Model,
        visible: &[usize],
        size: FrameSize,
    ) -> Result<f32, String> {
        self.text.draw(gpu, &mut self.raster, &self.style, model, visible, View::new(size))
    }
}

#[cfg(test)]
mod tests;
