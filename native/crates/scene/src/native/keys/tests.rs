use super::*;
use serde_json::Value;
use std::{fs, path::PathBuf};
#[test]
fn exact_reference_chords_and_island_poses() {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let rows: Vec<Value> =
        serde_json::from_slice(&fs::read(dir.join("keys.json")).unwrap()).unwrap();
    let mut poses = 0;
    let mut chords = 0;
    for row in rows {
        let model = Model::parse(row["model"].clone()).unwrap();
        let source: PointerTrack = serde_json::from_value(row["pointer"].clone()).unwrap();
        let keys = Keys::new(&model, Some(&source)).unwrap();
        if row["name"] == "hidden" {
            assert!(keys.is_none());
            continue;
        }
        let track = keys.unwrap().track;
        let expected = &row["chords"];
        let cuts: Vec<f64> = serde_json::from_value(expected["cuts"].clone()).unwrap();
        assert_eq!(cuts, *track.cuts);
        let items = expected["items"].as_array().unwrap();
        assert_eq!(items.len(), track.chords.len());
        for (actual, c) in track.chords.iter().zip(items) {
            assert_eq!(actual.time, c["Time"].as_f64().unwrap());
            assert_eq!(actual.began, c["Began"].as_f64().unwrap());
            assert_eq!(actual.text, c["Text"]);
            assert_eq!(actual.count, c["Count"].as_u64().unwrap() as usize);
            assert_eq!(actual.run, c["Run"].as_u64().unwrap() as usize);
            chords += 1;
        }
        let size = FrameSize::new(
            row["w"].as_u64().unwrap() as usize,
            row["h"].as_u64().unwrap() as usize,
        )
        .unwrap();
        let layout = track.layout(size, None);
        for frame in row["frames"].as_array().unwrap() {
            let reference = &frame["pose"];
            if reference.is_null() {
                continue;
            }
            let t = frame["time"].as_f64().unwrap();
            let pose = track.pose(track.index(t).unwrap(), t, &layout);
            for (k, v) in [
                ("X", pose.x),
                ("Y", pose.y),
                ("ScaleX", pose.sx),
                ("ScaleY", pose.sy),
                ("Size", pose.size),
                ("Alpha", pose.alpha),
            ] {
                let expected = reference[k].as_f64().unwrap() as f32;
                assert_eq!(v, expected, "{} {t} {k}", row["name"]);
            }
            poses += 1;
        }
    }
    println!("{chords} chords and {poses} poses matched");
}

#[test]
fn skipped_island_jobs_do_not_reappear_on_seek() {
    use mio_gpu::{Bgra, Border, CameraPose, CanvasStyle, Fill};
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let rows: Vec<Value> =
        serde_json::from_slice(&fs::read(dir.join("keys.json")).unwrap()).unwrap();
    let row = rows.iter().find(|row| row["name"] == "island").unwrap();
    let model = Model::parse(row["model"].clone()).unwrap();
    let source: PointerTrack = serde_json::from_value(row["pointer"].clone()).unwrap();
    let mut keys = Keys::new(&model, Some(&source)).unwrap().unwrap();
    let (w, h) = (3840, 2160);
    let size = FrameSize::new(w, h).unwrap();
    let mut gpu = GpuCanvas::new(size).unwrap();
    let style = CanvasStyle {
        frame: Rect::from_xywh(0., 0., w as f32, h as f32),
        crop: Rect::from_xywh(0., 0., 1., 1.),
        fill: Fill::Solid,
        base: [255; 4],
        accent: [255; 4],
        radius: 0.,
        strength: 0.,
        physical: false,
        angle: 0.,
        softness: 0.,
        length: 0.,
        border: Border {
            color: [0; 4],
            width: 0.,
        },
    };
    gpu.set_backdrop(style, None).unwrap();
    let grey = [128, 91, 38, 255].repeat(64 * 64);
    gpu.upload_bgra(Bgra {
        pixels: &grey,
        width: 64,
        height: 64,
        pitch: 256,
    })
    .unwrap();

    let pose = CameraPose {
        scale: 1.,
        offset: [0.; 2],
    };
    let mut reference = vec![0; w * h * 4];
    let mut actual = reference.clone();
    for (i, time) in [
        0.291, 0.17, 0.62, 0.429, 0.123, 0.52, 0.32, 0.215, 0.455, 0.377,
    ]
    .into_iter()
    .enumerate()
    {
        let still = i % 2 == 0;
        gpu.compose_resident(pose, &[]).unwrap();
        keys.draw(&mut gpu, time, size, None, still, None).unwrap();
        gpu.read_bgra(&mut reference, 4 * w).unwrap();
        // Simulate a canceled render between scheduling and compositing.
        drop(keys.begin(0.145, size, !still).unwrap());
        let pending = keys.begin(time, size, still).unwrap();
        gpu.compose_resident(pose, &[]).unwrap();
        keys.draw(&mut gpu, time, size, None, still, Some(pending))
            .unwrap();
        gpu.read_bgra(&mut actual, 4 * w).unwrap();
        assert!(reference == actual, "stale image at {time}");
    }
    let outstanding = keys.begin(0.215, size, false).unwrap();
    drop(keys);
    drop(outstanding);
    println!(
        "10 matching 4K shortcut images after cancellation, {} BGRA bytes",
        10 * w * h * 4
    );
}
