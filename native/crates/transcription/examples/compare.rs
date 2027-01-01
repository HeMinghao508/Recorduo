//! Run only against the synthetic frozen C# reference/Program.cs corpus.
use mio_core::{history::History, model::Model};
use mio_transcription::{
    Cancel, Result,
    activity::{Activity, Pauses},
    narration::{Clock, read},
    recognition::{audible_spans, quiet_boundary},
    review::Review,
};
use serde_json::Value;
use std::{env, fs, path::PathBuf, sync::Arc};

fn near(x: f64, y: f64) {
    assert!((x - y).abs() < 1e-10, "{x} != {y}");
}
fn main() -> Result<()> {
    let folder = PathBuf::from(env::args_os().nth(1).unwrap());
    let dir = PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    let load = |file: &str| fs::read(folder.join(file)).unwrap();
    let json =
        |file: &str| serde_json::from_slice::<Value>(&load(&format!("{file}.json"))).unwrap();
    let cancel = Cancel::default();
    let mut sample_count = 0;
    for name in json("cases").as_array().unwrap() {
        let id = name.as_str().unwrap();
        let p = Model::parse(json(id))?;
        let mut pcm = Vec::new();
        read(&p, &dir, Clock::Edited, &cancel, |block| {
            assert!(!block.is_empty() && block.len() <= 8192);
            for x in block {
                pcm.extend_from_slice(&x.to_le_bytes());
            }
            Ok(())
        })?;
        assert!(pcm == load(&format!("{id}.pcm")), "mismatched PCM {id}");
        if id == "retime" {
            let mut raw = vec![];
            read(&p, &dir, Clock::Source, &cancel, |b| {
                for x in b {
                    raw.extend_from_slice(&x.to_le_bytes());
                }
                Ok(())
            })?;
            assert!(raw == load("plain.pcm"));
        }
        if id == "fraction" {
            assert_eq!(pcm.len(), 4801 * 4);
        }
        sample_count += pcm.len() / 4;
    }
    println!("6 exact narration streams ({sample_count} samples), original-clock retiming bypass");
    for case in json("vad").as_array().unwrap() {
        let mut activity = Activity::default();
        let mut pauses = Pauses::new(
            case["minimum"].as_f64().unwrap(),
            case["keep"].as_f64().unwrap(),
        )?;
        let mut regions = vec![];
        for (prob, count) in case["probs"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["counts"].as_array().unwrap())
        {
            let (p, n) = (
                prob.as_f64().unwrap() as f32,
                count.as_u64().unwrap() as usize,
            );
            if let Some(span) = activity.add(p, n)? {
                regions.push(span);
            }
            pauses.add(p, n)?;
        }
        regions.extend(activity.end());
        let result = pauses.finish();
        assert_eq!(case["voiced"], activity.has_speech());
        assert_eq!(case["voiced"], result.has_speech);
        assert_eq!(case["regions"], serde_json::to_value(regions).unwrap());
        assert_eq!(
            serde_json::from_value::<Vec<(f64, f64)>>(case["cuts"].clone()).unwrap(),
            result.cuts
        );
    }
    println!("120 x 1200 VAD transitions, exact activity / pause boundaries");
    for (i, window) in json("windows").as_array().unwrap().iter().enumerate() {
        let n = window["n"].as_u64().unwrap() as usize;
        let mut x = vec![if i % 2 == 0 { 0.001 } else { -0.001 }; n];
        for peak in window["peaks"].as_array().unwrap() {
            x[peak.as_u64().unwrap() as usize] = 0.002;
        }
        assert_eq!(window["quiet"], quiet_boundary(&x));
        assert_eq!(
            window["spans"],
            serde_json::to_value(audible_spans(&x)).unwrap()
        );
    }
    println!("36 recognizer windows from 0 to 3,840,000 samples");
    let p = Model::parse(json("review"))?;
    let pointer = Arc::new(mio_pointer::load(
        &folder.join("review.miopointer"),
        p.source_duration,
    )?);
    let choices = (0..36)
        .map(|i| (i as f64 * 0.25, i as f64 * 0.25 + 0.155))
        .collect();
    let mut review = Review::new(&p, pointer.clone(), choices, &cancel)?;
    for (i, state) in json("review-states").as_array().unwrap().iter().enumerate() {
        if i % 4 == 2 {
            review.select(i, !review.trims()[i])?;
        }
        let index = state["idx"].as_u64().map(|v| v as usize);
        let a = review.listen(&p, &pointer, index, state["after"].as_bool().unwrap())?;
        assert_eq!(
            state["actions"],
            serde_json::to_value(review.actions()).unwrap()
        );
        assert_eq!(state["trim"], serde_json::to_value(review.trims()).unwrap());
        assert_eq!(state["Count"], review.count());
        assert_eq!(state["Protected"], review.protected());
        near(state["Removed"].as_f64().unwrap(), review.removed());
        near(state["Start"].as_f64().unwrap(), a.start);
        near(state["End"].as_f64().unwrap(), a.end);
        near(
            state["Duration"].as_f64().unwrap(),
            a.model.timeline.duration(),
        );
        for (j, t) in state["clock"].as_array().unwrap().iter().enumerate() {
            near(t.as_f64().unwrap(), a.original_time(j as f64 / 10.));
        }
    }
    println!("36 plans, 3,240 original playhead positions");
    let mut history = History::new(p.clone());
    let head = review.apply(&mut history, &pointer, 1.)?;
    let trimmed = history.current().clone();
    near(
        trimmed.timeline.duration(),
        p.timeline.duration() - review.removed(),
    );
    assert!(head <= 1.);
    assert_eq!(trimmed.metadata["Source"], p.metadata["Source"]);
    assert_eq!(
        trimmed.metadata["Microphone"]["Path"],
        p.metadata["Microphone"]["Path"]
    );
    history.undo();
    assert_eq!(*history.current(), Arc::new(p));
    assert!(!history.can_undo());
    history.redo();
    assert_eq!(*history.current(), trimmed);
    let project = folder.join("edited.recorduo");
    fs::write(
        &project,
        serde_json::to_vec(&trimmed.to_document()).unwrap(),
    )
    .unwrap();
    let reloaded = Model::decode(&fs::read(&project).unwrap())?;
    assert_eq!(trimmed.as_ref(), &reloaded);
    let path = folder.join("edited.mp4");
    let config = mio_export::ExportOptions {
        path: path.clone(),
        project_path: Some(project),
        width: 320,
        height: 180,
        fps: 30,
        quality: 1,
        hardware: false,
    };
    let report = mio_export::export(
        &reloaded,
        &pointer,
        &dir,
        &config,
        &cancel,
        |_| Ok(()),
        || {
            Ok(|_i: u64, _t: f64, dst: &mut [u8]| {
                dst.fill(255);
                Ok(())
            })
        },
    )?;
    let media = mio_media::Codecs::open(&dir)?.probe(&path)?;
    let diff = (media.duration - reloaded.timeline.duration()).abs();
    assert!(report.has_audio && media.has_audio && diff < 0.05);
    println!(
        "review -> undo/redo -> reload -> AAC MP4, duration delta {:.3} ms",
        diff * 1000.
    );
    Ok(())
}
