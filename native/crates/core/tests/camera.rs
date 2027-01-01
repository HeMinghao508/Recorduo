use mio_core::{
    camera::*,
    clock::{Clip, Timeline},
    motion::{Motion, Spring, Tuning},
};
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[test]
fn event_budget_rejects_repeated_caret_and_legacy_taps_before_expansion() {
    let clip = Clip {
        input: 0.,
        out: 100.,
        speed: 1.,
    };
    let timeline = Timeline::new(vec![clip; 5000], 100.).unwrap();
    let taps: Vec<_> = (0..1500).map(|i| i as f64 / 15.).collect();
    let points = taps
        .iter()
        .map(|&time| TypingPoint {
            time,
            x: Some(0.5),
            y: Some(0.5),
        })
        .collect();
    let mut track = PointerTrack {
        taps,
        typing: Some(points),
        ..Default::default()
    };
    assert!(Input::new(&timeline, &track, Rect::default()).is_err());
    track.typing = None;
    assert!(Input::new(&timeline, &track, Rect::default()).is_err());
    track.typing = Some(vec![]);
    assert!(Input::new(&timeline, &track, Rect::default()).is_ok());
}

#[derive(Deserialize)]
struct Probe {
    time: f64,
    #[serde(rename = "Scale")]
    scale: f32,
    offset: Point,
    webcam: f32,
    frame: Rect,
    xy: Point,
    scene: Point,
    screen: Point,
    source: Point,
}
#[derive(Deserialize)]
struct First {
    t: f64,
    pos: Option<Point>,
}
#[derive(Deserialize)]
struct Fitted {
    w: u32,
    h: u32,
    frame: Rect,
}
#[derive(Deserialize)]
struct Case {
    fitted: Vec<Fitted>,
    name: String,
    #[serde(rename = "Clips")]
    clips: Vec<Clip>,
    #[serde(rename = "Zooms")]
    zooms: Vec<ZoomClip>,
    #[serde(rename = "Camera")]
    settings: Settings,
    #[serde(rename = "Pointer")]
    pointer: PointerTrack,
    #[serde(rename = "Lenses")]
    lenses: Vec<ZoomClip>,
    #[serde(rename = "canSuggest")]
    can_suggest: bool,
    crop: Rect,
    suggestions: Vec<ZoomClip>,
    typing: Vec<TypingFocus>,
    probes: Vec<Probe>,
    first: Vec<First>,
}

#[test]
fn frozen_camera_parity() {
    let path = PathBuf::from(
        std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1, run tools/Oracle"),
    )
    .join("camera.json");
    let cases: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let mut probes = 0;
    let mut lens_count = 0;
    let mut suggestions = 0;
    let mut typing = 0;
    let mut snapshots = Vec::new();
    for value in cases {
        let c = Case::deserialize(&value).unwrap();
        let model=mio_core::model::Model::parse(serde_json::json!({
            "Source":"synthetic","Width":1920,"Height":1080,"Fps":60,"SourceDuration":20,
            "Clips":value["Clips"],"Camera":value["Camera"],"Zooms":value["Zooms"],"Scene":value["Scene"]
        })).unwrap();
        assert_eq!(Rect::crop_from_model(&model).unwrap(), c.crop);
        for fit in &c.fitted {
            assert_eq!(
                Rect::frame_from_model(&model, fit.w, fit.h).unwrap(),
                fit.frame,
                "{} {}×{}",
                c.name,
                fit.w,
                fit.h
            );
        }
        let from_model = Camera::from_model(&model, &c.pointer).unwrap();
        let mapped = Input::from_model(&model, &c.pointer).unwrap();
        assert_eq!(
            mapped.suggest(Settings::from_model(&model).unwrap()),
            c.suggestions
        );
        let timeline = Timeline::new(c.clips, 20.).unwrap();
        let input = Input::new(&timeline, &c.pointer, c.crop).unwrap();
        let name = &c.name;
        assert_eq!(input.can_suggest(), c.can_suggest, "{name} eligibility");
        assert_eq!(input.typing(), c.typing, "{name} typing");
        assert_eq!(input.suggest(c.settings), c.suggestions, "{name} auto");
        for e in c.first {
            assert_eq!(
                input.first_typing(e.t, e.t + 1.5),
                e.pos,
                "{name} first {}",
                e.t
            );
        }
        let cam = input.compile(&c.zooms, c.settings).unwrap();
        assert_eq!(cam.lenses(), c.lenses, "{name} lenses");
        lens_count += c.lenses.len();
        suggestions += c.suggestions.len();
        typing += c.typing.len();
        for probe in &c.probes {
            let t = probe.time;
            let pose = cam.at(t, probe.frame);
            assert_eq!(pose, from_model.at(t, probe.frame));
            assert_eq!(pose.scale, probe.scale, "{name} scale {t}");
            assert_eq!(pose.offset, probe.offset, "{name} offset {t}");
            assert_eq!(pose.webcam_progress, probe.webcam, "{name} webcam {t}");
            assert_eq!(pose.to_scene(probe.xy), probe.scene, "{name} scene {t}");
            assert_eq!(pose.to_source(probe.xy), probe.source, "{name} source {t}");
            assert_eq!(pose.to_screen(probe.xy), probe.screen, "{name} screen {t}");
            probes += 1;
        }
        snapshots.push((cam, c.probes));
    }
    // Drop the original timelines, tracks and all input indexes. Revisit the
    // old snapshot plans in reverse with arbitrary frame changes.
    for (cam, poses) in snapshots.iter().rev() {
        for p in poses.iter().rev() {
            let actual = cam.at(p.time, p.frame);
            assert_eq!(
                (actual.scale, actual.offset, actual.webcam_progress),
                (p.scale, p.offset, p.webcam)
            );
        }
    }
    assert!(snapshots.len() >= 67 && probes > 21000);
    println!(
        "{} snapshots, {lens_count} resolved lenses, {suggestions} suggestions, {typing} typing anchors, {probes} exact pose probes plus reverse replay",
        snapshots.len()
    );
}

fn timeline() -> Timeline {
    Timeline::new(
        vec![Clip {
            input: 0.,
            out: 12.,
            speed: 1.,
        }],
        12.,
    )
    .unwrap()
}

#[test]
fn timing_edits_reuse_gestures_without_changing_previous_plan() {
    let timeline = timeline();
    let track = PointerTrack {
        samples: (0..2400)
            .map(|i| Sample {
                time: i as f64 / 240.,
                x: 0.5 + 0.4 * (i as f32 / 880.).sin(),
                y: 0.3,
                down: false,
                shape: Shape::Other,
            })
            .collect(),
        ..Default::default()
    };
    let input = Input::new(&timeline, &track, Rect::default()).unwrap();
    let zooms = [
        ZoomClip {
            start: 0.,
            end: 4.,
            scale: 2.3,
            ..Default::default()
        },
        ZoomClip {
            start: 4.8,
            end: 10.,
            scale: 3.,
            ..Default::default()
        },
    ];
    let base = input.compile(&zooms, Settings::default()).unwrap();
    let prior = base.at(0.5, Rect::default());
    let tuned = Settings {
        tuning: Some(Tuning {
            enabled: true,
            connection_gap: 0.,
            enter_scale: 1.3,
            spring: Some(Spring {
                stiffness: 400.,
                damping: 8.,
                mass: 0.5,
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let edit = base.retime(tuned).unwrap();
    let fresh = input.compile(&zooms, tuned).unwrap();
    for i in 0..720 {
        let t = i as f64 / 60.;
        assert_eq!(edit.at(t, Rect::default()), fresh.at(t, Rect::default()));
    }
    assert_ne!(edit.at(0.5, Rect::default()), prior);
    assert_eq!(base.at(0.5, Rect::default()), prior);
    for changed in [
        Settings {
            connect: false,
            ..Default::default()
        },
        Settings {
            motion: Motion::Responsive,
            ..Default::default()
        },
        Settings {
            safe_area: 0.75,
            ..Default::default()
        },
    ] {
        assert!(base.retime(changed).is_none());
    }
}

#[test]
fn rejected_invalid_input_and_ignored_empty_layers() {
    let timeline = timeline();
    let empty = PointerTrack::default();
    let input = Input::new(&timeline, &empty, Rect::default()).unwrap();
    let cam = input
        .compile(&[ZoomClip::default()], Settings::default())
        .unwrap();
    assert!(cam.lenses().is_empty());
    assert_eq!(cam.at(1., Rect::default()).scale, 1.);
    assert!(
        input
            .compile(
                &[ZoomClip {
                    scale: f32::NAN,
                    ..Default::default()
                }],
                Settings::default()
            )
            .is_err()
    );
    assert!(
        Input::new(
            &timeline,
            &empty,
            Rect {
                top: 1.,
                ..Default::default()
            }
        )
        .is_err()
    );
    for invalid in [
        PointerTrack {
            taps: vec![1., 0.5],
            ..Default::default()
        },
        PointerTrack {
            typing: Some(vec![TypingPoint {
                time: 1.,
                x: Some(0.5),
                y: None,
            }]),
            ..Default::default()
        },
        PointerTrack {
            clicks: vec![Click {
                time: f64::NAN,
                x: 0.5,
                y: 0.5,
                button: 0,
            }],
            ..Default::default()
        },
    ] {
        assert!(Input::new(&timeline, &invalid, Rect::default()).is_err());
    }
}

#[test]
fn motion_ids_defaults_limits_and_old_tuning() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let reference: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("camera-profiles.json")).unwrap()).unwrap();
    assert_eq!(
        serde_json::json!(Motion::MENU.map(|m| m as i32)),
        reference["menu"]
    );
    for entry in reference["profiles"].as_array().unwrap() {
        let id = entry["id"].as_i64().unwrap();
        let mode = Motion::from(id);
        let profile = mode.profile();
        assert_eq!(id, mode as i64);
        assert_eq!(profile.duration, entry["Duration"].as_f64().unwrap());
        for (v, key) in [
            (profile.tracking, "Tracking"),
            (profile.area, "SafeArea"),
            (profile.smooth, "Smooth"),
            (profile.sway, "Sway"),
            (profile.blur, "CursorBlur"),
        ] {
            assert_eq!(v, entry[key].as_f64().unwrap() as f32);
        }
    }
    let old: Settings = serde_json::from_str("{}").unwrap();
    let clip: ZoomClip = serde_json::from_str(r#"{"Start":1,"End":5}"#).unwrap();
    assert_eq!(
        (clip.x, clip.y, clip.scale, clip.follow),
        (0.5, 0.5, 1.8, true)
    );
    assert!(old.connect);
    assert_eq!(old.blur, 2.);
    let import: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("import.json")).unwrap()).unwrap();
    let new = Settings::deserialize(&import["Camera"]).unwrap();
    assert_eq!(new.blur, 3.);
    assert_eq!(Tuning::default().connection_gap, 1.35);
    for (speed, area, gap, bias) in [(0.25, 0.1, 0., -0.9), (2.5, 0.92, 3., 0.9)] {
        let t = Tuning {
            enabled: true,
            enter_scale: speed,
            exit_scale: speed,
            tracking: speed as f32,
            safe_area: Some(area),
            connection_gap: gap,
            bias,
            spring: Some(Spring {
                damping: 0.,
                ..Default::default()
            }),
        };
        let ok = t.active();
        assert_eq!(ok.spring, None);
        assert_eq!(
            (
                ok.enter_scale,
                ok.exit_scale,
                ok.tracking,
                ok.safe_area,
                ok.connection_gap,
                ok.bias
            ),
            (speed, speed, speed as f32, Some(area), gap, bias)
        );
        for bad in [
            Tuning {
                enabled: false,
                ..t
            },
            Tuning { bias: 0.91, ..t },
            Tuning {
                tracking: 2.51,
                ..t
            },
            Tuning {
                safe_area: Some(0.099),
                ..t
            },
            Tuning {
                connection_gap: 3.01,
                ..t
            },
            Tuning {
                enter_scale: 0.24,
                ..t
            },
            Tuning {
                exit_scale: 2.51,
                ..t
            },
        ] {
            assert!(!bad.active().enabled);
        }
    }
}

// Original ZoomContinuity regression. Compare progress crossings, not just the
// stored timing value, to detect hidden compression of short layers.
#[test]
fn short_lens_clocks_and_handoff_velocity() {
    let timeline = timeline();
    let pointer = PointerTrack::default();
    let input = Input::new(&timeline, &pointer, Rect::default()).unwrap();
    let frame = Rect::default();
    let cross = |c: &Camera, mut a: f64, mut b: f64, level: f32, up: bool| {
        for _ in 0..32 {
            let at = (a + b) * 0.5;
            if (c.at(at, frame).scale < 1. + level) == up {
                a = at;
            } else {
                b = at;
            }
        }
        b
    };
    for mode in [
        Motion::Smooth,
        Motion::LegacySmooth,
        Motion::Responsive,
        Motion::Fast,
    ] {
        let settings = Settings {
            motion: mode,
            ..Default::default()
        };
        let lens = ZoomClip {
            start: 3.,
            end: 9.,
            scale: 2.,
            follow: false,
            ..Default::default()
        };
        for full in [
            lens,
            ZoomClip {
                transition: 1.75,
                exit_transition: Some(1.25),
                ..lens
            },
        ] {
            let reference = input.compile(&[full], settings).unwrap();
            for length in [0.05, 0.3, 0.5, 1.2, 2., 3.4] {
                let shot = input
                    .compile(
                        &[ZoomClip {
                            end: 3. + length,
                            ..full
                        }],
                        settings,
                    )
                    .unwrap();
                let (mut a, mut b) = (2., 8.);
                for _ in 0..40 {
                    let d = (b - a) / 3.;
                    if shot.at(a + d, frame).scale < shot.at(b - d, frame).scale {
                        a += d;
                    } else {
                        b -= d;
                    }
                }
                assert!(shot.at(b, frame).scale > 1.9999);
                for up in [true, false] {
                    let shift = |level| {
                        if up {
                            cross(&shot, 0., b, level, up) - cross(&reference, 0., 6., level, up)
                        } else {
                            cross(&shot, b, 12., level, up) - cross(&reference, 6., 12., level, up)
                        }
                    };
                    let m = shift(0.5);
                    assert!((shift(0.1) - m).abs() < 1e-5 && (shift(0.9) - m).abs() < 1e-5);
                }
            }
        }
        let left = ZoomClip {
            start: 0.,
            end: 3.,
            x: 0.25,
            ..lens
        };
        let right = ZoomClip {
            start: 3.,
            end: 7.,
            x: 0.75,
            ..lens
        };
        let dt = 1. / 240.;
        let mut speed = None;
        for gap in [0., 0.01, 0.08, 0.4, 1.35] {
            for length in [0.07, 0.5, 3.] {
                let next = ZoomClip {
                    start: 3. + gap,
                    end: 3. + gap + length,
                    ..right
                };
                let camera = input.compile(&[left, next], settings).unwrap();
                let x = |t| -(camera.at(t, frame).offset[0] as f64);
                let cut = 3. + gap * 0.5;
                let incoming = (x(cut) - x(cut - dt)) / dt;
                let outgoing = (x(cut + dt) - x(cut)) / dt;
                assert!((x(cut) - 0.5).abs() < 0.0001);
                assert!(
                    incoming > 0.3 && (incoming - *speed.get_or_insert(incoming)).abs() < 0.001
                );
                assert!((incoming - outgoing).abs() < incoming * 0.09);
                for n in -10..=10 {
                    let t = cut + n as f64 * dt;
                    assert!(x(t) > x(t - dt));
                    let pose = camera.at(t, frame);
                    assert_eq!((pose.scale, pose.webcam_progress), (2., 1.));
                }
            }
        }
        let middle = ZoomClip {
            start: 3.,
            end: 3.09,
            x: 0.5,
            ..left
        };
        let chain = input
            .compile(
                &[
                    left,
                    middle,
                    ZoomClip {
                        start: middle.end,
                        ..right
                    },
                ],
                settings,
            )
            .unwrap();
        let mut last = chain.at(2.8, frame);
        for n in 1..120 {
            let t = 2.8 + n as f64 * dt;
            let current = chain.at(t, frame);
            let travel = last.offset[0] - current.offset[0];
            assert!((-1e-6..0.03).contains(&travel));
            if (2.96..=3.14).contains(&t) {
                assert!(travel > 0.00001);
            }
            last = current;
        }
    }
}

#[test]
fn preset_timing_and_pinned_pair() {
    let lens = ZoomClip {
        start: 1.,
        end: 1.05,
        ..Default::default()
    };
    let mode = Settings {
        motion: Motion::Fast,
        ..Default::default()
    };
    assert_eq!(lens.timing(mode), (1., 1.));
    let speed = Settings {
        motion: Motion::Responsive,
        tuning: Some(Tuning {
            enabled: true,
            enter_scale: 0.5,
            exit_scale: 2.,
            ..Default::default()
        }),
        ..Default::default()
    };
    let edited = lens.with_timing(true, 1.75, mode);
    assert_eq!(edited.timing(speed), (1.75, 1.));
    let pinned = edited.with_timing(false, 1.25, speed);
    assert_eq!(pinned.timing(mode), (1.75, 1.25));
    assert_eq!(pinned.use_preset_timing(), lens);
    assert_eq!(pinned.use_preset_timing().timing(speed), lens.timing(speed));
    let old = ZoomClip {
        transition: 7.,
        exit_transition: Some(9.),
        ..pinned
    };
    assert_eq!(old.with_timing(true, 30., mode).timing(mode), (9., 9.));
    assert_eq!(old.with_timing(false, 0., mode).timing(mode), (7., 0.04));
}
