//! Read the camera subset of a Model without rewriting unrelated project fields.
use super::{Camera, Input, PointerTrack, Rect, Settings, ZoomClip};
use crate::model::Model;
use serde::Deserialize;

impl Settings {
    pub fn from_model(model: &Model) -> Result<Self, String> {
        model.metadata.get("Camera").map_or_else(
            || Ok(Self::default()),
            |value| Self::deserialize(value).map_err(|e| e.to_string()),
        )
    }
}

impl Rect {
    pub fn crop_from_model(model: &Model) -> Result<Self, String> {
        let scene = &model.metadata["Scene"];
        let edge = |key: &str| {
            scene.get(key).map_or(Ok(0.), |v| {
                v.as_f64()
                    .map(|x| x as f32)
                    .ok_or_else(|| format!("Invalid {key}"))
            })
        };
        let crop = Self {
            left: edge("CropLeft")?,
            top: edge("CropTop")?,
            right: 1. - edge("CropRight")?,
            bottom: 1. - edge("CropBottom")?,
        };
        if !crop.valid() {
            return Err("Invalid camera crop".into());
        }
        Ok(crop)
    }

    /// Fit the selected crop uniformly. Preserve the f32/f64 boundaries from
    /// Project.FittedVideo followed by SceneRenderer.GetFrameRect and Camera.At.
    pub fn frame_from_model(model: &Model, width: u32, height: u32) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("Invalid frame size".into());
        }
        let padding = model.metadata["Scene"]
            .get("Padding")
            .map_or(Ok(0.067_f32), |v| {
                v.as_f64().map(|x| x as f32).ok_or("Invalid scene padding")
            })?;
        let crop = Self::crop_from_model(model)?;
        let (w, h) = (
            (model.width as f32 * crop.width()) as f64,
            (model.height as f32 * crop.height()) as f64,
        );
        let pad = padding.clamp(0., 0.48) as f64 * width.min(height) as f64;
        let scale = ((width as f64 - 2. * pad) / w).min((height as f64 - 2. * pad) / h);
        let margin = |length: u32, fitted: f64| {
            let px = ((length as f64 - fitted) as f32 * 0.5).max(0.);
            if padding <= 0. && px < 1. { 0. } else { px }
        };
        let left = margin(width, w * scale);
        let top = margin(height, h * scale);
        let frame = Self {
            left: left / width as f32,
            top: top / height as f32,
            right: (width as f32 - left) / width as f32,
            bottom: (height as f32 - top) / height as f32,
        };
        if !frame.valid() {
            return Err("Invalid fitted camera frame".into());
        }
        Ok(frame)
    }
}

impl<'a> Input<'a> {
    pub fn from_model(model: &'a Model, pointer: &'a PointerTrack) -> Result<Self, String> {
        Self::new(&model.timeline, pointer, Rect::crop_from_model(model)?)
    }
}

impl Camera {
    pub fn from_model(model: &Model, pointer: &PointerTrack) -> Result<Self, String> {
        let input = Input::from_model(model, pointer)?;
        let settings = Settings::from_model(model)?;
        let lenses = model.visual[0]
            .iter()
            .map(|cue| {
                let z = ZoomClip::deserialize(cue.detail.as_ref()).map_err(|e| e.to_string())?;
                Ok::<_, String>(ZoomClip {
                    start: cue.start,
                    end: cue.end,
                    ..z
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        input.compile(&lenses, settings)
    }
}
