use crate::{
    camera::Settings,
    cursor::Style,
    model::Model,
    motion::{Motion, Tuning},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const MAX_CAMERA_BLUR: f32 = 5.;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default = "Shortcuts::legacy", rename_all = "PascalCase")]
pub struct Shortcuts {
    pub animation: String,
    pub position: String,
    pub size: f32,
    pub hold: f32,
    pub island_stroke: bool,
    pub island_color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub island_top_margin: Option<f32>,
}
impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            animation: "island".into(),
            position: "auto".into(),
            size: 0.9,
            hold: 1.5,
            island_stroke: true,
            island_color: "#39393C".into(),
            island_top_margin: Some(10.),
        }
    }
}
impl Shortcuts {
    // Missing fields in older documents used a size-dependent island margin.
    fn legacy() -> Self {
        Self {
            animation: "dissolve".into(),
            size: 1.,
            hold: 1.,
            island_top_margin: None,
            ..Self::default()
        }
    }
    pub fn from_model(model: &Model) -> Result<Self, String> {
        model.metadata.get("Shortcuts").map_or_else(
            || Ok(Self::legacy()),
            |v| Self::deserialize(v).map_err(|e| e.to_string()),
        )
    }
    pub fn valid(&self) -> bool {
        (0.4..=3.).contains(&self.size)
            && (0.2..=5.).contains(&self.hold)
            && self
                .island_top_margin
                .is_none_or(|v| (0.0..=300.).contains(&v))
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Sounds {
    pub mouse: bool,
    pub keyboard: bool,
    pub preset: String,
    pub mouse_volume: f32,
    pub keyboard_volume: f32,
}
impl Default for Sounds {
    fn default() -> Self {
        Self {
            mouse: false,
            keyboard: false,
            preset: "classic".into(),
            mouse_volume: 1.,
            keyboard_volume: 0.8,
        }
    }
}
impl Sounds {
    pub fn valid(&self) -> bool {
        (0.0..=1.).contains(&self.mouse_volume) && (0.0..=1.).contains(&self.keyboard_volume)
    }
}

fn read<T: Default + serde::de::DeserializeOwned>(doc: &Value, key: &str) -> Result<T, String> {
    doc.get(key).map_or_else(
        || Ok(T::default()),
        |v| T::deserialize(v).map_err(|e| e.to_string()),
    )
}

/// Keep a disabled tuning in the document, dropping only invalid data.
/// Camera playback uses Tuning::active separately.
fn sanitize_camera(camera: &mut Value, settings: Settings) {
    if camera.get("Motion").is_some() {
        camera["Motion"] = json!(settings.motion as i32);
    }
    let Some(map) = camera.as_object_mut() else {
        return;
    };
    let Some(t) = settings.tuning else {
        map.remove("Tuning");
        return;
    };
    let forced = Tuning { enabled: true, ..t }.active();
    if !forced.enabled {
        map.remove("Tuning");
    } else if forced.spring.is_none() {
        if let Some(inner) = map.get_mut("Tuning").and_then(Value::as_object_mut) {
            inner.remove("Spring");
        }
    }
}

/// Validate style projections on opening a project. Preserve unrelated fields,
/// sparse legacy objects and all time-indexed arrays from the original snapshot.
pub fn normalize_project(model: &Model) -> Result<Model, String> {
    let mut next = model.clone();
    let scene = super::Scene::from_model(model)?;
    if !scene.valid_crop() {
        return Err("无效的源裁剪".into());
    }
    if let Some(old) = model.metadata.get("Scene") {
        if old
            .get("BorderColor")
            .is_some_and(|v| v != &scene.border_color)
        {
            Arc::make_mut(&mut next.metadata)["Scene"]["BorderColor"] = json!(scene.border_color);
        }
        for (key, value) in [
            ("BorderWidth", scene.border_width),
            ("BorderOpacity", scene.border_opacity),
        ] {
            if old
                .get(key)
                .is_some_and(|v| v.as_f64().map(|n| n as f32) != Some(value))
            {
                Arc::make_mut(&mut next.metadata)["Scene"][key] = json!(value);
            }
        }
    }
    let camera = Settings::from_model(model)?;
    let shortcuts = Shortcuts::from_model(model)?;
    let sounds: Sounds = read(&model.metadata, "Sounds")?;
    Style::from_model(model)?;
    if !shortcuts.valid() || !sounds.valid() {
        return Err("无效的快捷键或操作音样式".into());
    }
    if shortcuts.animation == "elastic" {
        Arc::make_mut(&mut next.metadata)["Shortcuts"]["Animation"] = json!("fade");
    }
    if let Some(camera_json) = model.metadata.get("Camera") {
        let mut migrated = camera_json.clone();
        sanitize_camera(&mut migrated, camera);
        if migrated != *camera_json {
            Arc::make_mut(&mut next.metadata)["Camera"] = migrated;
        }
    }
    Ok(next)
}

impl Model {
    /// Match Project.WithMotion. Do not touch explicit zoom timing, tuning or
    /// hardware cursor settings while changing a preset.
    pub fn with_motion(&self, mode: Motion) -> Result<Self, String> {
        let mut next = self.clone();
        let v = Arc::make_mut(&mut next.metadata);
        for key in ["Camera", "Cursor"] {
            if v.get(key).is_none() {
                v[key] = json!({});
            }
            if !v[key].is_object() {
                return Err(format!("无效的样式 {key}"));
            }
        }
        let p = mode.profile();
        v["Camera"]["Motion"] = json!(mode as i32);
        v["Camera"]["SafeArea"] = json!(p.area);
        v["Cursor"]["Smooth"] = json!(p.smooth);
        v["Cursor"]["Sway"] = json!(p.sway);
        v["Cursor"]["Blur"] = json!(p.blur);
        Ok(next)
    }
}
