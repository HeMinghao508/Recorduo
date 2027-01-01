use mio_core::{camera::PointerTrack, model::Model};
use mio_gpu::{FrameSize, GpuShutter};
use mio_scene::Scene;
use serde_json::json;
use std::{fs, path::PathBuf, sync::Arc};
fn project() -> Arc<Model> {
    Arc::new(Model::parse(json!({
        "Source":"synthetic","Width":3840,"Height":2160,"SourceDuration":10,"Fps":60,"Clips":[{"In":0,"Out":10}],
        "Camera":{"Motion":3},
        "Zooms":[{"Start":1,"End":4,"Scale":2.1,"X":0.26,"Y":0.79,"Follow":false},
                 {"Start":4,"End":7,"Scale":2.1,"X":0.77,"Y":0.28,"Follow":false}]
    })).unwrap())
}
#[test]
fn model_to_hlsl() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let text = fs::read_to_string(dir.join("camera-shutter.txt")).unwrap();
    let mut scene = Scene::compile(project(), &PointerTrack::default()).unwrap();
    let mut gpu = GpuShutter::new().unwrap();
    let mut skipped = 0;
    let mut compared = 0;
    for line in text.lines().rev() {
        let v = line.split_whitespace().collect::<Vec<_>>();
        let id = v[0];
        let w = v[1].parse().unwrap();
        let h = v[2].parse().unwrap();
        let t = v[3].parse().unwrap();
        let size = FrameSize::new(w, h).unwrap();
        let f = scene.evaluate(t, size, v[4].parse().unwrap()).unwrap();
        assert_eq!(f.source_time, t);
        assert_eq!(
            [f.pose.scale, f.pose.offset[0], f.pose.offset[1]],
            std::array::from_fn(|i| v[6 + i].parse::<f32>().unwrap()),
            "pose {id}"
        );
        assert_eq!(f.exposure.is_some(), v[15] == "1");
        let Some(plan) = f.exposure else {
            skipped += 1;
            continue;
        };
        let sweep = plan.cursor_sweep();
        assert_eq!(
            [sweep.scale, sweep.translation[0], sweep.translation[1]],
            std::array::from_fn(|i| v[16 + i].parse::<f32>().unwrap()),
            "sweep {id}"
        );
        let bytes: Vec<u8> = (0..w * h * 4)
            .map(|i| {
                if i % 4 == 3 {
                    255
                } else {
                    (i * 37 + i / 17 + 23) as u8
                }
            })
            .collect();
        gpu.upload_bgra(size, &bytes, w * 4).unwrap();
        gpu.dispatch(plan.passes()).unwrap();
        let mut out = vec![0; bytes.len()];
        gpu.read_bgra(&mut out, w * 4).unwrap();
        let expected = fs::read(dir.join(format!("camera-shutter-{id}.bgra"))).unwrap();
        assert_eq!(expected.len(), out.len());
        assert_eq!(
            out.iter().zip(expected).filter(|(a, b)| **a != *b).count(),
            0,
            "frame {id}"
        );
        compared += out.len();
    }
    assert_eq!(skipped, 5);
    assert_eq!(gpu.transfers().readbacks, 8);
    println!("Rust model to D3D11: {compared} identical bytes");
}
