use mio_core::{
    camera::{Settings, ZoomClip},
    cursor::Style,
    model::Model,
    motion::Motion,
    preferences::*,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::Arc};

fn reference() -> Value {
    let dir = PathBuf::from(
        std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1 and run tools/Oracle"),
    );
    serde_json::from_slice(&fs::read(dir.join("preferences.json")).unwrap()).unwrap()
}
fn same(left: &Value, right: &Value, path: &str) {
    match (left, right) {
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "keys {path} {a:?} {b:?}");
            for (k, v) in a {
                assert!(b.contains_key(k), "missing {path}.{k}");
                same(v, &b[k], &format!("{path}.{k}"));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "length {path}");
            for (i, (v, r)) in a.iter().zip(b).enumerate() {
                same(v, r, &format!("{path}[{i}]"));
            }
        }
        (Value::Number(a), Value::Number(b)) => assert_eq!(a.as_f64(), b.as_f64(), "{path}"),
        _ => assert_eq!(left, right, "{path}"),
    }
}
fn serialized<T: Serialize>(value: T) -> Value {
    serde_json::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap()
}

#[test]
fn initial_corrupt_saved_and_legacy_profiles() {
    let v = reference();
    assert_eq!(json!(CAPTURE_RATES), v["CaptureRates"]);
    assert_eq!(json!(COUNTDOWNS), v["Countdowns"]);
    assert_eq!(json!(PREVIEW_RATES), v["PreviewRates"]);
    assert_eq!(json!(PREVIEW_DIVISORS), v["PreviewDivisors"]);
    assert_eq!(json!(INTERFACE_SCALES), v["InterfaceScales"]);
    let list = v["list"].as_array().unwrap();
    for (i, item) in list.iter().enumerate() {
        let mut case = item.clone();
        // The native preview now defaults to full size. Preserve the reference
        // for explicit tiers and for old profiles with a fixed preview width.
        let raw = case["raw"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
        if !raw.is_some_and(|v| v["PreviewDivisor"].is_i64() || v["PreviewWidth"].is_i64()) {
            case["prefs"]["PreviewDivisor"] = json!(1);
            case["restored"]["PreviewDivisor"] = json!(1);
        }
        if case["raw"].is_null() {
            let starter: Value = serde_json::from_str(include_str!("../src/preferences/starter.json")).unwrap();
            case["prefs"]["Styles"] = json!({"Starter":starter});
            case["restored"]["Styles"] = case["prefs"]["Styles"].clone();
            for profile in ["prefs", "restored"] {
                case[profile]["Webcam"]["Size"] = json!(0.25);
                case[profile]["WebcamMargin"] = json!(25.);
                case[profile]["WebcamRoundness"] = json!(0.41);
            }
            case["ordered"] = json!(["Starter"]);
        }
        let prefs = Preferences::load(case["raw"].as_str().map(str::as_bytes));
        let bytes = prefs.encode().unwrap();
        same(
            &serde_json::from_slice(&bytes).unwrap(),
            &case["prefs"],
            &format!("case {i}"),
        );
        let reopened = Preferences::decode(&bytes).unwrap();
        same(
            &serialized(&reopened),
            &case["restored"],
            &format!("reopened {i}"),
        );
        assert_eq!(
            json!(
                reopened
                    .styles
                    .saved()
                    .iter()
                    .map(|(k, _)| *k)
                    .collect::<Vec<_>>()
            ),
            case["ordered"]
        );
        if i == 8 {
            assert!(reopened.styles.starter().is_none());
            assert!(reopened.styles.saved().iter().any(|(_, v)| v["Name"] == "No padding"));
            assert_eq!(reopened.recent.len(), 12);
            assert_eq!(reopened.pinned, ["B", "A"]);
            assert_eq!(reopened.interface_scale, 119);
            assert_eq!(reopened.keep_gap, 0.25);
        }
    }
    println!("{} profile load/save/reload cases", list.len());
    assert!(list.len() >= 30);
}
#[test]
fn legacy_framing_only_accepts_exact_names() {
    for (name, ratio) in RATIOS {
        let mut p = Preferences::default();
        for (key, label, scene) in [
            ("bare", name.to_string(), json!({})),
            ("crop", name.to_string(), json!({"CropLeft":0.01})),
            ("includes", format!("x{name}x"), json!({})),
            ("aspect", name.to_string(), json!({"Aspect":1.0})),
            ("locked", name.to_string(), json!({"CropAspect":0.0})),
        ] {
            p.styles
                .set(key.into(), json!({"Name":label,"Scene":scene}))
                .unwrap();
        }
        p.normalize();
        for (key, value) in p.styles.saved() {
            if key == "bare" {
                assert_eq!(value["Scene"]["CropAspect"].as_f64(), Some(ratio));
                assert_eq!(value["IncludesFraming"], true);
            } else {
                assert!(value.get("IncludesFraming").is_none());
            }
        }
    }
    let too_deep = format!("{{\"Styles\":{}0{}}}", "[".repeat(17), "]".repeat(17));
    assert!(Preferences::decode(too_deep.as_bytes()).is_err());
    assert!(Preferences::decode(b"not-json").is_err());
    assert!(!Preferences::load(Some(b"[]")).use_default_preset);
    assert!(Preferences::load(None).use_default_preset);
}
#[test]
fn motion_preset_changes_only_five_fields() {
    let v = reference();
    let base = Model::parse(v["basis"].clone()).unwrap();
    let original = base.to_document();
    for mode in v["modes"].as_array().unwrap() {
        let m = Motion::from(mode["m"].as_i64().unwrap());
        let edited = base.with_motion(m).unwrap();
        let mut wanted = original.clone();
        wanted["Camera"] = mode["Camera"].clone();
        wanted["Cursor"] = mode["Cursor"].clone();
        // Camera and cursor profile values are stored as single precision.
        let cursor = Style::from_model(&edited).unwrap();
        let camera = Settings::from_model(&edited).unwrap();
        assert_eq!(
            camera.area(),
            wanted["Camera"]["SafeArea"].as_f64().unwrap() as f32
        );
        same(&serialized(cursor), &wanted["Cursor"], "cursor");
        let mut actual = edited.to_document();
        for (section, key) in [
            ("Camera", "SafeArea"),
            ("Cursor", "Smooth"),
            ("Cursor", "Sway"),
            ("Cursor", "Blur"),
        ] {
            assert_eq!(
                actual[section][key].as_f64().unwrap() as f32,
                wanted[section][key].as_f64().unwrap() as f32
            );
            actual[section][key] = wanted[section][key].clone();
        }
        assert_eq!(actual, wanted);
        assert!(Arc::ptr_eq(&edited.visual[0], &base.visual[0]));
        assert_eq!(base.to_document(), original);
    }
}
#[test]
fn camera_persistence_and_absolute_timing() {
    let v = reference();
    assert_eq!(MAX_CAMERA_BLUR, v["MaxBlur"].as_f64().unwrap() as f32);
    let mut count = 0;
    for entry in v["tunings"].as_array().unwrap() {
        let mut doc = v["basis"].clone();
        doc["Camera"] = entry["input"].clone();
        let model = normalize_project(&Model::parse(doc).unwrap()).unwrap();
        let bytes = serde_json::to_vec(&model.to_document()).unwrap();
        let restored = Model::decode(&bytes).unwrap();
        let cam = Settings::from_model(&restored).unwrap();
        let expected = Settings::deserialize(&entry["camera"]).unwrap();
        assert_eq!(cam.blur, 2.);
        assert_eq!(cam.motion, expected.motion);
        assert_eq!(cam.tuning.is_some(), expected.tuning.is_some());
        if let Some(t) = cam.tuning {
            let reference = expected.tuning.unwrap();
            assert_eq!(t.enabled, reference.enabled);
            assert_eq!(t.spring, reference.spring);
            assert_eq!(t.tracking, reference.tracking);
            assert_eq!(t.enter_scale, reference.enter_scale);
            assert_eq!(t.exit_scale, reference.exit_scale);
            assert_eq!(t.safe_area, reference.safe_area);
            assert_eq!(t.connection_gap, reference.connection_gap);
            assert_eq!(t.bias, reference.bias);
        }
        assert_eq!(
            cam.tracking(),
            entry["TrackingRate"].as_f64().unwrap() as f32
        );
        assert_eq!(
            cam.area(),
            entry["EffectiveSafeArea"].as_f64().unwrap() as f32
        );
        let active = cam.tuning.unwrap_or_default().active();
        assert_eq!(active.bias, entry["CurveBias"].as_f64().unwrap() as f32);
        assert_eq!(
            active.connection_gap,
            entry["ConnectionGap"].as_f64().unwrap()
        );
        for case in entry["clocks"].as_array().unwrap() {
            let lens = |key: &str| ZoomClip::deserialize(&case[key]).unwrap();
            let z = lens("z");
            assert_eq!(
                z.timing(cam),
                (case["In"].as_f64().unwrap(), case["Out"].as_f64().unwrap())
            );
            assert_eq!(z.with_timing(true, 99., cam), lens("enter"));
            assert_eq!(z.with_timing(false, 0.01, cam), lens("leave"));
            assert_eq!(z.use_preset_timing(), lens("reset"));
            count += 1;
        }
    }
    assert_eq!(count, 192);
    println!("{count} clock and pin cases");
}
#[test]
fn shortcuts_and_sound_validation_and_elastic_migration() {
    let v = reference();
    same(
        &serialized(Shortcuts::deserialize(&json!({})).unwrap()),
        &v["shortcuts"][0]["s"],
        "legacy shortcut defaults",
    );
    let defaults = Shortcuts::default();
    assert_eq!(defaults.animation, "island");
    assert_eq!(defaults.position, "auto");
    assert_eq!((defaults.size, defaults.hold, defaults.island_top_margin), (0.9, 1.5, Some(10.)));
    assert!(defaults.island_stroke);
    assert_eq!(defaults.island_color, "#39393C");
    let starter = Preferences::new_user();
    let saved = &starter.default_preset().unwrap().1["Shortcuts"];
    assert_eq!(Shortcuts::deserialize(saved).unwrap(), defaults);
    same(
        &serialized(Sounds::default()),
        &v["sounds"][0]["s"],
        "sound defaults",
    );
    for (key, label) in [("Shortcuts", "shortcuts"), ("Sounds", "sounds")] {
        for item in v[label].as_array().unwrap() {
            let mut doc = v["basis"].clone();
            doc[key] = item["s"].clone();
            doc["Camera"]["Motion"] = json!(-2);
            let parsed = Model::parse(doc);
            let direct = if key == "Shortcuts" {
                Shortcuts::deserialize(&item["s"]).unwrap().valid()
            } else {
                Sounds::deserialize(&item["s"]).unwrap().valid()
            };
            assert_eq!(direct, item["Valid"]);
            assert_eq!(parsed.is_ok(), direct);
            let Ok(candidate) = parsed else {
                continue;
            };
            let result = normalize_project(&candidate);
            assert_eq!(result.is_ok(), item["Valid"]);
            if let Ok(model) = result {
                assert_eq!(model.metadata["Camera"]["Motion"], 0);
                if item["s"]["Animation"] == "elastic" {
                    assert_eq!(model.metadata[key]["Animation"], "fade");
                    assert_eq!(candidate.metadata[key]["Animation"], "elastic");
                } else {
                    assert_eq!(model.metadata[key], item["s"]);
                }
            }
        }
    }
}
#[test]
fn legacy_scene_flat_border_fields_and_fixed_crop() {
    let v = reference();
    let mut count = 0;
    for case in v["scenes"].as_array().unwrap() {
        let raw: Value = serde_json::from_str(case["raw"].as_str().unwrap()).unwrap();
        let scene = Scene::deserialize(&raw).unwrap();
        same(&serialized(&scene), &case["scene"], "legacy scene");
        assert_eq!(scene.valid_crop(), case["ValidCrop"]);
        let mut doc = v["basis"].clone();
        doc["Scene"] = raw;
        doc["Annotations"] = json!([{"Start":0.05,"End":2,"Kind":"rect","X":0.72,"Y":0.36,"Width":0.12,"Height":0.26}]);
        let original = Model::parse(doc);
        assert_eq!(original.is_ok(), scene.valid_crop());
        let normalized = original
            .as_ref()
            .map_err(Clone::clone)
            .and_then(normalize_project);
        assert_eq!(normalized.is_ok(), scene.valid_crop());
        if let Ok(target) = normalized {
            assert_eq!(Scene::from_model(&target).unwrap(), scene);
            for key in ["BorderWidth", "BorderOpacity", "BorderColor"] {
                if target.metadata["Scene"].get(key).is_some() {
                    same(&target.metadata["Scene"][key], &case["scene"][key], key);
                }
            }
        }
        for fit in case["fits"].as_array().unwrap() {
            let adjusted = scene.fit_crop(fit["r"].as_f64().unwrap());
            same(&serialized(&adjusted), &fit["value"], "fit");
            if let Ok(original) = &original
                && adjusted.valid_crop()
            {
                let next = original.with_crop(&adjusted).unwrap();
                assert!(Arc::ptr_eq(&next.visual[2], &original.visual[2]));
                assert_eq!(Scene::from_model(&next).unwrap(), adjusted);
            }
            count += 1;
        }
    }
    let lower_left = Scene {
        crop_aspect: Some(1.),
        ..Scene::default()
    }
    .fit_crop(2.);
    assert_eq!((lower_left.crop_left, lower_left.crop_right), (0., 0.5));
    let lower_left = Scene {
        crop_aspect: Some(1.),
        ..Scene::default()
    }
    .fit_crop(0.5);
    assert_eq!((lower_left.crop_top, lower_left.crop_bottom), (0.5, 0.));
    let full = Scene {
        crop_aspect: Some(1.),
        ..Scene::default()
    };
    assert_eq!(full.fit_crop(1.00000009), full);
    let fresh: Value = serde_json::from_slice(
        &fs::read(PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("import.json"))
            .unwrap(),
    )
    .unwrap();
    let imported = Scene::deserialize(&fresh["Scene"]).unwrap();
    assert_ne!(imported, Scene::default());
    same(&serialized(imported), &fresh["Scene"], "import scene");
    assert_eq!(count, 63);
    println!("{count} scene/crop comparisons");
}
