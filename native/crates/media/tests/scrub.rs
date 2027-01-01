use mio_media::{Cancellation, Codecs, VideoRead};
use std::{io::Read, path::PathBuf, process::Stdio};

#[test]
fn precise_scrub_reproduces_original_recording_grid() {
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let src = PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.mp4");
    let codecs = Codecs::open(&dir).unwrap();
    let cancel = Cancellation::default();
    let scan = codecs.scan_recording(&src, 60., 1303, &cancel).unwrap();
    assert!(scan.regular && scan.high444 && scan.direct_frames(60.));
    assert!(!scan.direct_frames(59.94));
    assert!(codecs.regular_recording(&src, 60., 1303, &cancel).unwrap());
    assert!(
        !codecs
            .regular_recording(&src, 59.94, 1303, &cancel)
            .unwrap()
    );
    assert!(!codecs.regular_recording(&src, 60., 80000, &cancel).unwrap());
    let spec = VideoRead {
        width: 1280,
        height: 800,
        rate: 60.,
        recording: true,
        downscale: true,
        square: false,
    };
    let sample = |id, fast| {
        let mut cmd = codecs
            .video_command_format(&src, &spec, id, 1, None, false, &[], fast)
            .unwrap();
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut out = vec![0; 1280 * 800 * 4 * if id == 1302 { 1 } else { 2 }];
        let read = child.stdout.take().unwrap().read_exact(&mut out);
        let _ = child.kill();
        let _ = child.wait();
        read.unwrap();
        out
    };
    for id in [
        0, 1, 59, 60, 61, 222, 293, 294, 305, 400, 420, 590, 670, 838, 928, 1008, 1113, 1259, 1302,
    ] {
        let baseline = sample(id, mio_media::RecordingScan::default());
        let interactive = sample(id, scan);
        assert!(baseline == interactive, "different pixels at frame {id}");
    }
}

#[test]
#[ignore = "Sequentially compare every frame in the packaged recording"]
fn verified_direct_scrub_preserves_all_recorded_bgra_samples_through_eof() {
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let src = PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.mp4");
    let codecs = Codecs::open(&dir).unwrap();
    let scan = codecs
        .scan_recording(&src, 60., 1303, &Cancellation::default())
        .unwrap();
    assert!(scan.direct_frames(60.));
    let spec = VideoRead {
        width: 1280,
        height: 800,
        rate: 60.,
        recording: true,
        downscale: true,
        square: false,
    };
    let start = |verified: mio_media::RecordingScan| {
        let mut cmd = codecs
            .video_command_format(&src, &spec, 0, 1, None, false, &[], verified)
            .unwrap();
        cmd.stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut original = start(Default::default());
    let mut direct = start(scan);
    let mut compare = || -> std::io::Result<()> {
        let mut a = vec![0; 1280 * 800 * 4];
        let mut b = vec![0; a.len()];
        let (mut left, mut right) = (
            original.stdout.take().unwrap(),
            direct.stdout.take().unwrap(),
        );
        for id in 0..1303 {
            left.read_exact(&mut a)?;
            right.read_exact(&mut b)?;
            if a != b {
                return Err(std::io::Error::other(format!("pixel mismatch at {id}")));
            }
        }
        if left.read(&mut a)? != 0 || right.read(&mut b)? != 0 {
            return Err(std::io::Error::other("unexpected tail"));
        }
        Ok(())
    };
    let result = compare();
    if result.is_err() {
        let _ = original.kill();
        let _ = direct.kill();
    }
    let (a, b) = (original.wait().unwrap(), direct.wait().unwrap());
    result.unwrap();
    assert!(a.success() && b.success());
}

#[cfg(windows)]
#[test]
fn verified_recording_gate_accepts_integer_grids_and_falls_back_on_ambiguous_streams() {
    use std::{os::windows::process::CommandExt, process::Command};
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
        .join(format!("strict-grid-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let codecs = Codecs::open(&dir).unwrap();
    let cancel = Cancellation::default();
    for (name, rate, fps, gop, expected) in [
        ("integer-30", "30", 30., 30, true),
        ("integer-50", "50", 50., 17, true),
        ("integer-120", "120", 120., 16, true),
        ("fractional", "60000/1001", 60000. / 1001., 15, false),
        ("gop-gap", "30", 30., 120, false),
        ("reordered", "60", 60., 20, false),
        ("offset", "60", 60., 20, false),
    ] {
        let file = root.join(format!("{name}.mp4"));
        let mut cmd = Command::new(dir.join("ffmpeg.exe"));
        cmd.current_dir(&dir)
            .creation_flags(0x08000000)
            .env_remove("FFREPORT")
            .args([
                "-nostdin",
                "-n",
                "-v",
                "error",
                "-filter_threads",
                "1",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg(format!("testsrc2=s=320x180:r={rate}"))
            .args([
                "-frames:v",
                "65",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-preset",
                "ultrafast",
                "-g",
            ])
            .arg(gop.to_string())
            .args(["-sc_threshold", "0"]);
        if name == "reordered" {
            cmd.args(["-qp", "16", "-bf", "2", "-b_strategy", "0"]);
        } else {
            cmd.args(["-qp", "0", "-bf", "0"]);
        }
        if name == "offset" {
            cmd.args(["-output_ts_offset", "0.2"]);
        }
        let result = cmd.arg(&file).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let scan = codecs.scan_recording(&file, fps, 65, &cancel).unwrap();
        assert_eq!(scan.direct_frames(fps), expected, "{name}");
        if name == "offset" {
            assert!(!scan.regular);
        }
        if name == "gop-gap" || name == "fractional" {
            assert!(scan.regular && scan.high444);
        }
        assert!(
            !codecs
                .scan_recording(&file, fps, 64, &cancel)
                .unwrap()
                .direct_frames(fps)
        );
        if !expected {
            continue;
        }
        let spec = VideoRead {
            width: 160,
            height: 90,
            rate: fps,
            recording: true,
            downscale: true,
            square: false,
        };
        let tail = |from: u64, grid: mio_media::RecordingScan| {
            let out = codecs
                .video_command_format(&file, &spec, from, 1, None, false, &[], grid)
                .unwrap()
                .output()
                .unwrap();
            assert!(out.status.success());
            assert_eq!(
                out.stdout.len(),
                (65 - from) as usize * 160 * 90 * 4,
                "{name}, frame {from}"
            );
            out.stdout
        };
        for from in [0, 1, gop - 1, gop, 64] {
            let expected = tail(from, Default::default());
            assert!(expected == tail(from, scan), "{name}, frame {from}");
        }
    }
}
