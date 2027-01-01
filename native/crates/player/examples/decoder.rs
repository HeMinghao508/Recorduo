//! Mirror the original 90-frame DecodeBenchmark, replaying outside timing.
use mio_core::model::Model;
use mio_media::Codecs;
use mio_player::{Decoder, Grid, Stop};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, sync::Arc, time::Instant};

fn main() -> Result<(), String> {
    let path = PathBuf::from(std::env::var_os("MIO_EXPORTS").unwrap()).join("source.mp4");
    let codecs = Codecs::open(&PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap()))?;
    let info = codecs.probe(&path)?;
    assert_eq!((info.width, info.height, info.fps), (3840, 2160, 60.));
    let m = Arc::new(Model::parse(
        json!({"Source":path,"Version":1,"Width":3840,"Height":2160,"Fps":60.,"SourceDuration":2.,"HasAudio":true,"Clips":[{"In":0.,"Out":2.,"Speed":1.}]}),
    )?);
    let grid = Grid::source(&m, 3840)?;
    let mut decoder = Decoder::new(m, codecs, grid, 0, Stop::default())?;
    let mut times = [0.; 90];
    for (i, ms) in times.iter_mut().enumerate() {
        let start = Instant::now();
        let frame = decoder.frame(i as f64 / 60., true)?;
        *ms = start.elapsed().as_secs_f64() * 1e3;
        assert_eq!(frame.len(), 3840 * 2160 * 4);
    }
    let first = times[0];
    let tail = &mut times[1..];
    tail.sort_by(f64::total_cmp);
    let mut hash = Sha256::new();
    for i in 0..90 {
        hash.update(&*decoder.frame(i as f64 / 60., true)?);
    }
    let data = format!("{:X}", hash.finalize());
    let reference =
        fs::read_to_string(path.parent().unwrap().join("run.log")).map_err(|e| e.to_string())?;
    assert!(reference.contains(&data), "BGRA checksum changed {data}");
    println!(
        "{}",
        json!({"first":first,"p50":tail[44],"p95":tail[84],"p99":tail[88],"mean":tail.iter().sum::<f64>()/89.,"hash":data,"late60":tail.iter().filter(|x|**x>1000./60.).count()})
    );
    Ok(())
}
