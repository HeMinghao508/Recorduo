use super::*;
use mio_pointer::PointerSample;
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn picture(n: u8, w: u32, h: u32) -> CursorAsset {
    let mut rgba = [n, 255 - n, 0x87, 255].repeat((w * h) as usize);
    rgba[3] = 0;
    CursorAsset {
        width: w,
        height: h,
        hot_x: w - 1,
        hot_y: h - 1,
        png: encode(w, h, png::ColorType::Rgba, &rgba).unwrap(),
    }
}

fn sample(time: f64, id: i32, shape: &'static str) -> PointerSample {
    PointerSample {
        time,
        x: 0.5,
        y: 0.5,
        shape: shape.into(),
        asset: id,
        down: false,
    }
}

fn track() -> PointerTrack {
    let mut assets: Vec<_> = (0..20).map(|i| picture(i * 10, 12, 15)).collect();
    // A second capture slot with the same PNG has a separate original hotspot,
    // but both slots intentionally match one replacement by PNG identity.
    let mut alias = assets[18].clone();
    alias.hot_x = 3;
    assets.extend([alias, picture(222, 14, 14), picture(223, 15, 15)]);
    let mut samples: Vec<_> = pointer::ROLES
        .into_iter()
        .chain(["busy", "help", "forbidden"])
        .enumerate()
        .map(|(i, role)| sample(i as f64 * 0.05, 21, role))
        .collect();
    samples.push(sample(0.8, -1, "custom"));
    for id in 0..=20 {
        let t = 1. + id as f64 * 0.25;
        samples.extend([sample(t, id, "custom"), sample(t + 0.11, id, "brush")]);
    }
    PointerTrack {
        assets,
        samples,
        ..Default::default()
    }
}

#[test]
fn tool_index_is_snapshot_scoped_and_does_not_retain_the_recording() {
    let mut t = Arc::new(track());
    let before = Arc::downgrade(&t);
    assert_eq!(with_tools(&t, |items| items.len()), 21);
    assert!(raw(&t, 21).is_err() && raw(&t, 22).is_err());
    let prior = raw(&t, 18).unwrap().1;
    let next = Arc::make_mut(&mut t);
    next.samples = vec![
        sample(0., 18, "custom"),
        sample(1., 3, "brush"),
        sample(2., 18, "brush"),
    ];
    next.assets[18] = picture(2, 16, 16);
    assert!(before.upgrade().is_none());
    assert_eq!(
        with_tools(&t, |items| items.iter().map(|v| v.0).collect::<Vec<_>>()),
        [18, 3]
    );
    assert_ne!(raw(&t, 18).unwrap().1, prior);
    assert!(raw(&t, 20).is_err());
    let live = Arc::downgrade(&t);
    drop(t);
    assert!(live.upgrade().is_none());
}

fn edit(h: &Host, op: &str, value: Value) -> Result<Value, String> {
    let rev = h.editor.lock().unwrap().as_ref().unwrap().revision;
    h.inspect_look(rev, "library", -1, op, &value, 0.)
        .map(|v| v["settings"].clone())
}

fn current(h: &Host) -> (u64, Arc<Model>) {
    let guard = h.editor.lock().unwrap();
    let e = guard.as_ref().unwrap();
    (e.revision, e.history.current().clone())
}

// Source and cursor coordinates stay fixed so a different frame really
// requires the renderer to select a different PNG or hotspot.
fn replay(m: Arc<Model>, ids: impl IntoIterator<Item = usize>) -> Vec<[u8; 32]> {
    let full = mio_player::pointer(&m).unwrap();
    let camera = mio_player::camera_input(&full);
    let mut renderer =
        mio_scene::NativeRenderer::new_with_pointer(m, &camera, full, 320, 180).unwrap();
    let source = [0x32, 0x36, 0x24, 255].repeat(320 * 180);
    let mut pixels = vec![0; source.len()];
    ids.into_iter()
        .map(|id| {
            renderer
                .render_bgra(
                    1.05 + id as f64 * 0.25,
                    &source,
                    320,
                    180,
                    320 * 4,
                    &mut pixels,
                    320 * 4,
                )
                .unwrap();
            Sha256::digest(&pixels).into()
        })
        .collect()
}

#[test]
fn custom_png_gallery_sidecar_save_reopen_seek_and_restore_original_hotspots() {
    let path = |key: &str| PathBuf::from(std::env::var_os(key).unwrap());
    let codecs = path("MIO_FFMPEG_DIR");
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = path("MIO_ORACLE_DIR").join(format!("gallery-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let sidecar = root.join("custom.miopointer");
    let initial = root.join("gallery.recorduo");
    let saved = root.join("replaced.recorduo");
    let chosen = root.join("transient-upload.png");
    let host = Arc::new(Host {
        home: codecs.parent().unwrap().to_owned(),
        smoke: true,
        data: Some(root.join("profile")),
        runtime_dir: Some(codecs.clone()),
        ..Default::default()
    });
    mio_scene::configure_native_assets(&host.home).unwrap();
    fs::create_dir(host.profile()).unwrap();
    let captured = track();
    mio_pointer::save(&sidecar, &captured, 8.).unwrap();
    let project = Model::parse(json!({
        "Version":1,"Source":path("MIO_TOUR_DIR").join("示例工程.mp4"),
        "PointerPath":sidecar,"Width":320,"Height":180,"Fps":60.,"SourceDuration":8.,
        "Clips":[{"In":0.,"Out":8.,"Speed":1.}],
        "Scene":{"Background":"solid","Padding":0.},
        "Cursor":{"Visible":true,"UseReal":true,"FilterChanges":false,"Shadow":false}
    }))
    .unwrap();
    crate::store::save_copy(&project, &initial).unwrap();
    host.install(initial.clone()).unwrap();
    let original = edit(&host, "read", Value::Null).unwrap();
    let (rev, doc) = current(&host);
    let rows = original["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 21);
    let mut tiles = HashSet::new();
    for (id, row) in rows.iter().enumerate() {
        assert_eq!(row["id"], id);
        let image = cursor_tool(&host, rev, id, false).unwrap().unwrap();
        assert_eq!(image, captured.assets[id]);
        let bytes = cursor_tool_tile(&host, rev, id).unwrap().0;
        assert!(bytes.len() > 8);
        tiles.insert(Sha256::digest(bytes));
    }
    assert_eq!(tiles.len(), 20);
    for id in [21, 22, usize::MAX] {
        assert!(cursor_tool_tile(&host, rev, id).is_err());
    }
    let frames = replay(doc, 0..21);
    assert_eq!(frames[..20].iter().collect::<HashSet<_>>().len(), 20);
    assert_ne!(frames[18], frames[20]);

    fs::write(&chosen, picture(253, 19, 13).png).unwrap();
    let upload = open(&chosen, &captured.assets[18]).unwrap();
    assert_eq!((upload.hot_x, upload.hot_y), (17, 12));
    edit(
        &host,
        "replace",
        json!({"id":18,"image":upload,"x":18,"y":12}),
    )
    .unwrap();
    assert!(cursor_tool_tile(&host, rev, 18).is_err());
    let state = edit(&host, "hotspot", json!({"id":20,"x":0,"y":0})).unwrap();
    let (updated, model) = current(&host);
    for id in [18usize, 20] {
        assert_eq!(state["rows"][id]["replaced"], true);
        assert_eq!(state["rows"][id]["x"], 0);
        assert_eq!(state["rows"][id]["y"], 0);
    }
    for (x, y) in [(-1, 0), (19, 0), (0, 13)] {
        assert!(edit(&host, "hotspot", json!({"id":18,"x":x,"y":y})).is_err());
    }
    assert!(edit(&host, "restore", json!({"id":19})).is_err());
    assert_eq!(current(&host).0, updated);
    assert!(Arc::ptr_eq(&current(&host).1, &model));
    assert_eq!(read_library(&model.metadata).unwrap().len(), 1);
    crate::store::save_copy(&model, &saved).unwrap();
    let text = fs::read_to_string(&saved).unwrap();
    assert!(!text.contains("transient-upload") && text.contains("./custom.miopointer"));
    fs::remove_file(&chosen).unwrap();
    host.install(saved.clone()).unwrap();
    assert_eq!(edit(&host, "read", Value::Null).unwrap(), state);
    let (reopened, model) = current(&host);
    assert!(cursor_tool_tile(&host, updated, 18).is_err());
    let loaded = cursor_tool(&host, reopened, 20, false).unwrap().unwrap();
    assert_eq!((loaded.hot_x, loaded.hot_y), (0, 0));
    assert_eq!(loaded.png, upload.png);
    let seek = replay(model, [20, 4, 18, 19, 0, 18]);
    assert_eq!(seek[0], seek[2]);
    assert_eq!(seek[2], seek[5]);
    assert_ne!(seek[2], frames[18]);
    assert_eq!(
        [seek[1], seek[3], seek[4]],
        [frames[4], frames[19], frames[0]]
    );
    assert_eq!(edit(&host, "restore", json!({"id":20})).unwrap(), original);
    let restored = current(&host).1;
    assert!(read_library(&restored.metadata).unwrap().is_empty());
    assert_eq!(replay(restored, [20, 18]), [frames[20], frames[18]]);
    assert!(edit(&host, "restore", json!({"id":18})).is_err());

    // Exercise both sides of the old first-16 boundary with an embedded
    // library as well as the larger captured-image table in the sidecar.
    let populated = root.join("populated.recorduo");
    let mut replacements = Vec::new();
    for id in 0..18usize {
        let mut entry = picture(255 - id as u8 * 9, 11, 9);
        entry.hot_x = id as u32 % 11;
        entry.hot_y = id as u32 % 9;
        edit(
            &host,
            "replace",
            json!({"id":id,"image":entry,"x":entry.hot_x,"y":entry.hot_y}),
        )
        .unwrap();
        replacements.push(entry);
    }
    crate::store::save_copy(&current(&host).1, &populated).unwrap();
    host.install(populated.clone()).unwrap();
    let (rev, many) = current(&host);
    assert_eq!(read_library(&many.metadata).unwrap().len(), 18);
    for (id, expected) in replacements.into_iter().enumerate().rev() {
        assert_eq!(cursor_tool(&host, rev, id, false).unwrap(), Some(expected));
    }
    let pictures = replay(many, (0..18).rev());
    assert_eq!(pictures.iter().collect::<HashSet<_>>().len(), 18);
    for (id, frame) in pictures.iter().rev().enumerate() {
        assert_ne!(*frame, frames[id]);
    }
    edit(&host, "restore", json!({"id":17})).unwrap();
    let remaining = current(&host).1;
    assert_eq!(read_library(&remaining.metadata).unwrap().len(), 17);
    assert_eq!(replay(remaining, [17, 16]), [frames[17], pictures[1]]);
    assert_eq!(mio_pointer::load(&sidecar, 8.).unwrap(), captured);
    let profile = host.profile();
    drop(host);
    for file in [initial, saved, populated, sidecar] {
        fs::remove_file(file).unwrap()
    }
    fs::remove_dir(profile).unwrap();
    fs::remove_dir(root).unwrap();
}
