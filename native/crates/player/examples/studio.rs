//! Reuse the exact temporary signals saved by the frozen MediaSmoke suite.
use mio_core::model::Model;
use mio_export::{Cancel, ExportOptions};
use mio_media::Codecs;
use mio_player::{Engine, Output, Stop};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

fn stats(mut values: Vec<f64>) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    let first = values.remove(0);
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        return json!({"first":first});
    }
    let n = values.len();
    let q = |p: usize| values[(p * n).div_ceil(100) - 1];
    json!({"first":first,"mean":values.iter().sum::<f64>()/n as f64,"p50":q(50),"p95":q(95),"p99":q(99),"late60":values.iter().filter(|v|**v>1000./60.).count()})
}
fn main() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("MIO_EXPORTS").ok_or("Set MIO_EXPORTS")?);
    let mode = dir.file_name().unwrap().to_str().unwrap();
    let source: Value =
        serde_json::from_slice(&fs::read(dir.join("scene.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let project = Arc::new(Model::parse(source["model"].clone())?);
    let pointer =
        Arc::new(serde_json::from_value(source["pointer"].clone()).map_err(|e| e.to_string())?);
    let ff = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let home = ff.parent().unwrap();
    let codecs = Codecs::open(&ff)?;
    let fps = if mode == "stress" { 30 } else { 60 };
    let count = mio_export::frame_count(project.timeline.duration(), fps);
    let (width, height) = (project.width, project.height);
    let cfg = ExportOptions {
        path: dir.join("native.mp4"),
        project_path: None,
        width,
        height,
        fps,
        quality: 1,
        hardware: mode.ends_with("hw"),
    };
    assert_eq!(count, if mode == "stress" { 9000 } else { 180 });
    let result = Arc::new(Mutex::new(Value::Null));
    let t0 = Instant::now();
    let report = mio_export::export(
        &project,
        &pointer,
        &ff,
        &cfg,
        &Cancel::default(),
        |_| Ok(()),
        || {
            let output = Output::Movie {
                width,
                height,
                fps,
                read_ahead: mio_export::prefetch(width, height).then_some(count),
            };
            let mut pipeline = Engine::new(
                home,
                project.clone(),
                &pointer,
                codecs.clone(),
                output,
                Stop::default(),
            )?;
            let mut times = Vec::new();
            let mut decode = Vec::new();
            let mut submit = Vec::new();
            let mut peak = 0;
            let result = result.clone();
            Ok(move |i, t, out: &mut [u8]| {
                let start = Instant::now();
                pipeline.export_pipelined(i, t, count, out)?;
                times.push(start.elapsed().as_secs_f64() * 1000.);
                let s = pipeline.stages();
                decode.push((s.screen + s.camera).as_secs_f64() * 1000.);
                submit.push(s.commands.as_secs_f64() * 1000.);
                let gpu = pipeline.native_scene().ok_or("GPU composition lost")?.gpu();
                if i % 5 == 0 {
                    peak = peak.max(gpu.local_memory().map_err(|e| e.to_string())?.0);
                }
                if i + 1 == count {
                    let transfers = gpu.transfers();
                    *result.lock().unwrap() = json!({"surfaces":pipeline.decoded_surfaces(),"path":pipeline.decode_path(),"reason":pipeline.transfer_reason(),"adapter":gpu.adapter_name(),"localMiB":peak as f64/1048576.,
                   "uploadBytes":transfers.frame_upload_bytes,"uploads":transfers.frame_uploads,
                   "readbackBytes":transfers.readback_bytes,"readbacks":transfers.readbacks,"dispatches":transfers.dispatches,
                   "callbackMs":stats(std::mem::take(&mut times)),"decodeMs":stats(std::mem::take(&mut decode)),"submitMs":stats(std::mem::take(&mut submit))});
                }
                Ok(())
            })
        },
    )?;
    let elapsed = t0.elapsed().as_secs_f64();
    assert_eq!(report.frames, count);
    assert!(report.has_audio);
    println!(
        "{}",
        json!({"elapsed":elapsed,"width":width,"height":height,"report":report,"device":*result.lock().unwrap()})
    );
    Ok(())
}
