//! Sequential diagnostic using the same decoder and compositor as the editor.
#[path = "../../scene/examples/support/fence.rs"]
mod fence;
use mio_core::model::Model;
use mio_media::Codecs;
use mio_player::{Engine, Output, Stop};
#[path="support/complex.rs"]
mod complex;
use std::{fs, path::PathBuf, sync::Arc, time::Instant};
fn main() -> Result<(), String> {
    let count = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(120)
        .clamp(10, 146);
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let ff = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let home = ff.parent().unwrap();
    let codecs = Codecs::open(&ff)?;
    let case=complex::project(&dir);
    let pointer=Arc::new(serde_json::from_value(case["pointer"].clone()).unwrap());
    let v=case["model"].clone();
    let project = Arc::new(Model::parse(v)?);
    for (name, output) in [
        ("preview", Output::Preview(3840)),
        (
            "export",
            Output::Movie {
                width: 3840,
                height: 2160,
                fps: 60,
                read_ahead: Some(count as u64),
            },
        ),
    ] {
        let baseline = std::env::var("MIO_COMPARE_DIR").ok();
        if std::env::var_os("MIO_ENCODE_ONLY").is_some() || baseline.is_some() && name == "preview"
        {
            continue;
        }
        let start = Instant::now();
        let mut e = Engine::new(
            home,
            project.clone(),
            &pointer,
            codecs.clone(),
            output,
            Stop::default(),
        )?;
        println!(
            "{name} setup {:.2} ms, {}",
            start.elapsed().as_secs_f64() * 1e3,
            e.backend()
        );
        let mut out = if name == "export" {
            vec![0; 3840 * 2160 * 4]
        } else {
            vec![]
        };
        let mut fence = None;
        let mut samples = vec![];
        let mut stage = [0f64; 5];
        let mut layers = [0f64; 10];
        let mut peak = 0u64;
        for ix in 0..count {
            let now = Instant::now();
            let t = ix as f64 / 60.;
            if name == "preview" {
                e.prepare(t, true, true)?;
            } else {
                e.export(ix as u64, t, &mut out)?;
            }
            let gpu = e.native_scene().ok_or("GPU fallback")?;
            if let Some(root) = &baseline
                && [1, 4, 11, 25, 40, 62, 73, 94, 114].contains(&ix)
            {
                let path = PathBuf::from(root).join(format!("mixed-{ix}.bgra"));
                if path.exists() {
                    let old = fs::read(path).unwrap();
                    assert_eq!(old.len(), out.len());
                    let mut peak = 0;
                    let mut total = 0u64;
                    let mut high = 0;
                    for (&a, &b) in old.iter().zip(&out) {
                        let d = a.abs_diff(b);
                        peak = peak.max(d);
                        total += d as u64;
                        high += usize::from(d > 2);
                    }
                    println!("delta {ix} max {peak} total {total} >2 {high}");
                } else {
                    fs::write(path, &out).unwrap();
                }
            }
            if name == "preview" {
                if fence.is_none() {
                    fence = Some(fence::Fence::new(gpu).map_err(|e| e.to_string())?);
                }
                fence.as_ref().unwrap().wait().map_err(|e| e.to_string())?;
            }
            let ms = now.elapsed().as_secs_f64() * 1e3;
            let (mem, budget) = gpu.gpu().local_memory().map_err(|e| e.to_string())?;
            peak = peak.max(mem);
            if ix == 0 {
                println!(
                    "{}: first {:.3} ms, budget {:.2} MiB",
                    gpu.adapter_name(),
                    ms,
                    budget as f64 / 1048576.
                );
            } else {
                for (v, t) in layers.iter_mut().zip(gpu.submission) {
                    *v += t.as_secs_f64() * 1e3;
                }
                let diag = e.stages();
                let mut left = ms;
                for (slot, time) in
                    stage
                        .iter_mut()
                        .zip([diag.screen, diag.camera, diag.commands, diag.readback])
                {
                    let value = time.as_secs_f64() * 1e3;
                    *slot += value;
                    left -= value;
                }
                stage[4] += left;
                samples.push(ms)
            }
            if ix % 30 == 29 {
                println!(
                    "frame {} {:.3} ms, local {:.2} MiB",
                    ix + 1,
                    ms,
                    mem as f64 / 1048576.
                );
            }
        }
        samples.sort_by(f64::total_cmp);
        let n = samples.len();
        println!(
            "mean/step [screen,camera,commands,readback,fence] ms {:?}",
            stage.map(|t| t / n as f64)
        );
        println!(
            "model,edge,scene,ink,exposure,glass,inset+spot,captions,keys,cursor: {:?}",
            layers.map(|t| (t * 100. / n as f64).round() / 100.)
        );
        let avg = samples.iter().sum::<f64>() / n as f64;
        let gpu = e.native_scene().unwrap();
        println!(
            "{name} mean {avg:.3} p50 {:.3} p95 {:.3} p99 {:.3} effective {:.2} fps, over budget {}/{}; local peak {:.1} MiB, {:?}, {:?}",
            samples[n / 2],
            samples[n * 95 / 100],
            samples[n * 99 / 100],
            1000. / avg,
            samples.iter().filter(|&&t| t > 1000. / 60.).count(),
            n,
            peak as f64 / 1048576.,
            gpu.gpu().transfers(),
            gpu.stats()
        );
        assert_eq!(
            gpu.gpu().transfers().readbacks,
            if name == "export" { count as u64 } else { 0 }
        );
    }
    if std::env::var_os("MIO_ENCODE_UHD").is_some() {
        use mio_export::{Cancel, ExportOptions};
        let count = mio_export::frame_count(project.timeline.duration(), 60);
        for hardware in [true, false] {
            let path = dir.join("bench").join(if hardware {
                "native-uhd.mp4"
            } else {
                "software-uhd.mp4"
            });
            let cfg = ExportOptions {
                path: path.clone(),
                project_path: None,
                width: 3840,
                height: 2160,
                fps: 60,
                quality: 2,
                hardware,
            };
            let timer = Instant::now();
            let report = mio_export::export(
                &project,
                &pointer,
                &ff,
                &cfg,
                &Cancel::default(),
                |_| Ok(()),
                || {
                    let mut pipeline = Engine::new(
                        home,
                        project.clone(),
                        &pointer,
                        codecs.clone(),
                        Output::Movie {
                            width: 3840,
                            height: 2160,
                            fps: 60,
                            read_ahead: Some(count),
                        },
                        Stop::default(),
                    )?;
                    Ok(move |i, t, out: &mut [u8]| {
                        pipeline.export_pipelined(i, t, count, out)?;
                        let gpu = pipeline
                            .native_scene()
                            .ok_or("Full compositor lost during export")?;
                        if i + 1 == count {
                            let n = gpu.gpu().transfers();
                            println!("last frame: {n:?} on {}", gpu.adapter_name());
                            assert_eq!(n.readbacks, count);
                        }
                        Ok(())
                    })
                },
            )?;
            let elapsed = timer.elapsed().as_secs_f64();
            let info = codecs.probe(&path)?;
            println!(
                "Complete encode {report:?}, {info:?}, total {elapsed:.2} s, effective {:.2} fps",
                count as f64 / elapsed
            );
            assert_eq!((info.width, info.height), (3840, 2160));
            assert_eq!(info.fps, 60.);
            assert!(
                report.has_audio
                    && info.has_audio
                    && report.frames == count
                    && (info.duration - project.timeline.duration()).abs() <= 1. / 60.
            );
        }
    }
    Ok(())
}

