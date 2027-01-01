use crate::model::Model;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;
use std::sync::Arc;

pub fn parse_color(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_uppercase()))
}
const BORDER: &str = "#67676B";
fn border_color<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?
        .as_deref()
        .and_then(parse_color)
        .unwrap_or_else(|| BORDER.into()))
}
fn width<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let n = f32::deserialize(d)?;
    Ok(if n.is_finite() {
        n.clamp(0.5, 12.)
    } else {
        1.5
    })
}
fn opacity<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let n = f32::deserialize(d)?;
    Ok(if n.is_finite() { n.clamp(0., 1.) } else { 1. })
}

/// Old documents retain flat border keys. This is the read projection;
/// update only edited fields so unrecognized keys survive a save.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Scene {
    pub aspect: f64,
    pub background: String,
    pub color: String,
    pub color2: String,
    pub image_path: Option<String>,
    pub wallpaper: Option<String>,
    pub padding: f32,
    pub radius: f32,
    pub shadow: f32,
    pub physical_shadow: bool,
    pub light_angle: f32,
    pub shadow_length: f32,
    pub softness: f32,
    pub border: bool,
    #[serde(deserialize_with = "border_color")]
    pub border_color: String,
    #[serde(deserialize_with = "width")]
    pub border_width: f32,
    #[serde(deserialize_with = "opacity")]
    pub border_opacity: f32,
    pub crop_left: f32,
    pub crop_right: f32,
    pub crop_top: f32,
    pub crop_bottom: f32,
    pub crop_aspect: Option<f64>,
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            aspect: 0.,
            background: "wallpaper".into(),
            color: "#6047DF".into(),
            color2: "#FD9887".into(),
            image_path: None,
            wallpaper: Some("Midnight".into()),
            padding: 0.067,
            radius: 24.,
            shadow: 0.55,
            physical_shadow: false,
            light_angle: 333.,
            shadow_length: 96.,
            softness: 1.,
            border: false,
            border_color: BORDER.into(),
            border_width: 1.5,
            border_opacity: 1.,
            crop_left: 0.,
            crop_right: 0.,
            crop_top: 0.,
            crop_bottom: 0.,
            crop_aspect: None,
        }
    }
}
impl Scene {
    pub fn from_model(model: &Model) -> Result<Self, String> {
        model.metadata.get("Scene").map_or_else(
            || Ok(Self::default()),
            |v| Self::deserialize(v).map_err(|e| e.to_string()),
        )
    }
    pub fn valid_crop(&self) -> bool {
        self.crop_aspect
            .is_none_or(|a| a == 0. || (0.05..=20.).contains(&a))
            && self.crop_left >= 0.
            && self.crop_right >= 0.
            && self.crop_left + self.crop_right < 1.
            && self.crop_top >= 0.
            && self.crop_bottom >= 0.
            && self.crop_top + self.crop_bottom < 1.
    }
    pub fn fit_crop(&self, source_aspect: f64) -> Self {
        let Some(locked) = self.crop_aspect else {
            return self.clone();
        };
        let ratio = if locked == 0. {
            1.
        } else {
            locked / source_aspect
        };
        let w = 1. - self.crop_left as f64 - self.crop_right as f64;
        let h = 1. - self.crop_top as f64 - self.crop_bottom as f64;
        if (w - h * ratio).abs() < 1e-7 {
            return self.clone();
        }
        let extent = w.max(h);
        let w = extent * ratio.min(1.);
        let h = extent * (1. / ratio).min(1.);
        let offset = |start: f32, end: f32, room: f64| {
            if start > 0. {
                room * (start as f64 / (start as f64 + end as f64))
            } else {
                0.
            }
        };
        let left = offset(self.crop_left, self.crop_right, 1. - w);
        let bottom = offset(self.crop_bottom, self.crop_top, 1. - h);
        Self {
            crop_left: left as f32,
            crop_right: (1. - w - left) as f32,
            crop_top: (1. - h - bottom) as f32,
            crop_bottom: bottom as f32,
            ..self.clone()
        }
    }
}
impl Model {
    /// Apply just a crop. Layout and mark positions remain unchanged.
    pub fn with_crop(&self, scene: &Scene) -> Result<Self, String> {
        if !scene.valid_crop() {
            return Err("无效的源裁剪".into());
        }
        let mut next = self.clone();
        let v = &mut Arc::make_mut(&mut next.metadata)["Scene"];
        if v.is_null() {
            *v = json!({});
        }
        if !v.is_object() {
            return Err("无效的场景".into());
        }
        v["CropLeft"] = json!(scene.crop_left);
        v["CropRight"] = json!(scene.crop_right);
        v["CropTop"] = json!(scene.crop_top);
        v["CropBottom"] = json!(scene.crop_bottom);
        v["CropAspect"] = json!(scene.crop_aspect);
        Ok(next)
    }
}
