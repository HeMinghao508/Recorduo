use super::*;
use std::{fs, path::Path, sync::Arc};

impl Panel {
    fn open_models(&mut self) {
        assert!(!self.has("speech:verify") && !self.has("speech_set:model:Tiny"));
        self.apply("speech_model");
        let popup = &self.ui.pop;
        for (i, name) in ["Tiny", "Small", "Local"].into_iter().enumerate() {
            let (_, action, value) = &popup.menu[i];
            assert_eq!(action, &format!("speech_set:model:{name}"));
            assert_eq!(value, name);
            assert_eq!(popup.checked == Some(i), self.ui.screen.speech["model"] == name);
            assert!(self.has(&format!("menu:{i}")));
        }
        let verify = popup.menu.get(3).map(|row| row.1.as_str());
        assert_eq!(verify, (self.ui.screen.speech["cached"] == true).then_some("speech:verify"));
    }
    fn model_action(&mut self, action: &str) {
        self.open_models();
        let row = self.ui.pop.menu.iter().position(|(_, id, _)| id == action).unwrap();
        self.click(&format!("menu:{row}"));
        assert!(self.ui.pop.menu.is_empty());
    }
    pub(super) fn finish_option(&mut self) {
        let job = self.expect_job("speech_options");
        assert_ne!(job.args["value"], "Local");
        let result = commands::invoke(&self.ui.host, &job.op, job.args.clone());
        assert!(result.is_ok(), "{result:?}");
        self.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        });
        self.paint();
    }
    pub(super) fn verify(&mut self, expected: bool) {
        let job = self.expect_job("speech_run");
        assert_eq!(job.args["op"], "verify");
        assert!(!job.block && !self.ui.busy && self.has("cancel_speech"));
        let result = commands::invoke(&self.ui.host, &job.op, job.args.clone());
        assert_eq!(result.as_ref().unwrap()["valid"], expected);
        self.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        });
        self.paint();
        assert_eq!(self.has("speech:recognize"), expected);
        assert_eq!(self.ui.screen.speech["valid"], expected);
    }
    fn local_model(&self, path: &Path) {
        self.ui
            .host
            .update_prefs(|prefs| {
                prefs.model = Some(path.to_str().unwrap().into());
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn recognition_choose_store_verify_cancel_and_reselect_bad_model() {
    let mut p = Panel::new(|_| {});
    p.show("caption");
    assert!(p.has("speech_model") && !p.has("recognition"));
    assert_eq!(p.hit("speech_model").r.y(), p.hit("speech:download").r.y());
    assert_eq!(p.ui.screen.speech["model"], "Tiny");
    for lang in ["en", "zh", "auto"] {
        p.apply(&format!("speech_set:language:{lang}"));
        assert_eq!(p.ui.host.prefs().unwrap().language, lang);
        assert_eq!(p.ui.screen.speech["language"], lang);
    }
    for model in ["Small", "Tiny"] {
        p.model_action(&format!("speech_set:model:{model}"));
        p.finish_option();
        assert_eq!(p.ui.screen.speech["model"], model);
        assert!(
            p.ui.host
                .prefs()
                .unwrap()
                .model
                .unwrap()
                .ends_with(&format!("ggml-{}.bin", model.to_ascii_lowercase()))
        );
        assert!(p.has("speech:download") && !p.has("speech:recognize"));
        assert!(p.rx.try_recv().is_err());
    }
    p.click("speech:download");
    let job = p.expect_job("speech_run");
    assert_eq!(job.args["op"], "download");
    assert!(!job.block && !p.ui.busy);
    // The smoke host must reject network access, including an explicit download.
    let result = commands::invoke(&p.ui.host, &job.op, job.args.clone());
    assert_eq!(result.as_ref().unwrap_err(), "自动测试不联网");
    p.ui.finish(Answer {
        job,
        result,
        bytes: vec![],
    });
    p.paint();
    assert!(!p.ui.busy && p.has("speech:download") && !p.has("speech:recognize"));
    let cache = mio_transcription::models::TINY.path(&p.ui.host.profile());
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"incomplete").unwrap();
    p.model_action("speech_set:model:Tiny");
    p.finish_option();
    assert!(p.has("cancel_speech") && !p.has("speech_model"));
    p.click("cancel_speech");
    let job = p.expect_job("speech_run");
    assert_eq!(job.args["op"], "verify");
    let result = commands::invoke(&p.ui.host, &job.op, job.args.clone());
    assert_eq!(result.as_ref().unwrap_err(), "语音任务已取消");
    p.ui.finish(Answer {
        job,
        result,
        bytes: vec![],
    });
    p.paint();
    assert!(!p.ui.busy && p.has("speech_model") && !p.has("speech:recognize"));
    p.model_action("speech:verify");
    p.paint();
    p.verify(false);
    assert!(p.has("speech:download"));
    p.model_action("speech:verify");
    p.paint();
    let job = p.expect_job("speech_run");
    let result = commands::invoke(&p.ui.host, &job.op, job.args.clone());
    assert_eq!(result.unwrap()["valid"], false);
    p.click("cancel_speech");
    p.ui.finish(Answer {
        job,
        result: Ok(json!({"valid":true})),
        bytes: vec![],
    });
    p.paint();
    assert_eq!(p.ui.screen.speech["valid"], false);
    assert!(!p.ui.busy && p.has("speech_model"));
    let file = p.ui.host.home.join("trusted.bin");
    p.apply("panel_close:caption");
    p.local_model(&file);
    p.show("caption");
    assert_eq!(p.ui.screen.speech["cached"], false);
    assert!(p.has("speech_set:model:reselect") && !p.has("speech:download"));
    fs::write(&file, 0x67676d6cu32.to_le_bytes()).unwrap();
    p.apply("panel_close:caption");
    p.ui.show_panel("caption", false);
    p.finish_option();
    p.verify(false);
    assert!(p.has("speech_set:model:reselect") && !p.has("speech:download"));
}

#[test]
#[ignore = "Dedicated synthetic TTS fixture and checked local GGML copy in private TEMP"]
fn local_whisper_mixes_selects_replaces_cleans_wave_and_undoes_once() {
    let output = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    assert_eq!(
        std::env::temp_dir().canonicalize().unwrap(),
        output.canonicalize().unwrap()
    );
    let fixture = output.join("local-whisper.bin");
    let source = output.join("voice.mkv");
    let mut p = Panel::new(|_| {});
    let home = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap())
        .parent()
        .unwrap()
        .to_owned();
    let host = Arc::new(crate::Host {
        home,
        data: Some(p.ui.host.profile()),
        ..Default::default()
    });
    let mut editor = crate::Editor::open(&source, &host.codecs().unwrap()).unwrap();
    editor
        .change_caption(-1, 0., 1., "manual original".into())
        .unwrap();
    let before = editor.history.current().clone();
    p.ui.screen.doc = editor.session();
    p.ui.screen.caption_list = crate::captions::CaptionList::new(&p.ui.screen.doc);
    *host.editor.lock().unwrap() = Some(editor);
    // Rename only this test's copy. Other speech cases share the source fixture.
    let ggml = host.profile().join("recognition.bin");
    fs::create_dir_all(host.profile()).unwrap();
    fs::copy(fixture, &ggml).unwrap();
    p.ui.host = host;
    p.local_model(&ggml);
    p.ui.show_panel("caption", false);
    p.finish_option();
    assert_eq!(p.ui.screen.speech["model"], "Local");
    assert!(p.has("cancel_speech") && !p.has("speech:recognize"));
    p.verify(true);
    p.apply("speech_set:language:zh");
    p.apply("reveal_caption:0");
    assert!(p.has("speech:recognize") && p.has("speech_model"));
    let waves = || {
        fs::read_dir(&output)
            .unwrap()
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().starts_with("mio-speech-"))
            .count()
    };
    assert_eq!(waves(), 0);
    for cancel in [true, false] {
        p.click("speech:recognize");
        p.paint();
        let job = p.expect_job("speech_run");
        assert_eq!(job.args["op"], "recognize");
        assert!(p.has("cancel_speech") && !p.has("speech_model") && !p.has("speech:download"));
        let result = if cancel {
            let host = p.ui.host.clone();
            let args = job.args.clone();
            let worker = std::thread::spawn(move || commands::invoke(&host, "speech_run", args));
            let start = Instant::now();
            loop {
                let progress = crate::speech::speech_progress(&p.ui.host);
                if progress["progress"].as_u64().is_some_and(|n| n >= 150) {
                    assert_eq!(waves(), 1);
                    p.ui.screen.update_progress(progress);
                    p.click("cancel_speech");
                    break;
                }
                assert!(
                    !worker.is_finished() && start.elapsed().as_secs() < 20,
                    "mix missed or stalled"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            worker.join().unwrap()
        } else {
            commands::invoke(&p.ui.host, &job.op, job.args.clone())
        };
        assert_eq!(waves(), 0);
        if cancel {
            assert_eq!(result.as_ref().unwrap_err(), "语音任务已取消");
            assert!(Arc::ptr_eq(
                &before,
                p.ui.host
                    .editor
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .history
                    .current()
            ));
        } else {
            let answer = result.as_ref().unwrap();
            assert!(num(&answer["count"]) >= 1.);
            let first = num(&answer["head"]);
            assert!(first >= 0. && first < p.ui.duration());
        }
        p.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        });
        p.drain();
        p.paint();
    }
    let count = p.ui.screen.caption_list.total;
    let first = p.ui.span(2, 0).unwrap();
    assert_eq!(p.ui.item(), (2, 0));
    assert_ne!(first["label"], "manual original");
    assert!(
        (p.ui.time() - num(&first["start"])).abs() <= 0.5 / num(&p.ui.screen.doc["fps"]) + 1e-6
    );
    assert_eq!(p.ui.screen.speech_result["count"], count);
    assert!(p.has("speech_model") && p.has("speech:recognize"));
    p.ui.run_action("undo", Value::Null);
    p.drain();
    assert_eq!(p.ui.span(2, 0).unwrap()["label"], "manual original");
    assert!(Arc::ptr_eq(
        &before,
        p.ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
    ));
    // Model disappeared after verification. Do not enter the decoder.
    fs::rename(&ggml, ggml.with_extension("inactive")).unwrap();
    p.paint();
    p.click("speech:recognize");
    let job = p.expect_job("speech_run");
    let result = commands::invoke(&p.ui.host, &job.op, job.args.clone());
    assert_eq!(result.as_ref().unwrap()["valid"], false);
    p.ui.finish(Answer {
        job,
        result,
        bytes: vec![],
    });
    p.paint();
    assert!(!p.has("speech:recognize") && p.has("speech_set:model:reselect"));
    assert_eq!(p.ui.screen.speech["cached"], false);
    assert_eq!(waves(), 0);
    assert!(Arc::ptr_eq(
        &before,
        p.ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
    ));
}

#[test]
fn opening_captions_checks_cached_model_once_per_visit() {
    let mut p = Panel::new(|_| {});
    let cache = mio_transcription::models::TINY.path(&p.ui.host.profile());
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"incomplete").unwrap();
    p.ui.show_panel("caption", false);
    p.finish_option();
    assert!(p.has("cancel_speech") && p.has("add_caption") && !p.ui.busy);
    p.verify(false);
    let generation = p.ui.screen.generation;
    // Neither refreshing values nor switching the opposite dock rechecks the file.
    p.show("caption");
    p.show("input");
    p.apply("speech_set:language:zh");
    assert_eq!(p.ui.screen.generation, generation);
    assert_eq!(p.ui.screen.speech["valid"], false);
    assert!(p.rx.try_recv().is_err());

    p.apply("panel_close:caption");
    assert!(!p.has("speech_model"));
    p.ui.show_panel("caption", false);
    p.finish_option();
    assert_eq!(p.ui.screen.generation, generation + 1);
    p.verify(false);
}

#[test]
#[ignore = "Use a verified private Tiny fixture for cache recovery, no network"]
fn failed_explicit_download_can_retry_and_recover_from_a_verified_tiny_cache() {
    let mut p = Panel::new(|e| {
        e.change_caption(-1, 0., 0.5, "unchanged".into()).unwrap();
    });
    let revision = p.ui.rev();
    p.show("caption");
    assert_eq!(p.ui.screen.speech["model"], "Tiny");
    for attempt in 1..=2 {
        assert!(p.rx.try_recv().is_err() && !p.ui.busy);
        assert!(p.has("speech:download") && !p.has("speech:recognize"));
        p.click("speech:download");
        let job = p.expect_job("speech_run");
        assert!(p.ui.host.smoke);
        assert_eq!(job.args["op"], "download");
        assert_eq!(job.args["generation"], attempt);
        let result = commands::invoke(&p.ui.host, &job.op, job.args.clone());
        assert_eq!(result.as_ref().unwrap_err(), "自动测试不联网");
        p.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        });
        p.paint();
        assert_eq!(p.ui.screen.speech_result["channel"], "download");
        assert_eq!(p.ui.screen.speech_result["message"], "自动测试不联网");
        assert_eq!(p.ui.rev(), revision);
    }
    let profile = p.ui.host.profile();
    let cache = mio_transcription::models::TINY.path(&profile);
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let fixture =
        PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("local-whisper.bin");
    fs::copy(&fixture, &cache).unwrap();
    p.model_action("speech_set:model:Tiny");
    p.finish_option();
    assert!(p.ui.screen.speech_result.is_null());
    p.verify(true);
    assert!(p.has("speech:recognize") && !p.has("speech:download"));
    assert_eq!(p.ui.rev(), revision);
    assert_eq!(p.ui.span(2, 0).unwrap()["label"], "unchanged");
}

#[test]
#[ignore = "Private Tiny fixture, isolated model copy, no inference or download"]
fn verified_tiny_revoked_only_on_changed_or_missing_weights() {
    use mio_transcription::models::TINY;
    use std::{
        io::{Read, Seek, Write},
        os::windows::fs::OpenOptionsExt,
    };

    let mut p = Panel::new(|e| {
        e.change_caption(-1, 0., 0.5, "unchanged".into()).unwrap();
    });
    // The scratch host deliberately has no Speech DLLs. An unavailable
    // runtime must leave valid weights usable for a subsequent attempt.
    let smoke = p.ui.host.clone();
    let host = Arc::new(crate::Host {
        home: smoke.home.clone(),
        data: Some(smoke.profile()),
        ..Default::default()
    });
    assert!(!host.home.join("Speech").exists());
    host.codecs.set(smoke.codecs()).ok().unwrap();
    *host.editor.lock().unwrap() = smoke.editor.lock().unwrap().take();
    p.ui.host = host.clone();
    let rev = p.ui.rev();
    let cache = TINY.path(&host.profile());
    let fixture =
        PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("local-whisper.bin");
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    assert_eq!(fs::copy(fixture, &cache).unwrap(), TINY.bytes());
    p.ui.show_panel("caption", false);
    p.finish_option();
    p.verify(true);

    let attempt = |p: &mut Panel, invalid: Option<bool>| {
        p.click("speech:recognize");
        let job = p.expect_job("speech_run");
        assert_eq!(job.args["op"], "recognize");
        let result = commands::invoke(&host, &job.op, job.args.clone());
        if let Some(cached) = invalid {
            let value = result.as_ref().unwrap();
            assert_eq!(value["valid"], false);
            assert_eq!(value["cached"], cached);
        } else {
            assert!(result.is_err());
        }
        p.ui.finish(Answer { job, result, bytes: vec![] });
        p.paint();
        let cached = invalid.unwrap_or(true);
        let state = &p.ui.screen.speech;
        assert_eq!(state["valid"], invalid.is_none());
        assert_eq!(state["cached"], cached);
        assert_eq!(state["catalog"][0]["cached"], cached);
        assert_eq!(p.has("speech:recognize"), invalid.is_none());
        assert_eq!(p.has("speech:download"), invalid.is_some());
        p.open_models();
        p.ui.dismiss_menu();
        p.paint();
        assert_eq!(p.ui.rev(), rev);
        assert_eq!(p.ui.span(2, 0).unwrap()["label"], "unchanged");
        assert!(p.rx.try_recv().is_err() && !p.ui.busy);
    };

    let lock = fs::File::options().read(true).share_mode(0).open(&cache).unwrap();
    attempt(&mut p, None);
    drop(lock);
    attempt(&mut p, None);
    let flip_byte = || {
        let mut file = fs::File::options().read(true).write(true).open(&cache).unwrap();
        let mut byte = [0];
        file.read_exact(&mut byte).unwrap();
        file.rewind().unwrap();
        file.write_all(&[byte[0] ^ 1]).unwrap();
    };
    flip_byte();
    attempt(&mut p, Some(true));
    flip_byte();
    p.model_action("speech:verify");
    p.paint();
    p.verify(true);
    fs::rename(&cache, cache.with_extension("inactive")).unwrap();
    attempt(&mut p, Some(false));
    assert!(!cache.exists());
}

#[test]
#[ignore = "Private native dialogs, isolated profile and a supplied local-whisper.bin fixture"]
fn private_local_ggml_picker_cancel_reselect_and_verify() {
    use crate::shell::native_tests::{choose_prompt, isolated_window, private_desktop};
    private_desktop(|| {
        isolated_window(|owner, window| {
            let fixture =
                PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("local-whisper.bin");
            let dir = window.host.profile().join("LocalSpeech");
            fs::create_dir_all(&dir).unwrap();
            let invalid = "模型片段.bin";
            let valid = "本地语音模型.bin";
            fs::write(dir.join(invalid), 0x67676d6cu32.to_le_bytes()).unwrap();
            assert_eq!(
                fs::copy(fixture, dir.join(valid)).unwrap(),
                mio_transcription::models::TINY.bytes()
            );

            let mut panel = Panel::new(|_| {});
            let host = window.host.clone();
            assert!(host.smoke);
            *host.editor.lock().unwrap() = panel.ui.host.editor.lock().unwrap().take();
            panel.ui.host = host.clone();
            let revision = panel.ui.rev();
            panel.show("caption");
            assert_eq!(panel.ui.screen.speech["model"], "Tiny");
            let pick = |panel: &mut Panel, id: &str, name: Option<&str>| {
                if id == "speech_set:model:Local" {
                    panel.model_action(id);
                } else {
                    panel.click(id);
                }
                let job = panel.expect_job("speech_options");
                assert_eq!(job.args["op"], "model");
                assert_eq!(job.args["value"], "Local");
                let result = choose_prompt(owner, &dir, false, name, || {
                    commands::invoke(&host, &job.op, job.args.clone())
                });
                assert!(result.is_ok(), "{result:?}");
                panel.ui.finish(Answer { job, result, bytes: vec![] });
                panel.paint();
            };

            let initial = host.prefs().unwrap().model;
            pick(&mut panel, "speech_set:model:Local", None);
            assert_eq!(host.prefs().unwrap().model, initial);
            assert_eq!(panel.ui.screen.speech["model"], "Tiny");
            assert!(!panel.ui.busy && panel.rx.try_recv().is_err());
            pick(&mut panel, "speech_set:model:Local", Some(invalid));
            assert_eq!(panel.ui.screen.speech["file"], invalid);
            panel.verify(false);
            assert!(panel.has("speech_set:model:reselect") && !panel.has("speech:download"));

            pick(&mut panel, "speech_set:model:reselect", None);
            panel.verify(false);
            assert_eq!(PathBuf::from(host.prefs().unwrap().model.unwrap()), dir.join(invalid));
            pick(&mut panel, "speech_set:model:reselect", Some(valid));
            assert!(!panel.has("speech:recognize"));
            panel.verify(true);
            assert_eq!(PathBuf::from(host.prefs().unwrap().model.unwrap()), dir.join(valid));
            assert_eq!(panel.ui.screen.speech["model"], "Local");
            assert_eq!(panel.ui.screen.speech["file"], valid);
            assert!(!panel.has("speech:download") && !panel.has("speech_set:model:reselect"));
            assert!(!panel.ui.busy && panel.rx.try_recv().is_err());
            assert_eq!(panel.ui.rev(), revision);
            assert!(!host.profile().join("Models").exists());
        });
    });
}
