//! Presentation snapshots. Only explicit styling is transferred, never file references.
use super::{Preferences, Scene, Shortcuts, Sounds, normalize_project};
use crate::{model::Model, motion::Motion};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
fn project_fields(src: &Value, keys: &[&str]) -> Value {
    let mut fields = json!({});
    for &k in keys {
        if let Some(value) = src.get(k) {
            fields[k] = value.clone()
        }
    }
    fields
}
const WEBCAM: &[&str] = &[
    "Margin",
    "Roundness",
    "Outline",
    "Mirror",
    "PhysicalShadow",
    "AvoidCursor",
    "Shrink",
    "Blur",
    "LightAngle",
    "Softness",
    "Shadow",
    "Fixed",
    "Size",
];
const CURSOR: &[&str] = &[
    "Style",
    "Shadow",
    "Size",
    "Smooth",
    "Blur",
    "Effect",
    "OpticalStrength",
    "OpticalRange",
    "FilterChanges",
    "HideWhileTyping",
    "LoopCursor",
    "Sharpness",
    "Press",
    "PressDurationMs",
    "DragReleaseScale",
    "Sway",
];
impl Model {
    pub fn take_style(&self, name: &str) -> Value {
        let d = &self.metadata;
        let mut scene = json!(Scene::from_model(self).unwrap_or_default());
        scene["ImagePath"] = Value::Null;
        let mut cursor = project_fields(&d["Cursor"], CURSOR);
        for (k, v) in [
            ("Library", json!([])),
            ("ShowKeys", json!(false)),
            ("UseReal", json!(false)),
            ("OriginalPrimary", json!(false)),
            ("Visible", json!(true)),
        ] {
            cursor[k] = v
        }
        let mut shortcut = d["Shortcuts"].clone();
        if let Some(s) = shortcut.as_object_mut() {
            s.remove("SuppressMotionBlur");
        }
        let webcam = if !d["Webcam"].is_null() {
            project_fields(&d["Webcam"], WEBCAM)
        } else if !d["PendingWebcamStyle"].is_null() {
            project_fields(&d["PendingWebcamStyle"], WEBCAM)
        } else {
            Value::Null
        };
        json!({"Name":name,"IncludesFraming":true,"Scene":scene,"Cursor":cursor,"Camera":d["Camera"],"Captions":d["CaptionStyle"],"Sounds":d["Sounds"],"Shortcuts":shortcut,"Webcam":webcam,"WebcamBorder":webcam["Outline"],"Voice":d["Microphone"]["Voice"]})
    }
    pub fn apply_style(&self, p: &Value, automatic: bool) -> Result<Self, String> {
        if !p.is_object() {
            return Err("无效的预设".into());
        }
        let mut m = self.clone();
        if let Some(s) = p.get("Scene").filter(|v| v.is_object()) {
            let src = Scene::deserialize(s).map_err(|e| e.to_string())?;
            let mut dest = Scene::from_model(self)?;
            if src.background != "image" {
                dest.background = src.background.clone();
                dest.image_path = None;
            }
            if src.background == "wallpaper" {
                dest.wallpaper = src.wallpaper.clone()
            }
            if p["IncludesFraming"] == true
                && src.valid_crop()
                && (src.aspect == 0. || (0.05..=20.).contains(&src.aspect))
            {
                let fitted = src.fit_crop(self.width as f64 / self.height as f64);
                if fitted.valid_crop() {
                    dest.aspect = fitted.aspect;
                    m = m.with_crop(&fitted)?;
                }
            }
            m = m.with_layout(dest.aspect, src.padding)?;
            let d = &mut Arc::make_mut(&mut m.metadata)["Scene"];
            let mut values = json!(src);
            for k in [
                "CropAspect",
                "CropLeft",
                "CropRight",
                "CropTop",
                "CropBottom",
                "Aspect",
                "Padding",
            ] {
                values.as_object_mut().unwrap().remove(k);
            }
            values["ImagePath"] = json!(dest.image_path);
            values["Background"] = json!(dest.background);
            values["Wallpaper"] = json!(dest.wallpaper);
            for (k, v) in values.as_object().unwrap() {
                d[k] = v.clone()
            }
        }
        if p["Webcam"].is_object() {
            if let Ok(next) = m.with_webcam_style(&project_fields(&p["Webcam"], WEBCAM), automatic)
            {
                m = next
            }
        } else if p["Webcam"].is_null()
            && p["WebcamBorder"].is_object()
            && m.metadata["Webcam"].is_object()
        {
            Arc::make_mut(&mut m.metadata)["Webcam"]["Outline"] = p["WebcamBorder"].clone()
        }
        let d = Arc::make_mut(&mut m.metadata);
        for (from, to) in [("Camera", "Camera"), ("Captions", "CaptionStyle")] {
            if p[from].is_object() {
                d[to] = p[from].clone()
            }
        }
        if Sounds::deserialize(&p["Sounds"]).is_ok_and(|s| s.valid()) {
            d["Sounds"] = p["Sounds"].clone()
        }
        if Shortcuts::deserialize(&p["Shortcuts"]).is_ok_and(|s| s.valid()) {
            d["Shortcuts"] = p["Shortcuts"].clone()
        }
        let voice = &p["Voice"];
        if d["Microphone"].is_object()
            && voice.is_object()
            && voice.get("Enabled").is_none_or(Value::is_boolean)
            && voice
                .get("Strength")
                .is_none_or(|n| n.as_f64().is_some_and(|x| (0.0..=1.).contains(&x)))
        {
            d["Microphone"]["Voice"] = project_fields(voice, &["Enabled", "Strength"])
        }
        if p["Cursor"].is_object() {
            let mut new = project_fields(&p["Cursor"], CURSOR);
            for (k, fallback) in [
                ("Visible", json!(true)),
                ("UseReal", json!(true)),
                ("OriginalPrimary", json!(false)),
                ("ShowKeys", json!(false)),
                ("Library", json!([])),
            ] {
                new[k] = d["Cursor"].get(k).cloned().unwrap_or(fallback);
            }
            d["Cursor"] = new;
        }
        normalize_project(&m)
    }
}
impl Preferences {
    pub fn apply_new(&self, project: &Model, recording: bool) -> Result<Model, String> {
        let mode = Motion::from(self.motion as i64);
        if !recording && !self.use_default_preset {
            return project.with_motion(mode);
        }
        let Some((_, preset)) = self.default_preset() else {
            return if self.motion_overridden {
                project.with_motion(mode)
            } else {
                Ok(project.clone())
            };
        };
        let styled = project.apply_style(preset, true)?;
        if self.motion_overridden {
            styled.with_motion(mode)
        } else {
            Ok(styled)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};
    use std::sync::LazyLock;
    static BUILTINS: LazyLock<Value> =
        LazyLock::new(|| serde_json::from_str(include_str!("builtins.json")).unwrap());
    fn base() -> Model {
        Model::parse(json!({"Source":"signal.mp4","SourceDuration":5,"Clips":[{"In":0,"Out":5,"Speed":1}],"Fps":60,"Width":1920,"Height":1080})).unwrap()
    }
    #[test]
    fn verified_defaults() {
        let reference: Value = serde_json::from_slice(
            &fs::read(
                PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("builtins.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(&*BUILTINS, &reference);
        for (name, recording) in [("ordinary", false), ("record", true)] {
            let expected = &reference[name];
            let a = base().apply_style(expected, true).unwrap();
            assert_eq!(&a.metadata["PendingWebcamStyle"], &expected["Webcam"]);
            let expected_track: crate::model::webcam::Track =
                serde_json::from_value(expected["Webcam"].clone()).unwrap();
            let actual_track: crate::model::webcam::Track =
                serde_json::from_value(crate::model::webcam::import_style(recording)).unwrap();
            assert_eq!(format!("{expected_track:?}"), format!("{actual_track:?}"));
            assert_eq!(
                Scene::from_model(&a).unwrap(),
                Scene::deserialize(&expected["Scene"]).unwrap()
            );
            for k in ["Motion", "SafeArea", "Tuning"] {
                assert_eq!(a.metadata["Camera"][k], expected["Camera"][k])
            }
            assert_eq!(a.metadata["Cursor"]["Smooth"], expected["Cursor"]["Smooth"]);
            assert!(a.visual[0].is_empty());
            assert!(a.metadata["Cursor"]["UseReal"] == true);
        }
    }
    #[test]
    fn starter_is_a_saved_editable_style_and_stays_deleted() {
        let mut prefs = Preferences::load(None);
        let entries = prefs.styles.saved();
        assert_eq!(entries.len(), 1);
        let (key, starter) = entries[0];
        assert_eq!(starter["Name"], "默认01");
        assert_eq!(prefs.default_preset(), Some((key, starter)));
        assert_eq!(prefs.webcam.size, 0.25);
        assert_eq!(prefs.webcam_margin, 25.);
        assert_eq!(prefs.webcam_roundness, 0.41);
        assert!(starter["Scene"]["ImagePath"].is_null());
        assert_eq!(starter["Cursor"]["Library"], json!([]));
        for recording in [true, false] {
            let applied = prefs.apply_new(&base(), recording).unwrap();
            assert_eq!(applied.metadata["Camera"]["Motion"], 2);
            assert_eq!(applied.metadata["Scene"]["Wallpaper"], "Midnight");
            assert_eq!(applied.metadata["Scene"]["Radius"].as_f64(), Some(0.));
            assert_eq!(applied.metadata["Cursor"]["PressDurationMs"], 670);
            assert_eq!(applied.metadata["Cursor"]["Press"], 0.5);
            assert_eq!(applied.metadata["Cursor"]["DragReleaseScale"], false);
            assert!(crate::cursor::Style::from_model(&applied).unwrap().hide_while_typing);
            assert_eq!(applied.metadata["Cursor"]["Smooth"], starter["Cursor"]["Smooth"]);
            assert_eq!(applied.metadata["Sounds"], starter["Sounds"]);
            assert_eq!(applied.metadata["CaptionStyle"], starter["Captions"]);
        }
        let mut edited = starter.clone();
        let key = key.to_owned();
        edited["Name"] = json!("Mine");
        edited["Cursor"]["Size"] = json!(4.);
        edited["Cursor"]["HideWhileTyping"] = json!(false);
        prefs.styles.set(key.clone(), edited).unwrap();
        let mut saved = Preferences::decode(&prefs.encode().unwrap()).unwrap();
        let applied = saved.apply_new(&base(), true).unwrap();
        assert_eq!(applied.metadata["Cursor"]["Size"], 4.);
        assert_eq!(applied.metadata["Cursor"]["HideWhileTyping"], false);
        assert!(saved.styles.remove(&key));
        saved.normalize();
        let mut fresh = Preferences::decode(&saved.encode().unwrap()).unwrap();
        assert!(fresh.styles.saved().is_empty());
        fresh.styles.set("All1".into(), json!({"Name":"默认","Cursor":{"Size":8.}})).unwrap();
        assert!(fresh.styles.starter().is_none());
        for recording in [true, false] {
            assert_eq!(fresh.apply_new(&base(), recording).unwrap(), base());
        }
    }
    #[test]
    fn legacy_named_default_uses_the_saved_style_for_recordings_and_imports() {
        // A legacy user edit must survive migration independently of the shipping preset.
        let style = json!({
            "Name":"默认", "Camera":{"Motion":2}, "Scene":{"Padding":0.0},
            "Cursor":{"Size":2.5, "Blur":0.25, "PressDurationMs":500, "DragReleaseScale":false}
        });
        let mut profile = json!({
            "UseDefaultPreset": true,
            "Styles": {"All1": style, "All2": {"Name":"Other", "SavedOrder":12}}
        });
        let load = |v: &Value| Preferences::decode(&serde_json::to_vec(v).unwrap()).unwrap();
        let mut prefs = load(&profile);
        assert_eq!(prefs.default_preset().unwrap().0, "All1");
        assert!(prefs.styles.starter().is_none());
        let stored: Value = serde_json::from_slice(&prefs.encode().unwrap()).unwrap();
        assert_eq!(stored["DefaultPresetKey"], "All1");
        for recording in [true, false] {
            let applied = load(&stored).apply_new(&base(), recording).unwrap();
            assert_eq!(applied, base().apply_style(&style, true).unwrap());
            let doc = &applied.metadata;
            assert_eq!(doc["Scene"]["Padding"].as_f64(), Some(0.));
            assert_eq!(doc["Camera"]["Motion"], 2);
            assert_eq!(doc["Cursor"]["Size"], 2.5);
            assert_eq!(doc["Cursor"]["PressDurationMs"], 500);
            assert_eq!(doc["Cursor"]["Blur"], 0.25);
            assert_eq!(doc["Cursor"]["DragReleaseScale"], false);
        }
        prefs.set_default_preset(None);
        assert!(Preferences::decode(&prefs.encode().unwrap()).unwrap().default_preset().is_none());
        profile["DefaultPresetKey"] = json!("All2");
        assert_eq!(load(&profile).default_preset().unwrap().0, "All2");
        profile["DefaultPresetKey"] = json!("Missing");
        assert!(load(&profile).default_preset().is_none());
        profile.as_object_mut().unwrap().remove("DefaultPresetKey");
        profile["Styles"]["All2"]["Name"] = json!("默认");
        assert!(load(&profile).default_preset().is_none());
    }
    #[test]
    fn capture_style_and_placement() {
        let mut p = Preferences::new_user();
        let mut m = base();
        let d = Arc::make_mut(&mut m.metadata);
        d["Webcam"] = json!({"Path":"cam.mp4","Duration":5,"Keys":[{"Time":0,"Placement":{"X":0.5,"Y":0.5,"Size":0.29}}],"Size":0.24,"Visible":false});
        d["Cursor"] = json!({"Visible":false,"ShowKeys":true,"OriginalPrimary":true,"UseReal":true,"Library":[]});
        d["Microphone"] = json!({"Path":"mic.flac","Duration":5,"Volume":2});
        d["Scene"] = json!({"Background":"image","ImagePath":"picture.png"});
        let s = m.take_style("original");
        assert!(
            s["Scene"]["ImagePath"].is_null()
                && s["Webcam"]["Path"].is_null()
                && s["Webcam"]["Keys"].is_null()
        );
        assert_eq!(s["Cursor"]["Visible"], true);
        for (key, level, name) in [
            ("All1", 0.37, "无留白"),
            ("Starter", 0.4, "Renamed"),
            ("All2", 0.94, "x"),
        ] {
            let mut v = BUILTINS["record"].clone();
            v["Cursor"]["Smooth"] = level.into();
            v["Name"] = name.into();
            v["SavedOrder"] = 2.into();
            p.styles.set(key.to_string(), v).unwrap()
        }
        let auto = p.apply_new(&m, true).unwrap();
        assert_eq!(auto.metadata["Webcam"]["Size"], 0.24);
        assert!(auto.metadata["Webcam"]["Fixed"].is_null());
        assert_eq!(auto.metadata["Cursor"]["Smooth"], 0.4);
        assert_eq!(auto.metadata["Webcam"]["Visible"], false);
        let manual = m.apply_style(&BUILTINS["record"], false).unwrap();
        assert_eq!(manual.metadata["Webcam"]["Size"], 0.3);
        assert_eq!(manual.metadata["Webcam"]["Fixed"]["Y"], 1);
        assert!(Arc::ptr_eq(&m.music, &manual.music));
        p.motion_overridden = true;
        p.motion = 3;
        assert_eq!(
            p.apply_new(&m, true).unwrap().metadata["Camera"]["Motion"],
            3
        );
        let overlay = json!({"Scene":{"Background":"image","ImagePath":"alien.png"},"Cursor":{"Visible":true,"Library":[{}]},"Voice":{"Enabled":true,"Strength":3},"WebcamBorder":{"Enabled":true,"Opacity":0.5,"Width":2}});
        let changed = m.apply_style(&overlay, false).unwrap();
        assert_eq!(changed.metadata["Scene"]["ImagePath"], "picture.png");
        assert_eq!(changed.metadata["Webcam"]["Outline"]["Width"], 2);
        for k in [
            "Library",
            "Visible",
            "ShowKeys",
            "OriginalPrimary",
            "UseReal",
        ] {
            assert_eq!(changed.metadata["Cursor"][k], m.metadata["Cursor"][k])
        }
        assert!(changed.metadata["Microphone"]["Voice"].is_null());
        let next = changed
            .apply_style(&json!({"Voice":{"Enabled":true,"Strength":0.5}}), false)
            .unwrap();
        assert_eq!(next.metadata["Microphone"]["Voice"]["Strength"], 0.5);
        assert_eq!(next.metadata["Microphone"]["Volume"], 2);
    }
}
