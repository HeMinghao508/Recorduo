//! Synthetic plans and captions only. Never start an inference backend,
// player, model download, device or file dialog.
use super::*;
use crate::captions::test_files::generated_project;
use mio_pointer::PointerTrack;

#[test]
fn long_protected_review_manual_override_audition_close_and_undo() {
    let (host, _) = generated_project();
    let mut guard = host.editor.lock().unwrap();
    let e = guard.as_mut().unwrap();
    let original = e.history.current().clone();
    let revision = e.revision;
    let cuts = (0..137)
        .map(|i| {
            let start = 3. * i as f64 + 1.;
            (start, start + 0.5)
        })
        .collect::<Vec<_>>();
    let pointer = Arc::new(PointerTrack {
        taps: cuts.iter().map(|&(a, _)| a).collect(),
        ..Default::default()
    });
    e.automatic.full = pointer.clone();
    let make_plan =
        || Review::new(&original, pointer.clone(), cuts.clone(), &Cancel::default()).unwrap();
    let s = &host.speech;
    let plan = make_plan();
    assert_eq!(plan.protected(), 137);
    assert_eq!(plan.count(), 0);
    assert!(plan.chosen().is_empty());
    *s.review.lock().unwrap() = Some(plan);
    assert!(s.modify(e, "apply", None, 12.).is_err());
    assert!(s.modify(e, "toggle", Some(137), 12.).is_err());
    assert!(s.listen(e, Some(137), false).is_err());
    let first = s.listen(e, Some(0), false).unwrap();
    assert_eq!((first.start, first.end), (0., 2.75));
    let last = s.listen(e, Some(136), true).unwrap();
    assert_eq!((last.start, last.end), (407.75, 410.25));
    assert_eq!(last.original_time(409.), 409.5);
    // An individual audition includes the focused protected cut but may not
    // change the selections for Apply or All.
    assert_eq!(s.listen(e, None, true).unwrap().end, 480.);
    assert!(s.modify(e, "apply", None, 12.).is_err());
    for (n, i) in [0, 4, 5, 136].into_iter().enumerate() {
        let v = s.modify(e, "toggle", Some(i), 450.).unwrap();
        let plan = &v["plan"];
        assert_eq!(plan["count"], n + 1);
        assert_eq!(plan["blocked"], 136 - n);
        assert_eq!(plan["protected"][i], true);
        assert_eq!(plan["chosen"][i], true);
        assert_eq!(plan["removed"], (n + 1) as f64 * 0.5);
    }
    let all = s.listen(e, None, true).unwrap();
    assert_eq!((all.start, all.end), (0., 478.));
    for (n, i) in [0, 4, 5, 136].into_iter().enumerate() {
        let join = cuts[i].0 - n as f64 * 0.5;
        assert_eq!(all.original_time(join - 0.25), cuts[i].0 - 0.25);
        assert_eq!(all.original_time(join), cuts[i].1);
    }
    assert!(s.modify(e, "close", None, 450.).unwrap().is_null());
    assert!(s.listen(e, None, true).is_err());
    assert!(s.modify(e, "apply", None, 450.).is_err());
    assert!(Arc::ptr_eq(&original, e.history.current()));
    assert_eq!(e.revision, revision);
    assert!(!e.dirty());
    let mut plan = make_plan();
    for i in [0, 4, 5, 136] {
        plan.select(i, true).unwrap();
    }
    *s.review.lock().unwrap() = Some(plan);
    let reply = s.modify(e, "apply", None, 450.).unwrap();
    assert_eq!(reply["head"], 448.);
    assert_eq!(reply["protectedCount"], 133);
    assert_eq!(e.history.current().timeline.duration(), all.end);
    assert!(s.review.lock().unwrap().is_none() && e.dirty());
    e.edit("undo", 0, 0., 0.).unwrap();
    assert!(Arc::ptr_eq(&original, e.history.current()) && !e.dirty());
}

#[test]
fn recognition_empty_cancelled_or_superseded_keeps_manual_captions() {
    let (h, _) = generated_project();
    let mut g = h.editor.lock().unwrap();
    let e = g.as_mut().unwrap();
    e.change_caption(-1, 0., 1., "原有字幕".into()).unwrap();
    let saved = e.history.current().clone();
    let cues = mio_captions::segment("one two", 2., 4., &[("one".into(), 2.), ("two".into(), 3.)]);
    assert_eq!(cues.len(), 1);
    assert_eq!(cues[0].beats.len(), 2);
    assert_eq!(
        recognition::commit(&mut e.history, &saved, &[], &Cancel::default()).unwrap(),
        None
    );
    let cancelled = Cancel::default();
    cancelled.cancel();
    assert!(recognition::commit(&mut e.history, &saved, &cues, &cancelled).is_err());
    assert!(Arc::ptr_eq(&saved, e.history.current()));
    e.change_caption(0, 0., 1.25, "手动修改".into()).unwrap();
    let changed = e.history.current().clone();
    assert!(recognition::commit(&mut e.history, &saved, &cues, &Cancel::default()).is_err());
    assert!(Arc::ptr_eq(&changed, e.history.current()));
    let start = recognition::commit(&mut e.history, &changed, &cues, &Cancel::default())
        .unwrap()
        .unwrap();
    let response = post(e, start, Some(cues.len()));
    assert_eq!(response["head"], 2.);
    assert_eq!(response["count"], 1);
    let captions = &e.history.current().visual[1];
    assert_eq!(captions.len(), 1);
    assert_eq!(captions[0].detail["Text"], "one two");
    assert_eq!(captions[0].detail["Beats"][1]["Offset"], 4);
    e.edit("undo", 0, 0., 0.).unwrap();
    assert!(Arc::ptr_eq(&changed, e.history.current()));
}

#[test]
fn saved_speech_options_reopen_without_audio_or_cached_models() {
    let (h, project) = generated_project();
    let initial = h.speech_options().unwrap();
    assert_eq!(initial["voice"], false);
    assert_eq!(initial["mic"], false);
    assert_eq!(initial["cached"], false);
    h.set_speech("model", &json!("Small")).unwrap();
    h.set_speech("language", &json!("en")).unwrap();
    h.set_speech("pauses", &json!({"minimum":0.45,"keep":0.6}))
        .unwrap();
    let profile = h.profile();
    assert!(!profile.join("Models").exists());
    let reopened = Host {
        data: Some(profile.clone()),
        home: h.home.clone(),
        smoke: true,
        ..Default::default()
    };
    reopened.codecs.set(h.codecs()).ok().unwrap();
    drop(h);
    reopened.install(project).unwrap();
    let options = reopened.speech_options().unwrap();
    assert_eq!(options["model"], "Small");
    assert_eq!(options["language"], "en");
    assert_eq!(options["minimum"], 0.45);
    assert_eq!(options["keep"], 0.4);
    assert_eq!(options["voice"], false);
    let cache = models::SMALL.path(&profile);
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"wrong length").unwrap();
    assert_eq!(reopened.speech_options().unwrap()["cached"], true);
    let job = reopened.speech.start("verify", 31).unwrap();
    let revision = reopened.editor.lock().unwrap().as_ref().unwrap().revision;
    assert_eq!(
        reopened.run_speech(&job.1, revision, 0.).unwrap()["valid"],
        false
    );
    assert!(reopened.set_speech("model", &json!("Tiny")).is_err());
    std::fs::rename(&cache, cache.with_extension("removed")).unwrap();
    assert_eq!(reopened.speech_options().unwrap()["cached"], false);
    reopened.speech.cancel(Some(31));
    assert!(reopened.run_speech(&job.1, revision, 0.).is_err());
    drop(job);
    reopened.speech.join();
    assert_eq!(
        reopened.editor.lock().unwrap().as_ref().unwrap().revision,
        revision
    );
}
use std::fs;
