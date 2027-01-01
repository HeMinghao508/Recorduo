use super::*;

const MUSIC_ROW: f32 = 34.;

fn visible_tracks(top: f32, clip: R, count: usize) -> std::ops::Range<usize> {
    let first = ((clip.1 - top) / MUSIC_ROW).floor() as usize;
    let end = ((clip.bottom() - top) / MUSIC_ROW).ceil() as usize;
    first.min(count)..end.min(count)
}

fn mute_label(s: &Value, mic: bool) -> &'static str {
    let (gain, muted) = if mic {
        ("micVolume", "micMuted")
    } else {
        ("volume", "muted")
    };
    if flag(&s[muted]) || num(&s[gain]) == 0. {
        "恢复|Unmute"
    } else {
        "静音|Mute"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DuckAction {
    Unavailable,
    Analyze,
    Enable,
    Disable,
}

fn duck_action(s: &Value) -> DuckAction {
    let duck = &s["duck"];
    if flag(&duck["enabled"]) {
        DuckAction::Disable
    } else if !flag(&s["music"]) || !flag(&s["voice"]) {
        DuckAction::Unavailable
    } else if flag(&duck["available"]) {
        DuckAction::Enable
    } else {
        DuckAction::Analyze
    }
}

impl Ui {
    pub(in crate::ui) fn duck_toggle(&mut self, on: bool) {
        let op = match (on, duck_action(&self.screen.speech)) {
            // Keep the existing first-download confirmation and cancellable local task.
            (true, DuckAction::Analyze) => return self.run_action("speech:duck", Value::Null),
            (true, DuckAction::Enable) => "enable",
            (false, DuckAction::Disable) => "disable",
            _ => return,
        };
        self.enqueue(
            "speech_review",
            json!({"revision":self.rev(),"head":self.time(),"op":op}),
        );
    }
}

impl Fields<'_, '_> {
    fn recorded_volume(&mut self, mic: bool) {
        let s = self.s;
        let (label, volume, mute, max) = if mic {
            ("麦克风|Microphone", "MicVolume", "MicMute", 4.)
        } else {
            (
                if flag(&s["system"]) {
                    "系统声音|System audio"
                } else {
                    "视频原声|Source audio"
                },
                "Volume",
                "Mute",
                2.,
            )
        };
        let (width, y) = (self.w, self.y);
        let action_width = if self.b.lang.wide() { 68. } else { 52. };
        self.w -= action_width + 9.;
        self.number(label, volume, s, 0., max, 0.01);
        self.w = width;
        let rect = R(self.x + width - action_width, y + 16., action_width, 28.);
        self.b.btn(
            rect,
            &format!("prop:{}:{mute}", self.page),
            mute_label(s, mic),
            1,
        );
    }

    pub fn audio(&mut self) {
        let s = self.s;
        if !flag(&s["available"]) && !flag(&s["mic"]) {
            return;
        }
        self.heading("全片音量|Volume for all clips");
        if flag(&s["available"]) {
            self.recorded_volume(false)
        }
        if flag(&s["mic"]) {
            self.recorded_volume(true);
            self.toggle("麦克风人声美化|Enhance microphone", "Voice", s);
            if flag(&s["voice"]) {
                self.number("美化强度|Enhancement strength", "Strength", s, 0., 1., 0.01)
            }
        }
    }

    fn available_switch(&mut self, id: &str, label: &str, on: bool, available: bool) {
        let r = self.line(28.);
        if available {
            self.b.toggle(r, id, label, on);
            return;
        }
        // Do not register an unavailable action as a keyboard or pointer target.
        let alpha = self.b.opacity * 0.48;
        self.b.txt(
            R(r.0, r.1, r.2 - 37., r.3),
            label,
            13.,
            false,
            0,
            self.b.t.muted,
        );
        let track = R(r.right() - 33., r.y() - 9.5, 33., 19.);
        self.b.k.rect(
            track,
            if on {
                self.b.t.selected
            } else {
                self.b.t.muted
            },
            alpha * if on { 1. } else { 0.34 },
            10.,
        );
        self.b.k.circle(
            track.0 + if on { 23.5 } else { 9.5 },
            r.y(),
            7.5,
            0xffffff,
            alpha,
        );
    }

    fn action_sounds(&mut self) {
        let s = self.s;
        let sound = &s["sounds"];
        let clicks = flag(&s["clicks"]);
        let typing = flag(&s["typing"]);
        self.heading("操作音效|Action sounds");
        self.available_switch(
            "prop:mix:Mouse",
            "鼠标点击|Mouse clicks",
            flag(&sound["Mouse"]),
            clicks,
        );
        if clicks && flag(&sound["Mouse"]) {
            self.choices(
                "Preset",
                &[
                    ("经典|Classic", "classic"),
                    ("机械|Mechanical", "mechanical"),
                ],
            );
            self.number("点击音量|Click volume", "MouseVolume", sound, 0., 1., 0.01);
        }
        self.available_switch(
            "prop:mix:Keyboard",
            "键盘输入|Typing",
            flag(&sound["Keyboard"]),
            typing,
        );
        if typing && flag(&sound["Keyboard"]) {
            self.number(
                "键盘音量|Typing volume",
                "KeyboardVolume",
                sound,
                0.,
                1.,
                0.01,
            );
        }
        if !clicks || !typing {
            self.note("没有对应操作记录的音效不可用。|Sounds require recorded actions.");
        }
        if typing && flag(&s["legacy"]) {
            self.note("旧录制仅有组合键音效。|Only recorded shortcuts have sounds.");
        }
    }

    fn ducking(&mut self) {
        let s = &self.ui.screen.speech;
        let d = &s["duck"];
        let next = duck_action(s);
        let enabled = next == DuckAction::Disable;
        self.available_switch(
            "duck_toggle",
            "配乐自动避让人声|Auto-duck music",
            enabled,
            next != DuckAction::Unavailable
                && !(next == DuckAction::Analyze && self.ui.screen.progress.is_object()),
        );
        if enabled {
            self.number("压低幅度|Reduction", "amount", d, 1., 30., 1.);
        }
        if !s["voice"].is_boolean() {
            self.note("正在检查音轨…|Checking audio tracks…");
        } else if !flag(&s["voice"]) {
            self.note("没有可分析的人声轨道。|No narration track available.");
        } else if !flag(&s["music"]) {
            self.note("导入配乐后可用。|Import music to use this.");
        } else {
            self.note(if flag(&s["mic"]) {
                "人声来源为麦克风。|Narration source is the microphone."
            } else {
                "人声来源为视频原声。|Narration uses source audio."
            });
            if enabled {
                self.note(if flag(&d["muted"]) {
                    "人声已静音，避让已暂停。|Muted narration pauses ducking."
                } else {
                    "人声停顿后配乐平滑恢复。|Music fades back in after speech."
                });
            } else if next == DuckAction::Enable {
                self.note("再次开启将复用人声分析结果。|Uses the saved speech analysis.");
            } else if !flag(&s["vad"]) {
                let size = strv(&s["vadSize"]);
                self.note(&self.b.lang.text("首次开启下载 Silero VAD（{size}）|First download: Silero VAD ({size})").replace("{size}",size));
                self.note("人声分析在本机完成。|Speech is analyzed locally.");
            } else {
                self.note("本机检测到人声时自动压低配乐。|Lower music during speech.");
            }
        }
    }

    fn music_list(&mut self, lane: usize, index: usize, clip: R) {
        let tracks = array(&self.s["music"]);
        for id in visible_tracks(self.y, clip, tracks.len()) {
            let track = &tracks[id];
            let path = strv(&track["path"]);
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            let time = clock(num(&track["start"]));
            let r = R(self.x, self.y + id as f32 * MUSIC_ROW, self.w, 28.);
            let active = lane == 4 && index == id;
            self.b.button(
                r,
                &format!("music_select:{id}"),
                "",
                if active { 5 } else { 1 },
                path,
                Value::Null,
            );
            let stamp = if time.len() > 8 { 80. } else { 62. };
            self.b.txt(
                R(r.0 + 8., r.1, r.2 - stamp - 20., r.3),
                name,
                12.,
                false,
                0,
                if active {
                    self.b.t.bright
                } else {
                    self.b.t.text
                },
            );
            self.b.txt(
                R(r.right() - stamp - 8., r.1, stamp, r.3),
                &time,
                11.,
                false,
                2,
                if active {
                    self.b.t.bright
                } else {
                    self.b.t.muted
                },
            );
        }
        self.y += tracks.len() as f32 * MUSIC_ROW;
    }

    pub fn mix(&mut self, properties: bool, lane: usize, index: usize, clip: R) {
        self.activity();
        let lock = self.ui.busy && self.ui.screen.progress["op"] == "duck";
        let first = self.b.hits.len();
        let opacity = self.b.opacity;
        if lock {
            self.b.opacity *= 0.45
        }
        if properties {
            let track = &self.s["music"][index];
            let path = strv(&track["path"]);
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            let r = self.line(28.);
            self.b.txt(
                R(r.0, r.1, r.2 - 90., r.3),
                name,
                13.,
                true,
                0,
                self.b.t.text,
            );
            self.b.button(
                R(r.right() - 84., r.1, 84., r.3),
                "music_all",
                "全片音频|All audio",
                1,
                path,
                Value::Null,
            );
            self.number("音轨音量|Track volume", "TrackVolume", track, 0., 2., 0.01);
        } else {
            self.audio();
        }
        self.y += 5.;
        self.b.divider(self.x, self.y, self.w);
        self.y += 8.;
        let row = self.line(28.);
        self.b.txt(
            R(row.0, row.1, row.2 - 133., row.3),
            "配乐|Music",
            13.,
            true,
            0,
            self.b.t.text,
        );
        self.b.button(
            R(row.right() - 128., row.1, 128., row.3),
            "music",
            "＋ 导入音频|＋ Import audio",
            1,
            "WAV, MP3, FLAC, AAC, M4A, OGG, OPUS, MP4",
            Value::Null,
        );
        self.ducking();
        self.music_list(lane, index, clip);
        if !properties {
            self.action_sounds()
        }
        if lock {
            self.b.hits.truncate(first);
            self.b.opacity = opacity;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ducking_analyzes_only_when_ready_without_a_matching_cache() {
        let mut s = json!({"voice":false,"music":true,"duck":{"enabled":false,"available":false}});
        assert_eq!(duck_action(&s), DuckAction::Unavailable);
        s["voice"] = true.into();
        assert_eq!(duck_action(&s), DuckAction::Analyze);
        s["duck"]["available"] = true.into();
        assert_eq!(duck_action(&s), DuckAction::Enable);
        s["music"] = false.into();
        assert_eq!(duck_action(&s), DuckAction::Unavailable);
        s["duck"]["enabled"] = true.into();
        assert_eq!(duck_action(&s), DuckAction::Disable);
    }
    #[test]
    fn source_mute_mic_zero_and_click_choice_are_independent() {
        let mut s = json!({"volume":1.25,"micVolume":0.,"muted":false,"micMuted":false,"sounds":{"Preset":"mechanical"}});
        assert_eq!(mute_label(&s, true), "恢复|Unmute");
        assert_eq!(mute_label(&s, false), "静音|Mute");
        s["muted"] = true.into();
        s["micVolume"] = 1.5.into();
        assert_eq!(mute_label(&s, false), "恢复|Unmute");
        assert_eq!(mute_label(&s, true), "静音|Mute");
        assert_eq!(prop(&s, "Preset"), "mechanical");
    }
    #[test]
    fn music_rows_skip_offscreen_tracks_and_include_partial_rows() {
        let clip = R(0., 34., 240., 68.);
        assert_eq!(visible_tracks(0., clip, 50_000), 1..3);
        assert_eq!(visible_tracks(1., clip, 50_000), 0..3);
        assert_eq!(visible_tracks(112., clip, 50_000), 0..0);
        assert_eq!(visible_tracks(-5_000., clip, 4), 4..4);
        assert_eq!(visible_tracks(-34_000., clip, 50_000), 1001..1003);
    }
}
