use mio_core::{camera::PointerTrack, model::Model};
use mio_scene::NativeRenderer;
use serde_json::Value;
use std::{collections::HashMap, fs, io::Read, path::PathBuf, sync::Arc};
mod support;
use support::{CONFIG, Error};
fn pattern(k: usize) -> (usize, usize, Vec<u8>) {
    let (w, h) = if k < 2 { (640, 360) } else { (1280, 720) };
    let mut bytes = vec![0; 4 * w * h];
    for (i, px) in bytes.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        let pixel = match k {
            0 => CONFIG,
            1 => [
                (37 * x + 19 * y) as u8,
                (x ^ y) as u8,
                (((x / 6 + y / 5) % 2) * 255) as u8,
                255,
            ],
            _ => {
                let v = if (x + y + k) % 2 == 0 { 22 } else { 234 };
                [v, v, v, 255]
            }
        };
        px.copy_from_slice(&pixel);
    }
    (w, h, bytes)
}
#[test]
fn original_marks_and_protected_detail() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let rows: Vec<Value> =
        serde_json::from_slice(&fs::read(dir.join("marks.json")).unwrap()).unwrap();
    let pointer = PointerTrack::default();
    let mut worker = None::<NativeRenderer>;
    let mut total = Error::default();
    let mut regions = Error::default();
    let mut optics = Error::default();
    let mut check = HashMap::<String, Vec<u8>>::new();
    let mut oracles = HashMap::<String, Vec<u8>>::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let k = row["pattern"].as_u64().unwrap() as usize;
        let (w, h, pixels) = pattern(k);
        let mut out = vec![0; 640 * 360 * 4];
        let model = Arc::new(Model::parse(row["model"].clone()).unwrap());
        if let Some(r) = worker.as_mut() {
            r.replace_project(model, &pointer).unwrap();
        } else {
            worker = Some(NativeRenderer::new(model, &pointer, 640, 360).unwrap());
        }
        let r = worker.as_mut().unwrap();
        let mut local = Error::default();
        let mut first = None;
        let mut stable = None;
        for frame in row["frames"].as_array().unwrap() {
            let t = frame["time"].as_f64().unwrap();
            let file = frame["image"].as_str().unwrap();
            let mut expected = Vec::new();
            flate2::read::DeflateDecoder::new(fs::File::open(dir.join(file)).unwrap())
                .take((out.len() + 1) as u64)
                .read_to_end(&mut expected)
                .unwrap();
            assert_eq!(out.len(), expected.len());
            r.render_bgra(t, &pixels, w as _, h as _, 4 * w, &mut out, 640 * 4)
                .unwrap();
            if first.is_none() && out != pixels {
                first = Some((t, out.clone()));
            }
            local.collect(&out, &expected);
            match k {
                0 => total.collect(&out, &expected),
                1 => regions.collect(&out, &expected),
                _ => optics.collect(&out, &expected),
            }
            if std::env::var_os("MIO_MARK_COMPARE").is_some() {
                let mut d = Error::default();
                d.collect(&out, &expected);
                d.print(file);
                fs::write(dir.join(format!("native-{file}.bgra")), &out).unwrap();
            }
            if k == 1 && name != "cropped" {
                if (0.5..1.6).contains(&t) {
                    if let Some(prior) = &stable {
                        assert!(prior == &out, "onset or end ramp {name} {t}");
                    } else {
                        stable = Some(out.clone());
                    }
                    if name != "magnify" {
                        check.insert(name.to_owned(), out.clone());
                    }
                } else {
                    assert!(out == pixels, "region leaks outside interval {name} {t}");
                }
            }
            if k >= 2 && (0.5..1.6).contains(&t) {
                check.insert(name.to_owned(), out.clone());
                oracles.insert(name.to_owned(), expected.clone());
            }
        }
        if let Some((t, prior)) = first {
            r.compose_resident(t).unwrap();
            r.read_bgra(&mut out, 640 * 4).unwrap();
            assert!(out == prior, "mark seek {name}");
        }
        local.print(name);
        match name {
            "exposed" => assert!(local.maximum <= 42 && local.mae() < 0.4),
            "magnify" => assert!(local.maximum <= 2 && local.mae() < 0.002),
            "hidden-2" | "hidden-3" => assert!(local.maximum <= 16 && local.mae() < 0.005),
            _ => assert!(local.maximum <= 4 && local.mae() < 0.55),
        }
    }
    total.print("shape");
    regions.print("regions");
    assert!(regions.maximum <= 3 && regions.large == 0 && regions.mae() < 0.006);
    optics.print("protected");
    assert!(check["order"] == check["reverse"]);
    assert!(check["order"] == check["blur"]);
    for group in [&oracles, &check] {
        let delta = |key: &str, x0: usize, x1: usize| {
            let buf = &group[&format!("{key}-2")];
            let other = &group[&format!("{key}-3")];
            (x0..x1)
                .map(|x| buf[4 * (640 * 180 + x)].abs_diff(other[4 * (640 * 180 + x)]))
                .max()
                .unwrap()
        };
        assert_eq!(delta("detail", 312, 328), 212);
        // With R=192, the 0.72R patch ends at 138.24. A sample
        // 123.5 pixels from the center has just under 60% detail.
        assert_eq!(delta("detail", 443, 444), 126);
        assert_eq!(delta("detail", 459, 600), 0);
        // Radius 128 at 360p gives scene inset 71.12, projected about
        // x=60 at 2x => 82.24. The 12U border alone ends at x=8.
        assert_eq!(delta("corner", 0, 82), 0);
        assert_eq!(delta("corner", 82, 83), 212);
        assert_eq!(delta("border", 0, 8), 0);
        assert_eq!(delta("border", 8, 9), 212);
        assert_eq!(delta("hidden", 312, 328), 0);
        assert_eq!(delta("equal", 312, 328), 0);
        println!(
            "safe={} inside={} border={} near={} fade={} off={} hidden={} equal={}",
            delta("corner", 0, 82),
            delta("corner", 84, 110),
            delta("border", 0, 8),
            delta("border", 8, 16),
            delta("detail", 443, 444),
            delta("detail", 459, 600),
            delta("hidden", 312, 328),
            delta("equal", 312, 328)
        );
        assert_eq!(delta("protected", 387, 418), 212);
        assert_eq!(delta("protected", 268, 372), 0);
        assert_eq!(delta("moved", 336, 432), 0);
        assert_eq!(delta("multiple", 312, 328), 0);
        assert_eq!(delta("ink", 312, 328), 0);
        for y in 0..360 {
            let from = 4 * (640 * y + 268);
            assert_eq!(
                group["protected-2"][from..from + 4 * 104],
                group["protected-3"][from..from + 4 * 104],
                "blur guard row {y}"
            );
        }
        println!(
            "detail={} protected={} outside={} guard={} moved={} multiple={} ink={}",
            delta("detail", 312, 328),
            delta("protected", 272, 368),
            delta("protected", 387, 418),
            delta("protected", 268, 372),
            delta("moved", 336, 432),
            delta("multiple", 312, 328),
            delta("ink", 312, 328)
        );
    }
}
