//! One transactional export at a time. A hardware retry receives a fresh renderer.
use super::{Editor, Host, Shared, blocking};
use mio_core::{clock::output_size, model::Model};
use mio_export::{Cancel, ExportOptions, ExportReport, ExportStage};
use mio_player::{Engine, Output, Stop};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};
mod surface;
#[derive(Default)]
struct Job {
    cancel: Cancel,
    renderer: Option<Stop>,
    options: Option<ExportOptions>,
    started: Option<Instant>,
    elapsed: Duration,
    stage: &'static str,
    encoder: Option<&'static str>,
    progress: f64,
    state: &'static str,
    result: Option<PathBuf>,
    error: Option<String>,
    report: Option<ExportReport>,
}
impl Job {
    fn begin(options: &ExportOptions) -> Self {
        Self {
            options: Some(options.clone()),
            started: Some(Instant::now()),
            state: "running",
            stage: "preparing",
            ..Self::default()
        }
    }

    fn update_stage(&mut self, stage: ExportStage) {
        self.stage = match stage {
            ExportStage::Audio => "audio",
            ExportStage::EncoderSetup => {
                self.encoder = None;
                "encoding"
            }
            ExportStage::Rendering(codec) => {
                self.encoder = Some(codec);
                "rendering"
            }
            ExportStage::Finalizing => "finalizing",
        };
    }

    fn finish(&mut self, state: &'static str) {
        if let Some(start) = self.started.take() {
            self.elapsed = start.elapsed();
        }
        self.renderer = None;
        self.state = state;
    }

    fn status(&self) -> Value {
        let stage = match self.state {
            "running" if self.cancel.is_cancelled() => "cancelling",
            "running" => self.stage,
            state => state,
        };
        let elapsed = self.started.map_or(self.elapsed, |start| start.elapsed());
        let encoder = self
            .report
            .as_ref()
            .map(|r| r.codec.as_str())
            .or(self.encoder);
        let mut status = json!({
            "state": self.state, "stage": stage, "elapsedMs": elapsed.as_millis() as u64,
            "progress": self.progress, "path": self.result, "report": self.report,
            "error": self.error, "encoder": encoder
        });
        if let Some(o) = &self.options {
            let gif = o
                .path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"));
            status["width"] = o.width.into();
            status["height"] = o.height.into();
            status["fps"] = o.fps.into();
            status["format"] = if gif { "gif" } else { "mp4" }.into();
            status["quality"] = if gif {
                Value::Null
            } else {
                match o.quality {
                    0 => "small",
                    2 => "high",
                    _ => "standard",
                }
                .into()
            };
        }
        status
    }
}

#[derive(Default)]
pub struct Movie {
    job: Mutex<Job>,
    worker: Mutex<Option<JoinHandle<()>>>,
    closing: std::sync::atomic::AtomicBool,
}
struct Snapshot {
    nvenc: bool,
    model: Arc<Model>,
    pointer: Arc<mio_pointer::PointerTrack>,
    project: PathBuf,
    title: String,
}
impl Snapshot {
    fn from_editor(e: &Editor, captions: bool) -> Self {
        let mut model = e.history.current().clone();
        if !captions && !model.visual[1].is_empty() {
            Arc::make_mut(&mut model).visual[1] = Arc::default();
        }
        Self {
            nvenc: false,
            model,
            pointer: e.automatic.full.clone(),
            project: e.path.clone(),
            title: e.title.clone(),
        }
    }
    fn options(
        &self,
        path: PathBuf,
        format: &str,
        short: u32,
        fps: u32,
        quality: &str,
        hardware: bool,
    ) -> Result<ExportOptions, String> {
        let valid = match format {
            "mp4" => {
                matches!(short, 720 | 1080 | 1440 | 2160) && matches!(fps, 24 | 25 | 30 | 50 | 60)
            }
            "gif" => {
                matches!(short, 360 | 480 | 720 | 1080) && matches!(fps, 10 | 12 | 15 | 20 | 24)
            }
            _ => false,
        };
        if !valid
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(format))
        {
            return Err("导出格式、分辨率或帧率不正确".into());
        }
        let quality = match quality {
            "small" => 0,
            "standard" => 1,
            "high" => 2,
            _ => return Err("无效的质量设置".into()),
        };
        let (width, height) = output_size(mio_player::aspect(&self.model), short);
        Ok(ExportOptions {
            path,
            project_path: Some(self.project.clone()),
            width,
            height,
            fps,
            quality,
            hardware: hardware && format == "mp4",
        })
    }
    fn render(&self, h: &Host, o: &ExportOptions, cancel: &Cancel) -> Result<ExportReport, String> {
        let m = &self.model;
        if m.metadata["VideoSR"] == true || m.metadata["CursorSR"] == true {
            crate::sr::for_export(&h.profile(), cancel)?;
        }
        let count = mio_export::frame_count(m.timeline.duration(), o.fps);
        let target = Output::Movie {
            width: o.width,
            height: o.height,
            fps: o.fps,
            read_ahead: mio_export::prefetch(m.width, m.height).then_some(count),
        };
        let codecs = h.codecs()?;
        let progress = |progress: f64| {
            // Publish 100% in the same snapshot as the committed result.
            if progress < 1. {
                h.movie.job.lock().unwrap().progress = progress;
            }
            Ok(())
        };
        let stage = |s| h.movie.job.lock().unwrap().update_stage(s);
        let renderer = || {
            let stop = Stop::default();
            {
                let mut j = h.movie.job.lock().unwrap();
                if cancel.is_cancelled() {
                    return Err("已取消导出".into());
                }
                j.renderer = Some(stop.clone());
            }
            Engine::new(
                &h.home,
                m.clone(),
                &self.pointer,
                codecs.clone(),
                target,
                stop,
            )
        };
        let dir = h.ffmpeg_dir();
        if self.nvenc {
            surface::validate(o)?;
            return mio_export::export_surface_with_stages(
                m,
                &self.pointer,
                &dir,
                o,
                cancel,
                progress,
                stage,
                |file, frames, tick| {
                    let mut engine = renderer()?;
                    surface::encode(&mut engine, o, file, frames, tick)
                },
            )
            .map_err(|e| format!("NVIDIA NVENC · {e}"));
        }
        let route = std::cell::RefCell::new(mio_export::Transport::default());
        let mut report = mio_export::export_with_stages(
            m,
            &self.pointer,
            &dir,
            o,
            cancel,
            progress,
            stage,
            || {
                let mut engine = renderer()?;
                let route = &route;
                Ok(move |i, t, out: &mut [u8]| {
                    engine.export_pipelined(i, t, count, out)?;
                    if i + 1 == count {
                        *route.borrow_mut() = surface::measure(&engine);
                    }
                    Ok(())
                })
            },
        )?;
        report.transport = Some(route.into_inner());
        Ok(report)
    }
}
impl Movie {
    pub fn cancel(&self, closing: bool) {
        if closing {
            self.closing
                .store(true, std::sync::atomic::Ordering::Release)
        }
        let current = {
            let j = self.job.lock().unwrap();
            (j.state == "running").then(|| (j.cancel.clone(), j.renderer.clone()))
        };
        if let Some((cancel, renderer)) = current {
            cancel.cancel();
            if let Some(stop) = renderer {
                stop.cancel();
            }
        }
    }
    pub fn join(&self) {
        if let Some(t) = self.worker.lock().unwrap().take() {
            let _ = t.join();
        }
    }
    fn start(
        &self,
        host: Shared,
        snapshot: Snapshot,
        options: ExportOptions,
    ) -> Result<(), String> {
        let mut worker = self.worker.lock().unwrap();
        if self.job.lock().unwrap().state == "running" {
            return Err("正在导出，请等待当前任务结束".into());
        }
        if let Some(old) = worker.take() {
            let _ = old.join();
        }
        let cancel = {
            let mut j = self.job.lock().unwrap();
            if self.closing.load(std::sync::atomic::Ordering::Acquire) {
                return Err("编辑器已关闭".into());
            }
            *j = Job::begin(&options);
            j.cancel.clone()
        };
        let task = std::thread::Builder::new()
            .name("mio-export".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    snapshot.render(&host, &options, &cancel)
                }))
                .unwrap_or_else(|_| Err("导出线程异常退出".into()));
                let mut j = host.movie.job.lock().unwrap();
                match result {
                    Ok(report) => {
                        j.report = Some(report);
                        j.progress = 1.;
                        j.result = Some(options.path);
                        j.finish("done");
                    }
                    Err(_) if cancel.is_cancelled() => j.finish("cancelled"),
                    Err(e) => {
                        j.error = Some(e);
                        j.finish("error");
                    }
                }
            });
        match task {
            Ok(t) => {
                *worker = Some(t);
                Ok(())
            }
            Err(e) => {
                let mut j = self.job.lock().unwrap();
                j.error = Some(e.to_string());
                j.finish("error");
                Err(e.to_string())
            }
        }
    }
    fn status(&self) -> Value {
        self.job.lock().unwrap().status()
    }
}
#[cfg(test)]
type TestPicker = Box<dyn FnOnce(&str, &str) -> Option<PathBuf>>;
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_PICKER: std::cell::RefCell<Option<TestPicker>> = const { std::cell::RefCell::new(None) };
}
fn save_path(host:&crate::Host,format: &str, name: String) -> Result<Option<PathBuf>,String> {
    #[cfg(all(test,feature="capture-check"))]
    if crate::recording::joint::active(){
        return crate::recording::joint::export_path(host,format,&name).map(Some);
    }
    #[cfg(test)]
    if let Some(select) = TEST_PICKER.take() {
        return Ok(select(format, &name));
    }
    host.choose("导出视频 · Export video",&[(&format.to_ascii_uppercase(),&[format])],Some(&name),None)
}

pub(crate) fn export_start(
    state: &crate::Shared,
    revision: u64,
    format: String,
    short_edge: u32,
    fps: u32,
    quality: String,
    hardware: bool,
    captions: bool,
    nvenc: Option<bool>,
) -> Result<Option<bool>, String> {
    let h = state.clone();
    blocking(move || {
        if !matches!(format.as_str(), "mp4" | "gif") {
            return Err("未知格式".into());
        }
        let (mut snap, original) = {
            let editor = h.editor.lock().map_err(|_| "工程忙")?;
            let e = editor
                .as_ref()
                .filter(|e| e.revision == revision)
                .ok_or("导出工程已更改")?;
            (
                Snapshot::from_editor(e, captions),
                Arc::downgrade(e.history.current()),
            )
        };
        snap.nvenc = nvenc.unwrap_or(false) && hardware && format == "mp4";
        let name = format!("{} - Recorduo.{}", snap.title, format);
        let Some(path) = save_path(&h,&format, name)? else {
            return Ok(None);
        };
        // A save dialog can outlive the document which opened it.
        {
            let lock = h.editor.lock().map_err(|_| "工程忙")?;
            lock.as_ref()
                .filter(|e| {
                    e.revision == revision && original.ptr_eq(&Arc::downgrade(e.history.current()))
                })
                .ok_or("导出工程已更改")?;
        }
        let opts = snap.options(path, &format, short_edge, fps, &quality, hardware)?;
        h.movie.start(h.clone(), snap, opts)?;
        Ok(Some(true))
    })
}
pub(crate) fn export_status(state: &crate::Shared) -> Value {
    state.movie.status()
}
pub(crate) fn export_cancel(state: &crate::Shared) {
    state.movie.cancel(false)
}
pub(crate) fn reveal_export(state: &crate::Shared) -> Result<(), String> {
    let file = state
        .movie
        .job
        .lock()
        .unwrap()
        .result
        .clone()
        .filter(|f| f.is_file())
        .ok_or("找不到已导出的文件")?;
    reveal_item(&file)
}
#[cfg(test)]
type Pidl = *const windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
#[cfg(test)]
type RevealHandler = Box<dyn FnOnce(Pidl, u32, *const Pidl, u32) -> i32>;
#[cfg(test)]
thread_local! {
    static TEST_REVEAL: std::cell::RefCell<Option<RevealHandler>> = const { std::cell::RefCell::new(None) };
}
pub fn reveal_item(file: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree};
    // Recents can disappear or become directories while the menu is open.
    if !file.is_file() {
        return Err("找不到要定位的文件".into());
    }
    let _apartment = crate::picker::Apartment::enter().map_err(|e| e.to_string())?;
    let path = file
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    unsafe {
        let pidl = ILCreateFromPathW(path.as_ptr());
        if pidl.is_null() {
            return Err("无法定位文件".into());
        }
        #[cfg(not(test))]
        let open = windows_sys::Win32::UI::Shell::SHOpenFolderAndSelectItems;
        #[cfg(test)]
        let open = TEST_REVEAL.take().expect("Explorer launch is disabled during tests");
        let hr = open(pidl, 0, std::ptr::null(), 0);
        ILFree(pidl);
        if hr < 0 {
            return Err(format!("无法打开文件夹 ({hr:#x})"));
        }
    }
    Ok(())
}
#[cfg(test)]
mod reveal_view;
#[cfg(test)]
mod tests;
