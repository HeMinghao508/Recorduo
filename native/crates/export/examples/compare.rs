//! Runtime test adapter for the frozen exporter. Only the independently
//! generated raw frames cross the renderer boundary. Decode to check quality.
use mio_core::model::Model;
use mio_export::*;
use mio_media::Codecs;
use serde_json::Value;
use std::{
    env,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

fn run(dir: &Path, tool: &str, args: &[&str], path: &Path) -> Vec<u8> {
    let mut cmd = Command::new(dir.join(tool));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .current_dir(&dir)
        .env_remove("FFREPORT")
        .args(["-v", "error"])
        .args(args)
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn inspect(dir: &Path, path: &Path) -> Value {
    let data = run(
        dir,
        "ffprobe.exe",
        &["-show_streams", "-show_format", "-of", "json"],
        path,
    );
    serde_json::from_slice(&data).unwrap()
}
fn mae(dir: &Path, path: &Path, input: &[u8]) -> f64 {
    let mut command = Command::new(dir.join("ffmpeg.exe"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let decoded = command
        .env_remove("FFREPORT")
        .current_dir(&dir)
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-an", "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert_eq!(decoded.stdout.len(), input.len());
    let diff: u64 = input
        .iter()
        .zip(decoded.stdout)
        .enumerate()
        .filter(|(i, _)| i % 4 != 3)
        .map(|(_, (&a, b))| a.abs_diff(b) as u64)
        .sum();
    diff as f64 / (input.len() / 4 * 3) as f64
}
fn main() -> Result<(), String> {
    let dir = PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    let root = PathBuf::from(env::args_os().nth(1).unwrap());
    let codecs = Codecs::open(&dir)?;
    let model = Model::decode(&fs::read(root.join("project.json")).unwrap())?;
    let pointer = mio_pointer::load(&root.join("pointer.miopointer"), 4.)?;
    let raw = root.join("frames.bgra");
    let pixels = fs::read(&raw).unwrap();
    let digest = |p: &Path| {
        let mut command = Command::new(dir.join("ffmpeg.exe"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let hash = command
            .env_remove("FFREPORT")
            .current_dir(&dir)
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(p)
            .args(["-map", "0", "-f", "streamhash", "-"])
            .output()
            .unwrap();
        assert!(hash.status.success() && !hash.stdout.is_empty());
        hash.stdout
    };
    let mut same = 0;
    for quality in [0, 1, 2] {
        for ext in ["mp4", "gif"] {
            let path = root.join(format!("output-{quality}.{ext}"));
            let options = ExportOptions {
                path: path.clone(),
                project_path: None,
                width: 320,
                height: 180,
                fps: 20,
                quality,
                hardware: false,
            };
            let mut last = -1.;
            let report = export(
                &model,
                &pointer,
                &dir,
                &options,
                &Cancel::default(),
                |value| {
                    assert!(value > last);
                    if value == 1. {
                        assert!(path.exists());
                    }
                    last = value;
                    Ok(())
                },
                || {
                    let mut file = File::open(&raw).unwrap();
                    let mut n = 0;
                    Ok(move |i: u64, t: f64, data: &mut [u8]| {
                        assert_eq!(i, n);
                        n += 1;
                        assert_eq!(t, i as f64 / 20.);
                        file.read_exact(data).map_err(|e| e.to_string())
                    })
                },
            )?;
            assert_eq!(report.frames, 40);
            assert_eq!(report.has_audio, ext == "mp4");
            assert_eq!(last, 1.);
            let info = codecs.probe(&path)?;
            assert_eq!(
                (
                    info.width,
                    info.height,
                    info.duration,
                    info.fps,
                    info.has_audio
                ),
                (320, 180, 2., 20., ext == "mp4")
            );
            let expected = fs::read(root.join(format!("original-{quality}.{ext}"))).unwrap();
            let actual = fs::read(&path).unwrap();
            let meta = inspect(&dir, &path);
            let video = &meta["streams"][0];
            assert_eq!(video["nb_frames"], "40");
            let error = mae(&dir, &path, &pixels);
            if ext == "mp4" {
                assert_eq!(video["codec_name"], "h264");
                assert_eq!(video["pix_fmt"], "yuv420p");
                for key in ["color_space", "color_transfer", "color_primaries"] {
                    assert_eq!(video[key], "bt709");
                }
                assert_eq!(video["color_range"], "tv");
                let audio = &meta["streams"][1];
                assert_eq!(audio["codec_name"], "aac");
                assert_eq!(audio["sample_rate"], "48000");
                assert_eq!(audio["channels"], 2);
                assert_eq!(audio["duration"], "2.000000");
                let pos = |name: &[u8]| actual.windows(4).position(|bytes| bytes == name).unwrap();
                assert!(pos(b"moov") < pos(b"mdat"));
                assert!(error < 9.);
            } else {
                assert!(actual.windows(11).any(|s| s == b"NETSCAPE2.0"));
            }
            println!(
                "{} quality {} {} bytes MAE {:.5} identical={}",
                ext,
                quality,
                actual.len(),
                error,
                actual == expected
            );
            if ext == "gif" {
                assert!(actual == expected);
            }
            assert_eq!(
                digest(&root.join(format!("original-{quality}.{ext}"))),
                digest(&path)
            );
            same += 1;
        }
    }
    let wav = root.join("speech.wav");
    let mut values = vec![];
    mix_wave(
        &model,
        &pointer,
        &dir,
        &wav,
        None,
        &Cancel::default(),
        |v| {
            values.push(v);
            Ok(())
        },
    )?;
    assert!(values.len() >= 3 && values.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(values.last(), Some(&1.));
    let meta = inspect(&dir, &wav);
    let stream = &meta["streams"][0];
    assert_eq!(stream["codec_name"], "pcm_s16le");
    assert_eq!(stream["sample_rate"], "16000");
    assert_eq!(stream["channels"], 1);
    assert_eq!(stream["duration_ts"], 32000);
    assert!(fs::read(root.join("original.wav")).unwrap() == fs::read(&wav).unwrap());
    println!("speech WAV identical, 32000 samples, {same} matches for all decoded streams");
    assert_eq!(same, 6);
    Ok(())
}
