use super::*;
#[test]
fn transparent_blocks_are_lossless() {
    use mio_gpu::{Bgra, Border, CanvasStyle, Fill};
    let base = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let root = std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let rows: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(root.join("marks.json")).unwrap()).unwrap();
    let mut data = rows[0]["model"].clone();
    data["Annotations"] = serde_json::json!([
     {"Kind":"arrow","Start":0.,"End":2.1,"X":0.46,"Y":0.45,"Width":0.21,"Height":0.12,"Size":2.0},
     {"Kind":"rect","Start":0.,"End":2.1,"X":0.36,"Y":0.45,"Width":0.21,"Height":0.12,"Size":2.0},
     {"Kind":"ellipse","Start":0.,"End":2.1,"X":0.75,"Y":0.83,"Width":0.44,"Height":0.37,"Size":6.0}
    ]);
    let model = Model::parse(data).unwrap();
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
    let mut old = Track {
        reference: true,
        ..Default::default()
    };
    let mut new = Track::default();
    let mut a = vec![0; w * h * 4];
    let mut b = a.clone();
    let mut timings = [std::time::Duration::ZERO; 2];
    for i in 0..12 {
        let scale = 1. + 0.131 * i as f32;
        let pose = CameraPose {
            scale,
            offset: [(1. - scale) * 0.5 + 0.00041, (1. - scale) * 0.5 + 0.0002],
        };
        let active = if i % 2 == 0 {
            &[0, 1, 2][..]
        } else {
            &[1, 0][..]
        };
        for (k, (track, out)) in [(&mut old, &mut a), (&mut new, &mut b)]
            .into_iter()
            .enumerate()
        {
            gpu.compose_resident(pose, &[]).unwrap();
            let start = std::time::Instant::now();
            track
                .draw(&mut gpu, &model, active, 0.51, size, pose)
                .unwrap();
            timings[k] += start.elapsed();
            gpu.read_bgra(out, w * 4).unwrap();
        }
        assert!(
            a == b,
            "first difference {:?} at scale {scale}",
            a.iter().zip(&b).position(|(l, r)| l != r)
        );
    }
    println!(
        "12 exact 4K frames, {} BGRA bytes, dense vs tile CPU {timings:?}",
        w * h * 4 * 12
    );
}
