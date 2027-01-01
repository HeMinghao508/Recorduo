//! Cross-check the decoder against raw BGRA from the frozen C# readers.
use mio_core::model::Model;
use mio_media::Codecs;
use mio_player::{
    Decoder, Grid, Stop,
    webcam::{WebcamSource, inspect},
};
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};

fn main() -> Result<(), String> {
    let root = PathBuf::from(env::args_os().nth(1).unwrap());
    let dir = PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    let c = Codecs::open(&dir)?;
    let cases: Value = serde_json::from_slice(&fs::read(root.join("cases.json")).unwrap()).unwrap();
    let mut total = 0;
    let mut same = 0;
    let mut stills = 0;
    let mut max_image = 0f64;
    for item in cases.as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        let model = Arc::new(Model::parse(item["project"].clone())?);
        let width = item["width"].as_u64().unwrap() as u32;
        let output = item["output"].as_u64().unwrap() as u32;
        let playing = item["playing"] == true;
        let image = item["image"] == true;
        let times = item["times"].as_array().unwrap();
        let stop = Stop::default();
        let expected = fs::read(root.join(format!("{id}.bgra"))).unwrap();
        let mut data = vec![];
        if item["webcam"] == true {
            let replacement = &model.metadata["Webcam"]["Replacement"];
            if let Some(path) = replacement["Path"].as_str() {
                let checked = inspect(model.clone(), &c, Path::new(path), image, &stop)?;
                assert_eq!(checked["Fps"].as_f64(), replacement["Fps"].as_f64());
                assert_eq!(
                    checked["Duration"].as_f64(),
                    replacement["Duration"].as_f64()
                );
            }
            let mut camera =
                WebcamSource::new(model.clone(), c.clone(), width, output, stop.clone())?;
            let mut previous = None;
            for time in times {
                let frame = camera.frame(time.as_f64().unwrap(), playing)?.unwrap();
                let edge = camera.edge() as usize;
                assert_eq!(frame.len(), edge * edge * 4);
                data.extend_from_slice(&frame);
                if image {
                    if let Some(last) = &previous {
                        assert!(Arc::ptr_eq(&frame, last));
                    }
                    camera.update(Arc::new(model.split(0.4).unwrap()))?;
                    previous = Some(frame);
                }
            }
            if id == "loop" {
                let changed = Arc::new(model.split(0.4).unwrap());
                camera.update(changed)?;
                let request = Stop::default();
                request.cancel();
                assert!(camera.frame_cancellable(0.1, true, &request).is_err());
                let frame = camera.frame(0.1, false)?.unwrap();
                assert_eq!(&frame[..], &data[..frame.len()]);
                let mut doc = model.to_document();
                doc["Webcam"]["Visible"] = false.into();
                camera.update(Arc::new(Model::parse(doc)?))?;
                assert!(camera.frame(0.1, false)?.is_none());
                assert_eq!(camera.edge(), 0);
                let header = root.join("no-frame.mp4");
                assert!(c.probe(&header).is_ok());
                assert!(inspect(model.clone(), &c, &header, false, &stop).is_err());
                assert!(
                    inspect(
                        model.clone(),
                        &c,
                        &root.join("audio-only.wav"),
                        false,
                        &stop
                    )
                    .is_err()
                );
                let bad = root.join("bad.jpg");
                fs::write(&bad, b"invalid").unwrap();
                assert!(inspect(model.clone(), &c, &bad, true, &stop).is_err());
                assert!(inspect(model.clone(), &c, &bad, false, &stop).is_err());
                assert!(
                    inspect(
                        model.clone(),
                        &c,
                        Path::new("https://invalid/remote.jpg"),
                        true,
                        &stop
                    )
                    .is_err()
                );
            }
        } else {
            let grid = Grid::source(&model, width)?;
            let mut decoder = Decoder::new(model.clone(), c.clone(), grid, output, stop)?;
            for time in times {
                let pixels = decoder.frame(time.as_f64().unwrap(), playing)?;
                data.extend_from_slice(&pixels);
            }
        }
        if id == "paused" {
            let mut doc = model.to_document();
            doc["SourceDuration"] = 5.into();
            doc["Clips"] = serde_json::json!([{"In":0,"Out":5}]);
            let longer = Arc::new(Model::parse(doc)?);
            let grid = Grid::source(&longer, 160)?;
            let mut decoder = Decoder::new(longer.clone(), c.clone(), grid, 0, Stop::default())?;
            let last = decoder.frame(3.99, false)?;
            let after = decoder.frame(4.1, false)?;
            assert!(Arc::ptr_eq(&last, &after));
            let mut empty = Decoder::new(longer, c.clone(), grid, 0, Stop::default())?;
            assert!(empty.frame(4.5, false).is_err());
        }
        assert_eq!(expected.len(), data.len());
        let difference: u64 = expected
            .iter()
            .zip(&data)
            .map(|(x, y)| x.abs_diff(*y) as u64)
            .sum();
        let avg = difference as f64 / data.len() as f64;
        assert_eq!(difference, 0, "{id}");
        if !image {
            same += times.len();
        } else {
            stills += times.len();
            max_image = max_image.max(avg);
        }

        if id.contains("alpha") {
            for pixel in data.chunks_exact(4) {
                assert!(pixel[0] <= pixel[3] && pixel[1] <= pixel[3] && pixel[2] <= pixel[3]);
            }
        }
        println!("{id}: {} frames, MAE={avg:.5}", times.len());
        total += times.len();
    }
    println!(
        "total={total} identical video={same} still={stills} maximum image MAE={max_image:.6}"
    );
    Ok(())
}
