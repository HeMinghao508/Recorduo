use super::*;
use crate::movie::{TEST_PICKER, export_status};
use std::{fs, sync::Arc};

impl Panel {
    fn open_export(&mut self) {
        self.ui.run_action("export", Value::Null);
        self.paint();
        assert_eq!(self.ui.pop.dialog, "export");
        assert!(self.has("ok") && self.has("dialog_close") && !self.ui.playing());
    }
    fn set_export(&mut self, key: &str, choices: Value, index: usize) {
        let prefix = format!("out_set:{key}:");
        let group = |p: &Panel| {
            p.ui.hits
                .iter()
                .filter(|hit| hit.id.starts_with(&prefix))
                .map(|hit| (hit.id.clone(), hit.meta.clone(), hit.checked))
                .collect::<Vec<_>>()
        };
        let before = group(self);
        assert_eq!(
            Value::Array(before.iter().map(|h| h.1.clone()).collect()),
            choices
        );
        assert_eq!(before.iter().filter(|h| h.2).count(), 1);
        assert_eq!(
            before.iter().find(|h| h.2).unwrap().1,
            self.ui.pop.form[key]
        );
        self.apply(&before[index].0);
        assert!(self.ui.pop.menu.is_empty());
        assert!(group(self)[index].2);
        assert_eq!(self.ui.pop.form[key], choices[index]);
    }
    fn export_to(&mut self, path: Option<PathBuf>, change: bool) -> Result<Value, String> {
        let name = format!(
            "{} - Recorduo.{}",
            strv(&self.ui.screen.doc["title"]),
            strv(&self.ui.pop.form["format"])
        );
        let host = self.ui.host.clone();
        let format = self.ui.pop.form["format"].clone();
        assert!(TEST_PICKER.take().is_none());
        TEST_PICKER.set(Some(Box::new(move |ext, suggested| {
            assert_eq!(ext, format);
            assert_eq!(suggested, name);
            if change {
                host.editor
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .change_caption(-1, 0., 0.1, "edit while choosing a destination".into())
                    .unwrap();
            }
            path
        })));
        self.click("ok");
        let job = self.expect_job("export_start");
        assert!(self.ui.busy);
        let result = commands::invoke(&self.ui.host, &job.op, job.args.clone());
        assert!(TEST_PICKER.take().is_none());
        self.ui.finish(Answer {
            job,
            result: result.clone(),
            bytes: vec![],
        });
        self.paint();
        result
    }
    fn export_proof(&self, name: &str) {
        if let Some(dir) = std::env::var_os("MIO_EXPORT_PROOF") {
            let card = self.hit("dialog_title").r;
            let top = (card.1 - 8.).max(0.) as usize;
            let left = (card.0 - 8.).max(0.) as usize;
            let height = H - 2 * top;
            let width = W - 2 * left;
            crate::verify::observe::save(
                &PathBuf::from(dir).join(name),
                &self.pixels()[(top * W + left) * 4..],
                width,
                height,
                W * 4,
            )
            .unwrap();
        }
    }

    fn summary(&self) -> Vec<u8> {
        let data = self.pixels();
        let card = self.hit("dialog_title").r;
        let x = (card.0 + 20.) as usize * 4;
        let end = (card.right() - 20.) as usize * 4;
        let y = (card.1 + 61.) as usize;
        (y..y + 64)
            .flat_map(|row| {
                let at = row * W * 4;
                data[at + x..at + end].iter().copied()
            })
            .collect()
    }
}

#[test]
fn native_export_menus_checkmarks_summary_format_defaults_and_cancel_destination() {
    let mut p = Panel::new(|_| {});
    p.ui.screen.playing = true;
    p.open_export();
    assert!(!p.has("export:captions"));
    assert_eq!(p.ui.pop.form["fps"], 60);
    p.apply("dialog_close");
    assert!(p.ui.pop.dialog.is_empty());
    let mut p = Panel::new(|e| {
        e.change_caption(-1, 0., 2., "caption".into()).unwrap();
    });
    p.ui.screen.doc["fps"] = 45.into();
    p.open_export();
    for (key, expected) in [
        ("format", json!("mp4")),
        ("fps", json!(30)),
        ("shortEdge", json!(1080)),
        ("quality", json!("standard")),
        ("hardware", json!(true)),
        ("captions", json!(true)),
        ("nvenc", json!(false)),
    ] {
        assert_eq!(p.ui.pop.form[key], expected);
    }
    p.export_proof("export-settings.png");
    let original = p.summary();
    p.apply("dialog_close");
    let divisor = if p.ui.screen.quality["divisor"] == 4 {
        2
    } else {
        4
    };
    p.ui.run_action("quality_set:divisor", json!(divisor));
    p.drain();
    assert_eq!(p.ui.screen.quality["divisor"], divisor);
    // The previous click left the pointer on the close button. Its tooltip
    // overlaps the top-right of the parameter card after the dialog reopens.
    p.ui.pt.hover.clear();
    p.open_export();
    assert!(p.summary() == original, "preview resolution changed the export summary");
    p.set_export("shortEdge", json!([720, 1080, 1440, 2160]), 3);
    assert!(p.summary() != original, "resolution control did not update the summary");
    p.set_export("fps", json!([24, 25, 30, 50, 60]), 3);
    p.set_export("quality", json!(["small", "standard", "high"]), 2);
    p.apply("export:nvenc");
    assert_eq!(p.ui.pop.form["nvenc"], true);
    p.apply("export:hardware");
    assert!(!p.has("export:nvenc") && p.ui.pop.form["nvenc"] == false);
    p.apply("export:hardware");
    p.apply("export:captions");
    assert_eq!(p.ui.pop.form["captions"], false);
    let request = p.ui.pop.form.clone();
    assert_eq!(p.export_to(None, false).unwrap(), Value::Null);
    assert_eq!(p.ui.pop.form, request);
    assert_eq!(p.ui.pop.dialog, "export");
    p.set_export("format", json!(["mp4", "gif"]), 1);
    assert_eq!(p.ui.pop.form["shortEdge"], 480);
    assert_eq!(p.ui.pop.form["fps"], 15);
    assert!(
        p.has("export:captions")
            && !p.has("out_set:quality:standard")
            && !p.has("export:hardware")
            && !p.has("export:nvenc")
    );
    assert_eq!(p.ui.pop.form["captions"], false);
    p.set_export("shortEdge", json!([360, 480, 720, 1080]), 0);
    p.set_export("fps", json!([10, 12, 15, 20, 24]), 4);
    p.click("ok");
    let job = p.expect_job("export_start");
    for key in ["hardware", "nvenc", "captions"] {
        assert_eq!(job.args[key], false);
    }
    p.ui.finish(Answer {
        job,
        result: Ok(Value::Null),
        bytes: vec![],
    });
    p.paint();
    p.set_export("format", json!(["mp4", "gif"]), 0);
    assert_eq!(p.ui.pop.form["shortEdge"], 1080);
    assert_eq!(p.ui.pop.form["fps"], 30);
    assert!(p.has("out_set:quality:standard") && p.has("export:hardware"));
    let dest = p.ui.host.home.join("keep.mp4");
    fs::write(&dest, b"prior").unwrap();
    let err = p.export_to(Some(dest.clone()), true).unwrap_err();
    assert_eq!(err, "导出工程已更改");
    assert_eq!(p.ui.status_error, err);
    assert_eq!(fs::read(&dest).unwrap(), b"prior");
    assert_ne!(export_status(&p.ui.host)["state"], "running");
    assert!(crate::movie::reveal_export(&p.ui.host).is_err());
}

#[test]
fn modal_progress_fill_long_error_and_path_pages_are_navigable() {
    let mut p = Panel::new(|_| {});
    p.ui.dialog("progress", Value::Null);
    p.ui.update_export(
        json!({"state":"running","progress":0.375,"stage":"rendering",
        "elapsedMs":71236,"width":1920,"height":1080,"fps":60,"format":"mp4",
        "quality":"high","encoder":"h264_nvenc"}),
    );
    p.paint();
    p.export_proof("export-progress.png");
    let pixels = p.pixels();
    let card = p.hit("dialog_title").r;
    let y = card.1 + 149.;
    let x = card.0 + 20.;
    let theme = Theme::new(false);
    assert_eq!(Panel::rgb(&pixels, x + 146., y), theme.selected);
    assert_eq!(Panel::rgb(&pixels, x + 154., y), theme.control);
    assert!(p.has("ok") && !p.has("cancel"));
    for state in ["error", "done"] {
        let text = format!("{}result.gif", "很长的路径/".repeat(36));
        let mut status = json!({"state":state,"progress":0.375,"width":1920,"height":1080,
            "fps":60,"format":"mp4","elapsedMs":75634,"quality":"high","encoder":"h264_nvenc"});
        status[if state == "error" { "error" } else { "path" }] = json!(text);
        p.ui.dialog("progress", Value::Null);
        p.ui.update_export(status);
        p.paint();
        assert_eq!(p.hit("path_next").tip, text);
        assert_eq!(p.has("cancel"), state == "done");
        assert!(!p.has("path_back"));
        while p.has("path_next") {
            p.apply("path_next");
            assert!(p.ui.pop.page < 30);
        }
        assert!(p.has("path_back"));
        p.apply("path_back");
        assert!(p.has("path_next"));
        if state == "done" {
            let pixels = p.pixels();
            assert_eq!(
                Panel::rgb(&pixels, x + 394., p.hit("dialog_title").r.1 + 149.),
                theme.selected
            );
            p.click("ok");
            assert!(p.ui.pop.dialog.is_empty());
            assert_eq!(p.expect_job("reveal_export").args, Value::Null);
        } else {
            p.apply("ok");
            assert!(p.ui.pop.dialog.is_empty());
        }
    }
}

#[test]
#[ignore = "Serial native export using the bundled Tour in a private output directory"]
fn tour_export_button_escape_close_wait_for_worker_preserve_target_then_retry() {
    let mut p = Panel::new(|_| {});
    let out = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("ui-export");
    fs::create_dir(&out).unwrap();
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap())
        .parent()
        .unwrap()
        .to_owned();
    let tour = PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.recorduo");
    let host = Arc::new(crate::Host {
        home: base,
        data: Some(p.ui.host.profile()),
        smoke: true,
        ..Default::default()
    });
    let editor = crate::Editor::open(&tour, &host.codecs().unwrap()).unwrap();
    p.ui.screen.doc = editor.session();
    p.ui.screen.caption_list = crate::captions::CaptionList::new(&p.ui.screen.doc);
    *host.editor.lock().unwrap() = Some(editor);
    p.ui.host = host;
    let dest = out.join("keep.mp4");
    fs::write(&dest, b"previous export").unwrap();
    for route in ["button", "escape", "close", "retry"] {
        if route == "retry" {
            let mut editor = p.ui.host.editor.lock().unwrap();
            let e = editor.as_mut().unwrap();
            let model = e.history.current();
            let trimmed = model
                .remove_ranges(&[(0.2, model.timeline.duration())], 0.)
                .unwrap()
                .0;
            e.commit(trimmed);
            p.ui.screen.doc = e.session();
            p.ui.screen.caption_list = crate::captions::CaptionList::new(&p.ui.screen.doc);
        }
        p.open_export();
        p.set_export("shortEdge", json!([720, 1080, 1440, 2160]), 0);
        p.set_export("fps", json!([24, 25, 30, 50, 60]), 0);
        p.apply("export:hardware");
        assert_eq!(p.export_to(Some(dest.clone()), false).unwrap(), true);
        assert_eq!(p.ui.pop.dialog, "progress");
        assert_eq!(p.ui.screen.exporting["state"], "running");
        if route != "retry" {
            match route {
                "button" => p.click("ok"),
                "escape" => {
                    p.ui.key(27);
                }
                "close" => p.ui.close_request(),
                _ => unreachable!(),
            }
            assert!(p.ui.pop.form["cancelling"] == true && !p.ui.exit);
            p.paint();
            assert_eq!(p.ui.pop.dialog, "progress");
            assert!(!p.has("ok") && !p.has("cancel"));
            p.ui.close_request();
            assert!(!p.ui.exit);
        }
        let start = Instant::now();
        let mut previous = 0.;
        loop {
            let status = export_status(&p.ui.host);
            let f = num(&status["progress"]);
            assert!(f >= previous && f <= 1.);
            previous = f;
            let running = status["state"] == "running";
            p.ui.update_export(status);
            if !running {
                break;
            }
            assert!(start.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        p.ui.host.movie.join();
        p.paint();
        let v = &p.ui.screen.exporting;
        if route == "retry" {
            assert_eq!(v["state"], "done", "{v}");
            assert_eq!(v["path"], json!(dest));
            assert_eq!(v["report"]["frames"], 5);
            assert_eq!(v["progress"], 1.);
            assert!(p.has("ok") && p.has("cancel"));
            let info = p.ui.host.codecs().unwrap().probe(&dest).unwrap();
            assert_eq!(info.width.min(info.height), 720);
            assert!((info.duration - 0.2).abs() < 1. / 24.);
            p.apply("cancel");
        } else {
            assert_eq!(v["state"], "cancelled", "{v}");
            assert!(v["path"].is_null() && v["report"].is_null());
            assert_eq!(fs::read(&dest).unwrap(), b"previous export");
            assert!(p.ui.pop.toast.contains("已取消导出"));
        }
        assert!(p.ui.pop.dialog.is_empty() && !p.ui.exit);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
        assert!(p.rx.try_recv().is_err());
    }
}
