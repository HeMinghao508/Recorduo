//! Shared by the two opt-in workflow tests. Measure decoded video PTS and
//! decoded AAC sample offsets independently, including the container's A/V skew.
use std::{os::windows::process::CommandExt, path::Path, process::Command};

#[derive(Debug)]
pub struct Markers {
    pub video: Vec<f64>,
    pub video_index: Vec<usize>,
    pub pulse_edges: Vec<f64>,
    pub audio: Vec<f64>,
    pub mic: Vec<f64>,
    pub independent: Vec<f64>,
    pub frames: usize,
    pub pause_frames: usize,
}
impl Markers {
    pub fn check(&self, times: &[f64], fps: u32) {
        assert_eq!(self.pause_frames, 0, "paused frames entered the movie");
        assert_eq!(self.video.len(), times.len(), "lost or repeated flashes");
        assert_eq!(self.video_index.len(), self.video.len());
        assert_eq!(self.pulse_edges.len(), self.audio.len());
        assert_eq!(
            self.audio.len(),
            times.len(),
            "lost or repeated audio pulses"
        );
        // Include WGC/DWM scheduling, frame quantization and MF AAC priming.
        // These are fixture acceptance limits, not a device latency guarantee.
        let frame = 1. / fps as f64;
        for ((&v, &a), &t) in self.video.iter().zip(&self.audio).zip(times) {
            assert!((v - t).abs() <= 0.055 + frame, "flash at {v} expected {t}");
            assert!((a - t).abs() <= 0.045, "tone at {a} expected {t}");
            assert!((v - a).abs() <= 0.050 + frame, "A/V {v} vs {a}");
        }
    }
}
pub fn read(dir: &Path, path: &Path) -> Markers {
    let tool = |name: &str| {
        let mut cmd = Command::new(dir.join(name));
        cmd.creation_flags(0x08000000)
            .current_dir(dir)
            .env_remove("FFREPORT")
            .args(["-v", "error", "-protocol_whitelist", "file"]);
        cmd
    };
    let probe = |stream: &str| {
        let output = tool("ffprobe.exe")
            .args([
                "-select_streams",
                stream,
                "-show_frames",
                "-show_entries",
                "frame=best_effort_timestamp_time",
                "-of",
                "json",
                "-i",
            ])
            .arg(path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        json["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|frame| {
                frame["best_effort_timestamp_time"]
                    .as_str()
                    .unwrap()
                    .parse::<f64>()
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    let decode = |options: &[&str]| {
        let output = tool("ffmpeg.exe")
            .args(["-nostdin", "-i"])
            .arg(path)
            .args(options)
            .arg("pipe:1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let pts = probe("v:0");
    let samples = probe("a:0");
    assert!(pts.windows(2).all(|t| t[1] > t[0]));
    assert!(
        samples
            .windows(2)
            .all(|t| (0.020..0.023).contains(&(t[1] - t[0]))),
        "AAC gap"
    );
    let origin = pts[0].min(samples[0]);
    let rgb = decode(&[
        "-map",
        "0:v:0",
        "-vf",
        "crop=32:32:(iw-32)/2:(ih-32)/2,scale=1:1:flags=area",
        "-fps_mode",
        "passthrough",
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
    ]);
    assert_eq!(rgb.len(), pts.len() * 3);
    let mut video = vec![];
    let mut video_index = vec![];
    let mut pause_frames = 0;
    let mut bright = false;
    for (index, (&time, pixel)) in pts.iter().zip(rgb.chunks_exact(3)).enumerate() {
        if pixel[0] > 150 && pixel[1] < 80 && pixel[2] < 80 {
            pause_frames += 1;
        }
        let green = pixel[1] > 150 && pixel[2] < 80;
        if !bright && green {
            video.push(time - origin);
            video_index.push(index);
        }
        bright = green;
    }
    let pcm = decode(&["-map", "0:a:0", "-ar", "48000", "-ac", "1", "-f", "s16le"]);
    // Integer numbers of cycles in 5 ms separate the captured pulse (1 kHz)
    // from desktop-only mic (2 kHz) and independent audio (3 kHz) fixtures.
    let [audio, mic, independent] = [1., 2., 3.].map(|khz| {
        let mut events = vec![];
        let mut loud = false;
        for (i, block) in pcm.chunks_exact(480).enumerate() {
            let (mut x, mut y) = (0., 0.);
            for (j, p) in block.chunks_exact(2).enumerate() {
                let s = i16::from_le_bytes([p[0], p[1]]) as f64;
                let (a, b) = (std::f64::consts::TAU * khz * j as f64 / 48.).sin_cos();
                x += a * s;
                y += b * s;
            }
            let active = x.hypot(y) / 120. > 3000.;
            if active && !loud {
                events.push(samples[0] - origin + i as f64 * 0.005);
            }
            loud = active;
        }
        events
    });
    // Additional diagnostic for the generated 1 kHz tone only. Keep the
    // original 5 ms gate and its acceptance thresholds unchanged. Locate the
    // half-amplitude point with a centred one-cycle (1 ms) window.
    let offset = samples[0] - origin;
    let amplitude = |center: usize| {
        let mut x = 0.;
        let mut y = 0.;
        for (i, pair) in pcm[(center - 24) * 2..(center + 24) * 2]
            .chunks_exact(2)
            .enumerate()
        {
            let s = i16::from_le_bytes([pair[0], pair[1]]) as f64;
            let (a, b) = (std::f64::consts::TAU * i as f64 / 48.).sin_cos();
            x += s * a;
            y += s * b;
        }
        x.hypot(y) / 24.
    };
    let pulse_edges = audio
        .iter()
        .map(|&t| {
            let at = ((t - offset) * 48_000.).round() as usize;
            let high = amplitude(at + 1440);
            assert!(high > 3000.);
            let edge = (at.saturating_sub(480).max(24)..=at + 480)
                .find(|&i| amplitude(i) >= high * 0.5)
                .expect("missing tone edge");
            offset + edge as f64 / 48_000.
        })
        .collect();
    Markers {
        video,
        video_index,
        pulse_edges,
        audio,
        mic,
        independent,
        frames: pts.len(),
        pause_frames,
    }
}
