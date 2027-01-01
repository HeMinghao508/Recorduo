//! Synchronized 4K moving-loupe benchmark. Feed the same synthetic frames and
//! timestamps as oracle/SweepBench.cs. Do not run concurrently with other tests.
use mio_core::{camera::PointerTrack, model::Model};
use mio_gpu::FrameSize;
use mio_scene::{NativeRenderer, Scene, optics::Track};
use std::{fs, path::PathBuf, sync::Arc, time::Instant};
#[path = "support/fence.rs"]
mod fence;
use fence::Fence;

fn main() -> Result<(), String> {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap())?;
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let json = fs::read(dir.join("sweep-4k.json")).expect("Run scene/oracle -- --sweep-bench");
    let model = Arc::new(Model::parse(serde_json::from_slice(&json).unwrap())?);
    let (w, h) = (3840, 2160);
    let size = FrameSize::new(w, h).unwrap();
    let pitch = w * 4;
    let mut source = vec![0; pitch * h];
    for (i, pixel) in source.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        pixel.copy_from_slice(&[
            if x % 37 == 0 { 255 } else { 17 },
            if y % 41 == 0 { 255 } else { 23 },
            ((13 * y + 17 * x) % 251) as u8,
            255,
        ]);
    }
    let track = PointerTrack::default();
    let mut scene = Scene::compile(model.clone(), &track)?;
    let optics = Track::new(&model, &track)?;
    let time = |i: usize| 0.5 + i as f64 / 60.;
    let mut travel = vec![];
    for i in 0..72 {
        let t = time(i);
        let frame = scene.at(t, size)?;
        assert_eq!(frame.marks.len(), 1);
        let j = frame.marks[0];
        let s = optics
            .sweep(j, &model.visual[2][j], t, frame.pose, size, 1.5)
            .unwrap();
        let drift = s.drift[0].hypot(s.drift[1]) + s.expansion.abs() * s.lens.radius;
        travel.push(drift);
    }
    println!("travel px {travel:.2?}");
    let dense = travel.iter().filter(|&&v| v > 6.).count();
    assert_eq!(dense, 46);
    let start = Instant::now();
    let mut r = NativeRenderer::new(model, &track, w as u32, h as u32)?;
    let fence = Fence::new(&r).map_err(|e| e.to_string())?;
    let init = start.elapsed().as_secs_f64() * 1e3;
    let mem = |r: &NativeRenderer| {
        let (used, budget) = r.gpu().local_memory().unwrap();
        (
            used as f64 / (1024. * 1024.),
            budget as f64 / (1024. * 1024.),
        )
    };
    let (baseline, budget) = mem(&r);
    let mut peak = baseline;
    let start = Instant::now();
    r.compose(time(0), &source, w as u32, h as u32, pitch)?;
    fence.wait().map_err(|e| e.to_string())?;
    println!(
        "{} init {init:.3} ms first {:.3} ms memory {baseline:.1}/{budget:.1} MiB after first {:.1}",
        r.adapter_name(),
        start.elapsed().as_secs_f64() * 1e3,
        mem(&r).0
    );
    for i in 0..12 {
        r.compose_resident(time(i))?;
        fence.wait().unwrap();
    }
    let stats = |name: &str, mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let n = v.len();
        println!(
            "{name} mean {:.3} p50 {:.3} p95 {:.3} max {:.3} ms within {}/{n}",
            v.iter().sum::<f64>() / n as f64,
            v[(n - 1) / 2],
            v[(n * 95).div_ceil(100) - 1],
            v[n - 1],
            v.iter().filter(|x| **x <= 1000. / 60.).count()
        );
    };
    for mode in ["resident", "upload", "repeat"] {
        let start = r.gpu().transfers();
        let mut samples = vec![];
        let mut fast = vec![];
        for (i, &distance) in travel.iter().enumerate() {
            let begin = Instant::now();
            if mode == "upload" {
                r.compose(time(i), &source, w as u32, h as u32, pitch)?;
            } else {
                r.compose_resident(time(i))?;
            }
            fence.wait().map_err(|e| e.to_string())?;
            let ms = begin.elapsed().as_secs_f64() * 1e3;
            samples.push(ms);
            if distance > 6. {
                fast.push(ms);
            }
            peak = peak.max(mem(&r).0);
        }
        let end = r.gpu().transfers();
        assert_eq!(end.readbacks, start.readbacks);
        assert_eq!(
            end.frame_uploads - start.frame_uploads,
            if mode == "upload" { 72 } else { 0 }
        );
        println!("{mode} {samples:.2?}");
        stats(mode, samples);
        stats("dense", fast);
        println!("peak {peak:.1} MiB now {:.1} MiB", mem(&r).0);
    }
    let mut out = vec![0; source.len()];
    for i in [4, 8, 24] {
        let expected = fs::read(dir.join(format!("sweep-4k-{i}.bgra"))).unwrap();
        r.compose_resident(time(i))?;
        r.read_bgra(&mut out, pitch)?;
        let (mut maximum, mut total, mut large) = (0, 0u64, 0);
        for (j, (x, y)) in out.iter().zip(expected).enumerate() {
            if j % 4 == 3 {
                assert_eq!(*x, 255);
                continue;
            }
            let diff = x.abs_diff(y);
            maximum = maximum.max(diff);
            total += diff as u64;
            large += usize::from(diff > 8);
        }
        assert!(maximum <= 10 && large <= 2 && total as f64 / (w * h * 3) as f64 <= 0.3);
        println!(
            "sample {i} travel {:.2} px MAE {:.7} max {maximum} >8 {large}",
            travel[i],
            total as f64 / (w * h * 3) as f64
        );
    }
    Ok(())
}
