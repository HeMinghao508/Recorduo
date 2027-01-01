use crate::{
    camera::Rect,
    model::{Cue, Model},
};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(PartialEq, Clone, Copy)]
struct Layout {
    aspect: f64,
    padding: f32,
}
impl Layout {
    fn read(model: &Model) -> Self {
        let scene = &model.metadata["Scene"];
        Self {
            aspect: scene["Aspect"]
                .as_f64()
                .filter(|v| *v > 0.)
                .unwrap_or(model.width as f64 / model.height as f64),
            padding: (scene["Padding"].as_f64().unwrap_or(0.067) as f32).clamp(0., 0.48),
        }
    }
    fn height(self, model: &Model, crop: Rect) -> f64 {
        let w = (model.width as f32 * crop.width()) as f64;
        let h = (model.height as f32 * crop.height()) as f64;
        let pad = 2. * self.padding as f64 * self.aspect.min(1.);
        h * ((self.aspect - pad) / w).min((1. - pad) / h)
    }
}
const FIELDS: [&str; 4] = ["X", "Y", "Width", "Height"];
fn read(value: &Value) -> [f32; 4] {
    std::array::from_fn(|i| {
        value[FIELDS[i]]
            .as_f64()
            .unwrap_or([0.5, 0.5, 0.25, 0.18][i]) as f32
    })
}
fn write(value: &mut Value, rect: [f32; 4]) {
    for (key, x) in FIELDS.into_iter().zip(rect) {
        value[key] = json!(x)
    }
}
pub(super) fn reframe(cue: &mut Cue, model: &Model, from: &Model) -> Result<(), String> {
    let before = Layout::read(from);
    let after = Layout::read(model);
    if before == after {
        return Ok(());
    }
    let crop = Rect::crop_from_model(model)?;
    let project = |rect: [f32; 4], origin: Layout, target: Layout| {
        if origin == target {
            return rect;
        }
        let sy = target.height(model, crop) / origin.height(model, crop);
        let sx = sy * origin.aspect / target.aspect;
        let mut w = rect[2] as f64 * sx;
        let mut h = rect[3] as f64 * sy;
        let fit = w.max(h).max(1.);
        w /= fit;
        h /= fit;
        let x = (0.5 + (rect[0] as f64 - 0.5) * sx).clamp(w * 0.5, 1. - w * 0.5);
        let y = (0.5 + (rect[1] as f64 - 0.5) * sy).clamp(h * 0.5, 1. - h * 0.5);
        [x as f32, y as f32, w as f32, h as f32]
    };
    let d = Arc::make_mut(&mut cue.detail);
    let current = read(d);
    let raw = &d["OriginalFrame"];
    let mut origin = Layout {
        aspect: raw["Aspect"].as_f64().unwrap_or(before.aspect),
        padding: raw["Padding"].as_f64().map_or(before.padding, |x| x as f32),
    };
    let mut rect = read(raw);
    let keep_origin = raw.is_object()
        && (0.05..=20.).contains(&origin.aspect)
        && (0.0..=0.48).contains(&origin.padding)
        && project(rect, origin, before) == current;
    if !keep_origin {
        origin = before;
        rect = current;
    }
    // Rendering uses f32, but an authored file may contain more precise
    // numbers or rely on missing coordinates. Retain the four source fields
    // exactly. Existing OriginalFrame objects use the same coordinate keys.
    if origin == after {
        if let Some(saved) = d.as_object_mut().unwrap().remove("OriginalFrame") {
            for key in FIELDS {
                if let Some(v) = saved.get(key).filter(|v| v.is_number()) {
                    d[key] = v.clone();
                } else {
                    d.as_object_mut().unwrap().remove(key);
                }
            }
        }
    } else {
        if !keep_origin {
            let mut saved = json!({"Aspect":origin.aspect,"Padding":origin.padding});
            for key in FIELDS {
                if let Some(v) = d.get(key).filter(|v| v.is_number()) {
                    saved[key] = v.clone();
                }
            }
            d["OriginalFrame"] = saved;
        }
        write(d, project(rect, origin, after));
    }
    Ok(())
}
impl Model {
    pub fn with_layout(&self, aspect: f64, padding: f32) -> Result<Self, String> {
        if !padding.is_finite() || (aspect != 0. && !(0.05..=20.).contains(&aspect)) {
            return Err("无效的画幅或留白".into());
        }
        let mut next = self.clone();
        let data = Arc::make_mut(&mut next.metadata);
        if !data["Scene"].is_null() && !data["Scene"].is_object() {
            return Err("无效的场景".into());
        }
        data["Scene"]["Aspect"] = aspect.into();
        data["Scene"]["Padding"] = json!(padding.clamp(0., 0.48));
        if Layout::read(&next) != Layout::read(self) && !self.visual[2].is_empty() {
            let mut marks = self.visual[2].to_vec();
            for mark in &mut marks {
                reframe(mark, &next, self)?
            }
            next.visual[2] = marks.into();
        }
        Ok(next)
    }
}
