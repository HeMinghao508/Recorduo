use super::*;
#[test]
fn no_source_guards_pause_settings_and_first_vad_requires_confirmation() {
    let mut p = Panel::new(|_| {});
    p.show("speech");
    for id in ["speech:review", "speech:cut", "pause_options"] {
        assert!(!p.has(id), "should disable {id}")
    }
    p.ui.run_action("speech:review", Value::Null);
    assert!(!p.ui.busy && p.ui.pop.dialog.is_empty());
    let mut p = Panel::new(|e| revise(e, |doc| doc["HasAudio"] = true.into()));
    p.ui.screen.playing = true;
    p.show("speech");
    assert!(!p.ui.playing());
    for id in ["speech:review", "speech:cut"] {
        p.click(id);
        assert_eq!(p.ui.pop.dialog, "confirm");
        assert!(strv(&p.ui.pop.form["title"]).contains("Silero VAD"));
        assert_eq!(p.ui.pop.action, id);
        assert!(p.rx.try_recv().is_err() && !p.ui.busy);
        p.ui.key(27);
        p.paint();
    }
    let old = p.ui.host.prefs().unwrap();
    p.apply("pause_options");
    p.ui.numeric("pause:minimum", 0.30);
    p.ui.numeric("pause:keep", 0.60);
    assert_eq!(p.ui.pop.form["keep"], 0.25);
    assert_eq!(p.ui.host.prefs().unwrap().minimum_pause, old.minimum_pause);
    p.apply("ok");
    let persisted = p.ui.host.prefs().unwrap();
    assert_eq!((persisted.minimum_pause, persisted.keep_gap), (0.30, 0.25));
}

#[test]
fn stale_speech_completion_must_not_release_active_lock_or_commit() {
    let mut p = Panel::new(|_| {});
    p.ui.screen.generation = 45;
    p.ui.screen.progress = json!({"op":"recognize","generation":45,"progress":501});
    p.ui.busy = true;
    let rev = p.ui.rev();
    p.response(
        "speech_run",
        json!({"generation":44,"op":"recognize"}),
        Ok(json!({"session":{"revision":9999}})),
    );
    assert!(p.ui.busy);
    assert_eq!(p.ui.screen.progress["progress"], 501);
    assert_eq!(p.ui.rev(), rev);
    p.response(
        "speech_run",
        json!({"generation":45,"op":"recognize"}),
        Err("synthetic failure".into()),
    );
    assert!(!p.ui.busy && p.ui.screen.progress.is_null());
    assert_eq!(p.ui.status_error, "synthetic failure");
    assert_eq!(p.ui.screen.speech_result["message"], "synthetic failure");
    assert_eq!(p.ui.rev(), rev);
}

#[test]
fn speech_cancel_stops_interaction_and_only_allows_cancel_in_active_dock() {
    let mut p = Panel::new(|e| revise(e, |d| d["HasAudio"] = true.into()));
    for (page, op) in [
        ("speech", "review"),
        ("mix", "duck"),
        ("caption", "recognize"),
    ] {
        p.show(page);
        p.ui.start_speech(op);
        let active = p.rx.try_recv().unwrap();
        assert_eq!(active.op, "speech_run");
        p.ui.screen
            .update_progress(json!({"op":op,"generation":p.ui.screen.generation,"progress":420}));
        p.paint();
        let cancel = p.hit("cancel_speech").r;
        let pixels = p.pixels();
        let (left,right,y) = if page == "caption" {
            (25., cancel.0 - 20., cancel.bottom() - 1.5)
        } else {
            (cancel.0 + 10., cancel.right() - 10., cancel.1 - 7.)
        };
        assert_eq!(
            Panel::rgb(&pixels, left, y),
            Theme::new(false).selected
        );
        assert_eq!(
            Panel::rgb(&pixels, right, y),
            Theme::new(false).track
        );
        assert!(
            !p.has("pause_options")
                && !p.has("music")
                && !p.has("add_caption")
                && !p.has("speech:recognize")
        );
        p.ui.run_action("play", Value::Null);
        assert!(!p.ui.playing());
        p.click("cancel_speech");
        p.paint();
        assert!(p.ui.busy && !p.has("cancel_speech"));
        let aborted = commands::invoke(&p.ui.host, &active.op, active.args.clone());
        assert_eq!(aborted.as_ref().unwrap_err(), "语音任务已取消");
        p.ui.finish(Answer {
            job: active,
            result: aborted,
            bytes: vec![],
        });
        assert!(!p.ui.busy && p.ui.screen.progress.is_null());
        assert_eq!(p.ui.screen.speech_result["channel"], op);
        assert!(strv(&p.ui.screen.speech_result["message"]).contains("工程未更改"));
        p.ui.screen.left = Dock::default();
        p.ui.screen.right = Dock::default();
    }
}

fn cuts(n: usize) -> Analysis {
    Analysis::Pauses(PauseResult {
        has_speech: true,
        cuts: (0..n)
            .map(|i| {
                let x = 3. * i as f64 + 1.;
                (x, x + 0.5)
            })
            .collect(),
    })
}
fn narration() -> Panel {
    let mut p = Panel::new(|e| {
        revise(e, |d| d["HasAudio"] = true.into());
        let pointer = std::sync::Arc::make_mut(&mut e.automatic.full);
        pointer.clicks = vec![mio_pointer::ClickEvent {
            time: 1.2,
            x: 0.3,
            y: 0.5,
            button: 0,
        }];
        pointer.samples = vec![
            mio_pointer::PointerSample {
                time: 3.8,
                down: true,
                ..Default::default()
            },
            mio_pointer::PointerSample {
                time: 4.3,
                down: false,
                ..Default::default()
            },
        ];
        pointer.taps = vec![7.1];
    });
    p.show("speech");
    p
}
#[test]
fn vad_empty_short_protected_override_and_identical_one_click_trim() {
    let mut p = narration();
    let initial = p.ui.rev();
    p.analysis(
        "cut",
        Analysis::Pauses(PauseResult {
            has_speech: false,
            cuts: vec![],
        }),
    );
    assert!(p.ui.pop.toast.contains("未检测到人声"));
    p.analysis("review", cuts(0));
    assert!(p.ui.pop.toast.contains("没有足够长"));
    assert_eq!(p.ui.rev(), initial);
    p.analysis("cut", cuts(3));
    assert_eq!(p.ui.screen.review["count"], 0);
    assert_eq!(p.ui.screen.review["blocked"], 3);
    assert!(!p.has("review_apply") && !p.has("listen:after:all"));
    assert_eq!(p.ui.rev(), initial);
    p.apply("listen:toggle:1");
    assert_eq!(p.ui.time(), 4.);
    assert_eq!(p.ui.screen.review["selected"], 1);
    assert_eq!(p.ui.screen.review["blocked"], 2);
    assert_eq!(p.ui.screen.review["count"], 1);
    assert!(p.has("review_apply") && p.has("listen:after:all"));
    p.apply("review_close");
    assert!(p.ui.screen.review.is_null() && p.has("speech:cut"));
    let mut result = Vec::new();
    for manual in [true, false] {
        p.ui.screen.clock = 50.;
        p.ui.screen.timeline.selection = vec![(0, 0)];
        if manual {
            p.analysis("review", cuts(6));
            p.ui.screen.clock = 50.;
            assert_eq!(p.ui.screen.review["count"], 3);
            assert_eq!(p.ui.screen.review["removed"], 1.5);
            p.apply("review_apply");
        } else {
            p.analysis("cut", cuts(6));
        }
        assert_eq!(p.ui.time(), 48.5);
        assert_eq!(p.ui.duration(), 478.5);
        assert!(p.ui.screen.timeline.selection.is_empty());
        assert_eq!(p.ui.screen.speech_result["protectedCount"], 3);
        assert_eq!(p.ui.screen.speech_result["removed"], 1.5);
        assert_eq!(p.ui.screen.speech_result["duration"], 478.5);
        assert!(p.has("speech_again") && p.ui.screen.review.is_null());
        result.push(p.ui.screen.doc["clips"].clone());
        p.apply("speech_again");
        p.ui.run_action("undo", Value::Null);
        p.drain();
        assert_eq!(p.ui.duration(), 480.);
    }
    assert_eq!(result[0], result[1]);
}

#[test]
fn review_uses_five_row_pages_seeks_selected_and_paints_red_green_at_high_zoom() {
    let mut p = narration();
    p.analysis("review", cuts(137));
    assert_eq!(p.ui.screen.review["count"], 134);
    assert!(!p.has("review_page:prev"));
    assert!(p.has("review_seek:4") && !p.has("review_seek:5"));
    p.ui.screen.timeline.zoom = 24.;
    p.draw(true);
    let t = &p.ui.screen.timeline;
    let bar = |sec: f64| t.tracks.0 + ((sec - t.scroll) * t.pps) as f32;
    let pixels = p.pixels();
    assert_eq!(Panel::rgb(&pixels, bar(1.25), t.tracks.1 + 4.), 0x4ddead);
    assert_eq!(Panel::rgb(&pixels, bar(10.25), t.tracks.1 + 4.), 0xff7a7a);
    let dot = p.hit("listen:toggle:0").r;
    assert_eq!(Panel::rgb(&pixels, dot.0 + 11., dot.y()), 0x23bc8b);
    p.apply("listen:toggle:0");
    p.draw(true);
    let t = &p.ui.screen.timeline;
    let pixels = p.pixels();
    assert_eq!(
        Panel::rgb(
            &pixels,
            t.tracks.0 + ((1.25 - t.scroll) * t.pps) as f32,
            t.tracks.1 + 4.
        ),
        0xff7a7a
    );
    assert_eq!(Panel::rgb(&pixels, dot.0 + 11., dot.y()), 0xf36670);
    for page in 1..=27 {
        p.apply("review_page:next");
        assert_eq!(p.ui.screen.review_page, page);
        assert_eq!(p.ui.screen.review["selected"], 5 * page);
        assert_eq!(p.ui.time(), (15 * page + 1) as f64);
        let count =
            p.ui.hits
                .iter()
                .filter(|h| h.id.starts_with("review_seek:"))
                .count();
        assert_eq!(count, if page == 27 { 2 } else { 5 });
    }
    assert!(!p.has("review_page:next"));
    p.apply("review_seek:136");
    assert_eq!(p.ui.time(), 409.);
    p.apply("review_page:prev");
    assert_eq!(p.ui.time(), 391.);
    p.draw(true);
    let t = &p.ui.screen.timeline;
    let px = t.tracks.0 + ((391.25 - t.scroll) * t.pps) as f32;
    let py = t.tracks.1 + 4.;
    let pixels = p.pixels();
    assert_eq!(Panel::rgb(&pixels, px, py), 0xff7a7a);
    p.ui.show_panel("speech", true);
    p.drain();
    p.draw(true);
    assert!(p.ui.screen.review.is_null());
    assert_ne!(Panel::rgb(&p.pixels(), px, py), 0xff7a7a);
}

#[test]
fn audition_buttons_pause_escape_end_and_edit_restore_original_clock() {
    let mut p = narration();
    p.analysis("review", cuts(8));
    p.ui.screen.clock = 77.;
    for (cmd, end) in [
        ("listen:before", "stop"),
        ("listen:after", "escape"),
        ("listen:after:all", "natural"),
        ("listen:after", "edit"),
    ] {
        p.apply(cmd);
        assert!(p.has("stop_listen") && p.ui.playing());
        let status = || crate::preview::preview_status(&p.ui.host, p.ui.rev()).unwrap();
        assert_eq!(status()["audition"], true);
        match end {
            "stop" => p.apply("stop_listen"),
            "escape" => p.ui.key(27),
            "natural" => {
                p.ui.host.preview.finish_generated_audition();
                p.ui.tick();
            }
            _ => {
                let next = {
                    let mut lock = p.ui.host.editor.lock().unwrap();
                    let e = lock.as_mut().unwrap();
                    e.change_caption(-1, 0., 1., "示例".into()).unwrap()
                };
                p.ui.install(next, false);
            }
        }
        p.paint();
        assert_eq!(p.ui.time(), 77.);
        assert!(!p.ui.playing() && p.ui.screen.audition_origin.is_none() && !p.has("stop_listen"));
        assert_eq!(
            crate::preview::preview_status(&p.ui.host, p.ui.rev()).unwrap()["audition"],
            false
        );
    }
}

#[test]
fn speech_opens_from_the_sidebar_or_clip_properties_only() {
    let mut p = Panel::new(|e| revise(e, |d| d["HasAudio"] = true.into()));
    p.ui.screen.timeline.selection = vec![(0, 0)];
    p.ui.screen.divider = 0.3;
    p.show("video");
    for route in ["side", "video"] {
        p.ui.screen.left = Dock::default();
        p.ui.screen.playing = true;
        unsafe {
            p.ink.rt.BeginDraw();
        }
        p.ui.draw(&p.ink, false);
        unsafe { p.ink.rt.EndDraw(None, None) }.unwrap();
        let speech = p.ui.hits.iter().filter(|h| h.id == "panel:speech");
        assert_eq!(speech.clone().count(), 2, "no duplicate timeline button");
        let r = speech
            .map(|h| h.r)
            .find(|r| match route {
                "side" => r.x() < 80.,
                _ => p.ui.screen.right.area.contains(r.x(), r.y()),
            })
            .unwrap_or_else(|| panic!("missing {route}"));
        assert_eq!(p.ui.hit(r.x(), r.y()).unwrap().id, "panel:speech");
        p.ui.down(r.x(), r.y(), false, false);
        p.ui.up(r.x(), r.y());
        p.drain();
        p.paint();
        assert_eq!(p.ui.screen.left.page, "speech");
        assert!(!p.ui.playing() && p.has("pause_options"));
    }
}

#[test]
fn inline_pause_sliders_clamp_during_drag_and_persist_only_on_leave_or_analysis() {
    let mut p = narration();
    assert_eq!(
        p.hit("slide:speech:minimum").meta,
        json!([0.30, 3., 0.01, 0.60])
    );
    assert_eq!(
        p.hit("slide:speech:keep").meta,
        json!([0.12, 0.55, 0.01, 0.22])
    );
    p.ui.numeric("speech:keep", 0.53);
    p.ui.screen.speech_result = json!({"op":"review","notice":"old"});
    let slider = p.hit("slide:speech:minimum").r;
    p.ui.down(slider.x(), slider.y(), false, false);
    p.ui.hover(slider.0 - 4., slider.y());
    p.paint();
    assert_eq!(
        p.hit("slide:speech:keep").meta,
        json!([0.12, 0.25, 0.01, 0.25])
    );
    assert!(p.ui.screen.speech_result.is_null());
    p.ui.up(slider.0 - 4., slider.y());
    p.drain();
    p.paint();
    p.ui.load_panel();
    p.drain();
    p.paint();
    assert_eq!(p.hit("slide:speech:minimum").meta[3], 0.30);
    assert_eq!(p.ui.host.prefs().unwrap().minimum_pause, 0.60);
    p.apply("pause_options");
    assert_eq!(p.ui.pop.form["minimum"], 0.30);
    p.apply("cancel");
    p.show("caption");
    let settings = p.ui.host.prefs().unwrap();
    assert_eq!((settings.minimum_pause, settings.keep_gap), (0.30, 0.25));
    p.show("speech");
    p.apply("reset:speech:minimum");
    p.apply("reset:speech:keep");
    assert_eq!(p.ui.host.prefs().unwrap().minimum_pause, 0.30);
    p.apply("speech:review");
    assert_eq!(p.ui.pop.dialog, "confirm");
    let settings = p.ui.host.prefs().unwrap();
    assert_eq!((settings.minimum_pause, settings.keep_gap), (0.60, 0.22));
    assert!(p.ui.screen.pause_edit.is_null());
    let mut p = Panel::new(|_| {});
    p.show("speech");
    assert!(!p.has("slide:speech:minimum") && !p.has("slide:speech:keep"));
}

#[test]
#[ignore = "Serial generated 640x360 TTS video and native preview worker without a sound device"]
fn native_worker_finishes_whole_audition_and_rebinds_without_a_fake_end_signal() {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap())
        .parent()
        .unwrap()
        .to_owned();
    let source = PathBuf::from(std::env::var_os("MIO_SPEECH_FIXTURE").unwrap()).join("voice.mkv");
    let mut p = Panel::new(|_| {});
    let host = std::sync::Arc::new(crate::Host {
        home: base,
        data: Some(p.ui.host.profile()),
        smoke: true,
        ..Default::default()
    });
    let mut e = crate::Editor::open(&source, &host.codecs().unwrap()).unwrap();
    let source = e.history.current();
    let (trimmed, _) = source
        .remove_ranges(&[(1., source.timeline.duration())], 0.)
        .unwrap();
    e.commit(trimmed);
    let before = e.history.current().clone();
    p.ui.screen.doc = e.session();
    p.ui.screen.caption_list = crate::captions::CaptionList::new(&p.ui.screen.doc);
    *host.editor.lock().unwrap() = Some(e);
    p.ui.host = host.clone();
    p.show("speech");
    p.analysis(
        "review",
        Analysis::Pauses(PauseResult {
            has_speech: true,
            cuts: vec![(0.3, 0.6)],
        }),
    );
    assert_eq!(p.ui.screen.review["count"], 1);
    p.ui.screen.clock = 0.9;
    p.apply("listen:after:all");
    let mut render = crate::preview::Preview::inspector_driver(host.clone());
    let start = Instant::now();
    let mut frames = 0;
    loop {
        let (_, _, playing, _) = render();
        assert!(playing);
        frames += 1;
        let status = crate::preview::preview_status(&host, p.ui.rev()).unwrap();
        assert_eq!(status["audition"], true);
        assert_eq!(status["ready"], true);
        assert!(status["error"].is_null() && status["audioError"].is_null());
        let t = num(&status["time"]);
        assert!(t < 0.3 || t >= 0.6 - 1e-7);
        p.ui.tick();
        if !p.ui.playing() {
            break;
        }
        assert_eq!(p.ui.time(), t);
        assert!(start.elapsed().as_secs() < 10);
    }
    assert!(frames >= 2);
    assert_eq!(p.ui.time(), 0.9);
    assert!(p.ui.screen.audition_origin.is_none());
    assert_eq!(
        crate::preview::preview_status(&host, p.ui.rev()).unwrap()["audition"],
        false
    );
    let (_, _, playing, _) = render();
    assert!(!playing);
    let (model, _, _) = host.preview.inspector_snapshot();
    assert!(std::sync::Arc::ptr_eq(&model, &before));
    p.paint();
    assert!(!p.has("stop_listen") && p.has("listen:after:all"));
}

#[test]
fn corrupted_vad_requires_explicit_retry_preserves_cache_and_discards_late_prompts() {
    use mio_transcription::models::SILERO;
    use std::fs;

    let mut p = Panel::new(|e| {
        revise(e, |d| {
            d["HasAudio"] = true.into();
            d["Audio"] = json!([{"Start":0.,"In":0.,"Out":3.,"Speed":1.,"Path":"test.wav","Volume":1.}]);
        })
    });
    let rev = p.ui.rev();
    let path = SILERO.path(&p.ui.host.profile());
    let corrupt = vec![0x5a; SILERO.bytes() as usize];
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &corrupt).unwrap();
    p.show("speech");
    assert_eq!(p.ui.screen.speech["vad"], true);
    for (id, key) in [
        ("speech:review", "review"),
        ("speech:cut", "cut"),
        ("duck_toggle", "duck"),
    ] {
        if key == "duck" {
            p.show("mix");
        }
        p.click(id);
        let job = p.expect_job("speech_run");
        assert_eq!(job.args["op"], key);
        let result = commands::invoke(&p.ui.host, &job.op, job.args.clone());
        assert_eq!(result.as_ref().unwrap()["vadRequired"], true);
        if key == "review" {
            p.paint();
            p.click("cancel_speech");
        }
        p.ui.finish(Answer { job, result, bytes: vec![] });
        p.paint();
        assert!(!p.ui.busy && p.rx.try_recv().is_err());
        if key == "review" {
            assert!(p.ui.pop.dialog.is_empty());
            continue;
        }
        assert_eq!(p.ui.pop.dialog, "confirm");
        assert_eq!(p.ui.pop.form["value"]["vadDownload"], key);
        assert!(strv(&p.ui.pop.form["title"]).contains("Silero VAD"));
        assert_eq!(p.ui.screen.speech["vad"], false);
        if key == "cut" {
            p.apply("cancel");
            assert!(p.ui.pop.dialog.is_empty() && p.rx.try_recv().is_err());
        } else {
            p.click("ok");
            let retry = p.expect_job("speech_run");
            assert_eq!(retry.args["op"], "duck");
            // An authorized job reaches the smoke guard. No network access.
            let result = commands::invoke(&p.ui.host, &retry.op, retry.args.clone());
            assert_eq!(result.as_ref().unwrap_err(), "自动测试仅允许模拟推理");
            p.ui.finish(Answer { job: retry, result, bytes: vec![] });
            p.paint();
            p.apply("duck_toggle");
            assert_eq!(p.ui.pop.dialog, "confirm");
            p.apply("cancel");
        }
    }
    assert_eq!(p.ui.rev(), rev);
    assert_eq!(fs::read(&path).unwrap(), corrupt);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}
