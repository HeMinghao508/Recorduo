use mio_core::{camera::PointerTrack, model::Model};
use mio_gpu::Bgra;
use mio_pointer::PointerTrack as Full;
use mio_scene::NativeRenderer;
use serde_json::Value;
use std::{fs, io::Read, path::PathBuf, sync::Arc};
mod support;
use support::{CONFIG, Error};

#[test]
fn shortcut_composition() {
    let total = compare(false);
    assert_eq!(total.cases, 252);
    assert!(total.maximum <= 6 && total.mae() < 0.5 && total.exact >= 40 && total.large == 0);
}

#[test]
fn caption_composition() {
    let total = compare(true);
    assert_eq!(total.cases, 171);
    assert!(total.mae() < 0.12 && total.maximum <= 3 && total.large == 0 && total.exact >= 16);
}

#[test]
fn caption_preset_matches_preview_and_export_through_a_seek() -> Result<(), String> {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let model = Model::parse(serde_json::json!({
        "Source":"generated", "Width":640, "Height":360, "SourceDuration":2., "Fps":60.,
        "Clips":[{"In":0., "Out":2., "Speed":1.}],
        "Scene":{"Padding":0., "Radius":0., "Shadow":0., "Background":"solid"},
        "Captions":[{"Start":0.2, "End":1.5, "Text":"Hello 世界",
            "Beats":[{"Offset":6,"Fraction":0.5}]}],
        "CaptionStyle":{"Size":56., "Color":"#161718", "BackgroundColor":"#FFE879",
            "Background":1., "RevealWords":true}
    }))?;
    let mut renderer = NativeRenderer::new(Arc::new(model), &PointerTrack::default(), 640, 360)?;
    let bg = CONFIG.repeat(640 * 360);
    let mut out = bg.clone();
    let mut preview = bg.clone();
    renderer.compose_preview(
        0.2, Bgra { width: 640, height: 360, pitch: 2560, pixels: &bg }, 0.,
    )?;
    renderer.read_bgra(&mut preview, 2560)?;
    let plate = |image: &[u8]| image.chunks_exact(4).any(|p| p == [121, 232, 255, 255]);
    assert!(plate(&preview));
    renderer.render_bgra(1.5, &bg, 640, 360, 2560, &mut out, 2560)?;
    assert!(!plate(&out));
    renderer.render_bgra(1.4, &bg, 640, 360, 2560, &mut out, 2560)?;
    assert!(out == preview);
    Ok(())
}

fn compare(captions: bool) -> Error {
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1"))
        .join("scene");
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let cases: Vec<Value> = if captions {
        let data: Value = serde_json::from_slice(
            &fs::read(root.join("captions.json")).expect("Run scene/oracle -- --captions"),
        )
        .unwrap();
        data["rows"].as_array().unwrap().clone()
    } else {
        serde_json::from_slice(
            &fs::read(root.join("keys.json")).expect("Run scene/oracle -- --keys"),
        )
        .unwrap()
    };
    let mut cases = cases;
    if !captions {
        let more: Vec<Value> =
            serde_json::from_slice(&fs::read(root.join("key-gradient.json")).unwrap()).unwrap();
        cases.extend(more);
    }
    let mut gradient = Error::default();
    let mut total = Error::default();
    let mut worker = None::<NativeRenderer>;
    let mut regular = None::<NativeRenderer>;
    let mut size = (0, 0);
    for c in cases {
        let label = c["name"].as_str().unwrap();
        let quiet = c["quiet"] == true;
        let model = Arc::new(Model::parse(c["model"].clone()).unwrap());
        let ptr: PointerTrack = serde_json::from_value(c["pointer"].clone()).unwrap();
        let full = Arc::new(serde_json::from_value::<Full>(c["pointer"].clone()).unwrap());
        let w = c["w"].as_u64().unwrap() as usize;
        let h = c["h"].as_u64().unwrap() as usize;
        if size != (w, h) {
            worker = None;
            regular = None;
            size = (w, h);
        }
        let prepare = |slot: &mut Option<NativeRenderer>, doc: Arc<Model>| {
            if let Some(renderer) = slot {
                renderer.replace_with_pointer(doc, &ptr, full.clone()).unwrap();
            } else {
                *slot = Some(NativeRenderer::new_with_pointer(
                    doc, &ptr, full.clone(), w as u32, h as u32,
                ).unwrap());
            }
        };
        // The old animated snapshots no longer describe the intended output.
        // Compare all their timestamps to the same cues in regular preview,
        // retaining the original pixel oracle for ordinary text and shortcuts.
        let flags = ["Slide", "WordSlide", "RevealWords"];
        let legacy = captions && flags.iter().any(|&flag| model.metadata["CaptionStyle"][flag] == true);
        let reference_blur = if legacy {
            let mut reference = model.as_ref().clone();
            let style = &mut Arc::make_mut(&mut reference.metadata)["CaptionStyle"];
            for flag in flags {
                style.as_object_mut().unwrap().remove(flag);
            }
            prepare(&mut regular, Arc::new(reference));
            Some(mio_core::camera::Settings::from_model(&model).unwrap().blur)
        } else {
            None
        };
        prepare(&mut worker, model);
        let renderer = worker.as_mut().unwrap();
        let varied = label.starts_with("gradient-");
        let mut bg = CONFIG.repeat(w * h);
        if varied {
            for (i, p) in bg.chunks_exact_mut(4).enumerate() {
                let (x, y) = (i % w, i / w);
                p.copy_from_slice(&[(x * 5 + y) as u8, (x + y * 3) as u8, (x + y * 7) as u8, 255]);
            }
        }
        let mut out = bg.clone();
        let mut local = Error::default();
        let mut seek = None;
        for row in c["frames"].as_array().unwrap() {
            let t = row["time"].as_f64().unwrap();
            let file = row["image"].as_str().unwrap();
            let mut reference = Vec::new();
            if let Some(blur) = reference_blur {
                let baseline = regular.as_mut().unwrap();
                reference.resize(out.len(), 0);
                baseline.compose_preview(
                    t, Bgra { width: w, height: h, pitch: 4 * w, pixels: &bg }, blur,
                ).unwrap();
                baseline.read_bgra(&mut reference, 4 * w).unwrap();
            } else {
                flate2::read::DeflateDecoder::new(fs::File::open(root.join(file)).unwrap())
                    .take((w * h * 4 + 1) as u64)
                    .read_to_end(&mut reference)
                    .unwrap();
            }
            assert_eq!(reference.len(), out.len());
            if quiet {
                renderer
                    .compose_preview(
                        t,
                        Bgra {
                            width: w,
                            height: h,
                            pitch: w * 4,
                            pixels: &bg,
                        },
                        0.,
                    )
                    .unwrap();
                renderer.read_bgra(&mut out, w * 4).unwrap();
            } else {
                renderer
                    .render_bgra(t, &bg, w as _, h as _, 4 * w, &mut out, 4 * w)
                    .unwrap();
            }
            if seek.is_none() && out != bg && !quiet {
                seek = Some((t, out.clone()));
            }
            if legacy {
                assert!(out == reference, "legacy caption differs from regular preview: {label} at {t}");
            }
            local.collect(&out, &reference);
            if varied {
                gradient.collect(&out, &reference);
            } else {
                total.collect(&out, &reference);
            }
            if std::env::var_os("MIO_KEY_COMPARE").is_some() {
                let mut frame = Error::default();
                frame.collect(&out, &reference);
                frame.print(file);
                fs::write(root.join(format!("native-{file}.bgra")), &out).unwrap();
            }
        }
        if let Some((t, first)) = seek {
            renderer.compose_resident(t).unwrap();
            renderer.read_bgra(&mut out, 4 * w).unwrap();
            assert!(out == first, "nondeterministic seek {label}");
        }
        local.print(label);
        if !captions && !varied {
            match label {
                "hidden" => assert_eq!(local.different, 0),
                "island" | "still" => assert!(local.maximum <= 3 && local.mae() < 0.36),
                name if name.starts_with("show-") => {
                    assert!(local.maximum <= 3 && local.mae() < 0.34)
                }
                _ => assert!(local.maximum <= 16 && local.mae() < 1.5),
            }
        }
    }
    if !captions {
        gradient.print("grid");
        assert!(total.maximum <= 4 && total.mae() < 0.25);
        assert_eq!(gradient.cases, 75);
        assert!(gradient.mae() < 0.008 && gradient.maximum <= 8 && gradient.large == 0);
    }
    total.print("all");
    total
}
