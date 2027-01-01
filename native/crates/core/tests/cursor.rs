use mio_core::{
    camera::{Point, PointerTrack},
    clock::{Clip, Timeline},
    cursor::{
        Continuity, EditedPointer, Path, Settings,
        icons::{IconTrack, Style},
    },
    model::Model,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

#[derive(Debug, Deserialize, PartialEq)]
struct Resolved {
    origin: u8,
    #[serde(rename = "Shape")]
    shape: String,
    #[serde(rename = "Style")]
    style: String,
    #[serde(rename = "SourceEdge")]
    source_edge: i32,
    asset: Option<String>,
}
#[derive(Deserialize)]
struct Probe {
    time: f64,
    t: f64,
    clip: Clip,
    frame: Point,
    crop: Point,
    speed: f32,
    tilt: f32,
    #[serde(rename = "sourceTime")]
    source_time: f64,
    visible: Option<Point>,
    position: Point,
    follow: Option<Point>,
    velocity: Point,
    trailing: Point,
    scale: f32,
    shown: bool,
    raw: Point,
    bounded: Point,
    unbounded: Point,
    icon: Option<Resolved>,
}
#[derive(Deserialize)]
struct Case {
    name: String,
    probes: Vec<Probe>,
    #[serde(rename = "Pointer")]
    track: PointerTrack,
    #[serde(rename = "Cursor")]
    settings: Settings,
}
fn fixtures() -> Vec<Value> {
    let p = PathBuf::from(
        std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1 and run tools/Oracle"),
    )
    .join("cursor.json");
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}
#[test]
fn original_motion_and_resolved_icons() {
    let mut snapshots = vec![];
    let mut count = 0;
    let mut hidden = 0;
    let mut asset_count = 0;
    let mut pressed = 0;
    for mut value in fixtures() {
        // The reference predates the 150% sway range. The separate sway
        // test below exercises the full current range.
        if value["Cursor"]["Sway"].as_f64().is_some_and(|v| v > 1.) {
            value["Cursor"]["Sway"] = json!(1.);
        }
        let c = Case::deserialize(&value).unwrap();
        let model=Model::parse(json!({
            "Source":"generated","Width":value["Width"],"Height":value["Height"],"Fps":60,"SourceDuration":10,
            "Clips":value["Clips"],"Cursor":value["Cursor"]
        })).unwrap();
        let motion = EditedPointer::from_model(&model, &c.track).unwrap();
        let path = motion.path();
        let shapes = IconTrack::deserialize(&value["Pointer"]).unwrap();
        let style = Style::from_model(&model).unwrap();
        let mut plans = vec![];
        let legacy_scale = c.settings.press == 0.
            || (c.track.clicks.is_empty() && !c.track.samples.iter().any(|s| s.down));
        let mut scales = Vec::with_capacity(c.probes.len());
        for (i, p) in c.probes.iter().enumerate() {
            let time = p.time;
            let t = p.t;
            let name = &c.name;
            let smooth = c.settings.smooth;
            let why = format!("{name} #{i} at {time} -> {t}");
            assert_eq!(
                motion.continuity().locate(time),
                (p.clip, p.t),
                "locate {why}"
            );
            assert_eq!(path.visible(t), p.shown, "visibility {why}");
            assert_eq!(path.position(t, 0., None), p.raw, "raw {why}");
            assert_eq!(
                path.position(t, smooth, Some(p.clip)),
                p.bounded,
                "bounded {why}"
            );
            assert_eq!(
                path.position(t, smooth, None),
                p.unbounded,
                "unbounded {why}"
            );
            assert_eq!(motion.position(time), p.position, "position {why}");
            assert_eq!(
                motion.visible_position(time),
                p.visible.map(|v| (v, p.source_time)),
                "visible {why}"
            );
            // The legacy renderer anticipated presses. Only compare scale
            // with its oracle on tracks without press feedback. Replay the
            // current gesture samples in reverse along with every position.
            let scale = motion.scale(time);
            if legacy_scale {
                assert_eq!(scale, p.scale, "scale {why}");
            }
            assert!((0.72..=1.74).contains(&scale), "scale {why}: {scale}");
            scales.push(scale);
            assert_eq!(
                motion.velocity(time, 0.056, false),
                p.velocity,
                "velocity {why}"
            );
            assert_eq!(
                motion.velocity(time, 0.062 + 0.087 * smooth as f64, true),
                p.trailing,
                "trailing {why}"
            );
            assert_eq!(motion.tilt(time, p.frame, p.crop), p.tilt, "tilt {why}");
            assert_eq!(motion.follow(time, p.speed), p.follow, "follow {why}");
            if !plans.iter().any(|(clip, _)| *clip == p.clip) {
                plans.push((p.clip, shapes.compile(&style, p.clip)));
            }
            let plan = &plans.iter().find(|(clip, _)| *clip == p.clip).unwrap().1;
            let icon = plan.at(t).map(|v| Resolved {
                origin: v.origin as u8,
                shape: v.shape.into(),
                style: v.style.into(),
                source_edge: v.source_edge,
                asset: v.asset.map(|a| a.png.fingerprint.clone()),
            });
            assert_eq!(icon, p.icon, "resolved {why}");
            hidden += usize::from(icon.is_none());
            asset_count += usize::from(icon.is_some_and(|v| v.asset.is_some()));
            pressed += usize::from(scale < 1.);
            count += 1;
        }
        snapshots.push((motion, c.probes, scales));
    }
    for (m, probes, scales) in snapshots.iter().rev() {
        for (p, &scale) in probes.iter().zip(scales).rev() {
            assert_eq!((m.position(p.time), m.scale(p.time)), (p.position, scale));
            assert_eq!(m.follow(p.time, p.speed), p.follow);
        }
    }
    println!(
        "{} snapshots, {count} probes + reverse replay, {hidden} hidden icons, {asset_count} assets, {pressed} press samples",
        snapshots.len()
    );
    assert!(snapshots.len() >= 47 && count > 13000 && asset_count > 0);
}
fn trace(value: Value) -> PointerTrack {
    PointerTrack::deserialize(value).unwrap()
}
fn clip(a: f64, b: f64, s: f64) -> Clip {
    Clip {
        input: a,
        out: b,
        speed: s,
    }
}
#[test]
fn directional_sway_scales_both_directions_without_moving_the_hotspot() {
    let track = trace(json!({"Samples":[
        {"Time":0.0,"X":0.2,"Y":0.5},
        {"Time":0.5,"X":0.8,"Y":0.5},
        {"Time":1.0,"X":0.2,"Y":0.5}
    ]}));
    let at = |sway, t| {
        let doc = json!({"Source":"generated","Width":1920,"Height":1080,"Fps":60,
            "SourceDuration":1,"Clips":[{"In":0,"Out":1}],"Cursor":{"Sway":sway}});
        let m = Model::parse(doc).unwrap();
        let p = EditedPointer::from_model(&m, &track).unwrap();
        (p.position(t), p.tilt(t, [1920.,1080.], [1.,1.]))
    };
    for t in [0.35, 0.85] {
        let (pos, old) = at(1., t);
        assert!(if t < 0.5 { old > 0. } else { old < 0. });
        assert_eq!(at(0., t), (pos, 0.));
        assert_eq!(at(0.5, t), (pos, old * 0.5));
        assert_eq!(at(1.5, t), (pos, old * 1.5));
        assert_eq!(at(2., t), (pos, old * 1.5));
    }
}

#[test]
fn optical_releases_follow_the_up_edge_across_cuts() {
    let path = Path::new(&trace(json!({"Samples":[
        {"Time":0.1,"X":0.4,"Y":0.5,"Down":true},
        {"Time":0.4,"X":0.4,"Y":0.5},
        {"Time":0.8,"X":0.4,"Y":0.5,"Down":true}
    ]}))).unwrap();
    assert!(path.optical_triggers(0.4, clip(0., 0.4, 1.)).next().is_none());
    assert!(path.optical_triggers(0.6, clip(0.2, 1., 2.)).eq([0.4]));
    assert!(path.optical_triggers(0.9, clip(0.4, 1., 1.)).eq([0.4]));
    assert!(path.optical_triggers(0.9, clip(0.5, 1., 1.)).next().is_none());
}

#[test]
fn optical_drags_use_the_down_edge_even_for_text_sparse_or_open_gestures() {
    let path = Path::new(&trace(json!({"Samples":[
        {"Time":0.1,"X":0.5,"Y":0.5,"Down":true,"Shape":"text"},
        {"Time":0.3,"X":0.8,"Y":0.5,"Down":true,"Shape":"text"},
        {"Time":0.5,"X":0.5,"Y":0.5,"Shape":"text"},
        {"Time":0.6,"X":0.5,"Y":0.5,"Down":true},
        {"Time":0.7,"X":0.502,"Y":0.502},
        {"Time":0.8,"X":0.5,"Y":0.5,"Down":true},
        {"Time":0.85,"X":0.5,"Y":0.7},
        {"Time":1.0,"X":0.5,"Y":0.7,"Down":true},
        {"Time":1.3,"X":0.8,"Y":0.7,"Down":true}
    ],"Clicks":[{"Time":0.1,"X":0.5,"Y":0.5}]})))
    .unwrap();
    let full = clip(0., 2., 1.);
    assert!(path.optical_triggers(1.4, full).eq([1., 0.8, 0.7, 0.1]));
    assert!(path.optical_triggers(0.65, full).eq([0.1]));
    assert!(path.optical_triggers(0.1, full).eq([0.1]));
    assert!(path.optical_triggers(0.6, clip(0.2, 1., 1.)).next().is_none());
    assert!(path.optical_triggers(0.8, clip(0.1, 0.8, 2.)).eq([0.7, 0.1]));
    assert!(path.optical_triggers(0.81, clip(0.8, 1., 2.)).eq([0.8]));
}

#[test]
fn stationary_press_eases_holds_and_replays_the_full_800ms_setting() {
    let path = Path::new(&trace(json!({"Samples":[
        {"Time":0.0,"X":0.4,"Y":0.5},
        {"Time":0.25,"X":0.4,"Y":0.5,"Down":true},
        {"Time":1.5,"X":0.4,"Y":0.5}
    ]}))).unwrap();
    let at = |t, ms| path.scale(t, 1., clip(0., 3., 1.), ms);
    // Measured fractions of the travelled distance, independent of the user's depth.
    for ms in [60, 500, 800] {
        let speed = ms as f64 / 500.;
        for (age, down, up) in [
            (0.000, 0.00, 0.00), (0.033, 0.18, 0.24), (0.075, 0.50, 0.52),
            (0.100, 0.64, 0.63), (0.200, 0.90, 0.88), (0.300, 0.97, 0.96),
            (0.460, 1.00, 1.00),
        ] {
            let d = (1. - at(0.25 + age * speed, ms)) / 0.28;
            let r = (at(1.50 + age * speed, ms) - 0.72) / 0.28;
            assert!((d - down).abs() < 0.03 && (r - up).abs() < 0.03, "{age}: {d}, {r}");
        }
        assert_eq!(at(1.3, ms), 0.72);
        assert_eq!(at(1.5, ms), 0.72);
        assert_eq!(at(2.3, ms), 1.);
    }
    for t in [0.26, 1.52] { assert_eq!(at(t, 59), at(t, 60)); }
    for t in [0.39, 1.76] { assert_eq!(at(t, 801), at(t, 800)); }
    for i in (0..=50).rev() {
        let t = i as f64 / 60.;
        assert!(at(0.25 + t, 800) >= at(0.25 + t, 500));
        assert!(at(1.50 + t, 800) <= at(1.50 + t, 500));
    }
}

#[test]
fn drag_press_holds_until_release_and_is_seekable() {
    let path = Path::new(&trace(json!({"Samples":[
        {"Time":0.0,"X":0.2,"Y":0.3},
        {"Time":0.2,"X":0.2,"Y":0.3,"Down":true},
        {"Time":0.22,"X":0.22,"Y":0.3,"Down":true},
        {"Time":0.45,"X":0.58,"Y":0.3,"Down":true},
        {"Time":1.0,"X":0.7,"Y":0.3,"Down":true},
        {"Time":1.2,"X":0.7,"Y":0.3}
    ]})))
    .unwrap();
    let full = clip(0., 3., 1.);
    let scale = |t| path.scale(t, 0.62, full, 335);
    let held = 1. - 0.28 * 0.62;
    assert_eq!(scale(0.19), 1.);
    assert_eq!(scale(0.2), 1.);
    assert!(scale(0.22) > scale(0.24) && scale(0.24) > scale(0.26));
    assert!(1. - scale(0.22) < scale(0.22) - scale(0.24));
    assert!(scale(0.32) < scale(0.26) && scale(0.32) > held);
    for t in [0.49, 0.9, 1.15, 1.1999, 1.2] {
        assert_eq!(scale(t), held);
    }
    let peak = 1.2 + 0.33 * 0.335;
    assert!((scale(peak) - 1.46).abs() < 0.005);
    assert!(scale(1.201) > held && scale(1.201) < held + 0.001);
    assert!((scale(peak + 0.15) - 1.34).abs() < 0.01);
    assert!((scale(peak + 0.3) - 1.16).abs() < 0.01);
    assert!((1.0..1.01).contains(&scale(peak + 0.6)));
    assert_eq!(scale(2.2), 1.);
    for frame in (0..60).rev() {
        let t = peak + frame as f64 / 60.;
        assert!(scale(t) >= scale(t + 1. / 60.));
        assert_eq!(path.scale(t, 0., full, 335), 1.);
    }
    assert!(path.scale(1.5, 0.62, full, 150) < scale(1.5));
    assert_eq!(path.scale(1.15, 0.62, clip(0., 1.2, 1.), 335), held);
    assert_eq!(path.scale(1.3, 0.62, clip(1.2, 3., 1.), 335), 1.);
}

#[test]
fn repeated_presses_retarget_recovery_and_an_open_hold_never_expires() {
    let path = Path::new(&trace(json!({"Samples":[
        {"Time":0.1,"X":0.2,"Y":0.3,"Down":true},
        {"Time":0.14,"X":0.2,"Y":0.3},
        {"Time":0.26,"X":0.2,"Y":0.3,"Down":true},
        {"Time":1.0,"X":0.4,"Y":0.3,"Down":true}
    ],"Clicks":[{"Time":0.5,"X":0.2,"Y":0.3}]}))).unwrap();
    let scale = |t| path.scale(t, 1., clip(0., 10., 1.), 300);
    assert_eq!(scale(0.1), 1.);
    // A 40 ms tap must not hit the depth of a full hold, even on a reverse seek.
    assert!(scale(0.12) > scale(0.14) && scale(0.14) > 0.84);
    assert!((scale(0.139999) - scale(0.140001)).abs() < 0.0001);
    assert!(scale(0.2) > scale(0.14) && scale(0.2) < scale(0.26));
    assert!(scale(0.26) > 0.72 && scale(0.26) < 1.);
    assert!((scale(0.259999) - scale(0.260001)).abs() < 0.0001);
    assert!(scale(0.26) > scale(0.28) && scale(0.28) > scale(0.32));
    for t in [9., 1.1, 0.9, 0.52] {
        assert_eq!(scale(t), 0.72);
    }
}
#[test]
fn optical_strength_and_range_validate_and_round_trip_in_projects_and_presets() {
    let mut doc = json!({"Source":"generated","Width":1920,"Height":1080,"Fps":60,
        "SourceDuration":2,"Clips":[{"In":0,"Out":2}],"Cursor":{"Effect":"optical"}});
    let legacy = Model::parse(doc.clone()).unwrap();
    let original = Style::from_model(&legacy).unwrap();
    let legacy_preset = legacy.take_style("legacy");
    assert_eq!(original.optical_strength, 1.);
    assert_eq!(original.optical_range, 1.);
    for (key, below) in [("OpticalStrength", -0.01), ("OpticalRange", 0.24)] {
        for invalid in [json!(below), json!(2.01), json!("1"), Value::Null] {
            let mut bad = doc.clone();
            bad["Cursor"][key] = invalid;
            assert!(Model::parse(bad).is_err());
        }
    }
    for (strength, range) in [(0.0_f32, 2.0_f32), (0.625, 1.5), (2., 0.25)] {
        doc["Cursor"]["OpticalStrength"] = json!(strength);
        doc["Cursor"]["OpticalRange"] = json!(range);
        let edited = Model::parse(doc.clone()).unwrap();
        let saved = serde_json::to_vec(&edited.to_document()).unwrap();
        let reopened = Model::decode(&saved).unwrap();
        let preset = reopened.take_style("optical");
        let applied = legacy.apply_style(&preset, false).unwrap();
        for model in [&reopened, &applied] {
            let style = Style::from_model(model).unwrap();
            assert_eq!(style.effect, "optical");
            assert_eq!(style.optical_strength, strength);
            assert_eq!(style.optical_range, range);
            assert_eq!(style.press, original.press);
            assert_eq!(style.press_duration_ms, original.press_duration_ms);
        }
        let restored = edited.apply_style(&legacy_preset, false).unwrap();
        assert_eq!(Style::from_model(&restored).unwrap().optical_range, 1.);
    }
}

#[test]
fn hide_while_typing_defaults_on_and_round_trips_in_projects_and_presets() {
    let mut doc = json!({"Source":"generated","Width":1920,"Height":1080,"Fps":60,
        "SourceDuration":2,"Clips":[{"In":0,"Out":2}],"Cursor":{"Visible":true}});
    let legacy = Model::parse(doc.clone()).unwrap();
    assert!(Style::from_model(&legacy).unwrap().hide_while_typing);
    doc["Cursor"]["HideWhileTyping"] = json!("false");
    assert!(Model::parse(doc.clone()).is_err());
    doc["Cursor"]["HideWhileTyping"] = false.into();
    let edited = Model::parse(doc).unwrap();
    let saved = serde_json::to_vec(&edited.to_document()).unwrap();
    let reopened = Model::decode(&saved).unwrap();
    let preset = reopened.take_style("typing");
    assert_eq!(preset["Cursor"]["HideWhileTyping"], false);
    let applied = legacy.apply_style(&preset, false).unwrap();
    for model in [&reopened, &applied] {
        let style = Style::from_model(model).unwrap();
        assert!(style.visible && !style.hide_while_typing);
    }
}

#[test]
fn loop_cursor_defaults_off_and_round_trips_in_projects_and_presets() {
    let mut doc = json!({"Source":"generated","Width":1920,"Height":1080,"Fps":60,
        "SourceDuration":2,"Clips":[{"In":0,"Out":2}],"Cursor":{"Visible":true}});
    let legacy = Model::parse(doc.clone()).unwrap();
    assert!(!Style::from_model(&legacy).unwrap().loop_cursor);
    for invalid in [Value::Null, json!(1), json!("true")] {
        doc["Cursor"]["LoopCursor"] = invalid;
        assert!(Model::parse(doc.clone()).is_err());
    }
    doc["Cursor"]["LoopCursor"] = true.into();
    let edited = Model::parse(doc).unwrap();
    let reopened = Model::decode(&serde_json::to_vec(&edited.to_document()).unwrap()).unwrap();
    assert!(Style::from_model(&reopened).unwrap().loop_cursor);
    let preset = reopened.take_style("loop");
    assert_eq!(preset["Cursor"]["LoopCursor"], true);
    for automatic in [false, true] {
        let applied = legacy.apply_style(&preset, automatic).unwrap();
        assert!(Style::from_model(&applied).unwrap().loop_cursor);
        let restored = applied.apply_style(&legacy.take_style("legacy"), automatic).unwrap();
        assert!(!Style::from_model(&restored).unwrap().loop_cursor);
    }
}

#[test]
fn drag_release_switch_survives_reopen_without_changing_clicks_or_position() {
    let track = trace(json!({"Samples":[
        {"Time":0.0,"X":0.2,"Y":0.3},
        {"Time":0.2,"X":0.2,"Y":0.3,"Down":true},
        {"Time":0.3,"X":0.3,"Y":0.3,"Down":true},
        {"Time":0.6,"X":0.7,"Y":0.3,"Down":true},
        {"Time":0.7,"X":0.7,"Y":0.3},
        {"Time":1.75,"X":0.7,"Y":0.3,"Down":true},
        {"Time":1.8,"X":0.7,"Y":0.3}
    ]}));
    let mut doc = json!({"Source":"generated","Width":1920,"Height":1080,"Fps":60,
        "SourceDuration":2,"Clips":[{"In":0,"Out":1},{"In":1,"Out":2}],
        "Cursor":{"Press":0.62,"PressDurationMs":335}});
    let legacy = Model::parse(doc.clone()).unwrap();
    let original = EditedPointer::from_model(&legacy, &track).unwrap();
    assert!(Style::from_model(&legacy).unwrap().drag_release_scale);
    doc["Cursor"]["DragReleaseScale"] = json!("false");
    assert!(Model::parse(doc.clone()).is_err());
    doc["Cursor"]["DragReleaseScale"] = false.into();
    let edited = Model::parse(doc).unwrap();
    let saved = serde_json::to_vec(&edited.to_document()).unwrap();
    let reopened = Model::decode(&saved).unwrap();
    let preset = reopened.take_style("test");
    let applied = legacy.apply_style(&preset, false).unwrap();
    for model in [&reopened, &applied] {
        assert!(!Style::from_model(model).unwrap().motion().drag_release_scale);
        let disabled = EditedPointer::from_model(model, &track).unwrap();
        for t in [1.1, 0.7, 0.85, 1.0, 0.69] {
            assert_eq!(disabled.position(t), original.position(t));
        }
        assert_eq!(disabled.scale(0.69), original.scale(0.69));
        assert_eq!(disabled.scale(0.7), 1. - 0.28 * 0.62);
        assert!(disabled.scale(0.85) > disabled.scale(0.7) && disabled.scale(0.85) < 1.);
        assert_eq!(disabled.scale(1.02), 1.);
        assert!(original.scale(0.81) > 1.45);
        // Compare a normal click after the enabled release tail has ended.
        assert_eq!(disabled.scale(1.75), 1.);
        assert!(disabled.scale(1.78) < 1.);
        for t in [1.71, 1.75, 1.78, 1.82, 1.95] {
            assert_eq!(disabled.scale(t), original.scale(t));
        }
    }
}

#[test]
fn drag_after_a_hold_does_not_change_size_at_grab_time() {
    let path = Path::new(&trace(json!({"Samples":[
        {"Time":0.1,"X":0.2,"Y":0.3,"Down":true},
        {"Time":0.6,"X":0.2,"Y":0.3,"Down":true},
        {"Time":0.65,"X":0.28,"Y":0.3,"Down":true},
        {"Time":0.8,"X":0.67,"Y":0.3,"Down":true},
        {"Time":0.9,"X":0.7,"Y":0.3}
    ]})))
    .unwrap();
    let scale = |t| path.scale(t, 0.62, clip(0., 2., 1.), 335);
    assert_eq!(scale(0.07), 1.);
    for t in [0.39, 0.65, 0.85, 0.9] {
        assert_eq!(scale(t), 1. - 0.28 * 0.62);
    }
    assert!(scale(1.01) > 1.45 && scale(1.12) < scale(1.01));
}

#[test]
fn drag_feedback_excludes_short_clicks_jitter_and_text_selection() {
    for (shape, x, end) in [
        ("arrow", 0.6, 0.12),
        ("arrow", 0.201, 0.8),
        ("text", 0.6, 0.8),
    ] {
        let path = Path::new(&trace(json!({"Samples":[
            {"Time":0.,"X":0.2,"Y":0.3,"Down":true,"Shape":shape},
            {"Time":0.01,"X":x,"Y":0.3,"Down":true,"Shape":shape},
            {"Time":end-0.01,"X":x,"Y":0.3,"Down":true,"Shape":shape},
            {"Time":end,"X":x,"Y":0.3,"Shape":shape}
        ]})))
        .unwrap();
        let full = clip(0., 2., 1.);
        assert!((0.72..0.78).contains(&path.scale(0.12, 1., full, 335)));
        assert!(path.scale(end + 0.1, 1., full, 335) < 1.);
    }
}

#[test]
fn clips_are_snapshot_local_and_clicks_never_steer() {
    let mut raw = json!({"Samples":[
        {"Time":0,"X":0.2,"Y":0.3},{"Time":0.45,"X":0.2,"Y":0.3},
        {"Time":0.7,"X":0.99,"Y":0.01},{"Time":0.95,"X":0.8,"Y":0.9},{"Time":1.5,"X":0.8,"Y":0.9}
    ]});
    let old = Path::new(&trace(raw.clone())).unwrap();
    raw["Clicks"] = json!([{"Time":0.425,"X":0.01,"Y":0.99}]);
    let clicks = Path::new(&trace(raw.clone())).unwrap();
    raw["Samples"][2]["X"] = json!(0.01);
    let changed = Path::new(&trace(raw)).unwrap();
    let cut =
        Continuity::new(&Timeline::new(vec![clip(0., 0.45, 1.), clip(0.95, 1.5, 1.)], 2.).unwrap());
    let all =
        Continuity::new(&Timeline::new(vec![clip(0., 0.5, 1.), clip(0.5, 1.5, 1.)], 2.).unwrap());
    let compile = |c, p| EditedPointer::new(c, p, Settings::default(), 1920, 1080).unwrap();
    let base = compile(cut.clone(), old.clone());
    let with_click = compile(cut.clone(), clicks);
    let altered = compile(cut, changed.clone());
    let whole = compile(all.clone(), old);
    let after = compile(all, changed);
    assert_ne!(whole.position(0.7), after.position(0.7));
    assert_eq!(base.scale(0.4), with_click.scale(0.4));
    assert_ne!(base.scale(0.44), with_click.scale(0.44));
    for i in (0..=1000).rev() {
        let time = i as f64 / 1000.;
        assert_eq!(base.position(time), altered.position(time));
        assert_eq!(base.position(time), with_click.position(time));
    }
    assert_eq!(whole.continuity().continuous_clip(1), clip(0., 1.5, 1.));
}
#[test]
fn invalid_tracks_are_rejected() {
    for raw in [
        json!({"Samples":[{"Time":1,"X":0.1,"Y":0.2},{"Time":0,"X":0.1,"Y":0.2}]}),
        json!({"Samples":[{"Time":0,"X":1.1,"Y":0.2}]}),
        json!({"Clicks":[{"Time":1,"X":0.1,"Y":0.2},{"Time":0,"X":0.1,"Y":0.2}]}),
    ] {
        assert!(Path::new(&trace(raw)).is_err());
    }
}
#[test]
fn preset_capture_application_and_document_roundtrip() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let expected: Value =
        serde_json::from_slice(&fs::read(dir.join("cursor-style.json")).unwrap()).unwrap();
    let imported: Value =
        serde_json::from_slice(&fs::read(dir.join("import.json")).unwrap()).unwrap();
    let legacy = Style::default();
    let preset = Style::import_preset();
    let applied = preset.apply_to(&legacy);
    let no_padding = Style::no_padding_preset();
    let hand = Style::deserialize(&expected["hand"]).unwrap();
    let document = json!({"Source":"generated","Width":1920,"Height":1080,"Fps":60,"SourceDuration":2,"Clips":[{"In":0,"Out":2}]});
    let bytes = |style: &Style| serde_json::to_vec(style).unwrap();
    assert_eq!(
        bytes(&Style::from_model(&Model::parse(document.clone()).unwrap()).unwrap()),
        bytes(&legacy)
    );
    assert_eq!(
        bytes(&Style::deserialize(&imported["Cursor"]).unwrap()),
        bytes(&applied)
    );
    for (key, value) in [
        ("legacy", legacy.clone()),
        ("importPreset", preset),
        ("applied", applied),
        ("recording", no_padding.apply_to(&legacy)),
        ("manualPreset", hand.as_preset()),
        ("restored", no_padding.apply_to(&hand)),
        ("hand", hand),
    ] {
        let mut doc = document.clone();
        doc["Cursor"] = serde_json::from_slice(&bytes(&value)).unwrap();
        let fields = doc["Cursor"].as_object().unwrap();
        // The legacy reference predates these per-project options.
        let mut reference = expected[key].clone();
        reference["DragReleaseScale"] = true.into();
        reference["HideWhileTyping"] = true.into();
        reference["LoopCursor"] = false.into();
        reference["OpticalStrength"] = json!(1.);
        reference["OpticalRange"] = json!(1.);
        assert_eq!(fields.len(), reference.as_object().unwrap().len());
        for (name, actual) in fields {
            let original = &reference[name];
            if actual.is_number() {
                assert_eq!(actual.as_f64(), original.as_f64(), "{key}.{name}");
            } else {
                assert_eq!(actual, original, "{key}.{name}");
            }
        }
        let first = Model::parse(doc).unwrap();
        let saved = serde_json::to_vec(&first.to_document()).unwrap();
        let opened = Model::decode(&saved).unwrap();
        assert_eq!(bytes(&Style::from_model(&opened).unwrap()), bytes(&value));
    }
}

#[test]
fn icon_dwell_and_library_edits_are_separate_plans() {
    let track = IconTrack::deserialize(json!({"Samples":[
        {"Time":0,"X":0,"Y":0},
        {"Time":0.2,"X":0,"Y":0,"Shape":"hand"},
        {"Time":0.24,"X":0.002,"Y":0,"Shape":"hand"},
        {"Time":0.3,"X":0,"Y":0,"Shape":"text"},
        {"Time":0.31,"X":0.008,"Y":0,"Shape":"text"},
        {"Time":0.42,"X":0.1,"Y":0,"Shape":"cross","Down":true},
        {"Time":0.45,"X":0.2,"Y":0,"Shape":"up","Down":true},
        {"Time":0.475,"X":0.3,"Y":0,"Shape":"hidden"},
        {"Time":0.49,"X":0.4,"Y":0,"Shape":"hand"},
        {"Time":0.495,"X":0.4,"Y":0,"Shape":"text"}
    ]}))
    .unwrap();
    let style = Style::default();
    let natural = track.compile(&style, clip(0., 1., 1.));
    assert_eq!(natural.at(0.26).unwrap().shape, "hand");
    assert_eq!(natural.at(0.35).unwrap().shape, "hand");
    assert_eq!(natural.at(0.425).unwrap().shape, "cross");
    assert_eq!(natural.at(0.46).unwrap().shape, "cross");
    assert_eq!(natural.at(0.48), None);
    assert_eq!(natural.at(0.492).unwrap().shape, "hand");
    let slow = track.compile(&style, clip(0., 1., 0.25));
    assert_eq!(slow.at(0.35).unwrap().shape, "text");
    let raw = Style {
        filter_changes: false,
        ..style.clone()
    };
    assert_eq!(
        track
            .compile(&raw, clip(0., 1., 1.))
            .at(0.46)
            .unwrap()
            .shape,
        "up"
    );
    assert_eq!(natural.at(0.46).unwrap().shape, "cross");
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let data: Value =
        serde_json::from_slice(&fs::read(dir.join("cursor-style.json")).unwrap()).unwrap();
    let configured = Style::deserialize(&data["hand"]).unwrap();
    let asset = &configured.library[0].image;
    let custom = IconTrack::deserialize(
        json!({"Assets":[asset],"Samples":[{"Time":0,"X":0.1,"Y":0.8,"Shape":"custom","Asset":0}]}),
    )
    .unwrap();
    let mut replacement = style.clone();
    replacement.library = configured.library;
    replacement.library[0].fingerprint =
        replacement.library[0].image.png.fingerprint.to_lowercase();
    let a = custom.compile(&style, clip(0., 1., 1.));
    let b = custom.compile(&replacement, clip(0., 1., 1.));
    let origin = |p: &mio_core::cursor::icons::Shapes| p.at(0.5).unwrap().origin;
    use mio_core::cursor::icons::Origin;
    assert_eq!(origin(&a), Origin::Captured);
    assert_eq!(origin(&b), Origin::Library);
    assert_eq!(origin(&a), Origin::Captured);
}
#[test]
fn reject_inconsistent_png_envelopes_and_oversized_libraries() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let data: Value =
        serde_json::from_slice(&fs::read(dir.join("cursor-style.json")).unwrap()).unwrap();
    let hand = &data["hand"];
    let picture = &hand["Library"][0]["Image"];
    let custom = IconTrack::deserialize(
        json!({"Assets":[picture],"Samples":[{"Time":0.2,"X":0.1,"Y":0.8,"Asset":0}]}),
    )
    .unwrap();
    custom.validate().unwrap();
    for (key, value) in [
        ("Width", 0),
        ("Width", 513),
        ("Height", 19),
        ("HotX", 19),
        ("HotY", -1),
    ] {
        let mut bad = hand.clone();
        bad["Library"][0]["Image"][key] = json!(value);
        assert!(Style::deserialize(bad).unwrap().validate().is_err());
    }
    let mut library = Style::deserialize(hand).unwrap();
    library.validate().unwrap();
    let mut other = library.library[0].clone();
    other.fingerprint.make_ascii_lowercase();
    library.library.push(other);
    assert!(library.validate().is_err());
    library.library.clear();
    let mut valid = Style::deserialize(hand).unwrap().library.pop().unwrap();
    for i in 0..65 {
        valid.fingerprint = format!("{i:064x}");
        library.library.push(valid.clone());
    }
    assert!(library.validate().is_err());
    library.library.pop();
    library.validate().unwrap();
    let track = IconTrack::deserialize(json!({"Assets":vec![picture;513]})).unwrap();
    assert!(track.validate().is_err());
    let mut style = Style::deserialize(hand).unwrap();
    let image = std::sync::Arc::get_mut(&mut style.library[0].image).unwrap();
    let bytes = std::sync::Arc::get_mut(&mut image.png.png).unwrap();
    let length = bytes.len();
    bytes[length - 7] = 0;
    assert!(style.validate().is_err());
}
