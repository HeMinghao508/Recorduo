//! Synchronized 4K scene microbenchmark. Times include CPU command submission.
//! No decoder, compositor presentation, file encode, or user content.
use mio_core::{camera::PointerTrack, model::Model};
use mio_scene::NativeRenderer;
use serde_json::Value;
use std::{fs, path::PathBuf, sync::Arc, time::Instant};
#[path = "support/fence.rs"]
mod fence;
use fence::Fence;

fn main() -> Result<(), String> {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../assets/wallpapers")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let cases: Vec<Value> =
        serde_json::from_slice(&fs::read(dir.join("frames.json")).unwrap()).unwrap();
    let pointer = PointerTrack::default();
    let pitch = 3840 * 4;
    let mut source = vec![0u8; pitch * 2160];
    for (i, p) in source.chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(&[(i / 17) as u8, (i / 3840) as u8, i as u8, 255]);
    }
    let mut dest = vec![0u8; source.len()];
    let mut reference = vec![0u8; source.len()];
    for name in ["uhd", "uhd-motion"] {
        let case = cases.iter().find(|v| v["name"] == name).unwrap();
        let time = case["time"].as_f64().unwrap();
        let model = Arc::new(Model::parse(case["model"].clone())?);
        let start = Instant::now();
        let mut r = NativeRenderer::new(model, &pointer, 3840, 2160)?;
        r.set_wallpaper_dir(&root);
        let init = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        r.render_bgra(time, &source, 3840, 2160, pitch, &mut reference, pitch)?;
        let first = start.elapsed().as_secs_f64() * 1e3;
        println!(
            "{} {name} {} passes init {init:.3} ms, first frame {first:.3} ms",
            r.adapter_name(),
            r.gpu().transfers().dispatches
        );
        let fence = Fence::new(&r).map_err(|e| e.to_string())?;
        for mode in ["resident", "upload", "roundtrip"] {
            let mut samples = vec![];
            let before = r.gpu().transfers();
            for i in 0..100 {
                let start = Instant::now();
                if mode == "resident" {
                    r.compose_resident(time)?;
                } else {
                    r.compose(time, &source, 3840, 2160, pitch)?;
                }
                if mode == "roundtrip" {
                    r.read_bgra(&mut dest, pitch)?;
                } else {
                    fence.wait().map_err(|e| e.to_string())?;
                }
                let ms = start.elapsed().as_secs_f64() * 1e3;
                if i >= 10 {
                    samples.push(ms);
                }
            }
            let after = r.gpu().transfers();
            assert_eq!(
                after.frame_uploads - before.frame_uploads,
                if mode == "resident" { 0 } else { 100 }
            );
            assert_eq!(
                after.readbacks - before.readbacks,
                if mode == "roundtrip" { 100 } else { 0 }
            );
            r.read_bgra(&mut dest, pitch)?;
            assert!(dest == reference);
            samples.sort_by(f64::total_cmp);
            println!(
                "  {mode}: mean {:.3}, p50 {:.3}, p95 {:.3}, p99 {:.3} ms, {}/90 within 16.667 ms",
                samples.iter().sum::<f64>() / 90.,
                samples[44],
                samples[85],
                samples[89],
                samples.iter().filter(|&&ms| ms <= 1000. / 60.).count()
            );
        }
        println!("{:?}, {:?}", r.gpu().transfers(), r.stats());
    }
    Ok(())
}
