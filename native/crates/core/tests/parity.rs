use mio_core::{clock::*, history::History, model::*, motion::*};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
fn reference(name: &str) -> Value {
    let file = PathBuf::from(
        std::env::var_os("MIO_ORACLE_DIR").expect("Run tools/Env.ps1 and tools/Oracle first"),
    )
    .join(format!("{name}.json"));
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}
fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-10, "{a} differs from {b}")
}
#[test]
fn timeline_and_events() {
    let mut count = 0;
    let mut events = 0;
    for v in reference("timeline").as_array().unwrap() {
        let clips: Vec<Clip> = serde_json::from_value(v["Clips"].clone()).unwrap();
        let map = Timeline::new(clips, 60.).unwrap();
        near(map.duration(), f(&v["Duration"]));
        for s in v["starts"].as_array().unwrap() {
            near(map.start_of(s["i"].as_i64().unwrap() as isize), f(&s["t"]));
        }
        for s in v["located"].as_array().unwrap().iter().rev() {
            let t = f(&s["t"]);
            let (i, actual) = map.locate(t);
            assert_eq!(i, s["i"].as_u64().unwrap() as usize);
            near(actual, f(&s["s"]));
            near(map.frame_time(t, f(&v["Fps"])), f(&s["f"]));
            count += 1;
        }
        let times: Vec<f64> = serde_json::from_value(v["events"].clone()).unwrap();
        let actual: Vec<_> = map.events(&times, |t| *t).collect();
        let expected = v["mapped"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len());
        for ((t, i, k), s) in actual.into_iter().zip(expected) {
            near(t, f(&s["Time"]));
            assert_eq!(s["Index"], i);
            assert_eq!(s["Clip"], k);
            events += 1;
        }
    }
    assert!(Timeline::new(vec![], 10.).is_err());
    println!("matched {count} seeks, {events} events");
}
#[test]
fn dimensions() {
    let sizes = reference("sizes");
    for s in sizes.as_array().unwrap() {
        let (w, h) = output_size(f(&s["aspect"]), s["edge"].as_u64().unwrap() as _);
        assert_eq!(s["Width"], w);
        assert_eq!(s["Height"], h);
    }
    println!("matched {} output sizes", sizes.as_array().unwrap().len());
}
#[test]
fn zoom_response() {
    let mut count = 0;
    let mut peak = 0_f32;
    let mut half = 0_f64;
    for c in reference("curves").as_array().unwrap() {
        let mut changed = [0; 2];
        let mode = Motion::from(c["mode"].as_i64().unwrap());
        let tune = serde_json::from_value::<Option<Tuning>>(c["tuning"].clone())
            .unwrap()
            .unwrap_or_default();
        let curve = Response::for_camera(mode, tune);
        let (start, end) = Timing::default().seconds(mode, tune);
        near(start, f(&c["In"]));
        near(end, f(&c["Out"]));
        half = half.max((curve.half_time - f(&c["HalfTime"])).abs());
        for (i, value) in c["values"].as_array().unwrap().iter().enumerate() {
            let x = curve.at(i as f64 / 4096.);
            assert!(x.is_finite());
            let error = (x - f(value) as f32).abs();
            if error > 0. {
                changed[i % 2] += 1;
            }
            if error > peak {
                peak = error;
            }
            count += 1;
        }
        println!("{mode:?} {} {:?} {changed:?}", tune.bias, tune.spring);
        assert_eq!(curve.at(-1.), 0.);
        assert_eq!(curve.at(2.), 1.);
    }
    println!("matched {count} samples, peak error {peak:e}, half time error {half:e}");
    assert_eq!((peak, half), (0., 0.));
}
fn compare(a: &Value, b: &Value) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len());
            for (k, v) in a {
                compare(v, b.get(k).unwrap());
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(b) {
                compare(x, y)
            }
        }
        (Value::Number(_), Value::Number(_)) => near(f(a), f(b)),
        _ => assert_eq!(a, b),
    }
}
#[test]
fn edits() {
    let input = reference("edits");
    let m = Model::parse(input["input"].clone()).unwrap();
    let mut h = History::new(m.clone());
    let saved = h.current().clone();
    for (op, model) in [
        ("input", m.clone()),
        ("split", m.split(4.).unwrap()),
        ("speed", m.speed(1, 4.3).unwrap()),
        ("slow", m.speed(0, 0.01).unwrap()),
        ("fast", m.speed(1, 23.).unwrap()),
        (
            "remove",
            m.remove_ranges(&[(8.07, 8.2), (1.22, 2.3), (2.2, 3.5)], 4.)
                .unwrap()
                .0,
        ),
        ("delete", m.delete(&[0, 2]).unwrap()),
        ("duplicate", m.duplicate(1).unwrap()),
        ("trim", m.trim(1, true, 0.4).unwrap()),
        ("reorder", m.reorder(&[0, 2], 4).unwrap()),
    ] {
        println!("compare {op}");
        assert!(Arc::ptr_eq(&model.music, &m.music));
        assert!(Arc::ptr_eq(&model.metadata, &m.metadata));
        compare(&model.to_document(), &input[op]);
        h.commit(model, None, std::time::Duration::ZERO);
    }
    while h.can_undo() {
        h.undo()
    }
    assert!(Arc::ptr_eq(h.current(), &saved));
    compare(&saved.to_document(), &input["input"]);
    while h.can_redo() {
        h.redo()
    }
    compare(&h.current().to_document(), &input["reorder"]);
}
#[test]
fn rows_and_word_times() {
    let mut v = reference("edits")["input"].clone();
    v["Captions"] = json!([{"Start":3,"End":4,"Text":"one"},{"Start":0,"End":3,"Text":"two"},
        {"Start":1,"End":7,"Text":"three","Beats":[{"Offset":0,"Fraction":0},{"Offset":1,"Fraction":0.25},{"Offset":2,"Fraction":0.75}]}]);
    let m = Model::parse(v).unwrap();
    assert_eq!(row_numbers(&m.visual[1]), [0, 0, 1]);
    let (changed, t) = m.remove_ranges(&[(2., 3.)], 2.5).unwrap();
    assert_eq!(t, 2.);
    let beats = &changed.visual[1][2].detail["Beats"];
    assert_eq!(beats.as_array().unwrap().len(), 2);
    near(f(&beats[1]["Fraction"]), 0.7);
    assert_eq!(m.remove_ranges(&[(-1., 100.)], 0.).unwrap().0, m);
}
#[test]
fn first_crossing_and_response_lifetime() {
    let tune = Tuning {
        enabled: true,
        bias: 0.9,
        spring: Some(Spring {
            mass: 1.,
            damping: 2.,
            stiffness: 180.,
        }),
        ..Default::default()
    };
    let custom = Response::for_camera(Motion::Smooth, tune);
    let raw = Response::for_camera(Motion::Smooth, Tuning { bias: 0., ..tune });
    let mut over = false;
    let mut first = None;
    for i in 1..STEPS {
        let t = i as f64 / STEPS as f64;
        let x = raw.at(t) as f64;
        let y = custom.at(t);
        assert_eq!(y, (x + tune.bias as f64 * x.min(1.) * (1. - x)) as f32);
        if x > 1.001 {
            over = true;
            assert!(y > 1.)
        }
        if y >= 0.5 && first.is_none() {
            first = Some(t)
        }
    }
    assert!(over);
    assert!((custom.at(custom.half_time) - 0.5).abs() < 1e-6);
    assert!((0.0..=1. / STEPS as f64).contains(&(first.unwrap() - custom.half_time)));
    let weak = Arc::downgrade(&custom);
    let copy = custom.clone();
    drop(custom);
    assert!(weak.upgrade().is_some());
    drop(copy);
    assert!(weak.upgrade().is_none());
    let baseline = Response::for_camera(Motion::Smooth, Tuning::default());
    assert!(Arc::ptr_eq(
        &baseline,
        &Response::for_camera(Motion::Smooth, Tuning::default())
    ));
}

#[test]
fn aspect_centering_crop_and_padding() {
    use mio_core::{
        camera::Rect,
        preferences::{RATIOS, Scene},
    };
    let original=Model::parse(json!({"Source":"test.mp4","Width":2560,"Height":1440,"Fps":60,"SourceDuration":5,"Clips":[{"In":0,"Out":5}]})).unwrap();
    for a in std::iter::once(0.).chain(RATIOS.map(|(_, a)| a)) {
        let (w, h) = output_size(if a == 0. { 16. / 9. } else { a }, 1080);
        for pad in [-1f32, 0., 0.1, 0.48, 0.97] {
            for aspect in [None, Some(0.), Some(4. / 5.)] {
                let crop = Scene {
                    crop_aspect: aspect,
                    crop_left: 0.15,
                    crop_bottom: 0.1,
                    ..Default::default()
                };
                let edited = original
                    .with_layout(a, pad)
                    .unwrap()
                    .with_crop(&crop)
                    .unwrap();
                let restored = Model::parse(edited.to_document()).unwrap();
                let scene = Scene::from_model(&restored).unwrap();
                assert_eq!(scene.crop_aspect, aspect);
                assert_eq!(scene.padding, pad.clamp(0., 0.48));
                let r = Rect::frame_from_model(&restored, w, h).unwrap();
                assert!(
                    (r.left + r.right - 1.).abs() < 0.000001
                        && (r.top + r.bottom - 1.).abs() < 0.000001
                );
                let ratio = (r.right - r.left) * w as f32 / ((r.bottom - r.top) * h as f32);
                assert!((ratio - (2560. * 0.85) / (1440. * 0.9)).abs() < 0.00002);
                let margin = (r.left * w as f32).min(r.top * h as f32);
                assert!((margin - w.min(h) as f32 * scene.padding).abs() < 0.001)
            }
        }
    }
    for (l, r, t, b) in [(0.4, 0.6, 0., 0.), (0., 0., 0.8, 0.3)] {
        assert!(
            original
                .with_crop(&Scene {
                    crop_left: l,
                    crop_right: r,
                    crop_top: t,
                    crop_bottom: b,
                    ..Default::default()
                })
                .is_err()
        )
    }
}
