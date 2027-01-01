use super::*;
use std::{fs, path::PathBuf};
fn path(key: &str) -> PathBuf {
    std::env::var_os(key).unwrap().into()
}
fn host() -> Host {
    let home = path("MIO_ORACLE_DIR").join(format!("speech-host-{}", std::process::id()));
    let h = Host {
        home,
        smoke: true,
        ..Default::default()
    };
    fs::create_dir_all(h.profile()).unwrap();
    let codecs = mio_media::Codecs::open(&path("MIO_FFMPEG_DIR")).unwrap();
    h.codecs.set(Ok(codecs)).ok().unwrap();
    h.install(path("MIO_TOUR_DIR").join("示例工程.recorduo"))
        .unwrap();
    h
}
#[test]
fn native_progress_floors_fractional_per_mille_at_phase_edges() {
    let s = Speech::default();
    let task = s.start("review", 17).unwrap();
    for (value, expected) in [(0.0009,0), (0.0999,99), (0.1001,100), (0.1499,149), (0.1501,150), (0.9999,999)] {
        task.1.report(value);
        assert_eq!(task.1.progress.load(Ordering::Relaxed),expected);
    }
}

#[test]
fn isolated_settings_cancellation_and_cache() {
    let h = host();
    let rev = h.editor.lock().unwrap().as_ref().unwrap().revision;
    let s = h.speech_options().unwrap();
    assert_eq!(s["model"], "Tiny");
    assert_eq!(s["size"], "74 MiB");
    assert_eq!(s["minimum"], 0.6);
    assert_eq!(s["keep"], 0.22);
    assert!(!h.profile().join("Models").exists());
    h.set_speech("model", &json!("Small")).unwrap();
    h.set_speech("language", &json!("zh")).unwrap();
    h.set_speech("pauses", &json!({"minimum":0.3,"keep":0.6}))
        .unwrap();
    let s = h.speech_options().unwrap();
    assert_eq!(s["keep"], 0.25);
    assert_eq!(s["size"], "465 MiB");
    assert_eq!(s["language"], "zh");
    assert!(h.set_speech("language", &json!("invalid")).is_err());
    let lease = h.speech.start("verify", 8).unwrap();
    assert!(h.speech.start("cut", 9).is_err());
    let job = &lease.1;
    assert_eq!(h.run_speech(job, rev, 0.).unwrap()["valid"], false);
    assert!(!h.profile().join("Models").exists());
    let cache = models::SMALL.path(&h.profile());
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"short model").unwrap();
    assert_eq!(h.run_speech(job, rev, 0.).unwrap()["valid"], false);
    for n in [0.5, 0.1, f64::NAN, f64::INFINITY] {
        job.report(n);
    }
    assert_eq!(job.progress.load(Ordering::Relaxed), 500);
    job.report(1.);
    assert_eq!(job.progress.load(Ordering::Relaxed), 999);
    h.speech.cancel(Some(7));
    job.check().unwrap();
    h.speech.cancel(Some(8));
    assert!(h.run_speech(job, rev, 0.).is_err());
    drop(lease);
    h.speech.join();
    assert_eq!(h.editor.lock().unwrap().as_ref().unwrap().revision, rev);
    let lease = h.speech.start("download", 10).unwrap();
    assert!(h.run_speech(&lease.1, rev, 0.).is_err());
}
#[test]
fn preserve_review_only_for_matching_media_and_timeline() {
    let h = host();
    let mut g = h.editor.lock().unwrap();
    let e = g.as_mut().unwrap();
    let before = e.history.current().clone();
    let review = Review::new(
        &before,
        e.automatic.full.clone(),
        vec![(0.5, 0.7)],
        &Cancel::default(),
    )
    .unwrap();
    *h.speech.review.lock().unwrap() = Some(review);
    let mut same_source = before.as_ref().clone();
    Arc::make_mut(&mut same_source.metadata)["Scene"]["Padding"] = json!(0.1);
    e.commit(same_source);
    assert_eq!(
        h.speech.modify(e, "matches", None, 0.).unwrap()["valid"],
        true
    );
    assert!(h.speech.listen(e, Some(0), false).is_ok());
    e.commit(before.speed(0, 20.).unwrap());
    assert_eq!(
        h.speech.modify(e, "matches", None, 0.).unwrap()["valid"],
        false
    );
    assert!(h.speech.review.lock().unwrap().is_none());
    e.history.undo();
    assert_eq!(
        h.speech.modify(e, "matches", None, 0.).unwrap()["valid"],
        false
    );
}
#[test]
fn review_and_revert() {
    let h = host();
    let mut g = h.editor.lock().unwrap();
    let e = g.as_mut().unwrap();
    let before = e.history.current().clone();
    let p = e.automatic.full.clone();
    let mut r = Review::new(
        &before,
        p,
        vec![(0.5, 0.7), (1., 1.8), (2., 2.2)],
        &Cancel::default(),
    )
    .unwrap();
    r.select(0, false).unwrap();
    r.select(1, true).unwrap();
    r.select(2, false).unwrap();
    *h.speech.review.lock().unwrap() = Some(r);
    let a = h.speech.listen(e, Some(0), false).unwrap();
    assert_eq!((a.start, a.end), (0., 1.95));
    let b = h.speech.listen(e, Some(0), true).unwrap();
    assert!((b.original_time(0.5) - 0.7).abs() < 1e-8);
    let c = h.speech.listen(e, None, true).unwrap();
    assert!((before.timeline.duration() - c.end - 0.8).abs() < 1e-8);
    assert!(Arc::ptr_eq(&before, e.history.current()));
    let reply = h.speech.modify(e, "toggle", Some(2), 1.).unwrap();
    assert_eq!(reply["plan"]["count"], 2);
    let reply = h.speech.modify(e, "apply", None, 3.).unwrap();
    assert!((reply["head"].as_f64().unwrap() - 2.).abs() < 1e-8);
    assert!(h.speech.listen(e, None, true).is_err());
    e.history.undo();
    assert!(Arc::ptr_eq(&before, e.history.current()));
}

#[test]
fn cut_actions_and_pause_limits() {
    use mio_core::{
        clock::{Clip, Timeline},
        preferences::Preferences,
    };
    use mio_pointer::{ClickEvent, KeyEvent, PointerSample, PointerTrack};
    let h = host();
    let g = h.editor.lock().unwrap();
    let mut m = g.as_ref().unwrap().history.current().as_ref().clone();
    m.timeline = Timeline::new(
        vec![
            Clip {
                input: 0.,
                out: 1.,
                speed: 1.,
            },
            Clip {
                input: 5.,
                out: 7.,
                speed: 2.,
            },
        ],
        7.,
    )
    .unwrap();
    let ptr = Arc::new(PointerTrack {
        samples: vec![
            PointerSample {
                time: 4.985,
                down: true,
                ..Default::default()
            },
            PointerSample {
                time: 5.20,
                ..Default::default()
            },
        ],
        taps: vec![0.35, 3.],
        clicks: vec![ClickEvent {
            time: 0.20,
            ..Default::default()
        }],
        keys: vec![KeyEvent {
            time: 6.,
            text: "Ctrl + A".into(),
        }],
        ..Default::default()
    });
    let cuts = vec![
        (0., 0.2),
        (0.2, 0.3),
        (0.3, 0.5),
        (0.9, 1.01),
        (1.1, 1.5),
        (1.5, 1.9),
    ];
    let r = Review::new(&m, ptr, cuts, &Cancel::default()).unwrap();
    assert_eq!(r.actions(), [false, true, true, true, false, true]);
    let mut p = Preferences::new_user();
    for (min, gap, a, b) in [
        (0.3, 0.6, 0.3, 0.25),
        (0.45, 0.6, 0.45, 0.4),
        (3., 0.6, 3., 0.6),
        (5., 0.9, 0.6, 0.22),
        (0.29, 0.11, 0.6, 0.22),
        (0.61, 0.12, 0.61, 0.12),
    ] {
        p.minimum_pause = min;
        p.keep_gap = gap;
        p.normalize();
        assert_eq!((p.minimum_pause, p.keep_gap), (a, b));
    }
}
#[test]
fn microphone_source_and_gain_gates() {
    use mio_audio::{Ducking, VoiceRegion};
    let h = host();
    let g = h.editor.lock().unwrap();
    let p = g.as_ref().unwrap().history.current();
    let mut d: Ducking = serde_json::from_value(
        json!({"Enabled":true,"Microphone":true,"Regions":[{"Start":0.1,"End":2.001}]}),
    )
    .unwrap();
    assert_eq!(d.reduction_db, 12);
    d.validate(2.).unwrap();
    d.regions[0] = VoiceRegion {
        start: 0.1,
        end: 2.0011,
    };
    assert!(d.validate(2.).is_err());
    d.regions[0].end = 2.;
    for gain in [None, Some(0.), Some(0.01), Some(4.)] {
        let env = d
            .envelope(&p.timeline, p.source_duration, 1., gain, true)
            .unwrap();
        assert_eq!(env.is_some(), gain.unwrap_or(0.) > 0.);
    }
    let mut doc = p.to_document();
    doc["HasAudio"] = false.into();
    doc["SourceMuted"] = false.into();
    doc["Microphone"] =
        json!({"Path":doc["Source"],"Volume":4.0,"Voice":{"Enabled":true,"Strength":0.0}});
    doc["Audio"] =
        json!([{"Path":doc["Source"],"Start":0.4,"In":0.1,"Out":4.1,"Speed":2.0,"Volume":1.0}]);
    let m = mio_core::model::Model::parse(doc.clone()).unwrap();
    assert!((m.music[0].end - 2.4).abs() < 1e-12);
    assert!(narration::source(&m).is_ok());
    doc["Microphone"]["Volume"] = 4.01.into();
    assert!(mio_core::model::Model::parse(doc.clone()).is_err());
    doc["Microphone"]["Volume"] = 0.0.into();
    doc["Microphone"]["Voice"]["Strength"] = 1.1.into();
    assert!(mio_core::model::Model::parse(doc).is_err());
}

#[test]
fn vad_approval_is_single_use_and_bound_to_job_operation_and_revision() {
    let s = Speech::default();
    s.queue_task(7, Some(("review", 42)));
    assert_eq!(s.start("review", 6).unwrap().1.vad_approval, None);
    assert_eq!(s.start("review", 7).unwrap().1.vad_approval, Some(42));
    assert_eq!(s.start("review", 7).unwrap().1.vad_approval, None);
    s.queue_task(8, Some(("review", 42)));
    assert_eq!(s.start("cut", 8).unwrap().1.vad_approval, None);
    s.queue_task(9, Some(("duck", 42)));
    s.cancel(Some(9));
    assert!(s.start("duck", 9).is_err());
    assert_eq!(s.start("duck", 9).unwrap().1.vad_approval, None);
    s.queue_task(10, Some(("cut", 42)));
    s.unqueue(10);
    assert_eq!(s.start("cut", 10).unwrap().1.vad_approval, None);
}

impl Speech {
    /// Check the real pending UI request before an offline inference test runs.
    pub(crate) fn assert_offline_request(&self, generation: u64) {
        let pending = self.pending.lock().unwrap();
        let job = pending.as_ref().expect("no speech job queued");
        assert_eq!(job.generation, generation);
        assert!(!job.cancelled && job.download.is_none());
    }
}

#[test]
fn local_ggml_lock_is_not_a_missing_model() {
    use std::os::windows::fs::OpenOptionsExt;
    let (host, _) = crate::captions::test_files::generated_project();
    let home = host.profile();
    let file = home.join("private.bin");
    let model = Selection::Local(file.clone());
    let cancel = Cancel::default();
    assert!(!options::verified(&model, &home, &cancel).unwrap());
    let lock = fs::File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    assert!(options::verified(&model, &home, &cancel).is_err());
    drop(lock);
    assert!(!options::verified(&model, &home, &cancel).unwrap());
}
