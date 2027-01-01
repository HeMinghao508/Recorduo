use mio_core::model::Model;
use mio_export::*;
use mio_pointer::PointerTrack;
use serde_json::json;
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

fn codecs() -> PathBuf {
    PathBuf::from(env::var_os("MIO_FFMPEG_DIR").expect("Load tools/Env.ps1 first"))
}
fn fixture() -> (PathBuf, Model, ExportOptions) {
    let dir = env::temp_dir().join(format!("mio-output-{}", Uuid::new_v4().simple()));
    fs::create_dir(&dir).unwrap();
    let project = Model::parse(json!({
        "Source":dir.join("sample.mp4"),"Width":320,"Height":180,"Fps":30,
        "SourceDuration":1.000019,"Clips":[{"In":0,"Out":1.000019}]
    }))
    .unwrap();
    let options = ExportOptions {
        path: dir.join("成片 file.mp4"),
        project_path: Some(dir.join("untitled.recorduo")),
        width: 320,
        height: 180,
        fps: 30,
        quality: 1,
        hardware: false,
    };
    (dir, project, options)
}
fn clean(dir: &Path) {
    assert!(fs::read_dir(dir).unwrap().all(|item| {
        !item
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".mio-")
    }));
}
fn quiet(_: f64) -> Result<(), String> {
    Ok(())
}
fn paint(i: u64, _: f64, dst: &mut [u8]) -> Result<(), String> {
    for (j, bgra) in dst.chunks_exact_mut(4).enumerate() {
        bgra.copy_from_slice(&[i as u8, (j / 16) as u8, j as u8, 255]);
    }
    Ok(())
}
fn go(model: &Model, o: &ExportOptions) -> Result<ExportReport, String> {
    export(
        model,
        &Default::default(),
        &codecs(),
        o,
        &Cancel::default(),
        quiet,
        || Ok(paint),
    )
}
#[test]
fn bounds_and_asset_aliases() {
    let (dir, m, mut o) = fixture();
    for (w, h, f) in [
        (1, 20, 60),
        (20, 1, 60),
        (8194, 160, 60),
        (160, 8194, 60),
        (17, 20, 60),
        (20, 17, 60),
        (100, 100, 0),
        (100, 100, 241),
    ] {
        assert!(
            go(
                &m,
                &ExportOptions {
                    width: w,
                    height: h,
                    fps: f,
                    ..o.clone()
                }
            )
            .is_err()
        );
    }
    assert!(
        go(
            &m,
            &ExportOptions {
                path: dir.join("bad.webm"),
                ..o.clone()
            }
        )
        .is_err()
    );
    assert_eq!(frame_count(1.000000001, 30), 30);
    assert_eq!(frame_count(1.000019, 30), 31);
    assert_eq!(frame_count(0.0000001, 1), 1);
    assert!(prefetch(4096, 2048));
    assert!(!prefetch(4096, 2049));
    let mut doc = m.to_document();
    doc["Microphone"] = json!({"Path":dir.join("mic.wav")});
    doc["PointerPath"] = json!(dir.join("take.miopointer"));
    doc["Scene"] = json!({"ImagePath":dir.join("bg.gif")});
    doc["Webcam"] = json!({"Path":dir.join("cam.mp4"),"Duration":1,"Keys":[{"Time":0,"Placement":{"Size":0.4}}],"Replacement":{"Path":dir.join("replace.gif")}});
    doc["Audio"] = json!([{"Path":dir.join("music.wav"),"Out":1}]);
    let full = Model::parse(doc).unwrap();
    for name in [
        "sample.mp4",
        "mic.wav",
        "take.miopointer",
        "bg.gif",
        "cam.mp4",
        "replace.gif",
        "music.wav",
        "untitled.recorduo",
    ] {
        let asset = dir.join(name);
        fs::write(&asset, b"asset").unwrap();
        let err = mix_wave(
            &full,
            &Default::default(),
            &codecs(),
            &asset,
            o.project_path.as_deref(),
            &Cancel::default(),
            quiet,
        )
        .unwrap_err();
        assert!(err.contains("覆盖"), "{name}: {err}");
        assert_eq!(fs::read(asset).unwrap(), b"asset");
    }
    fs::hard_link(dir.join("sample.mp4"), &o.path).unwrap();
    assert!(go(&full, &o).unwrap_err().contains("覆盖"));
    o.path = dir.join("sample.mp4");
    assert!(go(&full, &o).unwrap_err().contains("覆盖"));
    clean(&dir);
}
#[test]
fn cancellation_and_progress() {
    let (dir, m, o) = fixture();
    fs::write(&o.path, b"old").unwrap();
    for failure in 0..4 {
        let start = Instant::now();
        let token = Cancel::default();
        if failure == 0 {
            token.cancel();
        }
        let e = export(
            &m,
            &Default::default(),
            &codecs(),
            &o,
            &token,
            |value| {
                if value > 0. && failure == 3 {
                    Err("progress".into())
                } else {
                    Ok(())
                }
            },
            || {
                Ok(|i: u64, t: f64, bytes: &mut [u8]| {
                    if i == 1 {
                        match failure {
                            1 => token.cancel(),
                            2 => return Err("frame".into()),
                            3 => std::thread::sleep(Duration::from_millis(85)),
                            _ => {}
                        }
                    }
                    paint(i, t, bytes)
                })
            },
        )
        .unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(15));
        assert_eq!(
            e,
            match failure {
                2 => "frame",
                3 => "progress",
                _ => "导出已取消",
            }
        );
        assert_eq!(fs::read(&o.path).unwrap(), b"old");
        clean(&dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&o.path)
            .unwrap();
        assert!(go(&m, &o).is_err());
        assert_eq!(fs::read(&o.path).unwrap(), b"old");
        clean(&dir);
    }
}
#[test]
fn movie_gif_audio_and_clock() -> Result<(), String> {
    let (dir, m, mut o) = fixture();
    let c = mio_media::Codecs::open(&codecs())?;
    fs::write(&o.path, b"old").unwrap();
    let mut values = vec![];
    let calls = std::cell::Cell::new(0);
    let pointers = std::cell::RefCell::new(std::collections::HashSet::new());
    let report = export(
        &m,
        &Default::default(),
        &codecs(),
        &o,
        &Cancel::default(),
        |v| {
            if v == 1. {
                assert_ne!(fs::read(&o.path).unwrap(), b"old");
            } else {
                assert_eq!(fs::read(&o.path).unwrap(), b"old");
            }
            values.push((v, Instant::now()));
            Ok(())
        },
        || {
            Ok(|i: u64, t: f64, bytes: &mut [u8]| {
                assert_eq!(t, i as f64 / 30.);
                calls.set(calls.get() + 1);
                pointers.borrow_mut().insert(bytes.as_ptr() as usize);
                if i % 10 == 0 {
                    std::thread::sleep(Duration::from_millis(80));
                }
                paint(i, t, bytes)
            })
        },
    )?;
    assert_eq!(calls.get(), 31);
    assert_eq!(pointers.borrow().len(), 2);
    assert_eq!(report.frames, 31);
    assert!(!report.has_audio);
    assert_eq!(values[0].0, 0.);
    assert_eq!(values.last().unwrap().0, 1.);
    assert!(values.len() >= 4);
    for pair in values.windows(2) {
        assert!(pair[0].0 < pair[1].0);
        if pair[1].0 != 1. {
            assert!(pair[1].1.duration_since(pair[0].1) >= Duration::from_millis(75));
            assert!(pair[1].0 <= 0.995);
        }
    }
    assert!(!c.probe(&o.path)?.has_audio);
    let mut v = m.to_document();
    v["Sounds"] = json!({"Keyboard":true});
    let keys = PointerTrack {
        taps: vec![0.2, 0.3],
        ..Default::default()
    };
    let keyed = Model::parse(v)?;
    let wave = dir.join("speech.wav");
    assert!(
        mix_wave(
            &keyed,
            &keys,
            &codecs(),
            &wave,
            None,
            &Cancel::default(),
            quiet
        )
        .is_err()
    );
    assert!(!wave.exists());
    o.hardware = true;
    let r = export(
        &keyed,
        &keys,
        &codecs(),
        &o,
        &Cancel::default(),
        quiet,
        || Ok(paint),
    )?;
    println!("Hardware preference selected {}", r.codec);
    assert!(r.has_audio && c.probe(&o.path)?.has_audio);
    o.path = dir.join("odd.GIF");
    o.fps = 10;
    o.width = 161;
    o.height = 93;
    let r = export(
        &keyed,
        &keys,
        &codecs(),
        &o,
        &Cancel::default(),
        quiet,
        || Ok(paint),
    )?;
    assert!(!r.has_audio);
    let media = c.probe(&o.path)?;
    assert_eq!(
        (media.width, media.height, media.has_audio),
        (161, 93, false)
    );
    clean(&dir);
    Ok(())
}

#[test]
fn sustained_gif() -> Result<(), String> {
    let (dir, m, mut o) = fixture();
    o.path = dir.join("long.gif");
    o.width = 64;
    o.height = 36;
    o.fps = 10;
    let mut doc = m.to_document();
    doc["SourceDuration"] = json!(120);
    doc["Clips"] = json!([{"In":0,"Out":120}]);
    let shared = std::cell::RefCell::new(std::collections::HashSet::new());
    let report = export(
        &Model::parse(doc)?,
        &Default::default(),
        &codecs(),
        &o,
        &Cancel::default(),
        quiet,
        || {
            Ok(|i: u64, t: f64, dst: &mut [u8]| {
                shared.borrow_mut().insert(dst.as_ptr() as usize);
                paint(i, t, dst)
            })
        },
    )?;
    assert_eq!(report.frames, 1200);
    assert_eq!(shared.borrow().len(), 2);
    let info = mio_media::Codecs::open(&codecs())?.probe(&o.path)?;
    assert_eq!(info.duration, 120.);
    clean(&dir);
    Ok(())
}
