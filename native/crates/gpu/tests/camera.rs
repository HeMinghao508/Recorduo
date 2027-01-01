use mio_gpu::{CameraPose, CursorSweep, ExposurePlan, FrameSize, GpuShutter};
use std::{fs, path::PathBuf};

#[test]
fn camera_exposure_matches_legacy_cpu_on_hardware() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1"));
    let oracle = fs::read_to_string(dir.join("camera-shutter.txt")).unwrap();
    let mut gpu = GpuShutter::new().unwrap();
    let mut skipped = 0;
    for line in oracle.lines() {
        let v: Vec<_> = line.split_whitespace().collect();
        let field = |i: usize| v[i].parse::<f32>().unwrap();
        let pose = |i| CameraPose {
            scale: field(i),
            offset: [field(i + 1), field(i + 2)],
        };
        let (index, w, h): (usize, usize, usize) = (
            v[0].parse().unwrap(),
            v[1].parse().unwrap(),
            v[2].parse().unwrap(),
        );
        let time: f64 = v[3].parse().unwrap();
        let step: f64 = v[5].parse().unwrap();
        let amount = field(4);
        let size = FrameSize::new(w, h).unwrap();
        let plan = ExposurePlan::camera(size, time, amount, |at| {
            if at == time {
                return pose(6);
            }
            if at == time - step {
                return pose(9);
            }
            assert_eq!(at, time + step);
            pose(12)
        })
        .unwrap();
        if v[15] == "0" {
            assert!(plan.is_none());
            skipped += 1;
            continue;
        }
        let plan = plan.unwrap();
        let expected = CursorSweep {
            scale: field(16),
            translation: [field(17), field(18)],
        };
        assert_eq!(
            plan.cursor_sweep(),
            expected,
            "hotspot sweep for sample {index}"
        );
        assert_eq!(plan.size(), size);
        let bytes: Vec<_> = (0..4 * w * h)
            .map(|i| {
                if i % 4 == 3 {
                    255
                } else {
                    (i * 37 + i / 17 + 23) as u8
                }
            })
            .collect();
        gpu.upload_bgra(size, &bytes, 4 * w).unwrap();
        gpu.dispatch(plan.passes()).unwrap();
        let mut out = vec![0; bytes.len()];
        gpu.read_bgra(&mut out, 4 * w).unwrap();
        let reference = fs::read(dir.join(format!("camera-shutter-{index}.bgra"))).unwrap();
        assert_eq!(out.len(), reference.len());
        let different = out.iter().zip(&reference).filter(|(x, y)| x != y).count();
        assert_eq!(different, 0, "mismatched camera bytes for sample {index}");
        println!(
            "PASS camera #{index} {w}×{h} t={time} amount={amount}, {} passes",
            plan.passes().len()
        );
    }
    assert_eq!(skipped, 5);
    assert_eq!(gpu.transfers().readbacks, 8);
    println!(
        "Camera GPU transfers {:?}, skipped {skipped}",
        gpu.transfers()
    );
}

#[test]
fn playback_rate_and_seek_order_do_not_change_exposure() {
    let size = FrameSize::new(3840, 2160).unwrap();
    let plan = |t| {
        ExposurePlan::camera(size, t, 3.0, |at| {
            let scale = (2.0 + 0.7 * (5.0 * at).sin()) as f32;
            CameraPose {
                scale,
                offset: [(1.0 - scale) * 0.42, (1.0 - scale) * 0.83],
            }
        })
        .unwrap()
    };
    let playback: Vec<_> = (0..120).map(|n| plan(n as f64 / 30.0)).collect();
    let export: Vec<_> = (0..240).map(|n| plan(n as f64 / 60.0)).collect();
    for i in (0..120).rev() {
        assert_eq!(playback[i], export[2 * i]);
        let jump = i * 71 % 120;
        let t = jump as f64 / 30.0;
        assert_eq!(playback[jump], plan(t));
        assert_eq!(playback[jump], plan(t));
    }
}
