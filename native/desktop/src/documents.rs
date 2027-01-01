use super::{Editor, Host, blocking, store};
use mio_core::preferences::{LEGACY_PROJECT_EXTENSION, PROJECT_EXTENSION, PROJECT_EXTENSIONS, is_project};
mod protected;
pub(crate) use protected::Location;
use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, String>;
pub(crate) const SAVE_FILTER: crate::picker::Filters<'static> = &[("Recorduo", &[PROJECT_EXTENSION])];
pub(crate) const FORMATS: &[&str] = &[
    PROJECT_EXTENSION,
    LEGACY_PROJECT_EXTENSION,
    "mp4",
    "m4v",
    "mov",
    "mkv",
    "avi",
    "gif",
    "webm",
];
pub fn startup(args: impl Iterator<Item = OsString>) -> Option<PathBuf> {
    let mut args = args.peekable();
    if args
        .peek()
        .is_some_and(|s| s.eq_ignore_ascii_case("--portable"))
    {
        args.next();
    }
    let path = PathBuf::from(args.next()?);
    if args.next().is_some() || path.as_os_str().is_empty() {
        return None;
    }
    let path = std::path::absolute(path).ok()?;
    if store::local(&path).is_err() || !path.is_file() {
        return None;
    }
    Some(path)
}
fn recovery_stem(slot: u32) -> String {
    match slot {
        0 => "Recovery".into(),
        n => format!("Recovery-window-{n}"),
    }
}

impl Host {
    pub fn recovery(&self) -> PathBuf {
        self.profile().join(recovery_stem(self.slot)).with_extension(PROJECT_EXTENSION)
    }
    pub(crate) fn available_recovery(&self) -> Option<PathBuf> {
        let current = self.recovery();
        if current.is_file() {
            return Some(current);
        }
        let legacy = current.with_extension(LEGACY_PROJECT_EXTENSION);
        legacy.is_file().then_some(legacy)
    }
    pub fn forget_recovery(&self) -> Result<()> {
        let mut active = self.recovered.lock().map_err(|_| "自动保存忙")?;
        if let Some(path) = active.as_ref() {
            match fs::remove_file(path) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.to_string()),
            }
            *active = None;
        }
        Ok(())
    }
    fn recover_now(&self, revision: u64) -> Result<()> {
        let e = self.editor.lock().map_err(|_| "工程忙")?;
        let Some(e) = e.as_ref().filter(|e| e.revision == revision) else {
            return Ok(());
        };
        if !e.dirty() {
            return self.forget_recovery();
        }
        let mut active = self.recovered.lock().map_err(|_| "自动保存忙")?;
        let dst = active.clone().unwrap_or_else(|| self.recovery());
        let backup = if active.is_none() && dst.try_exists().map_err(|e| e.to_string())? {
            // Keep an earlier, unopened session recoverable before starting another.
            let mut suffix = [0; 8];
            getrandom::fill(&mut suffix).map_err(|e| e.to_string())?;
            let backup = self.profile().join(format!(
                "{}-{:016x}.{PROJECT_EXTENSION}",
                recovery_stem(self.slot),
                u64::from_le_bytes(suffix)
            ));
            fs::hard_link(&dst, &backup).map_err(|e| e.to_string())?;
            Some(backup)
        } else {
            None
        };
        if let Err(error) = store::save(e.history.current(), &dst, true) {
            // Roll back only our redundant link. Keep the backup if the slot was
            // replaced, disappeared, or its identity can no longer be verified.
            if let Some(backup) = backup
                && same_file::is_same_file(&dst, &backup).unwrap_or(false)
            {
                let _ = fs::remove_file(backup);
            }
            return Err(error);
        }
        *active = Some(dst);
        Ok(())
    }
    fn save_to(&self, e: &mut Editor, path: &Path) -> Result<Value> {
        if self.document_location(path)?.reserved() {
            return Err("请选择个人工程目录".into());
        }
        let writer = Editor::writer_for(Some(e), path)?
            .ok_or("此工程已在另一个窗口打开，请另存为副本。|Open in another window. Save a copy to keep your edits.")?;
        store::save(e.history.current(), path, true)?;
        e.writer = Some(writer);
        e.destination = Some(path.to_owned());
        e.saved = Some(e.history.current().clone());
        e.title = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        e.path = path.to_owned();
        let mut doc = e.session();
        let result = self.update_prefs(|p| {
            p.remember(&path.to_string_lossy());
            Ok(())
        });
        // Both steps are independent. A failed recent-list update must
        // not resurrect an older recovery after the project was saved.
        let cleanup=self.forget_recovery();
        if let Err(err) = result.and(cleanup) {
            super::launch::log(&self.profile(),&err);
            doc["warning"] = err.into()
        }
        Ok(doc)
    }
}
pub(crate) fn save_document(
    
    state: &crate::Shared,
    copy: bool,
    revision: u64,
) -> Result<Option<Value>> {
    let h = state.clone();
    blocking(move || {
        let (dest, source) = {
            let g = h.editor.lock().map_err(|_| "工程忙")?;
            let e = g
                .as_ref()
                .filter(|e| e.revision == revision)
                .ok_or("工程已更改")?;
            (
                e.destination.clone(),
                PathBuf::from(
                    e.history.current().metadata["Source"]
                        .as_str()
                        .ok_or("源视频未找到")?,
                ),
            )
        };
        let dir = if h.document_location(&source)? == Location::Tour {
            crate::picker::documents().unwrap_or_else(||h.profile())
        } else {
            source.parent().ok_or("没有视频目录")?.to_owned()
        };
        let path = if let Some(path) = dest.as_ref().filter(|_| !copy) {
            path.clone()
        } else {
            let suggested = dest.as_ref().unwrap_or(&source).with_extension(PROJECT_EXTENSION);
            let Some(selected)=h.choose("保存工程 · Save project",SAVE_FILTER,
                Some(suggested.file_name().and_then(|s|s.to_str()).ok_or("路径无效")?),Some(&dir))?
            else {
                return Ok(None);
            };
            selected
        };
        let mut g = h.editor.lock().map_err(|_| "工程忙")?;
        let e = g
            .as_mut()
            .filter(|e| e.revision == revision)
            .ok_or("保存期间工程已更改")?;
        h.save_to(e, &path).map(Some)
    })
    
}
pub(crate) fn auto_save(state: &crate::Shared, revision: u64) -> Result<()> {
    let h = state.clone();
    blocking(move || {
        h.recover_now(revision)
            .inspect_err(|e| super::launch::log(&h.profile(), e))
    })
    
}
pub(crate) fn discard_document(state: &crate::Shared) -> Result<()> {
    let mut g = state.editor.lock().map_err(|_| "工程忙")?;
    state.forget_recovery()?;
    *g = None;
    Ok(())
}
pub(crate) fn startup_file(state: &crate::Shared) -> Option<PathBuf> {
    state.incoming.lock().ok()?.take()
}
pub(crate) fn open_given(
    state: &crate::Shared,
    path: PathBuf,
    motion: Option<i32>,
) -> Result<Value> {
    let h = state.clone();
    blocking(move || {
        store::local(&path)?;
        if !path
            .extension()
            .is_some_and(|e| FORMATS.iter().any(|s| e.eq_ignore_ascii_case(s)))
            || !path.is_file()
        {
            return Err("请选择本地工程或视频".into());
        }
        h.install_with_motion(path, motion)
    })
    
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_window_edits_a_copy_and_cannot_overwrite_the_first() {
        let (first, project) = crate::captions::test_files::generated_project();
        let second = Host { home: first.home.clone(), data: Some(first.profile()),
            slot: 1, smoke: true, ..Default::default() };
        second.codecs.set(first.codecs()).ok().unwrap();
        assert_eq!(first.install(project.clone()).unwrap()["writable"], true);
        let duplicate = second.install(project.clone()).unwrap();
        assert_eq!(duplicate["writable"], false);
        assert!(duplicate["warning"].is_string());
        let original = fs::read(&project).unwrap();
        let copy = first.home.join("copy.recorduo");
        {
            let mut edit = second.editor.lock().unwrap();
            let editor = edit.as_mut().unwrap();
            editor.edit("split", 0, 1., 0.).unwrap();
            assert!(second.save_to(editor, &project).is_err());
            assert!(editor.dirty());
            second.save_to(editor, &copy).unwrap();
        }
        assert_eq!(original, fs::read(&project).unwrap());
        assert_eq!(store::load(&copy).unwrap().timeline.clips().len(), 2);
        assert_eq!(first.install(copy.clone()).unwrap()["writable"], false);
        assert_eq!(second.install(project).unwrap()["writable"], true);
    }

    #[test]
    fn windows_sharing_a_profile_only_adopt_and_clear_their_own_recovery() {
        let (first, _) = crate::captions::test_files::generated_project();
        let second = Host {
            home: first.home.clone(),
            data: Some(first.profile()),
            slot: 1,
            smoke: true,
            ..Default::default()
        };
        second.codecs.set(first.codecs()).ok().unwrap();
        let split_and_save = |host: &Host, at| {
            let revision = {
                let mut guard = host.editor.lock().unwrap();
                let editor = guard.as_mut().unwrap();
                editor.edit("split", 0, at, 0.).unwrap();
                editor.revision
            };
            host.recover_now(revision).unwrap();
        };
        assert_eq!(first.recovery(), first.profile().join("Recovery.recorduo"));
        assert_eq!(second.recovery(), first.profile().join("Recovery-window-1.recorduo"));
        split_and_save(&first, 1.);
        let original = fs::read(first.recovery()).unwrap();
        assert_eq!(second.available_recovery(), None);

        let opened = second.install(first.recovery()).unwrap();
        assert_eq!(opened["writable"], false);
        assert!(second.recovered.lock().unwrap().is_none());
        split_and_save(&second, 2.);
        assert_eq!(first.available_recovery(), Some(first.recovery()));
        assert_eq!(second.available_recovery(), Some(second.recovery()));
        assert_eq!(store::load(&second.recovery()).unwrap().timeline.clips().len(), 3);
        assert_eq!(fs::read(first.recovery()).unwrap(), original);

        let own = second.install(second.recovery()).unwrap();
        assert_eq!(own["dirty"], true);
        second.forget_recovery().unwrap();
        assert!(second.available_recovery().is_none());
        assert_eq!(fs::read(first.recovery()).unwrap(), original);
    }

    #[test]
    fn autosave_failure_keeps_old_recovery_without_duplicate_backups() {
        let (host, _) = crate::captions::test_files::generated_project();
        let dst = host.recovery();
        fs::write(&dst, b"previous session").unwrap();
        let backups = || {
            fs::read_dir(host.profile()).unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("Recovery-"))
                .collect::<Vec<_>>()
        };
        // A missing media file fails validation after the hard link is created.
        let source = host.home.join("pending.mp4");
        let model = store::import(&source, mio_media::MediaInfo {
            width: 320, height: 180, duration: 5., fps: 60., has_audio: false,
        }).unwrap();
        let revision = {
            let mut editor = host.editor.lock().unwrap();
            let editor = editor.as_mut().unwrap();
            editor.commit(model);
            editor.revision
        };
        for _ in 0..2 {
            assert!(host.recover_now(revision).is_err());
            assert_eq!(fs::read(&dst).unwrap(), b"previous session");
            assert!(backups().is_empty());
            assert!(host.recovered.lock().unwrap().is_none());
        }
        fs::write(&source, b"metadata only").unwrap();
        host.recover_now(revision).unwrap();
        host.recover_now(revision).unwrap();
        let saved = backups();
        assert_eq!(saved.len(), 1);
        assert_eq!(fs::read(&saved[0]).unwrap(), b"previous session");
        assert!(store::load(&dst).is_ok());
    }

    #[test]
    fn save_restore_undo_and_switch() {
        let path = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let home = path("MIO_ORACLE_DIR").join(format!("recover-{}", std::process::id()));
        let h = Host {
            home: home.clone(),
            smoke: true,
            ..Default::default()
        };
        fs::create_dir_all(h.profile()).unwrap();
        let original = path("MIO_TOUR_DIR").join("示例工程.recorduo");
        let codecs = mio_media::Codecs::open(&path("MIO_FFMPEG_DIR")).unwrap();
        h.codecs.set(Ok(codecs)).ok().unwrap();
        assert!(
            startup(
                [
                    original.clone().into_os_string(),
                    original.clone().into_os_string()
                ]
                .into_iter()
            )
            .is_none()
        );
        assert_eq!(
            startup(["--portable".into(), original.clone().into_os_string()].into_iter()),
            Some(original.clone())
        );
        let doc = h.install(original).unwrap();
        assert_eq!(doc["dirty"], false);
        let rev = {
            let mut e = h.editor.lock().unwrap();
            let e = e.as_mut().unwrap();
            e.edit("split", 0, 1., 0.).unwrap();
            assert!(e.dirty());
            e.revision
        };
        h.recover_now(rev - 1).unwrap();
        assert!(!h.recovery().exists());
        h.recover_now(rev).unwrap();
        assert_eq!(
            store::load(&h.recovery()).unwrap().timeline.clips().len(),
            5
        );
        let rev = {
            let mut e = h.editor.lock().unwrap();
            let e = e.as_mut().unwrap();
            e.edit("undo", 0, 0., 0.).unwrap();
            assert!(!e.dirty());
            e.revision
        };
        h.recover_now(rev).unwrap();
        assert!(!h.recovery().exists());
        let rev = {
            let mut e = h.editor.lock().unwrap();
            let e = e.as_mut().unwrap();
            e.edit("redo", 0, 0., 0.).unwrap();
            e.revision
        };
        h.recover_now(rev).unwrap();
        assert!(h.install(home.join("invalid.recorduo")).is_err());
        assert!(h.recovery().exists());
        let d = h.install(h.recovery()).unwrap();
        assert_eq!(d["dirty"], true);
        assert_eq!(d["writable"], false);
        let next = home.join("new.recorduo");
        let mut g = h.editor.lock().unwrap();
        let e = g.as_mut().unwrap();
        assert!(h.save_to(e, &home.join("bad.mp4")).is_err() && e.dirty());
        let saved = h.save_to(e, &next).unwrap();
        assert_eq!(saved["dirty"], false);
        assert_eq!(saved["title"], "new");
        assert!(!h.recovery().exists());
        assert_eq!(store::load(&next).unwrap(), **e.history.current());
        assert_eq!(h.prefs().unwrap().recent[0], next.to_string_lossy());
    }
}
