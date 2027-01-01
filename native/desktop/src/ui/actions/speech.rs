//! Native speech commands and transitions. Keep panel state outside the
//! model so that selection and appearance edits never restart verification.
use super::*;

impl Studio {
    pub(in crate::ui) fn blocking_speech(&self) -> bool {
        self.progress.is_object() && !crate::speech::model_task(strv(&self.progress["op"]))
    }

    pub(in crate::ui) fn update_progress(&mut self, next: Value) -> bool {
        let p = &mut self.progress;
        if p["generation"] != self.generation
            || next["generation"] != self.generation
            || p["op"] != next["op"]
            || p["cancelling"] == true
        {
            return false;
        }
        let previous = p["progress"].as_u64().unwrap_or(0);
        let value = next["progress"].as_u64().unwrap_or(0).min(999);
        if value <= previous {
            return false;
        }
        p["progress"] = json!(value);
        previous / 10 != value / 10 || p["op"] == "recognize"
    }

    pub(in crate::ui) fn refresh_speech(&mut self, args: &Value, mut incoming: Value) -> bool {
        // A delayed read must not restart a task cancelled after this page opened.
        let verify = self.left.page == "caption" && !self.progress.is_object()
            && (args["op"] == "model" || args["checkModel"] == self.generation);
        if incoming["cached"] == true
            && incoming["model"] == self.speech["model"]
            && incoming["file"] == self.speech["file"]
            && !verify
        {
            incoming["valid"] = self.speech["valid"].take();
        }
        self.speech = incoming;
        verify && self.speech["cached"] == true
    }
}

impl Ui {
    pub(super) fn speech_model_menu(&mut self) {
        let speech = &self.screen.speech;
        let mut options = Vec::with_capacity(4);
        for (i, (model, hint)) in [("Tiny", "快速|Fast"), ("Small", "高精度|Accurate")].into_iter().enumerate() {
            let item = &speech["catalog"][i];
            let status = if item["cached"] == true { "已缓存|Cached" } else { "未下载|Not downloaded" };
            let label = format!("{model} · {} · {} · {}", self.text(hint), strv(&item["size"]), self.text(status));
            options.push((label, format!("speech_set:model:{model}"), json!(model)));
        }
        let mut local = self.text("本地文件…|Local file…").to_owned();
        if speech["model"] == "Local" && let Some(file) = speech["file"].as_str().filter(|s| !s.is_empty()) {
            local.push_str(" · ");
            local.push_str(file);
        }
        options.push((local, "speech_set:model:Local".into(), json!("Local")));
        if speech["cached"] == true {
            options.push(choice("校验模型|Verify model", "speech:verify"));
        }
        self.menu("speech_model", options);
    }

    pub(in crate::ui) fn close_review(&mut self) {
        self.pause();
        self.screen.review = Value::Null;
        self.screen.review_page = 0;
        self.screen.left.y = 0.;
        let _ = crate::speech::review::speech_review(
            &self.host,
            self.rev(),
            "close".into(),
            None,
            self.time(),
        );
    }

    pub(in crate::ui) fn confirm_vad(&mut self, key: &str, repair: bool) {
        let size = strv(&self.screen.speech["vadSize"]);
        let question = if repair {
            self.text("重新下载 Silero VAD（{size}）？|Redownload Silero VAD ({size})?").replace("{size}",size)
        } else {
            self.text("下载 Silero VAD（{size}）？|Download Silero VAD ({size})?").replace("{size}",size)
        };
        self.confirm(
            &question,
            &format!("speech:{key}"),
            json!({"vadDownload":key,"revision":self.rev()}),
        );
    }

    pub(in crate::ui) fn start_speech(&mut self, key: &str) {
        self.start_speech_request(key, false)
    }

    pub(super) fn start_speech_request(&mut self, key: &str, approved: bool) {
        if self.busy || self.screen.progress.is_object() {
            return;
        }
        let block = !crate::speech::model_task(key);
        if block {
            self.pause();
        }
        let generation = self.screen.generation.wrapping_add(1).max(1);
        self.screen.generation = generation;
        self.screen.speech_result = Value::Null;
        self.screen.progress = json!({"op":key,"generation":generation,"progress":0});
        if key == "duck" {
            self.screen.right.y = 0.;
        } else {
            self.screen.left.y = 0.;
        }
        if approved {
            self.host.speech.queue_task(generation, Some((key, self.rev())));
        } else {
            self.host.speech.queue(generation);
        }
        if !self.try_submit(
            "speech_run",
            json!({"op":key,"generation":generation,"revision":self.rev(),"head":self.time()}),
            block,
        ) {
            self.host.speech.unqueue(generation);
            self.screen.progress = Value::Null;
        }
    }

    pub(in crate::ui) fn cancel_speech(&mut self) {
        if self.screen.progress["generation"] != self.screen.generation
            || self.screen.progress["cancelling"] == true
        {
            return;
        }
        self.screen.progress["cancelling"] = true.into();
        self.host.speech.cancel(Some(self.screen.generation));
        self.dirty = true;
    }

    pub(in crate::ui) fn reveal_caption(&mut self, i: usize) {
        let Some(cue) = self.span(2, i) else {
            return;
        };
        let time = num(&cue["start"]);
        self.pause();
        self.choose(2, i, false, false);
        if self.screen.left.page != "caption" {
            self.show_panel("caption", false);
        }
        self.seek(time, false);
        self.follow_clock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_or_invalid_progress_never_hides_or_rewinds_active_job() {
        let mut s = Studio {
            generation: 12,
            progress: json!({"op":"review","generation":12,"progress":240}),
            ..Default::default()
        };
        for v in [
            Value::Null,
            json!({"op":"review","generation":11,"progress":980}),
            json!({"op":"verify","generation":12,"progress":890}),
            json!({"op":"review","generation":12,"progress":230}),
        ] {
            s.update_progress(v);
            assert_eq!(s.progress["progress"], 240);
        }
        s.update_progress(json!({"op":"review","generation":12,"progress":712}));
        s.progress["cancelling"] = true.into();
        s.update_progress(json!({"op":"review","generation":12,"progress":900}));
        assert_eq!(s.progress["progress"], 712);
    }
    #[test]
    fn caption_entry_and_model_selection_revalidate_once_without_restarting_cancelled_tasks() {
        let old = json!({"model":"Local","file":"test.bin","valid":true,"cached":true});
        let mut s = Studio {
            speech: old.clone(),
            ..Default::default()
        };
        let incoming = json!({"model":"Local","file":"test.bin","cached":true});
        let entry = json!({"op":"read","checkModel":s.generation});
        assert!(!s.refresh_speech(&entry, incoming.clone()));
        s.left.set("caption");
        assert!(!s.refresh_speech(&json!({"op":"read"}), incoming.clone()));
        assert!(!s.refresh_speech(&json!({"op":"language"}), incoming.clone()));
        assert_eq!(s.speech["valid"], true);
        for args in [&entry, &json!({"op":"model"})] {
            s.speech = old.clone();
            assert!(s.refresh_speech(args, incoming.clone()));
            assert!(s.speech["valid"].is_null());
        }
        s.generation += 1;
        assert!(!s.refresh_speech(&entry, incoming.clone()));
        assert!(!s.refresh_speech(&json!({"op":"read"}), incoming));
        s.speech = old;
        assert!(!s.refresh_speech(
            &json!({"op":"read"}),
            json!({"model":"Local","file":"test.bin","cached":false})
        ));
        assert!(s.speech["valid"].is_null());
    }
}
