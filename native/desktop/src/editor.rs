use crate::{automatic::Automatic, store};
use mio_core::{
    history::History,
    model::{Model, row_numbers},
    preferences::Preferences,
};
use mio_media::Codecs;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

pub struct Editor {
    pub history: History<Model>,
    pub saved: Option<Arc<Model>>,
    pub destination: Option<PathBuf>,
    pub(crate) writer: Option<Arc<crate::launch::Session>>,
    pub title: String,
    pub revision: u64,
    clock: Instant,
    pub automatic: Automatic,
    pub overview: crate::overview::Overview,
    pub stage: crate::selection::stage::Cache,
    pub path: PathBuf,
    offer: bool,
}
impl Editor {
    pub(crate) fn writer_for(current: Option<&Self>, path: &Path)
        -> Result<Option<Arc<crate::launch::Session>>, String>
    {
        if let Some(e) = current && e.destination.as_deref() == Some(path)
            && let Some(held) = &e.writer
        {
            return Ok(Some(held.clone()));
        }
        Ok(crate::launch::Session::project(path)?.map(Arc::new))
    }

    pub fn open(path: &Path, codecs: &Codecs) -> Result<Self, String> {
        let file = mio_core::preferences::is_project(path);
        let model = if file {
            store::load(path)?
        } else {
            store::import(path, codecs.probe(path)?)?
        };
        Self::from_model(path, model, file)
    }
    pub fn from_import(
        path: &Path,
        mut model: Model,
        prefs: &Preferences,
        motion: Option<i32>,
    ) -> Result<Self, String> {
        if prefs.default_preset().is_some() {
            model = prefs.apply_new(&model, false)?;
        }
        // Only a motion explicitly selected in the editor overrides the style.
        if let Some(mode) = mio_core::motion::Motion::MENU
            .into_iter()
            .find(|m| Some(*m as i32) == motion)
        {
            model = model.with_motion(mode)?;
        }
        Self::from_model(path, model, false)
    }
    fn from_model(path: &Path, model: Model, file: bool) -> Result<Self, String> {
        let automatic = Automatic::read(&model)?;
        let offer = automatic.available(&model);
        let history = History::new(model);
        Ok(Self {
            saved: file.then(|| history.current().clone()),
            destination: file.then(|| path.to_owned()),
            writer: None,
            automatic,
            overview: Default::default(),
            stage: Default::default(),
            path: path.to_owned(),
            offer,
            history,
            title: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            revision: 0,
            clock: Instant::now(),
        })
    }
    pub fn source(&self, time: f64, revision: u64) -> Result<(PathBuf, f64, bool), String> {
        if !time.is_finite() || revision != self.revision {
            return Err("帧请求已过期".into());
        }
        let p = self.history.current();
        let path = PathBuf::from(p.metadata["Source"].as_str().ok_or("缺少视频")?);
        let source_time = p
            .timeline
            .locate(time)
            .1
            .min((p.source_duration - 1. / p.fps).max(0.));
        Ok((path, source_time, p.metadata["PointerPath"].is_string()))
    }
    pub fn edit(&mut self, op: &str, index: usize, time: f64, value: f64) -> Result<(), String> {
        if !time.is_finite() || !value.is_finite() {
            return Err("无效的编辑请求".into());
        }
        let p = self.history.current();
        let before = Arc::clone(p);
        let t = p.timeline.frame_time(time, p.fps);
        match op {
            "undo" => self.history.undo(),
            "redo" => self.history.redo(),
            _ => {
                let i = p.timeline.locate(t).0;
                let result = match op {
                    "suggest" => self.automatic.suggest(p)?,
                    "split" => p.split(t)?,
                    "delete" => p.delete(&[index])?,
                    "duplicate" => p.duplicate(index)?,
                    "speed" => p.speed(index, value)?,
                    "trimLeft" | "trimRight" => {
                        let a = p.timeline.start_of(i as isize);
                        let b = p.timeline.start_of(i as isize + 1);
                        if !(a < t && t < b) {
                            return Err("请将播放头移至片段内".into());
                        }
                        let left = op == "trimLeft";
                        p.trim(i, left, t - if left { a } else { b })?
                    }
                    _ => return Err("未知编辑命令".into()),
                };
                let key = (op == "speed").then(|| format!("speed-{index}"));
                self.history
                    .commit(result, key.as_deref(), self.clock.elapsed());
            }
        }
        if Arc::ptr_eq(&before, self.history.current()) {
            return Err("当前位置不能执行此操作".into());
        }
        self.offer = self.automatic.available(self.history.current());
        self.revision += 1;
        Ok(())
    }
    pub fn commit(&mut self, model: Model) {
        self.commit_group(model, None);
    }

    pub fn commit_group(&mut self, model: Model, key: Option<&str>) {
        if self.history.commit(model, key, self.clock.elapsed()) {
            self.offer = self.automatic.available(self.history.current());
            self.revision += 1;
        }
    }
    pub(crate) fn track_history_change(&mut self) {
        self.offer = self.automatic.available(self.history.current());
        self.revision += 1;
    }
    pub fn dirty(&self) -> bool {
        self.saved
            .as_ref()
            .is_none_or(|s| !Arc::ptr_eq(s, self.history.current()))
    }
    pub fn session(&self) -> Value {
        let p = self.history.current();
        let clips = p
            .timeline
            .clips()
            .iter()
            .enumerate()
            .map(|(i, c)| {
                json!({
                    "start":p.timeline.start_of(i as isize),"end":p.timeline.start_of(i as isize+1),
                    "inPoint":c.input,"outPoint":c.out,"speed":c.speed,
                    "webcam":p.clip_webcam(i)
                })
            })
            .collect::<Vec<_>>();
        let mut layers = Vec::new();
        for (kind, lane) in ["zoom", "caption", "mark", "sound"]
            .into_iter()
            .zip(p.visual.iter().chain([&p.music]))
        {
            for (index, (c, row)) in lane.iter().zip(row_numbers(lane)).enumerate() {
                let detail = &c.detail;
                let label = match kind {
                    "zoom" => format!(
                        "{}× · {}",
                        detail["Scale"].as_f64().unwrap_or(1.8),
                        if detail["Follow"].as_bool().unwrap_or(true) {
                            "自动"
                        } else {
                            "手动"
                        }
                    ),
                    "caption" => detail["Text"].as_str().unwrap_or("").to_owned(),
                    "mark" => match detail["Kind"].as_str().unwrap_or("") {
                        "text" => "文字",
                        "arrow" => "箭头",
                        "line" => "线条",
                        "ellipse" => "椭圆",
                        "rect" => "矩形",
                        "dashed" => "虚线框",
                        "spotlight" => "聚光灯",
                        "loupe" => "玻璃放大",
                        "magnify" => "局部放大",
                        "blur" => "模糊",
                        _ => "标注",
                    }
                    .to_owned(),
                    _ => Path::new(detail["Path"].as_str().unwrap_or(""))
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                };
                let mut layer = json!({"index":index,"kind":kind,"start":c.start,"end":c.end,"label":label,"row":row});
                if kind == "mark" && detail["Kind"] == "text" {
                    layer["text"] = detail["Text"].clone();
                }
                if kind == "sound" {
                    // Only source handles are exposed. The path and the audio
                    // clock stay on the host. Body movement ignores handles.
                    let speed = detail["Speed"].as_f64().unwrap_or(1.);
                    let input = detail["In"].as_f64().unwrap_or(0.);
                    let out = detail["Out"].as_f64().unwrap_or(0.);
                    let duration = detail["SourceDuration"].as_f64().unwrap_or(0.);
                    layer["before"] = json!(input / speed);
                    layer["after"] = json!(((duration - out) / speed).max(0.));
                }
                layers.push(layer);
            }
        }
        json!({"fileName":self.path.file_name().unwrap_or_default().to_string_lossy(),"sceneAspect":p.metadata["Scene"]["Aspect"].as_f64().unwrap_or(0.),"initial":if !p.metadata["Webcam"].is_null() {"inset"} else if !self.automatic.full.samples.is_empty() {"cursor"} else {"scene"},"dirty":self.dirty(),"writable":self.destination.is_some(),"aspect":mio_player::aspect(p),"canSuggest":self.offer,"title":self.title,"width":p.width,"height":p.height,"fps":p.fps,
               "duration":p.timeline.duration(),"sourceDuration":p.source_duration,
               "videoSR":p.metadata["VideoSR"]==true,"cursorSR":p.metadata["CursorSR"]==true,
               "clips":clips,"layers":layers,"canUndo":self.history.can_undo(),
               "canRedo":self.history.can_redo(),"revision":self.revision})
    }
}
