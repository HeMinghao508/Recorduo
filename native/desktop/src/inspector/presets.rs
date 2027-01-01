//! PresetPanel. A checked editor revision identifies the immutable snapshot
//! for the life of the panel. Preview data deliberately excludes file names.
use super::{Host, Model};
use mio_core::{
    model::webcam::Track,
    preferences::{Preferences, Presets, Scene, Sounds, parse_color},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

fn default_name(suffix: &str, en: bool) -> String {
    format!("{} {suffix}", if en { "Preset" } else { "预设" })
}
fn title(key: &str, p: &Value, en: bool) -> String {
    if let Some(s) = p["Name"].as_str().filter(|s| !s.trim().is_empty()) {
        return s.to_owned();
    }
    key.strip_prefix("All")
        .map_or_else(|| key.to_owned(), |n| default_name(n, en))
}
fn name_key(name: &str) -> String {
    name.trim().to_uppercase()
}
fn next_key(styles: &Presets, en: bool) -> (String, String) {
    let list = styles.saved();
    let keys = list.iter().map(|(k, _)| *k).collect::<HashSet<_>>();
    let names = list
        .iter()
        .map(|(k, p)| name_key(&title(k, p, en)))
        .collect::<HashSet<_>>();
    for n in 1.. {
        let key = format!("All{n}");
        let name = default_name(&n.to_string(), en);
        if !keys.contains(key.as_str()) && !names.contains(&name_key(&name)) {
            return (key, name);
        }
    }
    unreachable!()
}
fn sounds(p: &Value) -> Option<Sounds> {
    Sounds::deserialize(&p["Sounds"]).ok().filter(Sounds::valid)
}
fn row(en: bool, key: &str, p: &Value, selected: bool) -> Value {
    let name = title(key, p, en);
    let scene = Scene::deserialize(&p["Scene"]).ok().map(|s| {
        let wallpaper = mio_scene::native::wallpaper_key(s.wallpaper.as_deref());
        json!({"background":s.background,"wallpaper":wallpaper,"aspect":s.aspect,"radius":s.radius,
            "color":parse_color(&s.color),"color2":parse_color(&s.color2),"border":s.border,
            "borderColor":s.border_color,"borderOpacity":s.border_opacity})
    });
    let webcam = &p["Webcam"];
    let camera = Track::style(webcam).ok().map(|c|{
            let place=c.fixed.unwrap_or_default();
            json!({"x":place.x,"y":place.y,"size":c.size.unwrap_or(place.size),
                "showSize":c.size.is_some()||c.fixed.is_some(),"margin":c.margin,"roundness":c.roundness})
        });
    json!({"key":key,"name":name,"default":selected,"framing":p["IncludesFraming"]==true,"scene":scene,"camera":camera,"sounds":sounds(p)})
}
fn settings(prefs: &Preferences, doc: &Model, en: bool) -> Value {
    let styles = &prefs.styles;
    let default = prefs.default_preset().map(|(key, _)| key);
    let (key, name) = next_key(styles, en);
    let rows: Vec<_> = styles.saved().into_iter().map(|(k, p)| row(en, k, p, default == Some(k))).collect();
    json!({"key":key,"name":name,"rows":rows,"sounds":sounds(&doc.metadata)})
}
const DUP: &str = "名称无效或已存在";
const SAVE: &str = "无法写入设置，原预设已保留。";
const STALE: &str = "预设已更新，请重新打开。";
fn write(prefs: &mut Preferences, doc: &Model, op: &str, v: &Value, en: bool) -> Result<(), String> {
    let key = v["key"].as_str().ok_or(STALE)?;
    if op == "default" {
        return prefs.set_default_preset(Some(key)).then_some(()).ok_or_else(|| STALE.into());
    }
    if op == "clear_default" {
        if prefs.default_preset().map(|(k, _)| k) != Some(key) {
            return Err(STALE.into());
        }
        prefs.set_default_preset(None);
        return Ok(());
    }
    if op == "delete" {
        let selected = prefs.default_preset().is_some_and(|(k, _)| k == key);
        if !prefs.styles.remove(key) {
            return Err(STALE.into());
        }
        if selected {
            prefs.set_default_preset(None);
        }
        return Ok(());
    }
    let styles = &mut prefs.styles;
    let list = styles.saved();
    let current = list.iter().find(|(k, _)| *k == key).map(|(_, p)| *p);
    let mut p = match (op, current) {
        ("save", None) if key == next_key(styles, en).0 => doc.take_style(""),
        ("update", Some(_)) => doc.take_style(""),
        ("rename", Some(old)) => old.clone(),
        _ => return Err(STALE.into()),
    };
    let name = if op == "update" {
        title(key, current.ok_or(STALE)?, en)
    } else {
        v["name"].as_str().unwrap_or("").trim().to_owned()
    };
    let cmp = name_key(&name);
    if name.trim().is_empty()
        || name.encode_utf16().count() > 28
        || name.chars().any(char::is_control)
        || list
            .iter()
            .any(|(k, item)| *k != key && name_key(&title(k, item, en)) == cmp)
    {
        return Err(DUP.into());
    }
    p["Name"] = json!(name);
    if op != "rename" {
        let max = list
            .iter()
            .map(|(_, p)| p["SavedOrder"].as_i64().unwrap_or(0))
            .max()
            .unwrap_or(0);
        p["SavedOrder"] = json!(max.checked_add(1).ok_or(SAVE)?);
    }
    styles.set(key.to_owned(), p)
}
impl Host {
    pub(super) fn preset_ops(
        &self,
        revision: u64,
        op: &str,
        value: &Value,
        en: bool,
    ) -> Result<Value, String> {
        let mut editor = self.editor.lock().map_err(|_| "工程忙")?;
        let e = editor
            .as_mut()
            .filter(|e| e.revision == revision)
            .ok_or("工程已更新")?;
        let doc = e.history.current().as_ref();
        let mut result = json!({});
        match op {
            "read" => result["settings"] = settings(&self.prefs()?, doc, en),
            "apply" => {
                let key = value["key"].as_str().ok_or(STALE)?;
                let prefs = self.prefs()?;
                let preset = prefs.styles.get(key).ok_or(STALE)?;
                let next = doc.apply_style(preset, false)?;
                e.commit(next);
                if e.revision != revision {
                    self.stop_frame();
                    result["session"] = e.session();
                }
            }
            "save" | "update" | "rename" | "delete" | "default" | "clear_default" => {
                result["settings"] = self
                    .update_prefs(|prefs| {
                        write(prefs, doc, op, value, en)?;
                        prefs.normalize();
                        Ok(settings(prefs, doc, en))
                    })
                    .map_err(|s| match s.as_str() {
                        DUP | STALE => s,
                        _ => SAVE.into(),
                    })?;
            }
            _ => return Err("无效预设操作".into()),
        }
        result["revision"] = json!(e.revision);
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::PathBuf, sync::Arc};

    fn host() -> Host {
        let mut h = crate::inspector::tests::fixture();
        h.home = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.local/oracle")
            .join(format!(
                "presets-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        h
    }
    fn command(h: &Host, op: &str, value: Value) -> Result<Value, String> {
        let revision = h.editor.lock().unwrap().as_ref().unwrap().revision;
        let r = h.inspect_look(revision, "presets", -1, op, &value, 0.)?;
        Ok(r["settings"].clone())
    }
    #[test]
    fn starter_is_editable_and_deleted_rows_do_not_return() {
        let h = host();
        let read = command(&h, "read", Value::Null).unwrap();
        assert_eq!(read["key"], "All1");
        assert_eq!(read["rows"].as_array().unwrap().len(), 1);
        assert_eq!(read["rows"][0]["key"], "Starter");
        assert_eq!(read["rows"][0]["name"], "默认01");
        assert_eq!(read["rows"][0]["default"], true);
        assert_eq!(read["rows"][0]["camera"]["size"], 0.25);
        assert_eq!(read["rows"][0]["camera"]["roundness"], json!(0.41f32));
        for op in ["apply", "delete", "rename", "update"] {
            assert_eq!(command(&h, op, json!({"key":null})).unwrap_err(), STALE);
        }
        command(&h, "rename", json!({"key":"Starter","name":"Studio"})).unwrap();
        let updated = command(&h, "update", json!({"key":"Starter"})).unwrap();
        assert_eq!(updated["rows"][0]["name"], "Studio");
        let empty = command(&h, "delete", json!({"key":"Starter"})).unwrap();
        assert_eq!(empty["rows"], json!([]));
        assert_eq!(empty["key"], "All1");
        assert_eq!(command(&h, "read", Value::Null).unwrap(), empty);
        assert_eq!(command(&h, "apply", json!({"key":"Starter"})).unwrap_err(), STALE);
    }
    #[test]
    fn chosen_default_follows_the_key_and_forgets_deleted_or_stale_entries() {
        let h = host();
        // A profile predating Starter has no implicit preset.
        h.update_prefs(|p| { *p = Preferences::default(); Ok(()) }).unwrap();
        let key = json!({"key":"All1"});
        let other = json!({"key":"All2"});
        let state = |v: &Value| v["rows"].as_array().unwrap().iter()
            .filter(|row| row["default"] == true)
            .map(|row| row["key"].clone()).collect::<Vec<_>>();
        assert_eq!(command(&h, "default", key.clone()).unwrap_err(), STALE);
        command(&h, "save", json!({"key":"All1","name":"A"})).unwrap();
        command(&h, "save", json!({"key":"All2","name":"B"})).unwrap();
        let first = command(&h, "default", key.clone()).unwrap();
        assert_eq!(state(&first), [json!("All1")]);
        assert_eq!(first["rows"][0]["key"], "All2");
        let edited = command(&h, "rename", json!({"key":"All1","name":"C"})).unwrap();
        assert_eq!(state(&edited), [json!("All1")]);
        let updated = command(&h, "update", key.clone()).unwrap();
        assert_eq!(state(&updated), [json!("All1")]);
        assert_eq!(updated["rows"][0]["key"], "All1");
        command(&h, "default", other.clone()).unwrap();
        assert_eq!(command(&h, "clear_default", key.clone()).unwrap_err(), STALE);
        assert_eq!(state(&command(&h, "read", Value::Null).unwrap()), [json!("All2")]);
        assert!(state(&command(&h, "clear_default", other).unwrap()).is_empty());
        command(&h, "default", key.clone()).unwrap();
        command(&h, "delete", key).unwrap();
        let reused = command(&h, "save", json!({"key":"All1","name":"C"})).unwrap();
        assert!(state(&reused).is_empty());
        assert!(h.prefs().unwrap().default_preset().is_none());
    }
    #[test]
    fn saved_names_slots_order_and_failed_write_preserve_existing_presets() {
        let h = host();
        h.update_prefs(|p| {
            *p = Default::default();
            Ok(())
        }).unwrap();
        assert_eq!(command(&h, "read", Value::Null).unwrap()["rows"], json!([]));
        for bad in [
            "",
            "  ",
            "foo\tbar",
            "abc12345678901234567890123456",
            "😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀",
        ] {
            assert_eq!(
                command(&h, "save", json!({"key":"All1","name":bad})).unwrap_err(),
                DUP
            )
        }
        let s = command(&h, "save", json!({"key":"All1","name":"  预设 2  "})).unwrap();
        assert_eq!(s["rows"][0]["name"], "预设 2");
        assert_eq!(s["key"], "All3");
        let s = command(&h, "save", json!({"key":"All3","name":"No Padding"})).unwrap();
        assert_eq!(s["rows"][0]["key"], "All3");
        assert_eq!(s["rows"].as_array().unwrap().len(), 2);
        for alt in ["NO PADDING", " No padding "] {
            assert_eq!(
                command(&h, "rename", json!({"key":"All1","name":alt})).unwrap_err(),
                DUP
            )
        }
        let s = command(&h, "rename", json!({"key":"All1","name":"无留白"})).unwrap();
        assert_eq!(s["rows"][1]["name"], "无留白");
        let s = command(&h, "rename", json!({"key":"All1","name":"Focus"})).unwrap();
        assert_eq!(s["rows"][1]["name"], "Focus");
        assert_eq!(
            command(&h, "rename", json!({"key":"All3","name":"fOcUs"})).unwrap_err(),
            DUP
        );
        let s = command(&h, "update", json!({"key":"All1"})).unwrap();
        assert_eq!(s["rows"][0]["name"], "Focus");
        use std::os::windows::fs::OpenOptionsExt;
        let file = h.profile().join("preferences.json");
        let bytes = std::fs::read(&file).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert_eq!(
            command(&h, "delete", json!({"key":"All1"})).unwrap_err(),
            SAVE
        );
        drop(lock);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert_eq!(command(&h, "read", Value::Null).unwrap(), s);
        let s = command(&h, "delete", json!({"key":"All3"})).unwrap();
        assert_eq!(s["rows"][0]["name"], "Focus");
        assert_eq!(s["rows"].as_array().unwrap().len(), 1);
        assert!(command(&h, "save", json!({"key":"All1","name":"Forged"})).is_err());
        let e = h.editor.lock().unwrap();
        assert!(!e.as_ref().unwrap().history.can_undo());
    }
    #[test]
    fn preview_never_exposes_resources_and_applying_is_a_single_undo() {
        let h = host();
        let (old, revision) = {
            let e = h.editor.lock().unwrap();
            let e = e.as_ref().unwrap();
            (e.history.current().clone(), e.revision)
        };
        h.update_prefs(|p| {
            p.styles.set("All2".into(),json!({
            "Scene":{"Background":"wallpaper","Wallpaper":"../foreign","ImagePath":"secret.jpg"},
            "Cursor":{"Library":["secret.cur"]},"Webcam":{"Path":"secret.mp4","Roundness":10},
            "Sounds":{"MouseVolume":9}
        }))
        })
        .unwrap();
        let s = h
            .inspect_look(revision, "presets_en", -1, "read", &Value::Null, 0.)
            .unwrap();
        assert!(!s.to_string().contains("secret"));
        assert!(!s.to_string().contains("foreign"));
        let row = s["settings"]["rows"].as_array().unwrap().iter()
            .find(|row| row["key"] == "All2").unwrap();
        assert_eq!(row["name"], "Preset 2");
        assert!(row["camera"].is_null() && row["sounds"].is_null());
        let applied = h
            .inspect_look(revision, "presets", -1, "apply", &json!({"key":"Starter"}), 0.)
            .unwrap();
        assert_eq!(applied["session"]["revision"], revision + 1);
        assert!(
            h.inspect_look(
                revision,
                "presets",
                -1,
                "delete",
                &json!({"key":"All2"}),
                0.
            )
            .is_err()
        );
        let mut lock = h.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let new = e.history.current();
        assert_eq!(new.metadata["Scene"]["Padding"].as_f64(), Some(0.));
        for k in ["Source", "Pointer", "SystemAudio", "Keyboard"] {
            assert_eq!(old.metadata[k], new.metadata[k])
        }
        e.edit("undo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(e.history.current(), &old));
    }
}
