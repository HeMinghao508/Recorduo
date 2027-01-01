use mio_core::{history::History, model::Model};
use mio_transcription::{
    Cancel, Result,
    activity::Detector,
    narration::{self, Clock},
    recognition::*,
};
use serde_json::json;
use std::{fs, path::PathBuf, sync::Arc};
use uuid::Uuid;

fn wave(samples: &[i16]) -> Vec<u8> {
    let len = (samples.len() * 2) as u32;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + len).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(16000u32.to_le_bytes());
    out.extend(32000u32.to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(len.to_le_bytes());
    for x in samples {
        out.extend(x.to_le_bytes());
    }
    out
}
struct Fixture(PathBuf);
impl Fixture {
    fn new(samples: &[i16]) -> Self {
        let path = std::env::temp_dir().join(format!("speech-test-{}.wav", Uuid::new_v4()));
        fs::write(&path, wave(samples)).unwrap();
        Self(path)
    }
    fn project(&self, duration: f64) -> Model {
        Model::parse(json!({
            "Source":self.0,"Width":320,"Height":180,"Fps":30,"SourceDuration":duration,"HasAudio":true,
            "Clips":[{"In":0,"Out":duration}],"Captions":[{"Start":0,"End":0.1,"Text":"old"}]
        })).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
#[derive(Default)]
struct Fake(Vec<usize>);
impl Recognizer for Fake {
    fn process(
        &mut self,
        samples: &[f32],
        o: &Options,
        _: &Cancel,
        emit: &mut dyn FnMut(Event) -> Result<()>,
    ) -> Result<()> {
        assert_eq!(o.language, "zh");
        self.0.push(samples.len());
        for p in [0, 25, 10, 100] {
            emit(Event::Percent(p))?;
        }
        emit(Event::Segment {
            text: "示例片段".into(),
            start: 0.15,
            end: 250.,
            tokens: vec![
                Token {
                    text: "示".into(),
                    start: 15,
                    end: 20,
                },
                Token {
                    text: "例".into(),
                    start: -1,
                    end: 25,
                },
                Token {
                    text: "片".into(),
                    start: 29,
                    end: 28,
                },
                Token {
                    text: "段".into(),
                    start: 43,
                    end: 50,
                },
            ],
        })?;
        emit(Event::Percent(30))
    }
}
#[test]
fn late_progress_words_and_invalid_wav() {
    let mut samples = vec![0; 80000];
    samples[16000] = 12000;
    samples[64000] = 12000;
    let wav = Fixture::new(&samples);
    let mut decoder = Fake::default();
    let mut log = vec![];
    let cues = transcribe(&wav.0, "zh", &mut decoder, &Cancel::default(), |p| {
        log.push(p)
    })
    .unwrap();
    assert_eq!(decoder.0, [11200, 11200]);
    assert_eq!(cues.len(), 2);
    assert_eq!((cues[0].start, cues[1].start), (0.7 + 0.15, 3.7 + 0.15));
    assert_eq!((cues[0].end, cues[1].end), (0.7 + 0.7, 3.7 + 0.7));
    assert_eq!(
        log,
        [0., 0.14, 0.175, 0.24, 0.28, 0.74, 0.775, 0.84, 0.88, 1.]
    );
    assert_eq!(cues[0].beats.len(), 2);
    assert!((cues[0].beats[1].fraction - (0.43 - 0.15) / (0.7 - 0.15)).abs() < 1e-9);
    let cancel = Cancel::default();
    log.clear();
    assert!(
        transcribe(&wav.0, "zh", &mut decoder, &cancel, |p| {
            log.push(p);
            if p > 0.15 {
                cancel.cancel();
            }
        })
        .is_err()
    );
    assert_eq!(log, [0., 0.14, 0.175]);
    for data in [vec![], vec![0; 16000]] {
        fs::write(&wav.0, wave(&data)).unwrap();
        log.clear();
        assert!(
            transcribe(&wav.0, "auto", &mut decoder, &Cancel::default(), |p| log
                .push(p))
            .unwrap()
            .is_empty()
        );
        assert_eq!(log, [0., 1.]);
    }
    for index in [0, 22, 24, 34, 40] {
        let mut invalid = wave(&samples);
        invalid[index] = 255;
        fs::write(&wav.0, &invalid).unwrap();
        assert!(transcribe(&wav.0, "auto", &mut decoder, &Cancel::default(), |_| {}).is_err());
    }
}
#[test]
fn crossing_240_seconds_is_sample_exact() {
    let wav = Fixture::new(&vec![3000; MAX_CHUNK + 16000]);
    let mut fake = Fake::default();
    let cues = transcribe(&wav.0, "zh", &mut fake, &Cancel::default(), |_| {}).unwrap();
    assert_eq!(fake.0, [MAX_CHUNK - 800, 16800]);
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[0].end, 239.95);
    assert_eq!(cues[1].start, 239.95 + 0.15);
    assert_eq!(cues[1].end, 241.);
}
fn dir() -> PathBuf {
    std::env::var_os("MIO_FFMPEG_DIR")
        .expect("Load tools/Env.ps1 first")
        .into()
}
struct Energy;
impl Detector for Energy {
    fn evaluate(&mut self, input: &[f32; 576], _: &[f32; 256], _: &mut [f32; 256]) -> Result<f32> {
        Ok(if input[64..].iter().any(|x| x.abs() > 0.05) {
            1.
        } else {
            0.
        })
    }
}
#[test]
fn ffmpeg_narration_rejects_missing_cancelled_and_truncated_sources() {
    let mut data = vec![0; 64000];
    data[16000..32000].fill(5000);
    data[48000..].fill(-8000);
    let w = Fixture::new(&data);
    let mut p = w.project(4.);
    let token = Cancel::default();
    let mut blocks = 0;
    assert!(
        narration::read(&p, &dir(), Clock::Edited, &token, |_| {
            blocks += 1;
            token.cancel();
            Ok(())
        })
        .is_err()
    );
    assert_eq!(blocks, 1);
    let cancel = Cancel::default();
    let regions = narration::analyze_regions(&p, &dir(), Energy, &cancel, |_| {}).unwrap();
    assert_eq!(regions, [(0.992, 2.016), (2.976, 4.)]);
    let edited = narration::analyze_cuts(&p, &dir(), Energy, 0.6, 0.22, &cancel, |_| {}).unwrap();
    assert!(edited.has_speech);
    assert_eq!(edited.cuts, [(0., 0.772), (2.126, 2.866)]);
    let bad = |m: &Model| {
        assert!(narration::read(m, &dir(), Clock::Edited, &cancel, |_| Ok(())).is_err())
    };
    bad(&w.project(7.));
    let meta = Arc::make_mut(&mut p.metadata);
    meta["HasAudio"] = false.into();
    bad(&p);
    Arc::make_mut(&mut p.metadata)["Microphone"] = json!({"Path":w.0.with_extension("missing")});
    bad(&p);
    fs::write(&w.0, "not a media file").unwrap();
    bad(&w.project(1.));
}
#[test]
fn mix_commit_preserves_snapshots_and_history() {
    let wav = Fixture::new(&vec![3000; 32000]);
    let p = wav.project(2.);
    let mut h = History::new(p.clone());
    let original = h.current().clone();
    let cancel = Cancel::default();
    let mut progress = vec![];
    let cues = mixed(
        &p,
        &Default::default(),
        &dir(),
        "zh",
        &mut Fake::default(),
        &cancel,
        |p| progress.push(p),
    )
    .unwrap();
    assert_eq!(cues.len(), 1);
    assert!(progress.windows(2).all(|w| w[0] <= w[1]) && progress.contains(&0.15));
    assert_eq!(progress.last(), Some(&1.));
    assert_eq!(commit(&mut h, &original, &[], &cancel).unwrap(), None);
    assert!(!h.can_undo());
    assert_eq!(
        commit(&mut h, &original, &cues, &cancel).unwrap(),
        Some(0.15)
    );
    assert!(commit(&mut h, &original, &cues, &cancel).is_err());
    assert_eq!(h.current().visual[1].len(), 1);
    assert_eq!(h.current().visual[1][0].detail["Text"], "示例片段");
    h.undo();
    assert!(!h.can_undo() && Arc::ptr_eq(h.current(), &original));
    cancel.cancel();
    assert!(commit(&mut h, &original, &cues, &cancel).is_err());
    let mut muted = p;
    Arc::make_mut(&mut muted.metadata)["SourceMuted"] = true.into();
    assert!(
        mixed(
            &muted,
            &Default::default(),
            &dir(),
            "zh",
            &mut Fake::default(),
            &Cancel::default(),
            |_| {}
        )
        .is_err()
    );
}

#[test]
fn regions_survive_reopen_and_edited_timeline_without_models() {
    let wav = Fixture::new(&vec![4000; 64000]);
    let mut h = History::new(wav.project(4.));
    let before = h.current().clone();
    let token = Cancel::default();
    assert!(!narration::commit_regions(&mut h, &before, &[], &token).unwrap());
    assert!(narration::commit_regions(&mut h, &before, &[(1., 1.2), (1.1, 1.4)], &token).is_err());
    assert!(narration::commit_regions(&mut h, &before, &[(0.4, 0.8), (2., 3.2)], &token).unwrap());
    assert!(narration::commit_regions(&mut h, &before, &[(0.1, 0.2)], &token).is_err());
    let loaded = Model::decode(&serde_json::to_vec(&h.current().to_document()).unwrap()).unwrap();
    let edited = loaded
        .split(1.75)
        .unwrap()
        .speed(0, 2.)
        .unwrap()
        .duplicate(1)
        .unwrap()
        .reorder(&[0], 3)
        .unwrap();
    assert_eq!(loaded.metadata["Ducking"], edited.metadata["Ducking"]);
    assert_eq!(
        edited.metadata["Ducking"],
        json!({
            "Enabled":true,"Microphone":false,"ReductionDb":12,
            "Regions":[{"Start":0.4,"End":0.8},{"Start":2.0,"End":3.2}]
        })
    );
    h.undo();
    assert!(Arc::ptr_eq(h.current(), &before));
    h.redo();
    assert_eq!(loaded.metadata, h.current().metadata);
}
