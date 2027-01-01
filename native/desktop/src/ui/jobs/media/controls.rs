use super::*;
#[test]
fn inset_editor_real_ranges_resets_and_hidden_camera_states() {
    let mut p = Panel::new(|e| {
        revise(e, |d| {
            d["Webcam"] = json!({"Path":"recording.mp4","Duration":480.,"Keys":[{"Time":0.,"Placement":{"X":0.5,"Y":0.5,"Size":0.53}}],
            "Visible":true,"Margin":77,"Roundness":1.,"Shadow":0.76,"Shrink":0.3,"Blur":0.65,"Softness":0.25,
            "PhysicalShadow":false,"LightAngle":89,"Mirror":true});
        })
    });
    p.show("inset");
    assert!(!p.has("prop:inset:AvoidCursor") && !p.has("dial:inset:LightAngle"));
    let initial =
        p.ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .clone();
    p.apply("option:inset:PhysicalShadow:1");
    assert!(p.has("dial:inset:LightAngle"));
    p.apply("reset:inset:LightAngle");
    assert_eq!(p.ui.screen.right.values["light"], 325.);
    for (key, lo, hi, step, default) in [
        ("Size", 0.15, 0.65, 0.01, 0.36),
        ("Margin", 0., 160., 1., 60.),
        ("Roundness", 0., 1., 0.01, 0.34),
        ("Shrink", 0., 0.8, 0.01, 0.2),
        ("Blur", 0., 2., 0.05, 1.),
        ("Shadow", 0., 1., 0.01, 0.5),
        ("Softness", 0.1, 2., 0.01, 1.),
    ] {
        let slider = format!("slide:inset:{key}");
        let m = &p.hit(&slider).meta;
        assert_eq!([num(&m[0]), num(&m[1]), num(&m[2])], [lo, hi, step]);
        p.apply(&format!("reset:inset:{key}"));
        assert!(
            (num(&p.hit(&slider).meta[3]) - default).abs() < 0.00001,
            "reset {key}"
        );
    }
    p.apply("prop:inset:Mirror");
    assert_eq!(p.ui.screen.right.values["mirror"], false);
    p.apply("prop:inset:Border");
    assert!(p.has("slide:inset:BorderWidth"));
    p.apply("prop:inset:Visible");
    assert!(!p.has("slide:inset:Size"));
    p.apply("prop:inset:Visible");
    {
        let mut lock = p.ui.host.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        std::sync::Arc::make_mut(&mut e.automatic.full)
            .samples
            .push(mio_pointer::PointerSample::default());
        let model = e.history.current();
        assert_eq!(model.metadata["Scene"], initial.metadata["Scene"]);
        let reopened = mio_core::model::Model::parse(model.to_document()).unwrap();
        let t = mio_core::model::webcam::Track::read(&reopened)
            .unwrap()
            .unwrap();
        assert!(t.physical_shadow && !t.mirror);
        assert_eq!((t.light_angle, t.shadow, t.softness), (325., 0.5, 1.));
        assert_eq!(model.take_style("webcam"), reopened.take_style("webcam"));
    }
    p.show("inset");
    assert!(p.has("prop:inset:AvoidCursor"));
}

fn audio(want_mic: bool) -> Panel {
    Panel::new(|e| {
        revise(e, |d| {
            d["HasAudio"] = true.into();
            d["SystemAudio"] = true.into();
            if want_mic {
                let path = PathBuf::from(d["Source"].as_str().unwrap()).with_extension("test.wav");
                std::fs::write(&path, b"audio metadata fixture only").unwrap();
                d["Microphone"] = json!({"Path":path,"Volume":1.25});
            }
            d["Cursor"] = json!({"Visible":false,"ShowKeys":false});
            let title = "demo ".repeat(86) + "曲目.wav";
            d["Audio"] = json!([{"Start":2.,"In":0.,"Out":3.,"Speed":1.,"Path":title,"Volume":0.75},
                {"Start":11.,"In":0.,"Out":0.8,"Speed":1.,"Path":"short.wav","Volume":1.0}]);
        });
        let track = std::sync::Arc::make_mut(&mut e.automatic.full);
        track.clicks = vec![mio_pointer::ClickEvent {
            time: 1.,
            x: 0.4,
            y: 0.4,
            button: 0,
        }];
        track.keys = vec![mio_pointer::KeyEvent {
            time: 1.,
            text: "Synthetic".into(),
        }];
    })
}
#[test]
fn mixer_whole_project_clip_navigation_and_shared_mic_controls() {
    let mut p = audio(true);
    p.show("mix");
    for (key, hi) in [("MicVolume", 4.), ("Volume", 2.)] {
        let slider = format!("slide:mix:{key}");
        let m = &p.hit(&slider).meta;
        assert_eq!([num(&m[0]), num(&m[1]), num(&m[2])], [0., hi, 0.01]);
        assert_eq!(p.hit(&format!("reset:mix:{key}")).meta, 1.);
    }
    assert!(!p.has("slide:mix:Strength"));
    p.apply("prop:mix:Voice");
    assert_eq!(p.hit("reset:mix:Strength").meta, 0.7);
    p.apply("prop:mix:MicMute");
    assert_eq!(p.ui.screen.right.values["micMuted"], true);
    p.ui.screen.timeline.selection = vec![(0, 0)];
    p.show("video");
    assert_eq!(p.ui.screen.right.values["micMuted"], true);
    assert_eq!(p.hit("slide:video:MicVolume").meta[3], 1.25);
    p.apply("reset:video:MicVolume");
    p.show("mix");
    assert_eq!(p.ui.screen.right.values["micVolume"], 1.);
    assert_eq!(p.ui.screen.right.values["micMuted"], false);
    assert!(
        p.hit("music_select:0").tip.ends_with("曲目.wav")
            && p.hit("music_select:0").tip.len() > 400
    );
    p.apply("music_select:0");
    assert_eq!(p.ui.item(), (4, 0));
    assert!((p.ui.time() - 2.55).abs() < 0.001);
    assert!(!p.has("slide:mix:MicVolume") && p.has("slide:mix:TrackVolume"));
    assert_eq!(p.hit("slide:mix:TrackVolume").meta[3], 0.75);
    p.apply("reset:mix:TrackVolume");
    p.apply("music_select:1");
    assert_eq!(p.ui.item(), (4, 1));
    assert_eq!(p.ui.time(), 11.4);
    p.apply("music_all");
    assert!(p.has("slide:mix:MicVolume") && !p.has("slide:mix:TrackVolume"));
    let mut source = audio(false);
    source.show("mix");
    assert!(!source.has("slide:mix:MicVolume") && !source.has("prop:mix:Voice"));
}
#[test]
fn action_sounds_use_old_shortcut_event_reset_gains_and_update_preset() {
    let mut p = audio(false);
    p.show("mix");
    assert_eq!(p.ui.screen.right.values["legacy"], true);
    for key in ["Keyboard", "Mouse"] {
        let id = format!("prop:mix:{key}");
        if p.ui.screen.right.values["sounds"][key] == true {
            p.apply(&id);
        }
        assert_eq!(p.ui.screen.right.values["sounds"][key], false);
        p.apply(&id);
    }
    assert_eq!(p.hit("reset:mix:MouseVolume").meta, 1.);
    assert_eq!(p.hit("reset:mix:KeyboardVolume").meta, 0.8);
    for key in ["classic", "mechanical", "classic"] {
        p.apply(&format!("option:mix:Preset:{key}"));
        let s = &p.ui.screen.right.values["sounds"];
        assert_eq!(s["Preset"], key);
        let (op, args) = p.ui.inspect("presets", "read", Value::Null);
        let summary = commands::invoke(&p.ui.host, op, args).unwrap();
        assert_eq!(summary["settings"]["sounds"], *s);
        let lock = p.ui.host.editor.lock().unwrap();
        let m = lock.as_ref().unwrap().history.current();
        let preset = &m.take_style("sounds")["Sounds"];
        for k in ["Mouse", "Keyboard", "Preset"] {
            assert_eq!(preset[k], s[k]);
        }
        for k in ["MouseVolume", "KeyboardVolume"] {
            assert_eq!(num(&preset[k]) as f32, num(&s[k]) as f32);
        }
        assert_eq!(m.metadata["Cursor"]["Visible"], false);
        assert_eq!(m.metadata["Cursor"]["ShowKeys"], false);
    }
    {
        let mut lock = p.ui.host.editor.lock().unwrap();
        let track = std::sync::Arc::make_mut(&mut lock.as_mut().unwrap().automatic.full);
        track.taps = vec![480.];
        track.clicks.clear();
    }
    p.show("mix");
    assert!(!p.has("prop:mix:Keyboard") && !p.has("prop:mix:Mouse"));
}

#[test]
fn ducking_confirm_cancel_empty_and_cache_reuse_mic_gain_blocks_dirty_result() {
    let mut p = audio(true);
    p.show("mix");
    let rev = p.ui.rev();
    assert_eq!(p.ui.screen.speech["mic"], true);
    assert_eq!(p.ui.screen.speech["duck"]["enabled"], false);
    p.apply("duck_toggle");
    assert_eq!(p.ui.pop.dialog, "confirm");
    p.ui.key(27);
    assert_eq!(p.ui.rev(), rev);
    p.analysis("duck", Analysis::Regions(vec![]));
    assert_eq!(p.ui.rev(), rev);
    assert!(!p.has("slide:mix:amount"));
    p.analysis("duck", Analysis::Regions(vec![(0.3, 1.8), (2.25, 4.)]));
    assert_eq!(p.ui.screen.speech["duck"]["enabled"], true);
    assert_eq!(p.hit("slide:mix:amount").meta, json!([1., 30., 1., 12.]));
    let cache = || {
        p.ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .metadata["Ducking"]
            .clone()
    };
    let first = cache();
    assert_eq!(first["Microphone"], true);
    let source = first["Regions"].clone();
    for db in [1., 30., 12.] {
        p.ui.numeric("mix:amount", db);
        p.drain();
        p.paint();
        assert_eq!(num(&p.ui.screen.speech["duck"]["amount"]), db);
    }
    for _ in 0..3 {
        p.apply("duck_toggle");
        assert!(!p.has("slide:mix:amount") && p.ui.screen.speech["duck"]["available"] == true);
        p.apply("duck_toggle");
        let lock = p.ui.host.editor.lock().unwrap();
        assert_eq!(
            lock.as_ref().unwrap().history.current().metadata["Ducking"]["Regions"],
            source
        );
    }
    p.apply("prop:mix:MicMute");
    assert_eq!(p.ui.screen.speech["duck"]["muted"], true);
    p.ui.numeric("mix:MicVolume", 0.);
    p.drain();
    assert_eq!(p.ui.screen.speech["duck"]["muted"], true);
    p.ui.numeric("mix:MicVolume", 1.);
    p.drain();
    assert_eq!(p.ui.screen.speech["duck"]["muted"], false);
    let mut p = audio(false);
    p.show("mix");
    p.ui.start_speech("duck");
    let job = p.rx.try_recv().unwrap();
    {
        let mut lock = p.ui.host.editor.lock().unwrap();
        lock.as_mut()
            .unwrap()
            .change_caption(-1, 1., 3., "new".into())
            .unwrap();
    }
    let result = crate::speech::generated_analysis(
        &p.ui.host,
        &job.args,
        Analysis::Regions(vec![(0.2, 1.)]),
    );
    assert!(result.is_err());
    p.ui.finish(Answer {
        job,
        result,
        bytes: vec![],
    });
    assert_eq!(
        p.ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .visual[1]
            .len(),
        1
    );
}

#[test]
#[ignore = "Isolated Silero model, generated TTS fixture, no download or microphone capture"]
fn local_silero_regions_reach_automatic_ducking_reopen_and_reuse_offline() {
    use mio_transcription::{models::SILERO, narration};
    use std::{fs, sync::Arc};
    let dir = PathBuf::from(std::env::var_os("MIO_SPEECH_FIXTURE").unwrap());
    let ff = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let voice = dir.join("voice.mkv");
    let music = dir.join("silent.wav");
    let mut p = Panel::new(|_| {});
    // Use the test panel's isolated profile, never the package's UserData.
    // Keep its smoke host unchanged for an independent reopen from disk.
    let smoke = p.ui.host.clone();
    assert!(smoke.smoke);
    let project = smoke.home.join("duck.recorduo");
    let h = Arc::new(crate::Host {
        home: ff.parent().unwrap().to_owned(),
        runtime_dir: Some(ff),
        data: Some(smoke.profile()),
        ..Default::default()
    });
    let mut editor = crate::Editor::open(&voice, &h.codecs().unwrap()).unwrap();
    revise(&mut editor, |d| {
        d["HasAudio"] = false.into();
        d["Microphone"] = json!({"Path":voice,"Volume":1.});
        d["Audio"] = json!([{"Start":0.,"In":0.,"Out":3.,"Speed":1.,"Path":music,"Volume":1.}]);
    });
    let saved = editor.history.current().clone();
    assert_eq!(narration::source(&saved).unwrap(), voice);
    p.ui.screen.doc = editor.session();
    p.ui.screen.caption_list = crate::captions::CaptionList::new(&p.ui.screen.doc);
    *h.editor.lock().unwrap() = Some(editor);
    p.ui.host = h.clone();
    let profile = h.profile();
    let model = SILERO.path(&profile);
    fs::create_dir_all(model.parent().unwrap()).unwrap();
    fs::copy(dir.join(model.file_name().unwrap()), &model).unwrap();
    p.show("mix");
    assert_eq!(p.ui.screen.speech["vad"], true);
    p.click("duck_toggle");
    let job = p.expect_job("speech_run");
    assert_eq!(job.args["op"], "duck");
    assert!(p.ui.pop.dialog.is_empty() && p.ui.busy);
    let generation = job.args["generation"].as_u64().unwrap();
    h.speech.assert_offline_request(generation);
    let args = job.args.clone();
    let worker = h.clone();
    let task = std::thread::spawn(move || commands::invoke(&worker, "speech_run", args));
    let mut last = 0;
    while !task.is_finished() {
        let state = crate::speech::speech_progress(&h);
        if let Some(progress) = state["progress"].as_u64() {
            assert_eq!(state["generation"], generation);
            assert_eq!(state["op"], "duck");
            assert!((last..=999).contains(&progress));
            last = progress;
            p.ui.screen.update_progress(state);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let result = task.join().unwrap();
    assert!(result.as_ref().unwrap()["session"].is_object(), "{result:?}");
    assert!(crate::speech::speech_progress(&h).is_null());
    p.ui.finish(Answer {
        job,
        result,
        bytes: vec![],
    });
    p.drain();
    p.paint();
    let model_before = h
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    let d = &model_before.metadata["Ducking"];
    assert_eq!(d["Microphone"], true);
    assert_eq!(d["Enabled"], true);
    let regions = array(&d["Regions"]);
    assert!(!regions.is_empty());
    let mut last_end = 0.;
    for span in regions {
        let (a, b) = (num(&span["Start"]), num(&span["End"]));
        assert!(last_end <= a && a < b && b <= saved.source_duration + 1e-6);
        last_end = b;
    }
    assert!(!p.ui.busy && p.ui.screen.progress.is_null());
    assert_eq!(p.ui.screen.speech["duck"]["enabled"], true);
    crate::store::save_copy(&model_before, &project).unwrap();

    // Simulate an offline reopen without any weights or the first editor's
    // in-memory analysis. Panel::drain rejects a second speech_run request.
    fs::rename(&model, model.with_extension("inactive")).unwrap();
    p.ui.host = smoke.clone();
    let doc = smoke.install(project).unwrap();
    p.ui.install(doc, true);
    p.show("mix");
    assert_eq!(p.ui.screen.speech["vad"], false);
    assert_eq!(p.ui.screen.speech["duck"]["enabled"], true);
    assert_eq!(p.ui.screen.speech["duck"]["available"], true);
    p.apply("duck_toggle");
    assert_eq!(p.ui.screen.speech["duck"]["enabled"], false);
    assert_eq!(p.ui.screen.speech["duck"]["available"], true);
    p.apply("duck_toggle");
    assert!(p.ui.pop.dialog.is_empty() && p.ui.screen.speech["duck"]["enabled"] == true);
    assert!(!model.exists() && p.rx.try_recv().is_err());
    let reopened = smoke
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    assert_eq!(reopened.metadata["Ducking"], *d);
    println!("Offline Silero speech_run committed and reused {} regions", regions.len());
}
