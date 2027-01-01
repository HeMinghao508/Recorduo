//! WARP hit tests with both docks open. No window messages, system input,
//! user models or outbound requests.
use super::*;
use crate::speech;
use mio_transcription::models::TINY;
use std::{fs, thread, time::Duration};

impl Panel {
    fn workspace(&mut self) {
        self.surface(|ui, board| {
            ui.editor(board, false);
        });
    }

    fn assert_locked_pages(&mut self, op: &str) {
        assert!(self.ui.busy && self.has("cancel_speech"));
        let state = |ui: &Ui| {
            (
                ui.screen.left.page.clone(),
                ui.screen.right.page.clone(),
                ui.screen.active_panel.clone(),
                ui.screen.left.y,
                ui.screen.right.y,
                ui.screen.generation,
                ui.rev(),
            )
        };
        let before = state(&self.ui);
        assert!(!before.0.is_empty() && !before.1.is_empty());
        for target in [
            "panel:speech",
            "panel:caption",
            "panel:input",
            "panel:mix",
            "panel:inset",
            "panel:speech",
            "panel:caption",
        ] {
            self.click(target);
            assert_eq!(state(&self.ui), before);
        }
        for page in [&before.0, &before.1] {
            self.click(&format!("panel_close:{page}"));
            assert_eq!(state(&self.ui), before);
        }
        for command in [
            "toggle_inspector",
            "panel:speech",
            "panel:mix",
            "speech_set:model:Small",
            "speech:recognize",
        ] {
            self.ui.run_action(command, Value::Null);
        }
        assert_eq!(state(&self.ui), before);
        assert!(self.rx.try_recv().is_err());
        let progress = speech::speech_progress(&self.ui.host);
        assert_eq!(progress["op"], op);
        assert_eq!(progress["generation"], before.5);
    }

    fn controlled_review(&mut self) {
        let job = self.expect_job("speech_run");
        assert_eq!(job.args["op"], "review");
        assert!(job.block);
        self.workspace();
        let host = self.ui.host.clone();
        let args = job.args.clone();
        // Hold the editor snapshot until the actual worker has acquired the
        // speech lease. No timings of disk reads or device access are assumed.
        let snapshot = host.editor.lock().unwrap();
        let worker_host = host.clone();
        let worker = thread::spawn(move || {
            speech::generated_analysis(
                &worker_host,
                &args,
                Analysis::Pauses(PauseResult {
                    has_speech: true,
                    cuts: vec![(1.0, 1.5), (2.0, 2.75)],
                }),
            )
        });
        let started = Instant::now();
        while speech::speech_progress(&host).is_null() {
            assert!(!worker.is_finished() && started.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        self.assert_locked_pages("review");
        drop(snapshot);
        let result = worker.join().unwrap();
        assert!(result.is_ok(), "{result:?}");
        self.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        });
        self.workspace();
        assert!(speech::speech_progress(&host).is_null());
        assert!(!self.ui.busy && self.ui.screen.progress.is_null());
    }
}

fn dual_dock() -> Panel {
    let mut p = Panel::new(|e| {
        revise(e, |m| m["HasAudio"] = true.into());
        e.change_caption(-1, 0., 0.5, "untouched".into()).unwrap();
    });
    p.show("input");
    p.show("caption");
    p
}

#[test]
fn background_download_allows_caption_edits_panel_switch_and_cancel() {
    let mut p = dual_dock();
    let host = p.ui.host.clone();
    let original = p.ui.rev();
    assert!(p.has("speech_model"));
    p.ui.screen.playing = true;
    p.click("speech:download");
    let job = p.expect_job("speech_run");
    assert_eq!(job.args["op"], "download");
    assert!(!job.block && !p.ui.busy && p.ui.playing());
    p.ui.screen.playing = false;
    let generation = p.ui.screen.generation;

    // Exercise the real lease and cancellation token with a staged transport.
    // No model file or network access, and no dependence on worker scheduling.
    let result = speech::generated_download(&host, &job.args, |report| {
        report(0.25)?;
        p.ui.screen.update_progress(speech::speech_progress(&host));
        p.paint();
        assert!(p.has("cancel_speech") && p.has("add_caption"));
        assert!(!p.has("speech:download") && !p.has("speech_model"));
        let cancel = p.hit("cancel_speech").r;
        let left = p.ui.screen.left.area.0 + 15.;
        let pixels = p.pixels();
        let y = cancel.bottom() - 1.5;
        assert_eq!(Panel::rgb(&pixels, left + 8., y), Theme::new(false).selected);
        assert_eq!(Panel::rgb(&pixels, cancel.0 - 18., y), Theme::new(false).track);
        for command in ["speech:download", "speech:verify", "speech_set:model:Small"] {
            p.ui.run_action(command, Value::Null);
        }
        assert!(p.rx.try_recv().is_err());
        assert_eq!(p.ui.screen.generation, generation);
        p.workspace();
        p.apply("panel:inset");
        assert_eq!(p.ui.screen.right.page, "inset");
        assert!(p.has("cancel_speech"));
        p.ui.screen.clock = 6.;
        p.apply("add_caption");
        p.ui.pop.input = "during download".into();
        p.apply("ok");
        assert_ne!(p.ui.rev(), original);

        report(0.75)?;
        p.ui.screen.update_progress(speech::speech_progress(&host));
        assert_eq!(p.ui.screen.left.page, "caption");
        assert!(p.rx.try_recv().is_err());
        assert_eq!(p.ui.screen.progress["progress"], 750);
        p.paint();
        p.click("cancel_speech");
        p.paint();
        assert!(!p.ui.busy && !p.has("cancel_speech"));
        assert_eq!(p.ui.screen.progress["cancelling"], true);
        report(0.8)
    });
    assert_eq!(result.as_ref().unwrap_err(), "语音任务已取消");
    let edited = p.ui.rev();
    p.ui.finish(Answer {
        job,
        result,
        bytes: vec![],
    });
    p.paint();
    assert!(!p.ui.busy && p.ui.screen.progress.is_null() && p.has("speech:download"));
    assert_eq!(p.ui.rev(), edited);
    assert_eq!(p.ui.span(2, 1).unwrap()["label"], "during download");
}

fn tiny() -> PathBuf {
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    assert_eq!(
        root.canonicalize().unwrap(),
        std::env::temp_dir().canonicalize().unwrap()
    );
    root.join("local-whisper.bin")
}

#[test]
#[ignore = "Requires a checked Tiny copy in an isolated TEMP directory"]
fn validation_keeps_rails_available_and_review_still_locks_them() {
    let mut p = dual_dock();
    let rev = p.ui.rev();
    let cache = TINY.path(&p.ui.host.profile());
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::copy(tiny(), cache).unwrap();
    for cancel in [true, false] {
        p.apply("panel_close:caption");
        p.ui.show_panel("caption", false);
        p.finish_option();
        let job = p.expect_job("speech_run");
        assert_eq!(job.args["op"], "verify");
        assert!(!job.block && !p.ui.busy && p.has("cancel_speech"));
        p.workspace();
        p.apply("panel:inset");
        assert_eq!(p.ui.screen.right.page, "inset");
        p.workspace();
        p.apply("panel:input");
        if cancel {
            p.click("cancel_speech");
            assert_eq!(p.ui.screen.progress["cancelling"], true);
        }
        let result = commands::invoke(&p.ui.host, &job.op, job.args.clone());
        if cancel {
            assert_eq!(result.as_ref().unwrap_err(), "语音任务已取消");
        } else {
            assert_eq!(result.as_ref().unwrap()["valid"], true);
        }
        p.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        });
        p.workspace();
        assert!(!p.ui.busy && p.ui.screen.progress.is_null());
        assert_eq!(p.has("speech:recognize"), !cancel);
        assert!(p.has("speech_model"));
        assert_eq!(p.ui.screen.speech["valid"] == true, !cancel);
        assert!(p.ui.screen.speech_result.is_null());
    }
    p.apply("panel:speech");
    assert!(!p.has("speech_model"));
    assert_eq!(p.ui.screen.right.page, "input");
    p.ui.start_speech("review");
    p.controlled_review();
    assert_eq!(p.ui.screen.review["count"], 2);
    let valid = |p: &Panel| {
        speech::review::speech_review(&p.ui.host, rev, "matches".into(), None, 0.).unwrap()["valid"]
            == true
    };
    for page in ["inset", "input", "mix", "input"] {
        p.click(&format!("panel:{page}"));
        p.drain();
        p.workspace();
        assert_eq!(p.ui.screen.right.page, page);
        assert_eq!(p.ui.screen.left.page, "speech");
        assert_eq!(p.ui.screen.active_panel, page);
        assert_eq!(p.ui.screen.review["count"], 2);
        assert!(valid(&p));
    }
    for page in ["caption", "speech", "caption"] {
        p.click(&format!("panel:{page}"));
        if page == "caption" {
            p.finish_option();
            p.verify(true);
        } else {
            p.drain();
        }
        p.workspace();
        assert_eq!(p.ui.screen.left.page, page);
        assert_eq!(p.ui.screen.right.page, "input");
        assert_eq!(p.ui.screen.active_panel, page);
        assert!(p.ui.screen.review.is_null() && !valid(&p));
    }
    assert_eq!(p.ui.rev(), rev);
    assert_eq!(p.ui.span(2, 0).unwrap()["label"], "untouched");
}

#[test]
#[ignore = "Drives the UI with the measured receiver events and a private Tiny fixture"]
fn background_download_keeps_editor_available_across_interruption_cancel_and_retry() {
    use std::sync::mpsc::sync_channel;
    let mut p = dual_dock();
    let original = p.ui.rev();
    let host = p.ui.host.clone();
    let cache = TINY.path(&host.profile());
    assert!(p.has("speech_model"));
    let mut previous = 0;
    // Reproduce the production receiver's progress trace for the early EOF,
    // cancellation and verified full transfer. Only the transport is staged.
    for final_step in [24, 33, 100] {
        assert!(!p.ui.busy && p.has("speech:download"));
        p.click("speech:download");
        let job = p.expect_job("speech_run");
        assert_eq!(job.args["op"], "download");
        assert!(!job.block && !p.ui.busy);
        let generation = p.ui.screen.generation;
        assert_eq!(generation, previous + 1);
        previous = generation;
        p.workspace();
        let (notify, events) = sync_channel(0);
        let (resume, gate) = sync_channel(0);
        let args = job.args.clone();
        let h = host.clone();
        let target = cache.clone();
        let worker = thread::spawn(move || {
            speech::generated_download(&h, &args, |report| {
                for step in 1..=final_step {
                    if step == 100 {
                        fs::create_dir_all(target.parent().unwrap()).unwrap();
                        fs::copy(tiny(), &target).unwrap();
                    }
                    let part = step as f64 / 100.;
                    report(part)?;
                    notify.send(step).unwrap();
                    gate.recv_timeout(Duration::from_secs(10)).unwrap();
                    report(part)?;
                }
                if final_step == 24 {
                    return Err("Tiny 模型校验失败".into());
                }
                Ok(())
            })
        });
        let mut previous_value = 0;
        for step in 1..=final_step {
            assert_eq!(events.recv_timeout(Duration::from_secs(10)).unwrap(), step);
            let progress = speech::speech_progress(&host);
            p.ui.screen.update_progress(progress);
            let value = p.ui.screen.progress["progress"].as_u64().unwrap();
            assert_eq!(
                value,
                ((step as f64 / 100. * 1000.).floor() as u64).min(999)
            );
            assert!(value > previous_value);
            previous_value = value;
            if step == final_step {
                p.workspace();
                assert!(!p.ui.busy && p.has("cancel_speech"));
                let cancel = p.hit("cancel_speech").r;
                let pixels = p.pixels();
                let y = cancel.bottom() - 1.5;
                assert_eq!(
                    Panel::rgb(&pixels, p.ui.screen.left.area.0 + 23., y),
                    Theme::new(false).selected
                );
                assert_eq!(
                    Panel::rgb(&pixels, cancel.0 - 18., y),
                    if step == 100 {
                        Theme::new(false).selected
                    } else {
                        Theme::new(false).track
                    }
                );
                let conflict = commands::invoke(
                    &host,
                    "speech_run",
                    json!({
                        "op":"verify","revision":original,"head":0.,"generation":generation+50
                    }),
                );
                assert_eq!(conflict.unwrap_err(), "请等待当前语音任务结束");
                if final_step == 33 {
                    p.click("cancel_speech");
                    p.workspace();
                    assert!(!p.has("cancel_speech") && !p.ui.busy);
                    assert_eq!(p.ui.screen.progress["cancelling"], true);
                }
            }
            resume.send(()).unwrap();
        }
        let result = worker.join().unwrap();
        match final_step {
            24 => assert_eq!(result.as_ref().unwrap_err(), "Tiny 模型校验失败"),
            33 => assert_eq!(result.as_ref().unwrap_err(), "语音任务已取消"),
            _ => assert_eq!(result.as_ref().unwrap()["valid"], true),
        }
        p.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        });
        p.paint();
        assert!(speech::speech_progress(&host).is_null());
        assert!(!p.ui.busy && p.ui.screen.progress.is_null());
        assert_eq!(p.ui.rev(), original);
        assert_eq!(p.ui.span(2, 0).unwrap()["label"], "untouched");
        assert_eq!(p.has("speech:recognize"), final_step == 100);
        assert_eq!(cache.exists(), final_step == 100);
        if final_step == 33 {
            assert!(p.ui.pop.toast.contains("已取消"));
            assert!(strv(&p.ui.screen.speech_result["message"]).contains("已取消模型下载"));
        }
    }
    assert_eq!(p.ui.screen.speech["cached"], true);
    assert_eq!(p.ui.screen.speech["valid"], true);
    assert_eq!(p.ui.screen.speech["model"], "Tiny");
}
