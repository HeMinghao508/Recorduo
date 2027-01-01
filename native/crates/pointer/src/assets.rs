use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{Error, SeqAccess, Visitor},
};
use serde_json::Value;
use std::{collections::HashSet, fmt};

const MIB: usize = 1024 * 1024;
const LIBRARY: (usize, usize) = (64, 6 * MIB);
const TRACK: (usize, usize) = (512, 16 * MIB);
const MAX_PNG: usize = 2 * MIB;
const MAX_DECODED: usize = 64 * MIB;

fn read_png<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    struct Png;
    impl Visitor<'_> for Png {
        type Value = Vec<u8>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("base64 PNG")
        }
        fn visit_str<E: Error>(self, s: &str) -> Result<Vec<u8>, E> {
            if s.len() > MAX_PNG.div_ceil(3) * 4 {
                return Err(E::custom("oversized PNG"));
            }
            let data = STANDARD
                .decode(s)
                .map_err(|_| E::custom("invalid base64"))?;
            if !(57..=MAX_PNG).contains(&data.len()) {
                return Err(E::custom("invalid PNG size"));
            }
            Ok(data)
        }
    }
    d.deserialize_str(Png)
}
fn write_png<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&STANDARD.encode(bytes))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CursorAsset {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub hot_x: u32,
    #[serde(default)]
    pub hot_y: u32,
    #[serde(deserialize_with = "read_png", serialize_with = "write_png")]
    pub png: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CursorReplacement {
    pub fingerprint: String,
    pub image: CursorAsset,
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().unwrap())
}

/// Match the original pre-decode framing checks. The pixel decoder is still
/// responsible for validating compressed image data and chunk checksums.
fn png_matches(image: &CursorAsset) -> bool {
    let data = &image.png;
    if !(57..=MAX_PNG).contains(&data.len())
        || &data[..8] != b"\x89PNG\r\n\x1a\n"
        || word(&data[8..]) != 13
        || &data[12..16] != b"IHDR"
        || word(&data[16..]) != image.width
        || word(&data[20..]) != image.height
    {
        return false;
    }
    let mut rest = &data[33..];
    let mut seen_data = false;
    while rest.len() >= 12 {
        let n = word(rest) as usize;
        if n > rest.len() - 12 {
            return false;
        }
        match &rest[4..8] {
            b"IHDR" => return false,
            b"IDAT" if n != 0 => seen_data = true,
            b"IEND" => return seen_data && n == 0 && rest.len() == 12,
            _ => {}
        }
        rest = &rest[n + 12..];
    }
    false
}

#[derive(Default)]
struct Totals {
    count: usize,
    bytes: usize,
    decoded: usize,
}
impl Totals {
    fn add(&mut self, img: &CursorAsset, limits: (usize, usize)) -> Result<(), &'static str> {
        if !(1..=512).contains(&img.width)
            || !(1..=512).contains(&img.height)
            || img.hot_x >= img.width
            || img.hot_y >= img.height
            || !png_matches(img)
        {
            return Err("光标图像尺寸、热点或 PNG 结构无效");
        }
        self.count += 1;
        self.bytes += img.png.len();
        self.decoded += (img.width * img.height * 4) as usize;
        if self.count > limits.0 || self.bytes > limits.1 || self.decoded > MAX_DECODED {
            return Err("光标素材超过数量或内存上限");
        }
        Ok(())
    }
}

pub(super) fn validate_assets(items: &[CursorAsset]) -> Result<(), String> {
    let mut total = Totals::default();
    for asset in items {
        total.add(asset, TRACK)?;
    }
    Ok(())
}

/// Enforce cumulative asset limits while reading. A malicious array is never
/// fully accumulated before checking the decoded or encoded byte budget.
pub(super) fn track_assets<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<CursorAsset>, D::Error> {
    struct Assets;
    impl<'de> Visitor<'de> for Assets {
        type Value = Vec<CursorAsset>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("cursor assets")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
            let mut items = Vec::new();
            let mut total = Totals::default();
            while let Some(super::Object(next)) =
                list.next_element::<super::Object<CursorAsset>>()?
            {
                total.add(&next, TRACK).map_err(A::Error::custom)?;
                items.push(next);
            }
            Ok(items)
        }
    }
    d.deserialize_seq(Assets)
}

fn check_fingerprints(entries: &[CursorReplacement]) -> Result<(), String> {
    if entries.len() > LIBRARY.0 {
        return Err("光标库条目过多".into());
    }
    let mut ids = HashSet::new();
    for item in entries {
        let id = &item.fingerprint;
        if id.len() != 64
            || !id.bytes().all(|c| c.is_ascii_hexdigit())
            || !ids.insert(id.to_ascii_lowercase())
        {
            return Err("光标指纹无效或重复".into());
        }
    }
    Ok(())
}

pub fn read_library(doc: &Value) -> Result<Vec<CursorReplacement>, String> {
    let project = doc.as_object().ok_or("工程结构无效")?;
    let Some(cursor) = project.get("Cursor") else {
        return Ok(vec![]);
    };
    let Some(library) = cursor.as_object().ok_or("光标样式无效")?.get("Library") else {
        return Ok(vec![]);
    };
    let entries = library.as_array().ok_or("光标库格式无效")?;
    if entries.len() > LIBRARY.0 {
        return Err("光标库条目过多".into());
    }
    let mut items = Vec::with_capacity(entries.len());
    let mut total = Totals::default();
    for entry in entries {
        if !entry.is_object() || !entry["Image"].is_object() {
            return Err("无效的光标库条目".into());
        }
        let asset = CursorReplacement::deserialize(entry).map_err(|_| "无效的光标库条目")?;
        total.add(&asset.image, LIBRARY)?;
        items.push(asset);
    }
    check_fingerprints(&items)?;
    Ok(items)
}

pub fn validate_library(doc: &Value) -> Result<(), String> {
    read_library(doc).map(drop)
}

/// Only mutate the selected property after validating and serializing the
/// entire candidate. All other style fields remain owned by the host.
pub fn replace_library(doc: &mut Value, library: &[CursorReplacement]) -> Result<(), String> {
    check_fingerprints(library)?;
    let mut total = Totals::default();
    for item in library {
        total.add(&item.image, LIBRARY)?;
    }
    let data = serde_json::to_value(library).map_err(|_| "光标库写入失败")?;
    let cursor = doc
        .as_object_mut()
        .ok_or("工程结构无效")?
        .entry("Cursor")
        .or_insert_with(|| Value::Object(Default::default()));
    cursor
        .as_object_mut()
        .ok_or("光标样式无效")?
        .insert("Library".to_owned(), data);
    Ok(())
}
