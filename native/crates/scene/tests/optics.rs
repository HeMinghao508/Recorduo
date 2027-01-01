use mio_core::{
    camera::{PointerTrack, Pose, Rect},
    model::Model,
};
use mio_gpu::FrameSize;
use mio_scene::optics::Track;
use serde_json::Value;
use std::{fs, path::PathBuf};
fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene")
}
#[test]
fn optical_track() {
    let cases: Vec<Value> =
        serde_json::from_slice(&fs::read(dir().join("optics.json")).unwrap()).unwrap();
    let mut count = 0;
    let mut error = [0f32; 10];
    for batch in cases {
        let model = Model::parse(batch["model"].clone()).unwrap();
        let p: PointerTrack = serde_json::from_value(batch["pointer"].clone()).unwrap();
        let track = Track::new(&model, &p).unwrap();
        let pose = Pose {
            scale: 1.375,
            offset: [-0.125, -0.31],
            webcam_progress: 0.,
            frame: Rect {
                left: 0.075,
                top: 0.11,
                right: 0.925,
                bottom: 0.89,
            },
            crop: Rect {
                left: 0.125,
                top: 0.043,
                right: 0.888,
                bottom: 0.937,
            },
        };
        let size = FrameSize::new(640, 360).unwrap();
        for row in batch["rows"].as_array().unwrap() {
            let i = row["i"].as_u64().unwrap() as usize;
            let t = row["t"].as_f64().unwrap();
            let c = &model.visual[2][i];
            let mut values = [0.; 10];
            if c.detail["Kind"] == "spotlight" {
                let s = track.spot(c, t, pose, size);
                values[..3].copy_from_slice(&[s.center[0], s.center[1], s.amount]);
                assert_eq!(s.rect, c.detail["Spot"].is_null());
            } else {
                let l = track.at(i, c, t, pose, size);
                let before = track.at(i, c, t - 1.5 / 120., pose, size);
                let k = 0.5 * (1. - 1. / before.zoom);
                values = [
                    l.center[0],
                    l.center[1],
                    l.radius,
                    l.zoom,
                    l.bend,
                    l.shadow,
                    l.amount,
                    (l.center[0] - before.center[0]) * k,
                    (l.center[1] - before.center[1]) * k,
                    0.5 / l.zoom - 0.5 / before.zoom,
                ];
                if let Some(s) = track.sweep(i, c, t, pose, size, 1.5) {
                    assert_eq!(s.drift, [values[7], values[8]]);
                    assert_eq!(s.expansion, values[9]);
                }
            }
            for (j, want) in row["values"].as_array().unwrap().iter().enumerate() {
                let want = want.as_f64().unwrap() as f32;
                let d = (values[j] - want).abs();
                assert!(
                    d < if matches!(j, 0..=2 | 7 | 8) {
                        0.0005
                    } else {
                        0.000005
                    },
                    "{i} {t} #{j}: {} vs {want}",
                    values[j]
                );
                error[j] = error[j].max(d);
            }
            count += 1;
        }
    }
    println!("{count} samples, max errors {error:?}");
}

#[test]
fn optical_pixels() {mio_skia::set_home(PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap()).parent().unwrap()).unwrap();
    let items: Vec<Value> =
        serde_json::from_slice(&fs::read(dir().join("optical-frames.json")).unwrap()).unwrap();
    let source = fs::read(dir().join("optics-in.bgra")).unwrap();
    let mut renderer = None;
    let mut shape = (0, 0);
    let p = PointerTrack::default();
    let mut totals = (0u64, 0u64, 0f64);
    for item in items {
        let name = item["name"].as_str().unwrap();
        let model = std::sync::Arc::new(Model::parse(item["model"].clone()).unwrap());
        let time = item["t"].as_f64().unwrap();
        let w = item["width"].as_u64().unwrap() as u32;
        let h = item["height"].as_u64().unwrap() as u32;
        if shape != (w, h) {
            renderer.take();
            renderer = Some(mio_scene::NativeRenderer::new(model, &p, w, h).unwrap());
            shape = (w, h);
        } else {
            renderer
                .as_mut()
                .unwrap()
                .replace_project(model, &p)
                .unwrap()
        }
        let expected = fs::read(dir().join(format!("{name}.bgra"))).unwrap();
        let mut actual = vec![0u8; expected.len()];
        let device = renderer.as_mut().unwrap();
        device
            .render_bgra(time, &source, 640, 360, 2560, &mut actual, w as usize * 4)
            .unwrap();
        let mut max = 0;
        let mut total = 0u64;
        let mut high = 0;
        for (i, (&x, &y)) in actual.iter().zip(&expected).enumerate() {
            if i % 4 == 3 {
                assert_eq!(x, 255);
                continue;
            }
            let d = x.abs_diff(y);
            max = max.max(d);
            total += d as u64;
            high += (d > 10) as u64;
        }
        let n = w as u64 * h as u64 * 3;
        let mean = total as f64 / n as f64;
        println!("{name} mae={mean:.5} max={max} >10={high}");
        assert_eq!(high,0,"{name}");
        assert!(max<=if name.starts_with("spot"){2}else{8},"{name} max {max}");
        totals.0 += total;
        totals.1 += n;
        totals.2 = totals.2.max(mean);
    }
    println!(
        "optics aggregate: {:.6} peak frame {:.6}",
        totals.0 as f64 / totals.1 as f64,
        totals.2
    );
    assert!(totals.2 < 0.61);assert!(totals.0 as f64 / (totals.1 as f64) < 0.17);
}


