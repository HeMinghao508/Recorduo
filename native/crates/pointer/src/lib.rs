//! Version 1 .miopointer and embedded project cursor library.
//! This crate does not read from the desktop or open capture devices.
mod assets;
mod stream;
pub use assets::{CursorAsset, CursorReplacement, read_library, replace_library, validate_library};
pub use stream::{budget, load, save};

use serde::{Deserialize, Deserializer, Serialize, de::Visitor};
use std::{borrow::Cow, fmt};

// JSON in the original format accepts named records only. Serde's default
// struct reader also accepts positional arrays, which could turn malformed
// entries such as an empty array into a valid default pointer sample.
struct Object<T>(T);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Record<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Record<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a named record")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(Record(std::marker::PhantomData))
    }
}

fn records<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Vec::<Object<T>>::deserialize(d)?
        .into_iter()
        .map(|o| o.0)
        .collect())
}
fn optional_records<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Vec<T>>, D::Error> {
    Ok(Option::<Vec<Object<T>>>::deserialize(d)?
        .map(|items| items.into_iter().map(|o| o.0).collect()))
}

static SHAPES: [&str; 15] = [
    "arrow",
    "text",
    "busy",
    "cross",
    "up",
    "sizenwse",
    "sizenesw",
    "sizewe",
    "sizens",
    "sizeall",
    "forbidden",
    "hand",
    "help",
    "custom",
    "hidden",
];

fn shape<'de, D: Deserializer<'de>>(d: D) -> Result<Cow<'static, str>, D::Error> {
    struct Shape;
    impl Visitor<'_> for Shape {
        type Value = Cow<'static, str>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("cursor shape")
        }
        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
            // A fixed vocabulary can be shared. Never intern external text.
            Ok(match SHAPES.iter().find(|&&s| s == value) {
                Some(s) => Cow::Borrowed(*s),
                None => Cow::Owned(value.to_owned()),
            })
        }
    }
    d.deserialize_str(Shape)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PointerSample {
    pub time: f64,
    pub x: f32,
    pub y: f32,
    #[serde(deserialize_with = "shape")]
    pub shape: Cow<'static, str>,
    pub down: bool,
    pub asset: i32,
}

impl Default for PointerSample {
    fn default() -> Self {
        Self {
            time: 0.,
            x: 0.,
            y: 0.,
            shape: Cow::Borrowed(SHAPES[0]),
            down: false,
            asset: -1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ClickEvent {
    pub time: f64,
    pub x: f32,
    pub y: f32,
    pub button: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct KeyEvent {
    #[serde(default)]
    pub time: f64,
    pub text: String,
}

/// Anonymous source timestamp with an optional normalized caret. No key identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct TypingPoint {
    pub time: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PointerTrack {
    #[serde(deserialize_with = "records")]
    pub samples: Vec<PointerSample>,
    #[serde(deserialize_with = "records")]
    pub clicks: Vec<ClickEvent>,
    #[serde(deserialize_with = "records")]
    pub keys: Vec<KeyEvent>,
    #[serde(deserialize_with = "optional_records")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_keys: Option<Vec<KeyEvent>>,
    #[serde(deserialize_with = "optional_records")]
    /// None is a legacy track. Some([]) records that classification ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typing: Option<Vec<TypingPoint>>,
    #[serde(default)]
    pub taps: Vec<f64>,
    #[serde(default, deserialize_with = "assets::track_assets")]
    pub assets: Vec<CursorAsset>,
}

fn position(x: f32, y: f32) -> bool {
    (0.0..=1.).contains(&x) && (0.0..=1.).contains(&y)
}

fn ordered<T>(items: &[T], time: impl Fn(&T) -> f64) -> bool {
    let mut previous = 0.;
    items.iter().all(|item| {
        let t = time(item);
        let ok = t.is_finite() && t >= previous;
        previous = t;
        ok
    })
}

impl PointerTrack {
    pub fn displayed_keys(&self, show_all_keys: bool) -> &[KeyEvent] {
        if show_all_keys && let Some(keys) = self.display_keys.as_deref().filter(|k| !k.is_empty())
        {
            return keys;
        }
        &self.keys
    }

    pub fn validate(&self) -> Result<(), String> {
        assets::validate_assets(&self.assets)?;
        self.validate_events()
    }
    fn validate_events(&self) -> Result<(), String> {
        if !ordered(&self.samples, |s| s.time)
            || !ordered(&self.clicks, |c| c.time)
            || !ordered(&self.keys, |k| k.time)
            || !ordered(&self.taps, |t| *t)
            || self
                .samples
                .iter()
                .any(|s| !position(s.x, s.y) || s.asset < -1 || s.asset >= self.assets.len() as i32)
            || self.clicks.iter().any(|c| !position(c.x, c.y))
        {
            return Err("指针轨道的时间、坐标或资源索引无效".into());
        }
        if let Some(points) = &self.typing
            && (!ordered(points, |p| p.time)
                || points.iter().any(|p| match (p.x, p.y) {
                    (None, None) => false,
                    (Some(x), Some(y)) => !position(x, y),
                    _ => true,
                }))
        {
            return Err("匿名输入时间或插入点坐标无效".into());
        }
        if let Some(labels) = &self.display_keys
            && (!ordered(labels, |k| k.time)
                || labels
                    .iter()
                    .any(|k| !(1..=256).contains(&k.text.encode_utf16().take(257).count())))
        {
            return Err("演示标签时间或长度无效".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
