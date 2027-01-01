//! Editor-owned session. Device startup and file finalization are blocking worker
//! operations. Status and dispose remain usable while either operation is pending.
use super::{
    Cancel, Result, files,
    protocol::{self as ipc, Command, Request, Stage, Status},
};
use mio_pointer::PointerTrack;
use serde::Serialize;
use std::{
    io::{BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

/// Parent owns the clock, sampler and optional camera. Implementations should
/// keep running() short. Finalization must not hold a shared capture lock.
pub trait Companions: Send + Sync + 'static {
    fn wait_ready(&self, cancel: &Cancel) -> Result<()> {
        cancel.check()
    }
    fn begin(&self, request: &Request) -> Result<()>;
    fn running(&self, active: bool);
    fn finish_pointer(&self) -> Result<PointerTrack>;
    fn finish_camera(&self) -> Result<Option<serde_json::Value>> {
        Ok(None)
    }
    fn dispose(&self);
}
pub struct Recording {
    pub path: PathBuf,
    pub pointer: PointerTrack,
    pub microphone: Option<PathBuf>,
    pub camera: Option<serde_json::Value>,
    pub microphone_error: Option<String>,
    pub speakers_error: Option<String>,
    pub camera_error: Option<String>,
    pub recovery_reason: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub stage: Stage,
    pub elapsed: f64,
    pub recovering: bool,
    #[serde(rename = "speakersInterrupted")]
    pub speakers_interrupted: bool,
    #[serde(rename = "micInterrupted")]
    pub mic_interrupted: bool,
    pub error: Option<String>,
}
struct Promise<T> {
    value: Mutex<Option<T>>,
    wake: Condvar,
}
impl<T: Clone> Promise<T> {
    fn new() -> Self {
        Self {
            value: Mutex::new(None),
            wake: Condvar::new(),
        }
    }
    fn signal(&self, value: T) {
        let mut pending = self.value.lock().unwrap();
        if pending.is_none() {
            *pending = Some(value);
            self.wake.notify_all();
        }
    }
    fn wait(&self, timeout: Duration) -> Option<T> {
        let value = self.value.lock().unwrap();
        let (result, _) = self
            .wake
            .wait_timeout_while(value, timeout, |v| v.is_none())
            .unwrap();
        result.clone()
    }
}
struct Inner {
    request: Option<Request>,
    companions: Option<Arc<dyn Companions>>,
    process: Option<Arc<Mutex<Child>>>,
    command: Option<SyncSender<Command>>,
    stage: Stage,
    elapsed: Duration,
    since: Option<Instant>,
    transition: Option<Arc<Promise<bool>>>,
    stopping: bool,
    recovering: bool,
    disposed: bool,
    error: Option<String>,
    mic_saved: bool,
    mic_error: Option<String>,
    speakers_error: Option<String>,
    owns_stage: bool,
}
impl Default for Inner {
    fn default() -> Self {
        Self {
            request: None,
            companions: None,
            process: None,
            command: None,
            stage: Stage::Startup,
            elapsed: Duration::ZERO,
            since: None,
            transition: None,
            stopping: false,
            recovering: false,
            disposed: false,
            error: None,
            mic_saved: false,
            mic_error: None,
            speakers_error: None,
            owns_stage: false,
        }
    }
}
impl Inner {
    fn running(&mut self, active: bool) {
        if self.since.is_some() == active {
            return;
        }
        if active {
            self.since = Some(Instant::now());
        } else if let Some(start) = self.since.take() {
            self.elapsed += start.elapsed();
        }
        if let Some(side) = &self.companions {
            side.running(active);
        }
    }
    fn complete_transition(&mut self, success: bool) {
        if let Some(change) = self.transition.take() {
            change.signal(success);
        }
    }
    fn send(&self, cmd: Command) -> bool {
        self.command
            .as_ref()
            .is_some_and(|tx| tx.try_send(cmd).is_ok())
    }
}
struct Shared {
    inner: Mutex<Inner>,
    cancel: Cancel,
    started: Promise<Result<()>>,
    finished: Promise<Result<()>>,
    result: Promise<Result<Arc<Recording>>>,
    ffmpeg: PathBuf,
}
impl Shared {
    fn status(&self, status: Status) -> Option<Result<()>> {
        let mut s = self.inner.lock().unwrap();
        if s.disposed || self.cancel.cancelled() {
            return Some(Err("录制会话已结束".into()));
        }
        match status {
            Status::Stage(Stage::Done) => return Some(Ok(())),
            Status::Stage(next) if next != s.stage => {
                s.stage = next;
                if !s.stopping {
                    s.running(next == Stage::Recording);
                }
                if next == Stage::Recording {
                    self.started.signal(Ok(()));
                }
                s.complete_transition(matches!(next, Stage::Recording | Stage::Paused));
            }
            Status::Stage(_) => {}
            Status::MicSaved => s.mic_saved = true,
            Status::MicError(e) => s.mic_error = Some(e),
            Status::SpeakersError(e) => s.speakers_error = Some(e),
            Status::Error(e) => return Some(Err(e)),
        }
        None
    }
    fn stop_sampling(&self) {
        let mut s = self.inner.lock().unwrap();
        s.command = None;
        s.complete_transition(false);
        s.running(false);
    }
    fn child_finished(&self, result: Result<()>) {
        let mut s = self.inner.lock().unwrap();
        if !s.disposed && !s.stopping {
            let reason = result
                .clone()
                .err()
                .unwrap_or_else(|| "录制意外结束".into());
            s.stage = Stage::Error;
            s.error = Some(reason.clone());
            self.started.signal(Err(reason));
        }
        self.finished.signal(result);
    }
    fn observe(self: Arc<Self>, worker: Arc<Mutex<Child>>, output: ChildStdout) {
        let mut reader = BufReader::new(output);
        let mut result = (|| {
            while let Some(line) = ipc::line(&mut reader)? {
                if let Some(status) = Status::parse(&line)?
                    && let Some(done) = self.status(status)
                {
                    return done;
                }
            }
            Err("录制进程意外退出".to_owned())
        })();
        drop(reader);
        // An error or broken pipe may skip Stage::Finalizing. Never capture
        // input or camera frames during the worker's shutdown timeout.
        self.stop_sampling();
        if !wait_exit(&worker, ipc::EXIT) {
            terminate(&worker);
            if !wait_exit(&worker, ipc::EXIT) && result.is_ok() {
                result = Err("录制进程退出超时".into());
            }
        }
        self.child_finished(result);
    }
    fn finalize(
        &self,
        request: &Request,
        side: &Arc<dyn Companions>,
        worker: &Arc<Mutex<Child>>,
    ) -> Result<Arc<Recording>> {
        let (track, camera, finished) = thread::scope(|scope| {
            let pointer = scope.spawn(|| side.finish_pointer());
            let webcam = scope.spawn(|| side.finish_camera());
            let result = match self.finished.wait(ipc::STOP) {
                Some(v) => v,
                None => {
                    let stage = self.inner.lock().unwrap().stage;
                    terminate(worker);
                    if !wait_exit(worker, ipc::TERMINATION) {
                        return Err("录制进程终止超时".to_owned());
                    }
                    Err(format!("录制在 {} 阶段超时", stage.name()))
                }
            };
            self.cancel.check()?;
            let pointer = pointer.join().map_err(|_| "指针线程异常")??;
            let camera = webcam
                .join()
                .unwrap_or_else(|_| Err("摄像头收尾异常".into()));
            Ok((pointer, camera, result))
        })?;
        self.cancel.check()?;
        let (mic_saved, mut microphone_error, speakers_error, owns_stage) = {
            let mut s = self.inner.lock().unwrap();
            (
                s.mic_saved,
                s.mic_error.clone(),
                s.speakers_error.clone(),
                std::mem::take(&mut s.owns_stage),
            )
        };
        let microphone = if owns_stage {
            match files::finalize_microphone(&request.path, request.take, mic_saved) {
                Ok(path) => Some(path),
                Err(e) => {
                    microphone_error.get_or_insert(e);
                    None
                }
            }
        } else {
            None
        };
        let (camera, camera_error) = match camera {
            Ok(v) => (v, None),
            Err(e) => (None, Some(e)),
        };
        files::wait_for_file(&request.path, &self.cancel)?;
        let recovery_reason = finished.err();
        if let Some(reason) = &recovery_reason {
            self.inner.lock().unwrap().recovering = true;
            let stop = track.samples.last().map_or(0., |s| s.time);
            files::recover(&self.ffmpeg, &request.path, reason, stop, &self.cancel)?;
        }
        Ok(Arc::new(Recording {
            path: request.path.clone(),
            pointer: track,
            microphone,
            camera,
            microphone_error,
            speakers_error,
            camera_error,
            recovery_reason,
        }))
    }
}
fn terminate(worker: &Mutex<Child>) {
    let mut child = worker.lock().unwrap();
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
    }
}
fn wait_exit(worker: &Mutex<Child>, budget: Duration) -> bool {
    let start = Instant::now();
    loop {
        if worker.lock().unwrap().try_wait().ok().flatten().is_some() {
            return true;
        }
        if start.elapsed() >= budget {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}
pub struct Recorder(Arc<Shared>);
impl Recorder {
    pub fn new(ffmpeg: PathBuf) -> Self {
        Self(Arc::new(Shared {
            inner: Mutex::new(Inner::default()),
            cancel: Cancel::default(),
            started: Promise::new(),
            finished: Promise::new(),
            result: Promise::new(),
            ffmpeg,
        }))
    }
    pub fn status(&self) -> Snapshot {
        let s = self.0.inner.lock().unwrap();
        Snapshot {
            stage: s.stage,
            elapsed: (s.elapsed + s.since.map_or(Duration::ZERO, |v| v.elapsed())).as_secs_f64(),
            recovering: s.recovering,
            speakers_interrupted: s.speakers_error.is_some(),
            mic_interrupted: s.mic_error.is_some(),
            error: s.error.clone(),
        }
    }
    /// An explicit cancellation before the first recording acknowledgement.
    /// The same lock protects that acknowledgement and activation of the sampler.
    /// The startup worker performs disposal, never the UI/hotkey thread.
    pub fn cancel_startup(&self) -> bool {
        let s = self.0.inner.lock().unwrap();
        if s.stage != Stage::Startup || s.disposed || s.stopping || self.0.cancel.cancelled() {
            return false;
        }
        self.0.cancel.cancel();
        self.0.started.signal(Err("录制已取消".into()));
        true
    }
    pub fn start(&self, request: Request, side: Arc<dyn Companions>) -> Result<()> {
        self.0.cancel.check()?;
        request.validate()?;
        if request.parent != std::process::id() {
            return Err("录制请求属于其他进程".into());
        }
        let line = request.encode()?;
        {
            let mut s = self.0.inner.lock().unwrap();
            self.0.cancel.check()?;
            if s.request.is_some() {
                return Err("已存在录制会话".into());
            }
            s.request = Some(request.clone());
            s.companions = Some(side.clone());
        }
        let startup = || -> Result<()> {
            side.wait_ready(&self.0.cancel)?;
            self.0.cancel.check()?;
            side.begin(&request)?;
            let mut s = self.0.inner.lock().unwrap();
            self.0.cancel.check()?;
            request.validate()?;
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut cmd = std::process::Command::new(&exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let mut worker = cmd
                .arg(ipc::SWITCH)
                .current_dir(exe.parent().unwrap())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let mut input = worker.stdin.take().unwrap();
            let output = worker.stdout.take().unwrap();
            let worker = Arc::new(Mutex::new(worker));
            s.process = Some(worker.clone());
            s.owns_stage = request.microphone.is_some();
            let (tx, rx) = mpsc::sync_channel::<Command>(3);
            s.command = Some(tx);
            drop(s);
            let shared = self.0.clone();
            thread::Builder::new()
                .name("capture-events".into())
                .spawn(move || shared.observe(worker, output))
                .map_err(|e| e.to_string())?;
            thread::Builder::new()
                .name("capture-control".into())
                .spawn(move || {
                    if writeln!(input, "{line}").is_err() {
                        return;
                    }
                    for cmd in rx {
                        if writeln!(input, "{}", cmd.name()).is_err() || cmd == Command::Stop {
                            break;
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
            self.0.started.wait(ipc::STARTUP).ok_or("录制启动超时")??;
            self.0.cancel.check()
        };
        let result = startup();
        if result.is_err() {
            self.dispose();
        }
        result
    }
    pub fn pause(&self, paused: bool) -> bool {
        let wait = {
            let mut s = self.0.inner.lock().unwrap();
            if s.disposed || s.stopping || !matches!(s.stage, Stage::Recording | Stage::Paused) {
                return false;
            }
            if (s.stage == Stage::Paused) == paused {
                return s.transition.is_none();
            }
            if let Some(wait) = &s.transition {
                wait.clone()
            } else {
                if !s.send(if paused {
                    Command::Pause
                } else {
                    Command::Resume
                }) {
                    return false;
                }
                let wait = Arc::new(Promise::new());
                s.transition = Some(wait.clone());
                wait
            }
        };
        wait.wait(ipc::TRANSITION).unwrap_or(false)
    }
    pub fn stop(&self) -> Result<Arc<Recording>> {
        let (request, side, worker) = {
            let mut s = self.0.inner.lock().unwrap();
            self.0.cancel.check()?;
            if s.stopping {
                drop(s);
                loop {
                    if let Some(result) = self.0.result.wait(Duration::from_secs(1)) {
                        return result;
                    }
                    self.0.cancel.check()?;
                }
            }
            let worker = s.process.clone().ok_or("尚未开始录制")?;
            s.stopping = true;
            s.complete_transition(false);
            s.running(false);
            s.send(Command::Stop);
            (
                s.request.clone().unwrap(),
                s.companions.clone().unwrap(),
                worker,
            )
        };
        let result = self.0.finalize(&request, &side, &worker);
        let mut s = self.0.inner.lock().unwrap();
        s.recovering = false;
        match &result {
            Ok(_) => {
                s.stage = Stage::Done;
                s.error = None;
            }
            Err(e) => {
                s.stage = Stage::Error;
                s.error = Some(e.clone());
            }
        }
        self.0.result.signal(result.clone());
        result
    }
    pub fn dispose(&self) {
        let (worker, side, pending) = {
            let mut s = self.0.inner.lock().unwrap();
            if s.disposed {
                return;
            }
            s.disposed = true;
            self.0.cancel.cancel();
            s.command = None;
            s.complete_transition(false);
            s.running(false);
            let pending = if std::mem::take(&mut s.owns_stage) {
                s.request.clone()
            } else {
                None
            };
            (s.process.take(), s.companions.take(), pending)
        };
        self.0.started.signal(Err("录制已取消".into()));
        self.0.finished.signal(Err("录制已取消".into()));
        self.0.result.signal(Err("录制已取消".into()));
        if let Some(child) = worker {
            terminate(&child);
        }
        if let Some(companion) = side {
            companion.dispose();
        }
        if let Some(req) = pending {
            let _ = thread::Builder::new().spawn(move || {
                let _ = files::discard_microphone(&req.path, req.take);
            });
        }
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        self.dispose();
    }
}
#[cfg(test)]
#[path = "session_start_tests.rs"]
mod startup_tests;

#[test]
fn worker_disconnect_stops_sampling_before_process_exit() {
    let recorder = Recorder::new(PathBuf::new());
    let shared = &recorder.0;
    assert!(shared.status(Status::Stage(Stage::Recording)).is_none());
    assert!(shared.inner.lock().unwrap().since.is_some());
    shared.stop_sampling();
    assert!(shared.inner.lock().unwrap().since.is_none());
    assert!(shared.finished.wait(Duration::ZERO).is_none());
    shared.child_finished(Err("test".into()));
    assert_eq!(recorder.status().stage, Stage::Error);
}
#[test]
fn audio_interruptions_roundtrip_and_leave_the_transport_running() {
    let recorder = Recorder::new(PathBuf::new());
    let shared = &recorder.0;
    assert!(shared.status(Status::Stage(Stage::Recording)).is_none());
    let snapshot = recorder.status();
    assert!(!snapshot.speakers_interrupted && !snapshot.mic_interrupted);
    let notice = Status::SpeakersError("设备失效\n\"stereo\"".into());
    let mut bytes = vec![];
    notice.write(&mut bytes).unwrap();
    let line = ipc::line(&mut &bytes[..]).unwrap().unwrap();
    assert_eq!(Status::parse(&line).unwrap(), Some(notice.clone()));
    assert!(Status::parse("speakers-error {").is_err());
    assert!(shared.status(notice).is_none());
    let live = recorder.status();
    assert_eq!(live.stage, Stage::Recording);
    assert!(live.error.is_none() && live.speakers_interrupted && !live.mic_interrupted);
    assert!(shared.status(Status::Stage(Stage::Paused)).is_none());
    assert!(shared.status(Status::MicError("mic".into())).is_none());
    assert_eq!(recorder.status().stage, Stage::Paused);
    assert!(shared.status(Status::Stage(Stage::Recording)).is_none());
    let json = serde_json::to_value(recorder.status()).unwrap();
    assert_eq!(json["speakersInterrupted"], true);
    assert_eq!(json["micInterrupted"], true);
    assert!(shared.status(Status::Stage(Stage::Finalizing)).is_none());
    assert!(shared.status(Status::MicSaved).is_none());
    assert!(shared.status(Status::Stage(Stage::Done)).unwrap().is_ok());
    let s = shared.inner.lock().unwrap();
    assert!(s.mic_saved && s.error.is_none() && !s.recovering);
    assert_eq!(s.mic_error.as_deref(), Some("mic"));
    assert_eq!(s.speakers_error.as_deref(), Some("设备失效\n\"stereo\""));
}
