use mio_core::{camera::PointerTrack, model::Model};
use mio_pointer::PointerTrack as Full;
use mio_scene::NativeRenderer;
use serde_json::Value;
use std::{fs, path::PathBuf, sync::Arc};
mod support;
use support::{CONFIG, Error};

#[test]
fn loop_cursor_closes_the_edited_movie_on_real_frame_times_and_seeks() {
    use serde_json::json;
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let (w, h, pitch) = (640, 360, 640 * 4);
    let bg = [246u8, 242, 240, 255].repeat(pitch * 360 / 4);
    let trace = json!({"Samples":[
        {"Time":0, "X":0.9,"Y":0.8}, {"Time":1, "X":0.25,"Y":0.35},
        {"Time":1.3,"X":0.25,"Y":0.35}, {"Time":1.75,"X":0.5,"Y":0.7},
        {"Time":2, "X":0.5,"Y":0.7}, {"Time":3, "X":0.78,"Y":0.4},
        {"Time":4.5,"X":0.78,"Y":0.4}
    ], "Clicks":[], "Keys":[]});
    let pointer: PointerTrack = serde_json::from_value(trace.clone()).unwrap();
    let full = Arc::new(serde_json::from_value::<Full>(trace).unwrap());
    let mut doc = json!({
        "Source":"generated","Width":w,"Height":h,"Fps":60,"SourceDuration":4.5,
        "Clips":[{"In":1,"Out":1.75},{"In":2,"Out":4.5,"Speed":2}],
        "Scene":{"Padding":0,"Radius":0,"Shadow":0,"Border":false,"Background":"solid",
                 "CropLeft":0.1,"CropTop":0.1,"CropRight":0.1,"CropBottom":0.1},
        "Cursor":{"Size":4,"Smooth":0,"Blur":0.3,"Style":"tahoe","LoopCursor":true}
    });
    let model = Arc::new(Model::parse(doc.clone()).unwrap());
    assert_eq!(model.timeline.duration(), 2.);
    let mut engine = NativeRenderer::new_with_pointer(model, &pointer, full.clone(), w, h).unwrap();
    let render = |engine: &mut NativeRenderer, t| {
        let mut out = vec![0u8; bg.len()];
        engine.render_bgra(t, &bg, w, h, pitch, &mut out, pitch).unwrap();
        out
    };
    // Start on the last frame. No history from a previous draw is required.
    let last = render(&mut engine, 119. / 60.);
    let first = render(&mut engine, 0.);
    assert!(first == last);
    for fps in [10., 12., 15., 24., 25., 30., 50., 60.] {
        assert!(render(&mut engine, 2. - 1. / fps) == first, "{fps} fps");
    }
    let middle = render(&mut engine, 1.45);
    let returning = render(&mut engine, 1.69);
    assert!(first != middle && returning != first && returning != middle);
    assert!(render(&mut engine, 2.) == first);
    assert!(render(&mut engine, 1.69) == returning);
    if let Some(path) = std::env::var_os("MIO_CURSOR_LOOP_PROOF") {
        use std::io::Write;
        let mut file = fs::File::create(path).unwrap();
        for i in 0..120 {
            file.write_all(&render(&mut engine, i as f64 / 60.)).unwrap();
        }
    }
    doc["Cursor"]["LoopCursor"] = false.into();
    engine.replace_with_pointer(Arc::new(Model::parse(doc).unwrap()), &pointer, full).unwrap();
    assert!(render(&mut engine, 0.) == first);
    assert!(render(&mut engine, 1.45) == middle);
    assert!(render(&mut engine, 119. / 60.) == middle);
}

#[test]
fn rendered_press_stays_small_through_hold_and_drag_until_release() {
    use serde_json::json;
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    // Resolve the small difference between a short tap and a full press.
    let (w, h) = (960u32, 540u32);
    let pitch = 4 * w as usize;
    let bg = [128u8, 128, 128, 255].repeat((w * h) as usize);
    let mut out = bg.clone();
    // Start after the optional drag accent settles. Hold for seven frames at 60 Hz.
    let tap = 5.25;
    let up = tap + 7. / 60.;
    let trace = json!({
        "Samples": [
            {"Time":0.0, "X":0.25, "Y":0.5},
            {"Time":0.25, "X":0.25, "Y":0.5, "Down":true},
            {"Time":1.25, "X":0.25, "Y":0.5},
            {"Time":2.0, "X":0.25, "Y":0.5, "Down":true},
            {"Time":2.25, "X":0.25, "Y":0.5, "Down":true},
            {"Time":2.5, "X":0.375, "Y":0.5, "Down":true},
            {"Time":3.0, "X":0.625, "Y":0.5, "Down":true},
            {"Time":3.5, "X":0.625, "Y":0.5},
            {"Time":tap, "X":0.625, "Y":0.5, "Down":true},
            {"Time":up, "X":0.625, "Y":0.5},
            {"Time":6.0, "X":0.625, "Y":0.5}
        ],
        "Clicks": [{"Time":0.25, "X":0.25, "Y":0.5}, {"Time":2.0, "X":0.25, "Y":0.5},
                   {"Time":tap, "X":0.625, "Y":0.5}],
        "Keys":[]
    });
    let pointer: PointerTrack = serde_json::from_value(trace.clone()).unwrap();
    let full = Arc::new(serde_json::from_value::<Full>(trace).unwrap());
    let model = |lift: bool| {
        Arc::new(Model::parse(json!({
            "Source":"generated", "Width":w, "Height":h, "Fps":60,
            "SourceDuration":6, "Clips":[{"In":0,"Out":6}],
            "Scene":{"Padding":0,"Radius":0,"Shadow":0,"Border":false,
                     "Background":"solid","Color":"#808080"},
            "Cursor":{"Press":1,"PressDurationMs":500,"DragReleaseScale":lift,
                      "Size":7,"Shadow":false,"Blur":0,"Smooth":0,"Sway":0}
        })).unwrap())
    };
    let mut engine =
        NativeRenderer::new_with_pointer(model(false), &pointer, full.clone(), w, h).unwrap();
    for lift in [false, true] {
        if lift {
            engine.replace_with_pointer(model(true), &pointer, full.clone()).unwrap();
        }
        // On flat gray, contrast integrates the arrow's area regardless of its
        // position. The square root gives a linear scale without edge thresholds.
        let mut size = |t| {
            engine.render_bgra(t, &bg, w, h, pitch, &mut out, pitch).unwrap();
            let ink: u64 = out.chunks_exact(4).map(|p| p[0].abs_diff(out[0]) as u64).sum();
            (ink as f64).sqrt()
        };
        let rest = size(0.);
        assert!(rest > 0.);
        let mut check = |t, expected: f64| {
            let scale = size(t) / rest;
            assert!((scale - expected).abs() < 0.02, "lift={lift} t={t} scale={scale}");
        };
        // Compare rendered scales at the reference half-travel and 90% times.
        for start in [0.25, 2.] {
            check(start - 0.01, 1.);
            check(start + 0.075, 0.86);
            check(start + 0.200, 0.748);
            check(start + 0.430, 0.72);
        }
        for t in [1.0, 1.25, 2.75, 3.49, 3.5] {
            check(t, 0.72);
        }
        check(1.25 + 0.070, 0.86);
        check(1.25 + 0.215, 0.972);
        check(1.25 + 0.460, 1.);
        if lift {
            check(3.5 + 0.165, 1.74);
        } else {
            check(3.5 + 0.070, 0.86);
            check(3.5 + 0.215, 0.972);
            check(3.5 + 0.460, 1.);
        }
        // Button-up reverses the partial press without forcing full shrink.
        check(tap - 0.01, 1.);
        check(tap + 0.075, 0.86);
        check(up, 0.801);
        check(up + 0.070, 0.900);
        check(up + 0.460, 1.);
    }
}

#[test]
fn rendered_optical_click_uses_release_for_taps_and_press_for_drags() {
    use serde_json::json;
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let (w, h) = (640u32, 360u32);
    let pitch = 4 * w as usize;
    let mut bg = [25u8, 25, 25, 255].repeat((w * h) as usize);
    bg[228 * pitch..230 * pitch].fill(255);
    let trace = json!({
        "Samples":[
            {"Time":0.0, "X":0.5, "Y":0.5},
            {"Time":0.1, "X":0.5, "Y":0.5, "Down":true},
            {"Time":0.4, "X":0.5, "Y":0.5},
            {"Time":2.0, "X":0.5, "Y":0.5}
        ],
        "Clicks":[{"Time":0.1, "X":0.5, "Y":0.5}], "Keys":[]
    });
    let pointer: PointerTrack = serde_json::from_value(trace.clone()).unwrap();
    let full = Arc::new(serde_json::from_value::<Full>(trace).unwrap());
    let model = Model::parse(json!({
        "Source":"generated", "Width":w, "Height":h, "Fps":60,
        "SourceDuration":2, "Clips":[{"In":0,"Out":2}],
        "Scene":{"Padding":0,"Radius":0,"Shadow":0,"Border":false,
                 "Background":"solid","Color":"#191919"},
        "Cursor":{"Effect":"optical","Press":0,"Size":0.5,"Shadow":false,
                  "Blur":0,"Smooth":0,"Sway":0}
    })).unwrap();
    let mut doc = model.to_document();
    let mut engine = NativeRenderer::new_with_pointer(Arc::new(model), &pointer, full.clone(), w, h).unwrap();
    let render = |engine: &mut NativeRenderer, t| {
        let mut out = vec![0; bg.len()];
        engine.render_bgra(t, &bg, w, h, pitch, &mut out, pitch).unwrap();
        out
    };
    let rest = render(&mut engine, 0.);
    assert!(render(&mut engine, 0.3) == rest && render(&mut engine, 0.4) == rest);
    let peak = 0.4 + 8. / 60.;
    let wave = render(&mut engine, peak);
    let line = 228 * pitch;
    assert_eq!(&wave[line..line + 100], &rest[line..line + 100]);
    assert!(wave[line..line + 14 * pitch].chunks_exact(4).any(|p| p[0].abs_diff(p[2]) > 24));
    assert!(wave[line + pitch / 2] < rest[line + pitch / 2]);
    assert!(render(&mut engine, 1.1) == rest);
    assert!(render(&mut engine, peak) == wave);

    let mut with_strength = |effect: &str, strength: f32| {
        doc["Cursor"]["Effect"] = json!(effect);
        doc["Cursor"]["OpticalStrength"] = json!(strength);
        let model = Arc::new(Model::parse(doc.clone()).unwrap());
        engine.replace_with_pointer(model, &pointer, full.clone()).unwrap();
        render(&mut engine, peak)
    };
    assert!(with_strength("optical", 0.) == rest);
    assert!(with_strength("optical", 1.) == wave);
    // Track the displaced horizontal line in green, independent of the red/blue fringe.
    let bright_row = |pixels: &[u8]| {
        (220..270).max_by_key(|&y| pixels[y * pitch + pitch / 2 + 1]).unwrap()
    };
    assert!(bright_row(&with_strength("optical", 0.5)) < bright_row(&wave));
    assert!(bright_row(&with_strength("optical", 2.)) > bright_row(&wave));
    assert!(with_strength("halo", 0.) == with_strength("halo", 2.));

    let mut with_range = |range: f32| {
        doc["Cursor"]["Effect"] = json!("optical");
        doc["Cursor"]["OpticalStrength"] = json!(1.);
        doc["Cursor"]["OpticalRange"] = json!(range);
        let model = Arc::new(Model::parse(doc.clone()).unwrap());
        engine.replace_with_pointer(model, &pointer, full.clone()).unwrap();
        render(&mut engine, peak)
    };
    // A narrow wave cannot reach the line. At double range the same wave
    // reaches a point well outside the original dispatch rectangle.
    let far = line + pitch / 2 + 165 * 4;
    assert!(with_range(0.25)[line..] == rest[line..]);
    assert_eq!(wave[far], rest[far]);
    assert!(with_range(2.)[far] < rest[far]);
    assert!(with_range(1.) == wave);

    // At the same age the horizontal line must have the exact same distortion
    // as a stationary tap, even after the pointer has moved far to the right.
    let drag = json!({
        "Samples":[
            {"Time":0.0, "X":0.5, "Y":0.5},
            {"Time":0.1, "X":0.5, "Y":0.5, "Down":true},
            {"Time":0.18, "X":0.85, "Y":0.5, "Down":true},
            {"Time":1.0, "X":0.85, "Y":0.5},
            {"Time":2.0, "X":0.85, "Y":0.5}
        ],
        "Clicks":[{"Time":0.1, "X":0.5, "Y":0.5}], "Keys":[]
    });
    doc["Cursor"]["Effect"] = json!("optical");
    doc["Cursor"]["OpticalStrength"] = json!(1.);
    let model = Arc::new(Model::parse(doc).unwrap());
    let pointer: PointerTrack = serde_json::from_value(drag.clone()).unwrap();
    let full = Arc::new(serde_json::from_value::<Full>(drag).unwrap());
    engine.replace_with_pointer(model, &pointer, full).unwrap();
    let band = line..line + 14 * pitch;
    assert!(render(&mut engine, 1. + 8. / 60.) == render(&mut engine, 1.9));
    assert!(render(&mut engine, 0.1 + 8. / 60.)[band.clone()] == wave[band]);
}

#[test]
fn rendered_typing_fades_cursor() {
    use serde_json::json;
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let (w, h) = (384u32, 216u32);
    let pitch = 4 * w as usize;
    let bg = [128u8, 128, 128, 255].repeat((w * h) as usize);
    let trace = json!({
        "Samples": [
            {"Time":0.0, "X":0.25, "Y":0.5},
            {"Time":2.39, "X":0.25, "Y":0.5},
            {"Time":2.4, "X":0.5, "Y":0.5},
            {"Time":5.0, "X":0.5, "Y":0.5}
        ],
        "Typing":[{"Time":0.5},{"Time":1.0},{"Time":2.0},{"Time":3.0}],
        "Clicks":[{"Time":3.4,"X":0.5,"Y":0.5}], "Keys":[]
    });
    let pointer: PointerTrack = serde_json::from_value(trace.clone()).unwrap();
    let full = Arc::new(serde_json::from_value::<Full>(trace).unwrap());
    let mut doc = json!({
        "Source":"generated", "Width":w, "Height":h, "Fps":60,
        "SourceDuration":5, "Clips":[{"In":0,"Out":5}],
        "Scene":{"Padding":0,"Radius":0,"Shadow":0,"Border":false,
                 "Background":"solid","Color":"#808080"},
        "Cursor":{"Press":0,"Size":7,"Shadow":true,"Blur":0,"Smooth":0,"Sway":0}
    });
    let model = Arc::new(Model::parse(doc.clone()).unwrap());
    let mut engine = NativeRenderer::new_with_pointer(model, &pointer, full.clone(), w, h).unwrap();
    let frame = |engine: &mut NativeRenderer, t| {
        let mut out = bg.clone();
        engine.render_bgra(t, &bg, w, h, pitch, &mut out, pitch).unwrap();
        let gray = out[0] as f32;
        out.chunks_exact(4).map(|p| p[0] as f32 - gray).collect::<Vec<_>>()
    };
    // Compare signed contrast per pixel so a scale, shift or leftover shadow
    // cannot stand in for a simple fade. Replay out of order to cover seeks.
    let left = frame(&mut engine, 0.);
    let right = frame(&mut engine, 4.);
    for (t, alpha) in [
        (1.91, 1.0_f32), (0.57, 0.5), (0.5, 1.), (0.65, 0.), (1.5, 0.),
        (1.75, 0.), (1.83, 0.5), (2.3, 0.), (2.48, 0.5), (2.57, 1.),
        (3.48, 0.5), (3.35, 0.), (3.57, 1.), (0.57, 0.5),
    ] {
        let reference = if t < 2.4 { &left } else { &right };
        let total = reference.iter().map(|p| p.abs()).sum::<f32>();
        let error = frame(&mut engine, t).iter().zip(reference)
            .map(|(p, r)| (p - alpha * r).abs()).sum::<f32>();
        assert!(total > 0. && error < total * 0.04, "t={t}, opacity={alpha}, error={error}/{total}");
    }
    doc["Cursor"]["HideWhileTyping"] = false.into();
    engine.replace_with_pointer(Arc::new(Model::parse(doc).unwrap()), &pointer, full).unwrap();
    assert!(frame(&mut engine, 1.5) == left, "disabled fade must preserve every cursor pixel");
}

#[test]
fn cursor_over_flat_scene() {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1"))
        .join("scene");
    let cases: Vec<Value> = serde_json::from_slice(
        &fs::read(root.join("cursor.json")).expect("Run crates/scene/oracle -- --cursor"),
    )
    .unwrap();
    let (w, h) = (640, 360);
    let bg = CONFIG.repeat(w * h);
    let mut out = bg.clone();
    let mut worker = None::<NativeRenderer>;
    let mut total = Error::default();
    let mut extended = Error::default();
    let chart: Vec<Value> =
        serde_json::from_slice(&fs::read(root.join("cursor-mix.json")).unwrap()).unwrap();
    let mut blends = 0;
    for row in chart {
        let alpha = (row["opacity"].as_f64().unwrap() as f32 * 255.).round() as usize;
        for (i, v) in row["values"].as_array().unwrap().iter().enumerate() {
            assert_eq!(v.as_u64().unwrap() as usize, (i * alpha + 255) >> 8);
            blends += 1;
        }
    }
    assert_eq!(blends, 2304);
    let mut alphas = 0;
    let mut retimed = 0;
    let mut replay = bg.clone();
    let (mut peak, mut difference, mut weight) = (0f64, 0u64, 0u64);
    let black = [0, 0, 0, 255].repeat(w * h);
    let white = [255u8; 4].repeat(w * h);
    let mut dark = black.clone();
    let mut light = white.clone();
    for case in cases {
        let label = case["name"].as_str().unwrap();
        let model = Arc::new(Model::parse(case["model"].clone()).unwrap());
        let pointer: PointerTrack = serde_json::from_value(case["pointer"].clone()).unwrap();
        let full: Full = serde_json::from_value(case["pointer"].clone()).unwrap();
        if let Some(old) = worker.as_mut() {
            old.replace_with_pointer(model, &pointer, Arc::new(full))
                .unwrap();
        } else {
            worker = Some(
                NativeRenderer::new_with_pointer(
                    model,
                    &pointer,
                    Arc::new(full),
                    w as u32,
                    h as u32,
                )
                .unwrap(),
            );
        }
        let engine = worker.as_mut().unwrap();
        let mut err = Error::default();
        let frames = case["frames"].as_array().unwrap();
        let mut start = None;
        for entry in frames {
            let t = entry["time"].as_f64().unwrap();
            let image = entry["image"].as_str().unwrap();
            let ref_bytes = fs::read(root.join(image)).unwrap();
            // These fixture times straddle the old anticipatory press or
            // click-only recovery. Keep the other oracle frames byte-checked.
            let changed = match label {
                "path" | "zoom" => {
                    matches!(t, 0.45 | 0.49 | 0.5 | 0.51 | 0.72 | 0.84 | 1.55 | 1.7)
                }
                "cuts" => matches!(t, 0.48 | 0.5 | 0.51 | 0.92 | 0.99 | 1.0 | 1.1),
                "halo" => matches!(t, 0.49 | 0.5 | 0.54 | 0.723 | 0.92),
                "crop" => matches!(t, 0.46 | 1.51),
                "press" => t > 0.4 && t <= 0.51,
                _ => false,
            };
            if let Some(alpha) = entry["opaque"].as_u64() {
                engine
                    .render_bgra(t, &black, w as _, h as _, 4 * w, &mut dark, 4 * w)
                    .unwrap();
                engine
                    .render_bgra(t, &white, w as _, h as _, 4 * w, &mut light, 4 * w)
                    .unwrap();
                let opacity = dark
                    .chunks_exact(4)
                    .zip(light.chunks_exact(4))
                    .map(|(a, b)| 255u64 + a[0] as u64 - b[0] as u64)
                    .sum::<u64>();
                if std::env::var_os("MIO_CURSOR_COMPARE").is_some()
                    && (label == "swing" || label == "path")
                {
                    let planes: Vec<u8> = dark
                        .chunks_exact(4)
                        .zip(light.chunks_exact(4))
                        .map(|(d, l)| 255 - l[0] + d[0])
                        .collect();
                    fs::write(root.join(format!("native-alpha-{image}")), planes).unwrap();
                }
                alphas += 1;
                if changed {
                    let larger = t < 0.6 || matches!(t, 0.72 | 0.723 | 1.0 | 1.51);
                    assert!(
                        if larger { opacity > alpha } else { opacity < alpha },
                        "{label} {t}: {opacity} vs {alpha}"
                    );
                } else {
                    let delta = opacity.abs_diff(alpha);
                    if alpha == 0 {
                        assert_eq!(opacity, 0, "{label} {t}");
                    }
                    let relative = delta as f64 / alpha.max(255) as f64;
                    if relative > 0.01 {
                        println!("opacity delta {label} {t}: {opacity} vs {alpha}");
                    }
                    peak = peak.max(relative);
                    difference += delta;
                    weight += alpha;
                }
            }
            engine
                .render_bgra(t, &bg, w as _, h as _, 4 * w, &mut out, 4 * w)
                .unwrap();
            if start.is_none() {
                start = Some((t, out.clone()));
            }
            assert_eq!(ref_bytes.len(), out.len());
            if changed {
                engine.compose_resident(t).unwrap();
                engine.read_bgra(&mut replay, 4 * w).unwrap();
                assert!(out == replay && out != ref_bytes, "{label} {t}");
                retimed += 1;
                continue;
            }
            if label == "swing" || label.starts_with("isolated-") || label.starts_with("cropped-") {
                extended.collect(&out, &ref_bytes);
            } else {
                total.collect(&out, &ref_bytes);
            }
            err.collect(&out, &ref_bytes);
            if std::env::var_os("MIO_CURSOR_COMPARE").is_some() {
                let mut single = Error::default();
                single.collect(&out, &ref_bytes);
                single.print(image);
                fs::write(root.join(format!("native-{image}")), &out).unwrap();
            }
        }
        let (t, first) = start.unwrap();
        engine.compose_resident(t).unwrap();
        engine.read_bgra(&mut out, 4 * w).unwrap();
        assert!(out == first, "non-deterministic seek {label}");
        err.print(label);
        match label {
            "hidden" => assert_eq!(err.different, 0),
            "path" | "zoom" | "crop" | "swing" => assert!(err.maximum <= 4 && err.mae() < 0.5),
            "press" => assert!(err.mae() < 0.004 && err.maximum <= 2),
            "halo" | "cuts" => assert!(err.mae() < 0.75 && err.maximum <= 4),
            s if s.ends_with("ripple") || s.ends_with("halo") => assert!(err.maximum <= 3),
            _ => assert_eq!(err.different, 0, "{label}"),
        }
    }
    total.print("all");
    println!("{alphas} alpha sums {difference}/{weight}, peak {peak}");
    extended.print("extended");
    assert_eq!(alphas, 248);
    assert!(difference as f64 / (weight as f64) < 0.00004 && peak < 0.0015);
    assert_eq!(retimed, 36);
    assert_eq!(total.cases + retimed, 226);
    assert_eq!(extended.cases, 43);
    assert!(extended.maximum <= 2 && extended.mae() < 0.4);
    assert!(total.mae() < 0.22 && total.exact >= 160 && total.maximum <= 2 && total.large == 0);
}
