//! One HUD and hotkey owner, one fresh recorder per explicitly confirmed take.
use super::*;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
};

pub(super) const RESTART: u8 = 3;

pub(crate) fn restart_take(hub: &Hub) -> Result<()> {
    let take = hub.current()?;
    // Serialize with pause requests, not with the potentially slow pause itself.
    let _worker = take.pause_worker.lock().unwrap();
    if hub.quitting.load(Ordering::Acquire)
        || !take.request_restart(take.recorder().status().stage)
    {
        return Err(if take.options.language == "en" {
            "Cannot restart in the current recording state."
        } else {
            "当前录制状态无法重新录制。"
        }.into());
    }
    Ok(())
}

impl Take {
    pub(super) fn restarting(&self) -> bool {
        self.choice.load(Ordering::Acquire) == RESTART
    }

    fn request_restart(&self, stage: Stage) -> bool {
        matches!(stage, Stage::Recording | Stage::Paused)
            && self.ready.load(Ordering::Acquire)
            && !self.closed.load(Ordering::Acquire)
            && !self.changing.load(Ordering::Acquire)
            && self.choice.compare_exchange(0, RESTART, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    fn rearm(&self, dir: PathBuf) -> bool {
        self.recorder().dispose();
        let _worker = self.pause_worker.lock().unwrap();
        let mut recorder = self.recorder.lock().unwrap();
        // An exit or stop racing finalization wins. A later stop sees the
        // fresh recorder, even if it lands before the first countdown tick.
        if self.choice.compare_exchange(RESTART, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        *recorder = Arc::new(Recorder::new(dir));
        *self.saving.lock().unwrap() = None;
        *self.countdown.lock().unwrap() = (self.options.countdown, None);
        true
    }
}

// Keep the complete saved project until the replacement is successfully
// finalized. Dropping this guard on any error or startup cancellation keeps it.
// Never delete by re-opening a path that could have changed in the meantime.
struct Previous {
    project: PathBuf,
    files: Option<Vec<fs::File>>,
}

fn pin(path: &Path) -> Option<fs::File> {
    let file = fs::File::options()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.nNumberOfLinks != 1
        || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return None;
    }
    Some(file)
}

fn mark(file: &fs::File, delete: bool) -> bool {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: delete.into() };
    // SAFETY: a live handle with DELETE access and a matching fixed-size struct.
    unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(), FileDispositionInfo, (&raw const disposition).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        ) != 0
    }
}

impl Previous {
    fn protect(segment: &Segment, project: &Path) -> Self {
        let files = (|| {
            let expected = segment.path.with_extension("recorduo");
            if project != expected { return None; }
            let mut files = vec![pin(project)?, pin(&segment.path.with_extension("miopointer"))?];
            for (actual, expected) in take_files(&segment.recording, &segment.path, &segment.mic_stage) {
                if actual != expected { return None; }
                files.push(pin(&actual)?);
            }
            Some(files)
        })();
        Self { project: project.to_owned(), files }
    }

    fn discard(&self) -> bool {
        let Some(files) = &self.files else { return false };
        for (i, file) in files.iter().enumerate() {
            if !mark(file, true) {
                for earlier in &files[..i] { mark(earlier, false); }
                return false;
            }
        }
        true
    }

    fn finish(self, replaced: bool, en: bool, notes: &mut Vec<String>) {
        if !replaced || !self.discard() {
            let text = if en { "Previous recording kept." } else { "已保留上一段录制。" };
            notes.push(format!("{text}\n{}", self.project.display()));
        }
    }
}

pub(super) fn series(
    host: &Host,
    take: &Take,
    controls: isize,
    mut prefs: Preferences,
    mut feed: Option<Arc<Feed>>,
) -> Result<(Value, Vec<String>)> {
    let en = take.options.language == "en";
    let speakers = take.options.speakers.is_some();
    let mut previous: Option<Previous> = None;
    let mut notes = vec![];
    let result: Result<Value> = (|| loop {
        let Some((done, _reservation)) = segment(host, take, controls, &mut prefs, feed.take(), previous.is_some(), &mut notes)?
            else { return Ok(Value::Null) };
        let rec = &done.recording;
        if take.choice.load(Ordering::Acquire) == 2 {
            // Explicit discard after a completed recording, never a cancelled startup.
            let issues = discard(rec, &done.path, &done.mic_stage);
            if let Some(old) = previous.take() {
                old.finish(issues.is_empty() && warnings(rec, false, en).is_empty(), en, &mut notes);
            }
            notes.extend(issues);
            return Ok(Value::Null);
        }
        let retained = |e| interrupted(e, &done.path, en);
        let (path, current) = save_project(host, rec, &prefs, speakers, en).map_err(retained)?;
        if take.restarting() && rec.recovery_reason.is_none() {
            let backup = Previous::protect(&done, &path);
            if take.rearm(host.ffmpeg_dir()) {
                if let Some(old) = previous.replace(backup) {
                    old.finish(current.is_empty(), en, &mut notes);
                }
                continue;
            }
        }
        let session = host.install(path).map_err(retained)?;
        if let Some(old) = previous.take() {
            old.finish(current.is_empty(), en, &mut notes);
        }
        notes.extend(current);
        return Ok(session);
    })();
    if let Some(old) = previous {
        old.finish(false, en, &mut notes);
    }
    match result {
        Ok(session) => Ok((session, notes)),
        Err(error) => {
            notes.insert(0, error);
            Err(notes.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_requires_stable_take_resets_hud_and_yields_to_stop() {
        let hub = Hub::default();
        let take = Arc::new(controls::countdown_fixture());
        *hub.active.lock().unwrap() = Some(take.clone());
        assert!(!take.request_restart(Stage::Recording));
        take.ready.store(true, Ordering::Release);
        *take.countdown.lock().unwrap() = (0, None);
        take.hotkeys.store(7, Ordering::Release);
        assert!(restart_take(&hub).is_err()); // Startup
        for stage in [Stage::Finalizing, Stage::Error, Stage::Done] {
            assert!(!take.request_restart(stage));
        }
        take.changing.store(true, Ordering::Release);
        assert!(!take.request_restart(Stage::Paused));
        take.changing.store(false, Ordering::Release);
        assert!(take.request_restart(Stage::Paused));
        assert!(!take.request_restart(Stage::Paused));
        assert_eq!(hud::capture_status(&hub).unwrap()["restarting"], true);
        *take.saving.lock().unwrap() = Some(Instant::now());
        let original = take.recorder();
        assert!(take.rearm(PathBuf::new()));
        assert!(!Arc::ptr_eq(&original, &take.recorder()));
        let (status, deadline) = hud::timed_status(&hub).unwrap();
        assert!(deadline.is_none());
        assert_eq!(status["restarting"], false);
        assert_eq!(status["saving"], false);
        assert_eq!(status["countdown"], 3);
        assert_eq!(status["hotkeys"], 7);
        assert_eq!(status["elapsed"], 0.);
        assert!(take.request_restart(Stage::Recording));
        hud::capture_stop(&hub).unwrap();
        assert!(!take.rearm(PathBuf::new()));
        assert_eq!(take.choice.load(Ordering::Acquire), 1);
    }

    #[test]
    fn restart_protects_previous_until_saved_and_rejects_unowned_outputs() {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!("mio-retake-{:032x}", u128::from_ne_bytes(nonce)));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("first.mp4");
        let project = path.with_extension("recorduo");
        let pointer = path.with_extension("miopointer");
        let mic = mio_capture::files::microphone(&path);
        let camera = mio_capture::files::camera(&path);
        let other = dir.join("other.flac");
        let files = [&path, &project, &pointer, &mic, &camera];
        for item in files.into_iter().chain([&other]) {
            fs::write(item, b"first").unwrap();
        }
        let mut done = Segment {
            recording: Arc::new(Recording {
                path: path.clone(), microphone: Some(other.clone()),
                camera: Some(json!({"Path": camera})), pointer: Default::default(),
                microphone_error: None, speakers_error: None, camera_error: None, recovery_reason: None,
            }),
            path: path.clone(), mic_stage: dir.join(".stage.flac"),
        };
        assert!(!Previous::protect(&done, &project).discard());
        Arc::get_mut(&mut done.recording).unwrap().microphone = Some(mic.clone());
        let mut notes = vec![];
        let backup = Previous::protect(&done, &project);
        assert!(backup.files.is_some());
        assert!(fs::write(&path, b"replaced").is_err());
        backup.finish(false, false, &mut notes);
        assert_eq!(notes.len(), 1);
        assert!(files.iter().all(|p| p.exists()));
        fs::hard_link(&pointer, dir.join("alias")).unwrap();
        assert!(!Previous::protect(&done, &project).discard());
        fs::remove_file(dir.join("alias")).unwrap();
        Previous::protect(&done, &project).finish(true, false, &mut notes);
        assert_eq!(notes.len(), 1);
        assert!(files.iter().all(|p| !p.exists()));
        assert_eq!(fs::read(&other).unwrap(), b"first");
        fs::remove_file(other).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
