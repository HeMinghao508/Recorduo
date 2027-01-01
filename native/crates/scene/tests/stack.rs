//! Differential stack tests use the production paths for both playback and export.
use mio_core::{camera::PointerTrack, model::Model};
use mio_gpu::Bgra;
use mio_pointer::PointerTrack as Full;
use mio_scene::NativeRenderer;
use serde_json::Value;
use std::{fs, path::PathBuf, sync::Arc};
mod support;
use support::Error;

#[test]
fn occlusion_and_frame_lifetimes() -> Result<(), String> {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap())?;
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let read = |name: &str| fs::read(root.join(format!("stack-{name}.bgra"))).unwrap();
    let mut src = read("base");
    let inset = Arc::new(read("camera"));
    let cases: Vec<Value> = serde_json::from_slice(
        &fs::read(root.join("stack.json")).expect("Run scene/oracle -- --stack"),
    )
    .unwrap();
    let mut renderer = None::<NativeRenderer>;
    let (w, h, pitch) = (640, 360, 2560);
    let mut out = vec![0; h * pitch];
    let mut preview = out.clone();
    let mut total = Error::default();
    let mut prev = None::<Vec<u8>>;
    let mut slots = [None, None];
    let mut overlap = Vec::new();
    for item in &cases {
        let name = item["name"].as_str().unwrap();
        let original = read(name);
        let model =
            Arc::new(Model::parse(item["model"].clone()).map_err(|e| format!("{name} {e}"))?);
        let pointer: PointerTrack = serde_json::from_value(item["pointer"].clone()).unwrap();
        let full: Full = serde_json::from_value(item["pointer"].clone()).unwrap();
        let time = item["t"].as_f64().unwrap();
        let blur = item["model"]["Camera"]["Blur"].as_f64().unwrap() as f32;
        let (clip, source_time) = model.timeline.locate(time);
        assert_eq!(clip, item["clip"].as_u64().unwrap() as usize);
        assert!((source_time - item["sourceTime"].as_f64().unwrap()).abs() < 1e-12);
        if let Some(r) = renderer.as_mut() {
            r.replace_with_pointer(model, &pointer, Arc::new(full))?;
        } else {
            renderer = Some(NativeRenderer::new_with_pointer(
                model,
                &pointer,
                Arc::new(full),
                w as u32,
                h as u32,
            )?)
        }
        let r = renderer.as_mut().unwrap();
        r.set_webcam(Some(inset.clone()), 196)?;
        r.compose_preview(
            time,
            Bgra {
                pixels: &src,
                width: w,
                height: h,
                pitch,
            },
            blur,
        )?;
        r.read_bgra(&mut preview, pitch)?;
        r.compose(time, &src, w as u32, h as u32, pitch)?;
        slots[0] = Some(r.enqueue_readback(slots[0].take())?);
        // Recycle decoder-owned storage immediately, then replace the source on
        // the device. The queued result must remain valid until its own consume.
        src.fill(0);
        for p in src.chunks_exact_mut(4) {
            p[3] = 255;
        }
        r.compose(time, &src, w as u32, h as u32, pitch)?;
        slots[1] = Some(r.enqueue_readback(slots[1].take())?);
        slots[1].as_mut().unwrap().consume(&mut out, pitch).unwrap();
        assert!(out != preview, "{name} discarded the input");
        slots[0].as_mut().unwrap().consume(&mut out, pitch).unwrap();
        assert!(out == preview, "{name} preview / export mismatch");
        src = read("base");
        r.compose(time, &src, w as u32, h as u32, pitch)?;
        r.compose_resident(time)?;
        r.read_bgra(&mut preview, pitch)?;
        assert!(out == preview, "{name} after reusing a texture");
        if std::env::var_os("MIO_STACK_COMPARE").is_some() {
            fs::write(root.join(format!("stack-{name}.actual")), &out).unwrap()
        }
        let mut e = Error::default();
        e.collect(&out, &original);
        e.print(name);
        total.collect(&out, &original);
        let bound = match name {
            "video" => 1,
            "shadow" => 2,
            "magnify" | "blur" => 3,
            "glass" | "inset" => 7,
            _ => 6,
        };
        assert!(e.maximum <= bound && e.mae() < 0.39, "{name}");
        if let Some(old) = prev.as_ref() {
            let mask = old
                .chunks_exact(4)
                .zip(original.chunks_exact(4))
                .map(|(a, b)| a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 8))
                .collect::<Vec<_>>();
            let changed = mask.iter().filter(|v| **v).count();
            assert!(changed > 10, "{name} vacuous diff");
            let shared = overlap
                .iter()
                .zip(&mask)
                .filter(|(a, b)| **a && **b)
                .count();
            match name {
                "shadow" => {
                    assert!(changed > 18000);
                    for y in 60..300 {
                        assert!(!mask[640 * y + 85..640 * y + 550].iter().any(|v| *v));
                    }
                }
                "magnify" | "keys" => {
                    assert_eq!(shared, 0, "shadow under video, shortcut above caption")
                }
                "blur" | "border" | "shape" | "glass" | "inset" | "dimming" | "captions"
                | "cursor" | "unrefracted" | "no-caption" | "exposed" | "exposed-glass" => {
                    assert!(shared >= 64, "{name} failed to overlap");
                    println!("{name} shared={shared}");
                }
                _ => {}
            }
            overlap = mask;
        }
        prev = Some(original);
    }
    total.print("layers");
    assert_eq!(total.cases, 29);
    assert!(total.mae() < 0.26);
    assert_eq!(total.large, 0);
    Ok(())
}
