mod automatic;
mod captions;

mod documents;
mod picker;
mod editor;
mod inspector;
mod feedback;
mod launch;
mod setup;
mod movie;
mod sr;
mod overview;
use macstyle_ui_native::{ink,layout};
mod preview;
mod profile;
mod recording;
mod selection;
mod shelf;
mod speech;
mod store;
use editor::Editor;
use mio_media::Codecs;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Default)]
struct Host {
    slot: u32,
    profile_lock: Mutex<()>,
    last_revision: std::sync::atomic::AtomicU64,
    recovered: Mutex<Option<PathBuf>>,
    incoming: Mutex<Option<PathBuf>>,
    shelf: shelf::Shelf,
    speech: speech::Speech,
    editor: Mutex<Option<Editor>>,
    clipboard: Mutex<Option<mio_core::editing::Clipboard>>,

    preview: preview::Preview,
    crop: inspector::crop::CropPreview,
    drawing: inspector::marks::DrawingMemory,
    movie: movie::Movie,
    codecs: OnceLock<Result<Codecs, String>>,
    runtime_dir: Option<PathBuf>,
    recorder: recording::Hub,
    window: std::sync::atomic::AtomicIsize,
    home: PathBuf,
    videos: Option<PathBuf>,
    data: Option<PathBuf>,
    smoke: bool,
}
impl Host {
    fn codecs(&self) -> Result<Codecs, String> {
        self.codecs
            .get_or_init(|| Codecs::open(&self.ffmpeg_dir()))
            .clone()
    }
    fn stop_frame(&self) {
        self.crop.cancel(None);
        self.preview.invalidate(false);
    }
    fn install(&self, path: PathBuf) -> Result<Value, String> {
        self.install_with_motion(path, None)
    }
    fn install_with_motion(&self, path: PathBuf, motion: Option<i32>) -> Result<Value, String> {
        let codecs = self.codecs()?;
        let location = self.document_location(&path)?;
        let project = mio_core::preferences::is_project(&path);
        let recording = location == documents::Location::Profile && project
            && self.videos.as_ref().is_some_and(|dir| path.starts_with(dir));
        let remember = !self.home.as_os_str().is_empty() && !self.smoke
            && (location == documents::Location::Personal || recording);
        let mut duplicate = false;
        let mut next = if project {
            let writer = if location.reserved() {
                None
            } else {
                let current = self.editor.lock().map_err(|_| "工程忙")?;
                Editor::writer_for(current.as_ref(), &path)?
            };
            let mut editor = Editor::open(&path, &codecs)?;
            duplicate = !location.reserved() && writer.is_none();
            editor.writer = writer;
            if remember {
                self.update_prefs(|p| {
                    p.remember(&path.to_string_lossy());
                    Ok(())
                })?;
            }
            editor
        } else {
            // Probe outside the profile lock. Style and remember the import
            // from the same snapshot, committing only after it opens.
            let model = store::import(&path, codecs.probe(&path)?)?;
            let open = |prefs: &mio_core::preferences::Preferences| {
                Editor::from_import(&path, model, prefs, motion)
            };
            if remember {
                self.update_prefs(|p| {
                    let editor = open(p)?;
                    p.remember(&path.to_string_lossy());
                    Ok(editor)
                })?
            } else {
                open(&self.prefs()?)?
            }
        };
        let recovery = location == documents::Location::Recovery;
        if location.reserved() || duplicate {
            next.destination = None;
        }
        if recovery {
            next.saved = None;
        }
        let mut current = self.editor.lock().map_err(|_| "工程忙")?;
        next.revision = current.as_ref().map_or_else(
            || {
                self.last_revision
                    .load(std::sync::atomic::Ordering::Acquire)
                    + 1
            },
            |e| e.revision + 1,
        );
        if current.is_some() && !recovery {
            self.forget_recovery()?;
        }
        if recovery {
            // Adopt only the slot actually opened, even if both formats exist.
            *self.recovered.lock().unwrap() = Some(self.recovery().with_extension(
                path.extension().ok_or("恢复工程缺少扩展名")?
            ));
        }
        self.crop.cancel(None);
        
        self.preview.end_session();
        self.speech.clear();
        let mut doc = next.session();
        if duplicate {
            doc["warning"] = "此工程已在另一个窗口打开，请另存为副本。|Open in another window. Save a copy to keep your edits.".into();
        }
        *current = Some(next);
        drop(current);
        Ok(doc)
    }
}
type Shared = Arc<Host>;
fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    f()
}
pub(crate) fn open_demo(state: &crate::Shared) -> Result<Value, String> {
    let h = state.clone();
    blocking(move || h.install(h.home.join("Tour/示例工程.recorduo")))
}
pub(crate) fn open_file(state: &crate::Shared, motion: Option<i32>) -> Result<Option<Value>, String> {
    let h = state.clone();
    blocking(move || {
        let path=h.choose("打开工程或视频 · Open project or video",&[("Recorduo / Video",documents::FORMATS)],None,None)?;
        path.map(|p|documents::open_given(&h,p,motion)).transpose()
    })
    
}
pub(crate) fn save_copy(state: &crate::Shared) -> Result<bool, String> {
    let h = state.clone();
    blocking(move || {
        let (model, name) = {
            let lock = h.editor.lock().map_err(|_| "工程忙")?;
            let editor = lock.as_ref().ok_or("没有打开工程")?;
            (
                editor.history.current().clone(),
                format!("{} - 副本.{}", editor.title, mio_core::preferences::PROJECT_EXTENSION),
            )
        };
        let Some(path)=h.choose("另存工程副本 · Save a copy",documents::SAVE_FILTER,Some(&name),None)?
        else {
            return Ok(false);
        };
        if h.document_location(&path)?.reserved() {
            return Err("请选择个人工程目录".into());
        }
        store::save_copy(&model, &path)?;
        Ok(true)
    })
    
}
pub(crate) fn edit(
    state: &crate::Shared,
    op: String,
    index: usize,
    time: f64,
    value: f64,
) -> Result<Value, String> {
    let h = state.clone();
    blocking(move || {
        let mut lock = h.editor.lock().map_err(|_| "工程忙")?;
        let editor = lock.as_mut().ok_or("没有打开工程")?;
        editor.edit(&op, index, time, value)?;
        h.stop_frame();
        let mut value=editor.session();
        if matches!(op.as_str(),"undo"|"redo")&&!editor.dirty()
            &&let Err(e)=h.forget_recovery(){
            launch::log(&h.profile(),&e);
            value["warning"]=e.into();
        }
        Ok(value)
    })
    
}
pub(crate) fn gpu_check() -> Result<String, String> {
    blocking(mio_gpu::self_test)
}

mod view;
mod ui;
mod shell;
mod commands;
mod verify;
impl Host {
    fn ffmpeg_dir(&self) -> PathBuf {
        self.runtime_dir.clone().unwrap_or_else(|| self.home.join("ffmpeg"))
    }
}
