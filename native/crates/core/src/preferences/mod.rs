//! Profile normalization and compatibility on immutable project snapshots.
//! Disk access and atomic replacement belong to the host.
mod apply;
mod presets;
mod recent;
pub use recent::{
    LEGACY_PROJECT_EXTENSION, PROJECT_EXTENSION, PROJECT_EXTENSIONS, is_project, project_title,
    recording_name, renamed,
};
mod scene;
pub mod drawing;
mod styles;
use crate::{
    model::{MAX_PROJECT, depth_ok},
    motion::Motion,
};
pub use presets::{Presets, RATIOS};
pub use scene::{Scene, parse_color};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
pub use styles::{MAX_CAMERA_BLUR, Shortcuts, Sounds, normalize_project};

pub const CAPTURE_RATES: [i32; 2] = [30, 60];
pub const COUNTDOWNS: [i32; 4] = [0, 3, 5, 10];
pub const PREVIEW_RATES: [i32; 4] = [15, 24, 30, 60];
pub const PREVIEW_DIVISORS: [i32; 5] = [0, 1, 2, 4, 8];
pub const INTERFACE_SCALES: [i32; 6] = [80, 90, 100, 110, 120, 135];

fn nullable<'de, T: Default + Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}
fn paths<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<Option<String>>>::deserialize(d)?
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .collect())
}
fn clean_paths(paths: &mut Vec<String>, limit: usize) {
    let mut seen = HashSet::new();
    paths.retain(|p| !p.trim().is_empty() && !p.contains('\0') && seen.insert(p.to_uppercase()));
    paths.truncate(limit);
}
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Placement {
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub size: f32,
}
impl Default for Placement {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 1.,
            size: 0.36,
        }
    }
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Preferences {
    pub english: bool,
    #[serde(deserialize_with = "nullable")]
    pub theme: String,
    #[serde(deserialize_with = "paths")]
    pub recent: Vec<String>,
    #[serde(deserialize_with = "paths")]
    pub pinned: Vec<String>,
    pub capture_fps: i32,
    pub countdown: i32,
    pub show_all_keys_on_capture: bool,
    /// Local recorder identities only. Never part of projects or style presets.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub last_recording: Value,
    pub webcam: Placement,
    pub webcam_roundness: f32,
    pub webcam_margin: f32,
    pub webcam_mirror: bool,
    pub preview_width: i32,
    pub preview_divisor: i32,
    pub preview_rate: i32,
    pub motion: i32,
    pub use_default_preset: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_preset_key: Option<String>,
    pub motion_overridden: bool,
    #[serde(deserialize_with = "nullable")]
    pub annotation_styles: BTreeMap<i32, Value>,
    #[serde(deserialize_with = "nullable")]
    pub drawing_tools: BTreeMap<String, Value>,
    #[serde(deserialize_with = "nullable")]
    pub editor_shortcuts: BTreeMap<String, String>,
    pub paused_blur: bool,
    pub interface_scale: i32,
    pub inspector_width: Option<f64>,
    pub timeline_height: Option<f64>,
    #[serde(deserialize_with = "nullable")]
    pub track_heights: BTreeMap<String, i32>,
    #[serde(deserialize_with = "nullable")]
    pub styles: Presets,
    pub model: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub language: String,
    pub minimum_pause: f64,
    pub keep_gap: f64,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            english: false,
            theme: "dark".into(),
            recent: vec![],
            pinned: vec![],
            capture_fps: 60,
            countdown: 3,
            show_all_keys_on_capture: false,
            last_recording: Value::Null,
            webcam: Placement::default(),
            webcam_roundness: 0.34,
            webcam_margin: 60.,
            webcam_mirror: false,
            preview_width: 1280,
            preview_divisor: 1,
            preview_rate: 60,
            motion: Motion::Fast as i32,
            use_default_preset: false,
            default_preset_key: None,
            motion_overridden: false,
            annotation_styles: BTreeMap::new(),
            drawing_tools: BTreeMap::new(),
            editor_shortcuts: BTreeMap::new(),
            paused_blur: true,
            interface_scale: 100,
            inspector_width: None,
            timeline_height: None,
            track_heights: BTreeMap::new(),
            styles: Presets::default(),
            model: None,
            language: "auto".into(),
            minimum_pause: 0.60,
            keep_gap: 0.22,
        }
    }
}
fn two_digits(v: f64) -> f64 {
    (v * 100.).round_ties_even() / 100.
}
fn valid_tool(v: &Value) -> bool {
    if !v["Look"].is_object() {
        return false;
    }
    let loupe = &v["Loupe"];
    if loupe.is_null() {
        return true;
    }
    if !loupe.is_object() {
        return false;
    }
    [("Zoom", 1., 6.), ("Refraction", 0., 1.), ("Shadow", 0., 1.)]
        .iter()
        .all(|&(k, a, b)| {
            loupe
                .get(k)
                .is_none_or(|n| n.as_f64().is_some_and(|x| (a..=b).contains(&(x as f32))))
        })
}
impl Preferences {
    /// Older profiles marked the initial Starter implicitly. A name or a
    /// row index is never a preset identity: both can change after editing.
    pub fn default_preset(&self) -> Option<(&str, &Value)> {
        if !self.use_default_preset {
            return None;
        }
        let key = self.default_preset_key.as_deref().unwrap_or(Presets::STARTER);
        self.styles.get(key).map(|preset| (key, preset))
    }

    pub fn set_default_preset(&mut self, key: Option<&str>) -> bool {
        if let Some(key) = key {
            if self.styles.get(key).is_none() {
                return false;
            }
            self.motion_overridden = false;
        }
        self.use_default_preset = key.is_some();
        self.default_preset_key = key.map(str::to_owned);
        true
    }

    pub fn new_user() -> Self {
        let styles = Presets::new_user();
        // Capture writes placement keys before applying the preset. Seed the
        // floating camera from the same style so those keys match on first use.
        let webcam = crate::model::webcam::Track::style(&styles.starter().unwrap()["Webcam"])
            .expect("valid starter webcam");
        Self {
            styles,
            use_default_preset: true,
            motion: Motion::Smooth as i32,
            webcam: webcam.at(0.),
            webcam_margin: webcam.margin,
            webcam_roundness: webcam.roundness,
            webcam_mirror: webcam.mirror,
            ..Self::default()
        }
    }
    /// Only a missing file uses the new-user preset. Pass Some(&[]) for a
    /// present-but-unreadable profile to retain the legacy error fallback.
    pub fn load(data: Option<&[u8]>) -> Self {
        let Some(data) = data else {
            return Self::new_user();
        };
        Self::decode(data).unwrap_or_default()
    }
    pub fn decode(data: &[u8]) -> Result<Self, String> {
        let data = data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data);
        if data.len() > MAX_PROJECT {
            return Err("偏好设置超过容量限制".into());
        }
        let value: Value = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if !value.is_object()
            || value.get("Recent").is_some_and(Value::is_null)
            || !depth_ok(&value, 16)
        {
            return Err("无效的偏好设置".into());
        }
        // Older profiles could specify a fixed pixel width without a divisor.
        let fixed_width = value.get("PreviewWidth").is_some() && value.get("PreviewDivisor").is_none();
        drop(value);
        let mut prefs: Self = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if fixed_width {
            prefs.preview_divisor = 0;
        }
        prefs.normalize();
        // Before the star was added, upgraded profiles could have the
        // default enabled but only a user-saved “默认”, with no Starter.
        // Resolve that legacy name once and persist its stable key.
        if prefs.use_default_preset
            && prefs.default_preset_key.is_none()
            && prefs.styles.starter().is_none()
        {
            prefs.default_preset_key = prefs.styles.legacy_default_key();
        }
        Ok(prefs)
    }
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_PROJECT {
            return Err("偏好设置超过容量限制".into());
        }
        Ok(bytes)
    }
    pub fn gap_limit(pause: f64) -> f64 {
        0.6_f64.min(two_digits(pause - 0.05))
    }
    pub fn normalize(&mut self) {
        clean_paths(&mut self.recent, 12);
        clean_paths(&mut self.pinned, usize::MAX);
        if !(0.0..=1.).contains(&self.webcam.x)
            || !(0.0..=1.).contains(&self.webcam.y)
            || !(0.15..=0.65).contains(&self.webcam.size)
        {
            self.webcam = Placement::default();
        }
        if !(0.0..=1.).contains(&self.webcam_roundness) {
            self.webcam_roundness = 0.34;
        }
        if !(0.0..=160.).contains(&self.webcam_margin) {
            self.webcam_margin = 60.;
        }
        self.styles.normalize();
        // AllN keys may be reused by a later save. Forget a deleted
        // selection before that happens, without falling back to Starter.
        if self.default_preset_key.is_some() && self.default_preset().is_none() {
            self.set_default_preset(None);
        }
        self.annotation_styles.retain(|_, v| v.is_object());
        self.drawing_tools.retain(|_, v| valid_tool(v));
        if !Motion::MENU.iter().any(|v| *v as i32 == self.motion) {
            self.motion = Motion::Smooth as i32;
        }
        if !PREVIEW_DIVISORS.contains(&self.preview_divisor) {
            self.preview_divisor = 0;
        }
        if !PREVIEW_RATES.contains(&self.preview_rate) {
            self.preview_rate = 60;
        }
        self.preview_width = self.preview_width.clamp(160, 4096);
        self.interface_scale = self.interface_scale.clamp(80, 135);
        if !CAPTURE_RATES.contains(&self.capture_fps) {
            self.capture_fps = 60;
        }
        if !COUNTDOWNS.contains(&self.countdown) {
            self.countdown = 3;
        }
        self.minimum_pause = if (0.30..=3.).contains(&self.minimum_pause) {
            two_digits(self.minimum_pause)
        } else {
            0.60
        };
        self.keep_gap = if (0.12..=0.60).contains(&self.keep_gap) {
            two_digits(self.keep_gap).min(Self::gap_limit(self.minimum_pause))
        } else {
            0.22
        };
        if !matches!(self.language.as_str(), "auto" | "zh" | "en") {
            self.language = "auto".into();
        }
        if !matches!(self.theme.as_str(), "light" | "system" | "dark") {
            self.theme = "dark".into();
        }
    }
}
