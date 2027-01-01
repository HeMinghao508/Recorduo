//! Local project shelf. Only read a project's media header and cuts for covers.
mod recycle;
pub(crate) use recycle::{confirmation as recycle_confirmation, eligible as can_modify_recent};
use super::{Host, blocking, store};
use mio_core::{
    clock::{Clip, Timeline},
    model::MAX_PROJECT,
    preferences::{PROJECT_EXTENSIONS, is_project as project, project_title},
};
use mio_media::{Cancellation, Codecs};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};
type Result<T> = std::result::Result<T, String>;
#[derive(PartialEq, Eq)]
struct Stamp(PathBuf, u64, SystemTime);
impl Stamp {
    fn read(p: &Path) -> Result<Self> {
        store::local(p)?;
        let m = fs::metadata(p).map_err(|e| e.to_string())?;
        if !m.is_file() {
            return Err("文件不可用".into());
        }
        Ok(Self(
            p.into(),
            m.len(),
            m.modified().map_err(|e| e.to_string())?,
        ))
    }
    fn valid(&self) -> bool {
        Self::read(&self.0).is_ok_and(|v| v == *self)
    }
}
struct Cover {
    project: Stamp,
    source: Stamp,
    bytes: Vec<u8>,
}
#[derive(Default)]
pub struct Shelf {
    covers: Mutex<VecDeque<Cover>>,
    active: Mutex<HashMap<u64, Cancellation>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Head {
    version: u32,
    source: String,
    width: u32,
    height: u32,
    fps: f64,
    source_duration: f64,
    clips: Vec<Clip>,
}
impl Head {
    fn read(p: &Path) -> Result<Self> {
        store::local(p)?;
        if fs::metadata(p).map_err(|e| e.to_string())?.len() > MAX_PROJECT as u64 {
            return Err("工程超过上限".into());
        }
        let mut data = vec![];
        File::open(p)
            .map_err(|e| e.to_string())?
            .take(MAX_PROJECT as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() > MAX_PROJECT {
            return Err("工程超过上限".into());
        }
        serde_json::from_slice(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data))
            .map_err(|e| e.to_string())
    }
    fn times(&self) -> Result<(f64, f64)> {
        if self.version != 1
            || self.width == 0
            || self.height == 0
            || self.width.max(self.height) > 16384
            || self.fps <= 0.
            || !self.fps.is_finite()
            || self.source_duration <= 0.
            || !self.source_duration.is_finite()
            || self.clips.is_empty()
        {
            return Err("工程头无效".into());
        }
        let c = self.clips[0];
        let timeline = Timeline::new(self.clips.clone(), self.source_duration)?;
        let duration = timeline.duration();
        if !(0.0..=604800.).contains(&duration) || duration == 0. {
            return Err("时长越界".into());
        }
        let t = (c.input + 0.55f64.min((c.out - c.input) * 0.5)) * self.fps;
        Ok((duration, (t + 1e-6).floor() / self.fps))
    }
}
impl Shelf {
    fn render(&self, codecs: &Codecs, path: &Path, cancel: &Cancellation) -> Result<Vec<u8>> {
        let mut lru = self.covers.lock().map_err(|_| "封面不可用")?;
        let key = Stamp::read(path)?;
        if let Some(i) = lru.iter().position(|c| c.project.0 == path) {
            let c = lru.remove(i).unwrap();
            if c.project == key && c.source.valid() {
                let result = c.bytes.clone();
                lru.push_front(c);
                return Ok(result);
            }
        }
        let (source, width, height, duration, at) = if project(path) {
            let head = Head::read(path)?;
            let (duration, at) = head.times()?;
            let media = store::resolve(path.parent().ok_or("工程目录无效")?, &head.source)?;
            (media, head.width, head.height, duration, at)
        } else {
            let info = codecs.probe_cancellable(path, cancel)?;
            if info.fps <= 0. || info.duration <= 0. {
                return Err("没有视频".into());
            }
            (
                path.to_owned(),
                info.width,
                info.height,
                info.duration,
                (0.55f64.min(info.duration / 2.) * info.fps + 1e-6).floor() / info.fps,
            )
        };
        let asset = Stamp::read(&source)?;
        let mut pic = codecs.cover(&source, at, width, height, cancel)?;
        if !key.valid() || !asset.valid() {
            return Err("读取期间文件有变动".into());
        }
        let mut bytes = Vec::with_capacity(pic.bgra.len() + 24);
        for x in [pic.width, pic.height, width, height] {
            bytes.extend(x.to_le_bytes())
        }
        bytes.extend(duration.to_le_bytes());
        bytes.append(&mut pic.bgra);
        lru.push_front(Cover {
            project: key,
            source: asset,
            bytes: bytes.clone(),
        });
        lru.truncate(16);
        Ok(bytes)
    }
    // Reserve before sending to the bounded worker queue. Leaving the
    // viewport can then cancel a queued request as well as an active one.
    pub(crate) fn reserve(&self,request:u64)->bool{
        let mut active=self.active.lock().unwrap();
        if active.len()>=32||active.contains_key(&request){return false}
        active.insert(request,Cancellation::default());true
    }
    pub fn stop(&self) {
        if let Ok(mut q) = self.active.lock() {
            for (_, c) in q.drain() {
                c.cancel()
            }
        }
    }
}
fn recent(h: &Host, path: &Path) -> Result<()> {
    store::local(path)?;
    if !h.prefs()?.entries().iter().any(|s| Path::new(s) == path) {
        return Err("请重新选择最近工程".into());
    }
    Ok(())
}
pub(crate) fn shelf_cover(
    state: &crate::Shared,
    path: PathBuf,
    request: u64,
) -> Result<crate::commands::Response> {
    let h = state.clone();
    let cancel=h.shelf.active.lock().unwrap().get(&request).cloned()
        .ok_or("封面读取已取消")?;
    blocking(move || {
        let r = recent(&h, &path).and_then(|_| h.shelf.render(&h.codecs()?, &path, &cancel));
        h.shelf.active.lock().unwrap().remove(&request);
        r.map(crate::commands::Response::new)
    })
    
}
pub(crate) fn stop_cover(state: &crate::Shared, request: u64) {
    if let Some(c) = state.shelf.active.lock().unwrap().remove(&request) {
        c.cancel()
    }
}
// Keep the original UTC file stamp for sorting. Resolve the project date in
// the local time zone once per listing, including the rules for its year.
fn local_modified(ticks: u64) -> Option<[u16; 5]> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(time: *const FILETIME, utc: *mut SYSTEMTIME) -> i32;
        fn SystemTimeToTzSpecificLocalTimeEx(
            zone: *const std::ffi::c_void, utc: *const SYSTEMTIME, local: *mut SYSTEMTIME,
        ) -> i32;
    }
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: All input and output structs are live, separate Win32 values.
    // A null zone requests the system's current dynamic time zone.
    unsafe {
        if FileTimeToSystemTime(&time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
    }
    Some([local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute])
}

pub(crate) fn shelf_list(state: &crate::Shared) -> Result<Value> {
    use std::os::windows::fs::MetadataExt;
    let h = state.clone();
    blocking(move || {
        let p = h.prefs()?;
        let mut local = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut local) };
        // entries() puts pinned items before recent ones. Preserve their
        // actual recent ranks even when the stored path casing differs.
        let ranks: HashMap<_, _> = p.recent.iter().enumerate()
            .map(|(i, path)| (path.to_uppercase(), i)).collect();
        let list = p.entries().into_iter().filter_map(|path| {
            let f = Path::new(&path);
            store::local(f).ok()?;
            let file = f.metadata().ok().filter(|m| m.is_file());
            let modified = file.as_ref().map(|m| m.last_write_time()).filter(|&v| v != 0);
            Some(json!({
                "path":path, "title":project_title(f, local.wYear),
                "name":f.file_stem().unwrap_or_default().to_string_lossy(),
                "pinned":p.pinned.contains(&path), "missing":file.is_none(),
                "project":project(f), "recyclable":recycle::eligible(&h,f),
                "recentIndex":ranks.get(&path.to_uppercase()),
                "modified":modified, "modifiedLocal":modified.and_then(local_modified)
            }))
        }).collect::<Vec<_>>();
        Ok(json!({"entries":list,"recovery":h.available_recovery().is_some(),"fps":p.capture_fps,"countdown":p.countdown,"keys":p.show_all_keys_on_capture}))
    })
}
pub(crate) fn set_capture_pref(
    state: &crate::Shared,
    fps: i32,
    countdown: i32,
    keys: bool,
) -> Result<()> {
    if ![30, 60].contains(&fps) || ![0, 3, 5, 10].contains(&countdown) {
        return Err("无效录制参数".into());
    }
    state.update_prefs(|p| {
        p.capture_fps = fps;
        p.countdown = countdown;
        p.show_all_keys_on_capture = keys;
        Ok(())
    })
}
pub(crate) fn shelf_action(
    state: &crate::Shared,
    path: PathBuf,
    action: String,
    name: Option<String>,
    confirmation: Option<recycle::Identity>,
) -> Result<()> {
    let h = state.clone();
    blocking(move || {
        recent(&h, &path)?;
        let text = path.to_str().ok_or("路径无效")?;
        let _writer = if project(&path) && matches!(action.as_str(), "rename" | "recycle") {
            Some(crate::launch::Session::project(&path)?
                .ok_or("工程正在编辑，请先关闭对应窗口。|This project is open. Close it first.")?)
        } else { None };
        match &*action {
            "reveal" => super::movie::reveal_item(&path),
            "recycle" => recycle::request(&h,&path,confirmation.as_ref()),
            "rename" => {
                h.rename_item(&path, &name.ok_or("名称无效")?)?;
                Ok(())
            }
            "relink" if !path.exists() => {
                let filter: &[&str] = if project(&path) {
                    PROJECT_EXTENSIONS
                } else {
                    &["mp4", "mkv", "mov", "m4v", "avi", "webm", "gif"]
                };
                let choice=h.pick_asset("重新链接 · Relink",&[("Recorduo",filter)])?;
                let Some(next)=choice else {
                    return Ok(());
                };
                store::local(&next)?;
                if !next.is_file()
                    || !next
                        .extension()
                        .is_some_and(|e| filter.iter().any(|s| e.eq_ignore_ascii_case(s)))
                {
                    return Err("请选择相同类型的本地文件".into());
                }
                h.update_prefs(|p| {
                    p.replace_path(text, next.to_str());
                    Ok(())
                })
            }
            "pin" | "unpin" | "remove" => h.update_prefs(|p| {
                if action == "remove" {
                    p.replace_path(text, None)
                } else {
                    p.pin(text, action == "pin")
                }
                Ok(())
            }),
            _ => Err("无法执行该操作".into()),
        }
    })
    
}
pub(crate) fn open_recent(
    state: &crate::Shared,
    path: Option<PathBuf>,
    motion: Option<i32>,
) -> Result<Value> {
    let h = state.clone();
    blocking(move || {
        let path = if let Some(p) = path {
            recent(&h, &p)?;
            p
        } else {
            h.available_recovery().ok_or("未找到恢复工程")?
        };
        h.shelf.stop();
        h.install_with_motion(path, motion)
    })
    
}
pub(crate) fn return_home(state: &crate::Shared) -> Result<()> {
    let mut e = state.editor.lock().map_err(|_| "工程忙")?;
    state.crop.cancel(None);
    state.preview.end_session();
    state.forget_recovery()?;
    if let Some(previous) = e.as_ref() {
        state
            .last_revision
            .store(previous.revision, std::sync::atomic::Ordering::Release);
    }
    state.speech.clear();
    *e = None;
    *state.clipboard.lock().unwrap() = None;
    Ok(())
}

#[cfg(test)] mod tests;
