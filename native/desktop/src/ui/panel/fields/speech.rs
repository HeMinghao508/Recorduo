use super::*;

fn recognized_seconds(progress: &Value, duration: f64) -> Option<f64> {
    let step = progress["progress"].as_u64()?;
    (progress["op"] == "recognize" && step >= 150 && duration.is_finite())
        .then(|| duration.max(0.) * (step.min(1000) - 150) as f64 / 850.)
}
fn model_state(cached: bool, valid: &Value) -> &'static str {
    if !cached {
        "未下载|Not downloaded"
    } else if valid == true {
        "可用|Ready"
    } else if valid == false {
        "校验失败|Invalid file"
    } else {
        "已缓存|Cached"
    }
}
fn review_page(count: usize, page: usize) -> std::ops::Range<usize> {
    let start = page.min(count.saturating_sub(1) / 5) * 5;
    start..(start + 5).min(count)
}
impl Fields<'_, '_> {
    pub(in crate::ui) fn activity(&mut self) {
        let state = &self.ui.screen;
        let p = &state.progress;
        let channel = if p.is_object() {
            &p["op"]
        } else {
            &state.speech_result["channel"]
        };
        let page = match strv(channel) {
            "duck" => "mix",
            "review" | "cut" => "speech",
            _ => "caption",
        };
        if self.page != page {
            return;
        }
        if !p.is_object() {
            if let Some(message) = state.speech_result["message"].as_str() {
                self.note(message);
            }
            return;
        }
        if let Some((title, pct)) = crate::ui::actions::speech_meter(p, state.generation) {
            let stopping = flag(&p["cancelling"]);
            let title = if stopping {
                "正在取消…|Cancelling…"
            } else {
                title
            };
            let title = tr(title, self.b.lang);
            if page == "caption" {
                let row = self.line(28.);
                let cancel = R(row.right() - 52., row.1, 52., row.3);
                let width = cancel.0 - row.0 - 10.;
                let mut label = title.to_owned();
                if let Some(done) = recognized_seconds(p, self.ui.duration()) {
                    let timed = format!("{title}  {} / {}", clock(done), clock(self.ui.duration()));
                    if self.b.k.text_width(&timed, 11.5, false) < width - 40. {
                        label = timed;
                    }
                }
                self.b.txt(
                    R(row.0, row.1, width - 40., 22.),
                    &label,
                    11.5,
                    false,
                    0,
                    self.b.t.muted,
                );
                self.b.rolling_text(
                    "roll:speech:progress",
                    R(row.0 + width - 40., row.1, 40., 22.),
                    &format!("{pct}%"),
                    pct as f64,
                    11.5,
                    false,
                    2,
                    self.b.t.muted,
                );
                let bar = R(row.0, row.bottom() - 3., width, 3.);
                self.progress_track(bar, pct as f32);
                self.b.button(
                    cancel,
                    if stopping { "" } else { "cancel_speech" },
                    "取消|Cancel",
                    1,
                    "取消任务|Cancel task",
                    Value::Null,
                );
                return;
            }
            let caption = format!("{title}    {pct}%");
            // Keep wrapped labels on the existing note layout in narrow locales.
            if self.b.k.text_width(&format!("{title}    100%"), 12., false) <= self.w {
                let row = self.line(22.);
                self.b.rolling_text(
                    "roll:speech:progress",
                    row,
                    &caption,
                    pct as f64,
                    12.,
                    false,
                    0,
                    self.b.t.muted,
                );
            } else {
                self.note(&caption);
            }
            let r = self.line(8.);
            self.progress_track(r, pct as f32);
            self.action(
                if stopping { "" } else { "cancel_speech" },
                "取消任务|Cancel task",
                1,
            );
        }
    }

    fn progress_track(&mut self, bar: R, percent: f32) {
        let radius = bar.3 * 0.5;
        self.b.k.rect(bar, self.b.t.track, self.b.opacity, radius);
        self.b.k.rect(
            R(bar.0, bar.1, bar.2 * percent / 100., bar.3),
            self.b.t.selected,
            self.b.opacity,
            radius,
        );
    }

    pub(super) fn recognition(&mut self) {
        let state = &self.ui.screen;
        self.activity();
        if state.progress.is_object() {
            return;
        }

        let a = &state.speech;
        let row = self.line(28.);
        let cached = flag(&a["cached"]);
        let local = a["model"] == "Local";
        let (op, action, tip) = if cached && a["valid"] == true {
            (
                "speech:recognize",
                "生成字幕|Generate captions",
                "本机识别混音，替换字幕可撤销。|Transcribe this mix. Undo to restore.",
            )
        } else if local {
            (
                "speech_set:model:reselect",
                "重新选择文件|Locate file",
                "选择可信的 GGML 模型|Choose a trusted GGML file",
            )
        } else {
            (
                "speech:download",
                if cached {
                    "重新下载|Download again"
                } else {
                    "下载|Download"
                },
                "从 Hugging Face 下载，本机识别。|Hugging Face model. Local processing.",
            )
        };
        let width = (self.b.k.text_width(tr(action, self.b.lang), 13., true) + 24.)
            .max(row.2 * 0.32)
            .min(row.2 * 0.56);
        let model_r = R(row.0, row.1, row.2 - width - 6., row.3);
        let label = if local {
            tr("本地文件…|Local file…", self.b.lang)
        } else {
            a["model"].as_str().unwrap_or("…")
        };
        let status = if local && !cached {
            "未找到文件|File missing"
        } else {
            model_state(cached, &a["valid"])
        };
        let detail = if !cached && !local {
            strv(&a["size"])
        } else {
            tr(status, self.b.lang)
        };
        let model = format!("{label} · {detail}");
        let text = if self.b.k.text_width(&model, 13., false) + 32. <= model_r.2 {
            format!("{model}   ⌄")
        } else {
            format!("{label}   ⌄")
        };
        let hint = format!(
            "{} · {} · {}",
            tr("语音模型|Speech model", self.b.lang),
            if local { strv(&a["file"]) } else { label },
            tr(status, self.b.lang)
        );
        self.b
            .button(model_r, "speech_model", &text, 1, &hint, Value::Null);
        self.b.button(
            R(row.right() - width, row.1, width, row.3),
            op,
            action,
            2,
            tip,
            if local && op == "speech_set:model:reselect" {
                json!("Local")
            } else {
                Value::Null
            },
        );
        let segment = self.segments(28., 3);
        for (i, (lang, label)) in [("auto", "自动|Auto"), ("zh", "中文"), ("en", "English")]
            .into_iter()
            .enumerate()
        {
            self.b.button(
                segment(i),
                &format!("speech_set:language:{lang}"),
                label,
                if a["language"] == lang { 2 } else { 0 },
                "语音语言|Spoken language",
                json!(lang),
            );
            let id = format!("speech_set:language:{lang}");
            self.b.name(&id, label, crate::ui::access::Kind::Choice);
            if let Some(hit) = self.b.hits.last_mut().filter(|h| h.id == id) {
                hit.checked = a["language"] == lang;
            }
        }
        if state.speech_result["op"] == "recognize" && state.speech_result["count"] == 0 {
            self.note("未识别到人声，已保留原字幕。|No speech. Captions unchanged.")
        }
    }
    pub(super) fn speech_cuts(&mut self) {
        let state = &self.ui.screen;
        self.activity();
        if state.review["cuts"].is_array() {
            self.review();
            return;
        }
        if matches!(strv(&state.speech_result["op"]), "apply" | "cut") {
            let count = state.speech_result["protectedCount"].as_u64().unwrap_or(0);
            self.heading("已完成剪辑|Edits applied");
            let removed = clock(num(&state.speech_result["removed"]));
            let duration = clock(num(&state.speech_result["duration"]));
            self.note(
                &self
                    .b
                    .lang
                    .text("缩短 {removed} · 成片 {duration}|Removed {removed} · Final {duration}")
                    .replace("{removed}", &removed)
                    .replace("{duration}", &duration),
            );
            self.note(
                &self
                    .b
                    .lang
                    .text(
                        "已保护 {count} 处操作，可一次撤销。|{count} protected. Undo in one step.",
                    )
                    .replace("{count}", &count.to_string()),
            );
            self.action("speech_again", "返回口播设置|Back to settings", 1);
            return;
        }
        let a = &state.speech;
        let voice = flag(&a["voice"]);
        self.heading(if !voice {
            "没有可分析的人声轨道|No source audio"
        } else if flag(&a["mic"]) {
            "麦克风 · 全片|Microphone · full timeline"
        } else {
            "视频原声 · 全片|Video audio · full timeline"
        });
        if voice {
            self.note("默认保留含点击、拖拽或输入的停顿。|Keep pauses with recorded actions.");
            self.note("可一次撤销。|Undo the cuts in one step.");
        } else {
            self.note("请使用带原声或麦克风分轨的视频。|Use video with sound or a mic track.");
        }
        let timing = state.pause_settings();
        let minimum = num(&timing["minimum"]).clamp(0.30, 3.);
        let gap = mio_core::preferences::Preferences::gap_limit(minimum);
        let start = self.b.hits.len();
        let opacity = self.b.opacity;
        if !voice || self.ui.busy {
            self.b.opacity *= 0.48;
        }
        self.number("最短停顿|Minimum pause", "minimum", timing, 0.30, 3., 0.01);
        self.number("保留间隔|Keep gap", "keep", timing, 0.12, gap, 0.01);
        self.action("pause_options", "停顿设置|Pause settings", 1);
        if !voice || self.ui.busy {
            self.b.hits.truncate(start);
        }
        self.b.opacity = opacity;
        let r = self.line(32.);
        let w = (r.2 - 6.) / 2.;
        let enabled = voice && !self.ui.busy && !state.progress.is_object();
        self.b.btn(
            R(r.0, r.1, w, r.3),
            if enabled { "speech:review" } else { "" },
            "预览剪辑|Review",
            2,
        );
        self.b.btn(
            R(r.0 + w + 6., r.1, w, r.3),
            if enabled { "speech:cut" } else { "" },
            "一键裁剪|Trim pauses",
            1,
        );
        if voice {
            if a["vad"] != true {
                self.note(&format!(
                    "{} Silero VAD ({})",
                    tr("首次下载|Download", self.b.lang),
                    strv(&a["vadSize"])
                ))
            }
            self.note("音频仅在本机处理。|Audio stays on this device.");
        }
    }
    fn review(&mut self) {
        let s = &self.ui.screen;
        let p = &s.review;
        let n = array(&p["cuts"]).len();
        let rows = review_page(n, s.review_page);
        let current = rows.start / 5;
        let selected = p["selected"].as_u64().unwrap_or(0) as usize;
        let enabled = num(&p["count"]) > 0.;
        let r = self.line(30.);
        self.b.label(
            R(r.0, r.1, r.2 - 95., r.3),
            &format!("{}  {} / {n}", tr("裁剪|Trim", self.b.lang), p["count"]),
        );
        self.b.btn(
            R(r.right() - 92., r.1, 92., r.3),
            "review_close",
            "调整参数|Settings",
            1,
        );
        let removed = num(&p["removed"]);
        self.note(&format!(
            "−{removed:.2} s   ·   {}  {}",
            tr("成片|Result", self.b.lang),
            clock(self.ui.duration() - removed)
        ));
        if !enabled && num(&p["blocked"]) as usize == n {
            self.note("全部停顿均有操作，默认保留|All pauses protected")
        }
        let r = self.line(30.);
        let w = (r.2 + 4.) / 3.;
        for (i, (key, label)) in [
            ("before", "原片|Before"),
            ("after", "剪后|After"),
            ("all", "整片|All"),
        ]
        .into_iter()
        .enumerate()
        {
            let stop = s.audition_origin.is_some() && p["listening"] == key;
            let cmd = if stop {
                "stop_listen"
            } else {
                match key {
                    "all" if !enabled => "",
                    "all" => "listen:after:all",
                    "before" => "listen:before",
                    _ => "listen:after",
                }
            };
            self.b.button(
                R(r.0 + w * i as f32, r.1, w - 4., r.3),
                cmd,
                if stop { "停止|Stop" } else { label },
                if stop { 2 } else { 1 },
                "",
                if i == 2 { Value::Null } else { json!(selected) },
            );
        }
        if n > 5 {
            let r = self.line(26.);
            self.b.btn(
                R(r.0, r.1, 30., r.3),
                if current > 0 { "review_page:prev" } else { "" },
                "‹",
                1,
            );
            self.b.txt(
                r,
                &format!("{} / {}", current + 1, n.div_ceil(5)),
                12.,
                false,
                1,
                self.b.t.text,
            );
            self.b.btn(
                R(r.right() - 30., r.1, 30., r.3),
                if rows.end < n { "review_page:next" } else { "" },
                "›",
                1,
            );
        }
        for i in rows {
            let cut = &p["cuts"][i];
            let (start, end) = (num(&cut[0]), num(&cut[1]));
            let chosen = flag(&p["chosen"][i]);
            let protected = flag(&p["protected"][i]);
            let state = if chosen {
                "裁剪|Cut"
            } else if protected {
                "保护|Protected"
            } else {
                "保留|Keep"
            };
            let label = format!("{}   {:.2} s", clock(start), end - start);
            let r = self.line(29.);
            let width = if self.b.lang.wide() { 94. } else { 70. };
            let range = format!("{} – {}", clock(start), clock(end));
            self.b.button(
                R(r.0, r.1, r.2 - width - 5., r.3),
                &format!("review_seek:{i}"),
                &label,
                if selected == i { 5 } else { 1 },
                &range,
                Value::Null,
            );
            let toggle = R(r.right() - width, r.1, width, r.3);
            self.b.button(
                toggle,
                &format!("listen:toggle:{i}"),
                "",
                1,
                if protected {
                    "此处含点击、拖拽或输入，点击切换裁剪。|Contains recorded actions. Toggle cut."
                } else if chosen {
                    "保留停顿|Keep pause"
                } else {
                    "裁剪停顿|Trim pause"
                },
                json!(i),
            );
            self.b.k.circle(
                toggle.0 + 11.,
                toggle.y(),
                3.5,
                if chosen { 0xf36670 } else { 0x23bc8b },
                self.b.opacity,
            );
            self.b.txt(
                R(toggle.0 + 18., r.1, width - 19., r.3),
                state,
                12.,
                false,
                1,
                self.b.t.text,
            );
        }
        self.note("点击时间定位，红色裁剪，绿色保留。|Tap time to seek. Red cuts, green keeps.");
        self.action(
            if enabled { "review_apply" } else { "" },
            "应用剪辑|Apply cuts",
            2,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognized_time_excludes_the_mix_and_stops_at_duration() {
        let duration = 30.;
        let f = |n| recognized_seconds(&json!({"op":"recognize","progress":n}), duration);
        assert_eq!(f(149), None);
        assert_eq!(f(150), Some(0.));
        assert_eq!(f(575), Some(15.));
        assert_eq!(f(1001), Some(duration));
        assert_eq!(
            recognized_seconds(&json!({"op":"verify","progress":740}), duration),
            None
        );
    }
    #[test]
    fn cache_status_and_pause_pages_have_distinct_boundaries() {
        assert!(model_state(true, &Value::Null).contains("Cached"));
        assert!(model_state(false, &Value::Bool(true)).contains("Not downloaded"));
        assert!(model_state(true, &Value::Bool(false)).contains("Invalid file"));
        assert!(model_state(true, &Value::Bool(true)).contains("Ready"));
        assert_eq!(review_page(0, 3), 0..0);
        assert_eq!(review_page(10, 2), 5..10);
        assert_eq!(review_page(12, 2), 10..12);
        assert_eq!(review_page(12, 0), 0..5);
    }
}
