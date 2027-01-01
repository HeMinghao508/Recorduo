//! Resolve picture identity before applying dwell times. Asset equality uses
//! object identity, as two PNGs with equal pixels can have separate owners.
use super::Clip;
use crate::{camera::Click, model::Model};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Image {
    pub png: Arc<[u8]>,
    pub fingerprint: String,
}
impl<'de> Deserialize<'de> for Image {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;

        const LIMIT: usize = 2 * 1024 * 1024;
        if text.len() > LIMIT.div_ceil(3) * 4 {
            return Err(serde::de::Error::custom("光标图像过大"));
        }
        let bytes = STANDARD.decode(text).map_err(serde::de::Error::custom)?;
        if !(57..=LIMIT).contains(&bytes.len()) {
            return Err(serde::de::Error::custom("无效的光标图像长度"));
        }
        Ok(Self {
            fingerprint: format!("{:X}", Sha256::digest(&bytes)),
            png: bytes.into(),
        })
    }
}
impl Serialize for Image {
    fn serialize<S: Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(&STANDARD.encode(&self.png))
    }
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Asset {
    pub width: i32,
    pub height: i32,
    pub hot_x: i32,
    pub hot_y: i32,
    pub png: Image,
}
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Replacement {
    pub fingerprint: String,
    pub image: Arc<Asset>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Style {
    pub visible: bool,
    pub shadow: bool,
    pub size: f32,
    pub smooth: f32,
    pub blur: f32,
    pub effect: String,
    pub optical_strength: f32,
    pub optical_range: f32,
    pub show_keys: bool,
    pub sharpness: f32,
    pub press: f32,
    pub press_duration_ms: i32,
    pub drag_release_scale: bool,
    pub sway: f32,
    pub style: String,
    pub use_real: bool,
    pub original_primary: bool,
    pub filter_changes: bool,
    pub hide_while_typing: bool,
    pub loop_cursor: bool,
    pub library: Vec<Replacement>,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            visible: true,
            shadow: true,
            size: 3.1,
            smooth: crate::motion::Motion::Smooth.profile().smooth,
            blur: crate::motion::Motion::Smooth.profile().blur,
            effect: "none".into(),
            optical_strength: 1.,
            optical_range: 1.,
            show_keys: false,
            sharpness: 0.56,
            press: 2. / 3.5,
            press_duration_ms: 290,
            drag_release_scale: true,
            sway: crate::motion::Motion::Smooth.profile().sway,
            style: "tahoe".into(),
            use_real: true,
            original_primary: false,
            filter_changes: true,
            hide_while_typing: true,
            loop_cursor: false,
            library: vec![],
        }
    }
}
impl Style {
    pub fn import_preset() -> Self {
        Self {
            size: 2.,
            smooth: 0.63,
            blur: 0.3,
            sway: 1.,
            sharpness: 0.75,
            press: 0.62,
            press_duration_ms: 335,
            use_real: false,
            ..Self::default()
        }
    }
    pub fn no_padding_preset() -> Self {
        Self {
            smooth: 0.37,
            ..Self::import_preset()
        }
    }
    pub fn as_preset(&self) -> Self {
        Self {
            library: vec![],
            original_primary: false,
            show_keys: false,
            use_real: false,
            visible: true,
            ..self.clone()
        }
    }
    pub fn apply_to(&self, receiver: &Self) -> Self {
        Self {
            visible: receiver.visible,
            use_real: receiver.use_real,
            show_keys: receiver.show_keys,
            original_primary: receiver.original_primary,
            library: receiver.library.clone(),
            ..self.clone()
        }
    }
    pub fn motion(&self) -> super::Settings {
        super::Settings {
            smooth: self.smooth,
            press: self.press,
            press_duration_ms: self.press_duration_ms,
            drag_release_scale: self.drag_release_scale,
            sway: self.sway,
        }
    }
    pub fn from_model(model: &Model) -> Result<Self, String> {
        let style = model.metadata.get("Cursor").map_or_else(
            || Ok(Self::default()),
            |v| Self::deserialize(v).map_err(|e| e.to_string()),
        )?;
        style.validate()?;
        Ok(style)
    }
    pub fn validate(&self) -> Result<(), String> {
        use std::collections::HashSet;
        if !(0.0..=2.).contains(&self.optical_strength) {
            return Err("光学点击强度应在 0% 至 200% 之间".into());
        }
        if !(0.25..=2.).contains(&self.optical_range) {
            return Err("光学点击范围应在 25% 至 200% 之间".into());
        }
        let mut known = HashSet::new();
        if self.library.len() > 64
            || self.library.iter().any(|item| {
                item.fingerprint.len() != 64
                    || !item.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                    || !known.insert(item.fingerprint.to_ascii_uppercase())
            })
        {
            return Err("无效的光标图标库".into());
        }
        validate_images(self.library.iter().map(|v| &*v.image), 6 * 1024 * 1024)
    }
    pub fn family(&self) -> &'static str {
        match self.style.as_str() {
            "macos" | "black" => "macos",
            "white" | "tahoe-inverted" => "tahoe-inverted",
            "figma" | "minimal" => "figma",
            "dot" => "dot",
            "blue" => "blue",
            _ => "tahoe",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Origin {
    Main,
    Library,
    Captured,
}
#[derive(Debug, Clone)]
pub struct Icon {
    pub origin: Origin,
    pub shape: &'static str,
    pub style: &'static str,
    pub asset: Option<Arc<Asset>>,
    pub source_edge: i32,
}
impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        self.origin == other.origin
            && self.shape == other.shape
            && self.style == other.style
            && self.source_edge == other.source_edge
            && match (&self.asset, &other.asset) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Role(&'static str);
fn arrow() -> Role {
    Role("arrow")
}
fn role<'de, D: Deserializer<'de>>(d: D) -> Result<Role, D::Error> {
    let key = String::deserialize(d)?;
    // No arbitrary project-supplied text is interned.
    Ok(canonical_role(&key))
}
fn canonical_role(key: &str) -> Role {
    Role(match key {
        "hidden" => "hidden",
        "arrow" => "arrow",
        "text" => "text",
        "hand" => "hand",
        "cross" => "cross",
        "sizeall" => "sizeall",
        "sizewe" => "sizewe",
        "sizens" => "sizens",
        "sizenwse" => "sizenwse",
        "sizenesw" => "sizenesw",
        "up" => "up",
        "busy" | "forbidden" | "help" => "status",
        _ => "custom",
    })
}
fn not_set() -> i32 {
    -1
}
#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(rename_all = "PascalCase")]
struct Sample {
    time: f64,
    x: f32,
    y: f32,
    #[serde(default = "arrow", deserialize_with = "role")]
    shape: Role,
    #[serde(default = "not_set")]
    asset: i32,
    #[serde(default)]
    down: bool,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
pub struct IconTrack {
    samples: Vec<Sample>,
    clicks: Vec<Click>,
    assets: Vec<Arc<Asset>>,
}
impl IconTrack {
    /// Build a shape-only projection without copying event labels or
    /// materializing a second sidecar document. Source indices stay stable.
    pub fn from_parts<'a>(
        samples: impl IntoIterator<Item = (f64, f32, f32, &'a str, bool, i32)>,
        clicks: Vec<Click>,
        assets: Vec<Arc<Asset>>,
    ) -> Result<Self, String> {
        let samples = samples
            .into_iter()
            .map(|(time, x, y, shape, down, asset)| Sample {
                time,
                x,
                y,
                shape: canonical_role(shape),
                down,
                asset,
            })
            .collect();
        let result = Self {
            samples,
            clicks,
            assets,
        };
        result.validate()?;
        Ok(result)
    }
    /// Validate the shape and asset projection before using imported sidecar data.
    /// This is separate from in-memory resolution, which supports missing assets.
    pub fn validate(&self) -> Result<(), String> {
        let in_range = |x: f32, y: f32| (0.0..=1.).contains(&x) && (0.0..=1.).contains(&y);
        if self.assets.len() > 512
            || self.samples.iter().any(|s| {
                s.asset < -1
                    || s.asset >= self.assets.len() as i32
                    || !(s.time >= 0. && s.time.is_finite())
                    || !in_range(s.x, s.y)
            })
            || self
                .clicks
                .iter()
                .any(|c| !(c.time >= 0. && c.time.is_finite()) || !in_range(c.x, c.y))
            || !self.samples.is_sorted_by(|a, b| a.time <= b.time)
            || !self.clicks.is_sorted_by(|a, b| a.time <= b.time)
        {
            return Err("无效的光标图标轨迹".into());
        }
        validate_images(self.assets.iter().map(|a| &**a), 16 * 1024 * 1024)
    }
    fn resolve(&self, style: &Style, sample: Sample) -> Option<Icon> {
        let family = style.family();
        let png = self.assets.get(sample.asset as usize);
        let basic = Icon {
            origin: Origin::Main,
            shape: "arrow",
            style: family,
            asset: None,
            source_edge: 0,
        };
        let shape = sample.shape.0;
        match shape {
            "hidden" => None,
            "arrow" | "text" | "hand" => {
                if style.original_primary && style.use_real && png.is_some() {
                    Some(Icon {
                        shape,
                        style: "system",
                        asset: png.cloned(),
                        ..basic
                    })
                } else {
                    Some(Icon { shape, ..basic })
                }
            }
            "status" => Some(basic),
            "custom" => {
                if let Some(asset) = png {
                    if let Some(item) = style
                        .library
                        .iter()
                        .find(|r| r.fingerprint.eq_ignore_ascii_case(&asset.png.fingerprint))
                    {
                        return Some(Icon {
                            origin: Origin::Library,
                            shape,
                            style: "png",
                            asset: Some(item.image.clone()),
                            source_edge: asset.width.max(asset.height),
                        });
                    }
                    if style.use_real {
                        return Some(Icon {
                            origin: Origin::Captured,
                            shape,
                            style: "png",
                            asset: png.cloned(),
                            source_edge: 0,
                        });
                    }
                }
                Some(basic)
            }
            _ => Some(Icon {
                origin: Origin::Library,
                shape,
                ..basic
            }),
        }
    }
    fn index(&self, t: f64) -> usize {
        self.samples
            .partition_point(|p| p.time <= t)
            .saturating_sub(1)
    }
    pub fn compile<'a>(&'a self, style: &'a Style, clip: Clip) -> Shapes<'a> {
        let mut changes: Vec<(f64, Option<Icon>)> = vec![];
        if !self.samples.is_empty() && style.filter_changes {
            let mut first = self.index(clip.input);
            let mut start = clip.input;
            let mut click = self.clicks.partition_point(|v| v.time < start);
            let mut last = self.resolve(style, self.samples[first]);
            loop {
                let mut pressed = first > 0
                    && self.samples[first].time > clip.input
                    && self.samples[first].down
                    && !self.samples[first - 1].down;
                let mut moving = false;
                let origin = self.samples[first];
                let mut end = first + 1;
                let mut next = None;
                while end < self.samples.len() && self.samples[end].time < clip.out {
                    let s = self.samples[end];
                    let prev = self.samples[end - 1];
                    if s.shape != prev.shape || s.asset != prev.asset {
                        let resolved = self.resolve(style, s);
                        if resolved != last {
                            next = Some(resolved);
                            break;
                        }
                    }
                    pressed |= s.down && !prev.down;
                    let dx = (s.x - origin.x) * 1920.;
                    let dy = (s.y - origin.y) * 1080.;
                    moving |= dx * dx + dy * dy > 36.;
                    end += 1;
                }
                let until = if next.is_some() {
                    self.samples[end].time
                } else {
                    clip.out
                };
                while click < self.clicks.len() && self.clicks[click].time < start {
                    click += 1;
                }
                let clicked = pressed || self.clicks.get(click).is_some_and(|v| v.time < until);
                let dwell = if moving { 0.16 } else { 0.08 };
                let previous = changes.last().map(|x| &x.1);
                if previous != Some(&last)
                    && (previous.is_none_or(Option::is_none)
                        || last.is_none()
                        || clicked
                        || until - start >= dwell * clip.speed)
                {
                    changes.push((start, last));
                }
                let Some(value) = next else {
                    break;
                };
                last = value;
                first = end;
                start = until;
            }
        }
        Shapes {
            track: self,
            style,
            changes,
        }
    }
}
/// A plan borrows both immutable inputs. Recompile on track, clip or style edits.
pub struct Shapes<'a> {
    track: &'a IconTrack,
    style: &'a Style,
    changes: Vec<(f64, Option<Icon>)>,
}
impl Shapes<'_> {
    /// Detach the accepted changes for one continuous clip. Unfiltered
    /// samples are resolved directly and need no persistent plan.
    pub fn into_owned(self) -> Option<Vec<(f64, Option<Icon>)>> {
        self.style.filter_changes.then_some(self.changes)
    }
    pub fn at(&self, time: f64) -> Option<Icon> {
        if self.track.samples.is_empty() {
            return None;
        }
        if !self.style.filter_changes {
            return self
                .track
                .resolve(self.style, self.track.samples[self.track.index(time)]);
        }
        let i = self
            .changes
            .partition_point(|v| v.0 <= time)
            .saturating_sub(1);
        self.changes[i].1.clone()
    }
}

// Check the PNG envelope and declared dimensions before any pixel allocation.
// The actual decoder is still responsible for checksums and compressed data.
fn valid_png(a: &Asset) -> bool {
    let png = &a.png.png;
    if !(57..=2 * 1024 * 1024).contains(&png.len())
        || &png[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"
        || png[16..20] != a.width.to_be_bytes()
        || png[20..24] != a.height.to_be_bytes()
    {
        return false;
    }
    let mut data = &png[33..];
    let mut image = false;
    while data.len() >= 12 {
        let size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        if size > data.len() - 12 {
            return false;
        }
        match &data[4..8] {
            b"IHDR" => return false,
            b"IDAT" if size > 0 => image = true,
            b"IEND" => return image && size == 0 && data.len() == 12,
            _ => {}
        }
        data = &data[size + 12..];
    }
    false
}
fn validate_images<'a>(images: impl Iterator<Item = &'a Asset>, max: usize) -> Result<(), String> {
    let mut total = 0;
    let mut decoded = 0;
    for asset in images {
        if !(1..=512).contains(&asset.width)
            || !(1..=512).contains(&asset.height)
            || !(0..asset.width).contains(&asset.hot_x)
            || !(0..asset.height).contains(&asset.hot_y)
            || !valid_png(asset)
        {
            return Err("无效的光标图像或热点".into());
        }
        total += asset.png.png.len();
        decoded += asset.width * asset.height * 4;
        if total > max || decoded > 64 * 1024 * 1024 {
            return Err("光标图像超过容量限制".into());
        }
    }
    Ok(())
}
