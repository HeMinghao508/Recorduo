//! Decode actual files after the editor has finished exporting. Align by
//! container timestamps, preserving the relative onset of both AAC streams.
use super::*;
use std::{os::windows::process::CommandExt, process::Command};

fn pcm(host: &Host, path: &Path) -> Vec<i16> {
    let dir = host.ffmpeg_dir();
    let out = Command::new(dir.join("ffmpeg.exe"))
        .creation_flags(0x08000000)
        .current_dir(&dir)
        .env_remove("FFREPORT")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:a:0",
            "-t",
            "9",
            "-af",
            "aresample=48000:first_pts=0",
            "-ac",
            "1",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.len().is_multiple_of(2));
    out.stdout
        .chunks_exact(2)
        .map(|p| i16::from_le_bytes([p[0], p[1]]))
        .collect()
}

// 1 ms windows contain an integer number of cycles in both bands. A
// time-domain loudness test could pass if only one track survived the mix.
fn energy(samples: &[i16], khz: f64) -> Vec<bool> {
    let table: [_; 48] =
        std::array::from_fn(|i| (std::f64::consts::TAU * i as f64 * khz / 48.).sin_cos());
    samples
        .chunks_exact(48)
        .map(|chunk| {
            let mut a = 0.;
            let mut b = 0.;
            for (x, (s, c)) in chunk.iter().zip(&table) {
                a += *x as f64 * s;
                b += *x as f64 * c;
            }
            a.hypot(b) / 24. > 3000.
        })
        .collect()
}

pub(super) fn verify(host: &Host, project: &Path, change: usize, frames: usize) {
    let mic = pcm(host, &project.with_extension("mic.flac"));
    let screen = pcm(host, &project.with_extension("mp4"));
    let export = pcm(host, &host.home.join("joint-export.mp4"));
    assert_eq!(
        mic.len().div_ceil(800),
        frames,
        "CFR and microphone endpoints differ"
    );
    assert!(screen.len().abs_diff(mic.len()) <= 2048);
    assert!(export.len().abs_diff(frames * 800) <= 1024);
    let reference = energy(&mic, 2.);
    // An abrupt pulse or a cut between phases leaks into the other band in
    // the single 1 ms window crossing the edge. No sustained second tone
    // may exist in an unmixed file, anywhere in either recording.
    for other in [energy(&mic, 1.), energy(&screen, 2.)] {
        assert!(
            !other.windows(2).any(|w| w[0] && w[1]),
            "source channel bleed"
        );
    }
    let tracks = [
        energy(&screen, 1.),
        energy(&export, 1.),
        energy(&export, 2.),
    ];
    let boundary = (change * 1000 + 30) / 60;
    assert!(boundary >= 2400 && reference.len() >= boundary + 2300);
    let mut sides = [0usize; 2];
    let mut max_error = [0usize; 3];
    for i in 20..reference.len() - 20 {
        // A pause may bisect a pulse. Exclude only this edge from the timing
        // comparison. The full occupancy mask is still checked below.
        if i.abs_diff(boundary) < 50 || reference[i - 1] || !reference[i] {
            continue;
        }
        sides[usize::from(i >= boundary)] += 1;
        for (k, band) in tracks.iter().enumerate() {
            let error = (i - 10..=i + 10)
                .filter(|&n| !band[n - 1] && band[n])
                .map(|n| n.abs_diff(i))
                .min()
                .unwrap_or_else(|| panic!("Missing edge in band {k} around {i} ms"));
            max_error[k] = max_error[k].max(error);
        }
    }
    assert!(
        sides.iter().all(|&n| n >= 8),
        "Missing clock markers {sides:?}"
    );
    let differences = tracks
        .each_ref()
        .map(|v| v.iter().zip(&reference).filter(|(a, b)| a != b).count());
    eprintln!(
        "Joint audio samples={} split_ms={} marks={sides:?} onset_error_ms={max_error:?} changed_ms={differences:?}",
        mic.len(),
        boundary
    );
    assert!(max_error.iter().all(|&v| v <= 3));
    assert!(
        differences
            .iter()
            .all(|&v| v <= 4 * (sides[0] + sides[1]) + 10)
    );
    let report = json!({"rate":48000,"frames":frames,"samples":mic.len(),"color_change_ms":boundary,
        "edges":sides,"bands":["source_1k","export_1k","export_2k"],"max_onset_ms":max_error,
        "mask_difference_ms":differences});
    store::write_new(
        &host.home.join("joint-audio.json"),
        &serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}

pub(super) fn verify_recovery(host: &Host, project: &Path, frames: usize) {
    let mic = pcm(host, &project.with_extension("mic.flac"));
    let system = pcm(host, &project.with_extension("mp4"));
    let a = energy(&mic, 2.);
    let b = energy(&system, 1.);
    let diff = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    let pulses = a.windows(2).filter(|w| !w[0] && w[1]).count();
    eprintln!(
        "Recovery audio samples={} loopback={} frames={frames} pulses={pulses} changed_ms={diff}",
        mic.len(),
        system.len()
    );
    assert_eq!(
        mic.len().div_ceil(800),
        frames,
        "recovered video and microphone boundary"
    );
    // AAC packets are 1024 samples. Missing the complete 100 ms lookahead
    // on source removal is a lost recording tail, even if it was quiet.
    assert!(
        system.len().abs_diff(mic.len()) <= 2048,
        "lost loopback tail"
    );
    assert!(pulses >= 10 && diff <= pulses * 4 + 5);
}
