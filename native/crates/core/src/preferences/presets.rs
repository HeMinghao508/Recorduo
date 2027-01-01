//! Preserve insertion order for tied legacy presets, even if serde_json's
//! default Value maps sort by key. A replacement does not move a key.
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{MapAccess, Visitor},
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, Default)]
pub struct Presets(Vec<(String, Value)>);
impl Serialize for Presets {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.0.iter().map(|(k, v)| (k, v)))
    }
}
impl<'de> Deserialize<'de> for Presets {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = Presets;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "style dictionary")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Presets, M::Error> {
                let mut indices = HashMap::<String, usize>::new();
                let mut list: Vec<(String, Value)> = vec![];
                while let Some((key, value)) = map.next_entry::<String, Value>()? {
                    if !value.is_object() && !value.is_null() {
                        return Err(serde::de::Error::custom("invalid preset"));
                    }
                    if let Some(&index) = indices.get(&key) {
                        list[index].1 = value;
                    } else {
                        indices.insert(key.clone(), list.len());
                        list.push((key, value));
                    }
                }
                Ok(Presets(list))
            }
        }
        d.deserialize_map(Entries)
    }
}
pub const RATIOS: [(&str, f64); 7] = [
    ("16:9", 16. / 9.),
    ("16:10", 1.6),
    ("4:3", 4. / 3.),
    ("1:1", 1.),
    ("9:16", 9. / 16.),
    ("4:5", 0.8),
    ("21:9", 21. / 9.),
];
impl Presets {
    // Unlike the generated AllN keys this key is never reused after deletion.
    // Only first-run preferences get a copy. Loading or normalizing a saved
    // profile must not add it back.
    pub(super) const STARTER: &str = "Starter";
    pub(super) fn new_user() -> Self {
        let value = serde_json::from_str(include_str!("starter.json")).expect("starter preset");
        Self(vec![(Self::STARTER.to_owned(), value)])
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, value)| value)
    }
    pub fn starter(&self) -> Option<&Value> {
        self.get(Self::STARTER)
    }
    pub(super) fn legacy_default_key(&self) -> Option<String> {
        let mut named = self.0.iter().filter(|(_, style)| style["Name"] == "默认");
        let (key, _) = named.next()?;
        named.next().is_none().then(|| key.clone())
    }
    pub fn saved(&self) -> Vec<(&str, &Value)> {
        let mut sorted = self
            .0
            .iter()
            .rev()
            .map(|(k, v)| (k.as_str(), v))
            .collect::<Vec<_>>();
        sorted.sort_by_key(|(_, v)| std::cmp::Reverse(v["SavedOrder"].as_i64().unwrap_or(0)));
        sorted
    }
    pub fn remove(&mut self, key: &str) -> bool {
        let count = self.0.len();
        self.0.retain(|(k, _)| k != key);
        self.0.len() != count
    }
    pub fn set(&mut self, key: String, value: Value) -> Result<(), String> {
        if !value.is_object() {
            return Err("无效的样式".into());
        }
        if let Some((_, v)) = self.0.iter_mut().find(|(k, _)| *k == key) {
            *v = value;
        } else {
            self.0.push((key, value));
        }
        Ok(())
    }
    pub(super) fn normalize(&mut self) {
        self.0.retain(|(_, v)| v.is_object());
        for (_, v) in &mut self.0 {
            let s = &v["Scene"];
            if v["IncludesFraming"] == true
                || !s.is_object()
                || !s["CropAspect"].is_null()
                || ["Aspect", "CropLeft", "CropRight", "CropTop", "CropBottom"]
                    .iter()
                    .any(|key| s.get(*key).is_some_and(|n| n.as_f64() != Some(0.)))
            {
                continue;
            }
            let name = v["Name"]
                .as_str()
                .unwrap_or("")
                .trim()
                .replace(['：', '比'], ":");
            if let Some((_, ratio)) = RATIOS.iter().find(|(key, _)| *key == name) {
                v["IncludesFraming"] = json!(true);
                v["Scene"]["Aspect"] = json!(ratio);
                v["Scene"]["CropAspect"] = json!(ratio);
            }
        }
    }
}
