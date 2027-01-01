use super::*;
use mio_core::preferences::Preferences;
use models::{SILERO, SMALL, TINY};
use std::path::Path;

pub(super) fn cached(selection: &Selection, home: &Path) -> bool {
    match selection {
        Selection::BuiltIn(model) => model.path(home).is_file(),
        Selection::Local(path) => path.is_file(),
    }
}

pub(super) fn verified(selection: &Selection, home: &Path, cancel: &Cancel) -> Result<bool> {
    match selection {
        Selection::BuiltIn(m) => m.installed(home, cancel),
        Selection::Local(path) => {
            super::super::store::local(path)?;
            let mut f = match std::fs::File::open(path) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e.to_string()),
            };
            use std::io::Read;
            // A trusted local file has no pinned digest. Check the Whisper
            // header and the bounds of its mel filters before loading it.
            let size = f.metadata().map_err(|e| e.to_string())?.len();
            let mut header = [0; 56];
            if size <= header.len() as u64 {
                return Ok(false);
            }
            f.read_exact(&mut header).map_err(|e| e.to_string())?;
            let field = |i: usize| {
                u32::from_le_bytes(header[4 * i..4 * (i + 1)].try_into().unwrap()) as u64
            };
            if field(0) != 0x67676d6c
                || field(10) != field(12)
                || (1..=10).any(|i| field(i) == 0)
                || field(13) == 0
            {
                return Ok(false);
            }
            let filters = field(12) * field(13);
            Ok(filters < (size - header.len() as u64) / 4)
        }
    }
}
impl Host {
    pub(super) fn speech_options(&self) -> Result<Value> {
        let prefs = self.prefs()?;
        let home = self.profile();
        let model = models::select(&home, prefs.model.as_deref().unwrap_or(""))?;
        let (key, path, size) = match model {
            Selection::BuiltIn(m) => (m.name(), m.path(&home), m.size()),
            Selection::Local(p) => ("Local", p, String::new()),
        };
        let (voice, mic, music, ducking) = {
            let g = self.editor.lock().map_err(|_| "工程忙")?;
            let p = g.as_ref().ok_or("工程未打开")?.history.current();
            let mic = !p.metadata["Microphone"].is_null();
            let d = &p.metadata["Ducking"];
            let gain = if mic {
                &p.metadata["Microphone"]
            } else {
                &*p.metadata
            };
            let muted = gain["Volume"].as_f64().unwrap_or(1.) <= 0.
                || if mic {
                    gain["Muted"] == true
                } else {
                    gain["SourceMuted"] == true
                };
            let cached =
                d["Microphone"] == mic && d["Regions"].as_array().is_some_and(|v| !v.is_empty());
            (
                narration::source(p).is_ok(),
                mic,
                !p.music.is_empty(),
                json!({"enabled":cached&&d["Enabled"]==true,
        "available":cached,"amount":d["ReductionDb"].as_i64().unwrap_or(12),"muted":muted}),
            )
        };
        Ok(
            json!({"model":key,"size":size,"file":path.file_name().unwrap_or_default().to_string_lossy(),
     "cached":path.is_file(),"language":prefs.language,"minimum":prefs.minimum_pause,"keep":prefs.keep_gap,
     "catalog":([TINY, SMALL].map(|m|json!({"name":m.name(),"size":m.size(),"cached":m.path(&home).is_file()}))),
     "voice":voice,"mic":mic,"music":music,"duck":ducking,
     "vad":SILERO.path(&home).is_file(),"vadSize":SILERO.size()}),
        )
    }
    pub(crate) fn set_speech(&self, op: &str, value: &Value) -> Result<()> {
        if op == "read" {
            return Ok(());
        }
        if self.speech.work.lock().unwrap().as_ref()
            .is_some_and(|job| op != "pauses" || !model_task(&job.op))
        {
            return Err("语音任务正在运行".into());
        }
        let home = self.profile();
        let path = if op == "model" {
            match value.as_str() {
                Some("Tiny") => Some(TINY.path(&home)),
                Some("Small") => Some(SMALL.path(&home)),
                Some("Local") => {
                    let Some(path)=self.choose("选择可信的本地 GGML 模型 · Select a trusted local GGML model",&[("GGML",&["bin"])],None,None)?
                    else {
                        return Ok(());
                    };
                    crate::store::local(&path)?;
                    models::select(&home, path.to_str().ok_or("无效的路径")?)?;
                    Some(path)
                }
                _ => return Err("请选择模型".into()),
            }
        } else {
            None
        };
        self.update_prefs(|p| {
            match op {
                "model" => p.model = path.map(|p| p.to_string_lossy().into_owned()),
                "language" => {
                    let language = value.as_str().ok_or("缺少语言")?;
                    recognition::Options::new(language)?;
                    p.language = language.to_string()
                }
                "pauses" => {
                    p.minimum_pause = value["minimum"].as_f64().ok_or("停顿时长无效")?;
                    p.keep_gap = value["keep"]
                        .as_f64()
                        .ok_or("保留时长无效")?
                        .min(Preferences::gap_limit(p.minimum_pause));
                }
                _ => return Err("语音设置无效".into()),
            }
            Ok(())
        })?;
        if op == "pauses" {
            self.speech.review.lock().unwrap().take();
        }
        Ok(())
    }
}
pub(crate) fn speech_options(
    state: &crate::Shared,
    op: String,
    value: Option<Value>,
) -> Result<Value> {
    let h = state.clone();
    blocking(move || {
        h.set_speech(&op, &value.unwrap_or(Value::Null))?;
        h.speech_options()
    })
}
