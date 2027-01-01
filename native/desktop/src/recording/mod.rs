//! Host boundary for recording. This state is independent of Editor and is
//! inert until a recording or an explicit picker/preview command is requested.
#[cfg(all(test,feature="capture-check"))]
pub(crate) mod joint;
pub mod hud;
pub mod camera;
mod restart;
mod last_source;
pub(crate) use restart::restart_take;
#[cfg(test)]
pub(crate) mod workflow;
use crate::{Host, Shared, blocking, store};
use mio_capture::{
    Cancel, Result,
    camera::{Camera, Feed},
    device::{self, Device, Kind, Meter},
    pointer::Sampler,
    protocol::{Request, Stage},
    session::{Companions, Recorder, Recording},
    source::{Source, SystemDesktop, Target},
};
use mio_core::{
    model::Model,
    preferences::{Placement, Preferences, recording_name},
};
use mio_pointer::PointerTrack;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};


#[derive(Default)]
pub struct Hub {
    quitting: AtomicBool,
    active: Mutex<Option<Arc<Take>>>,
    // A capture target belongs to this session. Only devices survive relaunch.
    last_source: Mutex<Option<Value>>,
    meters: Mutex<[Option<(String, Meter)>; 2]>,
    camera: Mutex<Option<camera::View>>,
    switching: Mutex<()>,
}
impl Hub {
    // Request normal finalization before the UI joins its worker. A render
    // failure can exit the message loop without delivering WM_CLOSE.
    pub(crate) fn request_exit(&self) {
        self.quitting.store(true, Ordering::Release);
        if let Ok(t)=self.current(){t.choose(true)}
    }
    fn require_ready(&self, options: &Options) -> Result<()> {
        let meters = self.meters.lock().unwrap();
        for (requested, current) in [options.microphone.as_ref(), options.speakers.as_ref()]
            .into_iter()
            .zip(meters.iter())
        {
            if let Some(requested) = requested
                && !current.as_ref().is_some_and(|(id, m)| {
                    id == requested
                        && matches!(
                            m.sample().state,
                            device::MeterState::Ready | device::MeterState::Muted
                        )
                })
            {
                return Err(if options.language == "en" {
                    "Audio device not ready. Wait, switch or disable the unavailable device."
                } else {
                    "音频设备未就绪，请等待连接完成，或切换、关闭不可用的音频设备。"
                }
                .into());
            }
        }
        Ok(())
    }
    fn current(&self) -> Result<Arc<Take>> {
        self.active
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "录制未启动".into())
    }
    fn switch_meter(&self,kind:Kind,id:Option<String>,start:impl FnOnce(Kind,String)->Result<Meter>)->Result<()>{
        let _switch=self.switching.lock().unwrap();
        let index=match kind{
            Kind::Microphone=>0,Kind::Speakers=>1,_=>return Err("非法音频类型".into())
        };
        let old=self.meters.lock().unwrap()[index].take();
        if let Some((_,meter))=old{meter.stop()}
        if let Some(id)=id{
            if self.current().is_ok(){return Err("录制期间无法切换设备".into())}
            let meter=start(kind,id.clone())?;
            self.meters.lock().unwrap()[index]=Some((id,meter));
        }
        Ok(())
    }
    fn stop_meters(&self) {
        let meters = std::mem::take(&mut *self.meters.lock().unwrap());
        for (_, meter) in meters.into_iter().flatten() {
            meter.stop();
        }
    }
    pub fn shutdown(&self) {
        if let Ok(t) = self.current() {
            t.choice.store(1, Ordering::Release);
            t.recorder().dispose();
        }
        self.stop_meters();
        let preview = self.camera.lock().unwrap().take();
        if let Some(c) = preview {
            c.feed.close();
        }
    }
}
pub fn worker_mode(home: &Path) -> Option<i32> {
    if std::env::args_os().nth(1).as_deref()
        != Some(std::ffi::OsStr::new(mio_capture::protocol::SWITCH))
    {
        return None;
    }
    if std::env::args_os().len() != 2 {
        return Some(2);
    }
    let Ok(runtime) = crate::setup::offline(home, false) else { return Some(2) };
    Some(mio_capture::worker::run(|request, ctl| {
        mio_capture::screen::record(request, ctl, &runtime.directory)
    }))
}
fn interactive(host: &Host) -> Result<()> {
    #[cfg(all(test,feature="capture-check"))]
    if joint::active(){return Err("Generated recording check cannot open user devices".into())}
    if host.smoke {
        return Err("自动验证禁用真实采集".into());
    }
    Ok(())
}
pub(crate) fn capture_targets(state: &crate::Shared) -> Result<Vec<Target>> {
    #[cfg(all(test,feature="capture-check"))]
    if let Some(target)=joint::target(){return Ok(vec![target.clone()])}
    interactive(&state)?;
    blocking(|| Target::enumerate(&SystemDesktop))
}
/// Resolve on the job thread. Enumerating targets alone must never open a device.
pub(crate) fn capture_choices(state: &Shared, restore: bool) -> Result<Value> {
    let targets = capture_targets(state)?;
    target_choices(state, &targets, restore)
}
fn target_choices(state: &Shared, targets: &[Target], restore: bool) -> Result<Value> {
    let mut result = json!({"targets":targets});
    if restore {
        let saved = state.prefs()?.last_recording;
        // Older profiles can contain a region or window. Never use it on launch.
        result["devices"] = saved["devices"].clone();
        if let Some(source) = state.recorder.last_source.lock().unwrap().as_ref() {
            result["previous"] = json!(last_source::resolve(source, targets));
        }
        #[cfg(all(test,feature="capture-check"))]
        if let Some(target) = joint::target() { result["previous"] = json!(target); }
    }
    Ok(result)
}
pub(crate) fn capture_devices(state: &crate::Shared, kind: Kind) -> Result<Value> {
    #[cfg(all(test,feature="capture-check"))]
    if joint::active(){return joint::devices::list(kind)}
    interactive(&state)?;
    blocking(move || {
        let d = device::enumerate(kind)?;
        Ok(json!({"list":d.list,"default":d.default}))
    })
    
}
pub(crate) fn capture_meter(

    state: &crate::Shared,
    kind: Kind,
    id: Option<String>,
) -> Result<()> {
    #[cfg(all(test,feature="capture-check"))]
    if joint::active(){return joint::devices::meter(&state.recorder,kind,id)}
    interactive(&state)?;
    let owner=state.clone();
    blocking(move||owner.recorder.switch_meter(kind,id,Meter::start))
    
}
pub(crate) fn capture_levels(hub: &crate::recording::Hub) -> Value {
    let meters = hub.meters.lock().unwrap();
    let sample = |i: usize| {
        meters[i].as_ref().map_or_else(
            || json!({"state":"unavailable","peak":0}),
            |(_, m)| json!(m.sample()),
        )
    };
    json!({"microphone":sample(0),"speakers":sample(1)})
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    source: Source,
    fps: u32,
    microphone: Option<String>,
    speakers: Option<String>,
    camera: Option<Device>,
    #[serde(default)]
    display_keys: bool,
    #[serde(default)]
    countdown: u32,
    #[serde(default)]
    language: String,
    #[serde(default)]
    theme: String,
}
impl Options {
    fn device_settings(&self) -> Value {
        json!({
            "devices": {
                "microphone": self.microphone,
                "speakers": self.speakers,
                "camera": self.camera.as_ref().map(|c| &c.id),
            }
        })
    }
}
struct Take {
    options: Options,
    recorder: Mutex<Arc<Recorder>>,
    choice: AtomicU8,
    // Publish the digit and final tick deadline as one snapshot for the HUD.
    countdown: Mutex<(u32, Option<Instant>)>,
    saving: Mutex<Option<Instant>>,
    changing: AtomicBool,
    pause_worker: Mutex<Option<thread::JoinHandle<()>>>,
    ready: AtomicBool,
    hotkeys: AtomicU8,
    closed: AtomicBool,
}
impl Take {
    fn countdown(&self) {
        for i in (1..=self.options.countdown).rev() {
            let deadline = Instant::now() + Duration::from_secs(1);
            *self.countdown.lock().unwrap() = (i, (i == 1).then_some(deadline));
            while Instant::now() < deadline && self.pending() {
                thread::sleep(Duration::from_millis(15));
            }
            if !self.pending() {
                break;
            }
        }
        *self.countdown.lock().unwrap() = (0, None);
    }
    fn recorder(&self) -> Arc<Recorder> {
        self.recorder.lock().unwrap().clone()
    }
    fn choose(&self, save: bool) {
        // Stop and app exit can withdraw a restart while the previous take
        // is being finalized. Neither may reverse a confirmed discard.
        if self.choice.try_update(Ordering::AcqRel, Ordering::Acquire, |choice| {
            (choice == 0 || (save && choice == restart::RESTART)).then_some(if save { 1 } else { 2 })
        }).is_ok() {
            // Only cancel a pending start. An acknowledged recording must
            // always finish through stop(), even during a pause transition.
            self.recorder().cancel_startup();
        }
    }
    fn pending(&self) -> bool {
        self.choice.load(Ordering::Acquire) == 0
    }
}
struct Sides {
    sampler: Mutex<Option<Sampler>>,
    camera: Mutex<Option<Camera>>,
    feed: Option<Arc<Feed>>,
    placement: Placement,
    dir: PathBuf,
    controls: isize,
    display: bool,
}
impl Companions for Sides {
    fn wait_ready(&self, token: &Cancel) -> Result<()> {
        if let Some(feed) = &self.feed {
            feed.wait(token)?;
        }
        token.check()
    }
    fn begin(&self, req: &Request) -> Result<()> {
        #[cfg(all(test,feature="capture-check"))]
        if joint::active(){return joint::validate(req).map(|_|())}
        let target = req.resolve(&SystemDesktop)?;
        if let Some(feed) = &self.feed {
            *self.camera.lock().unwrap() = Some(Camera::start(
                &self.dir,
                feed.clone(),
                &req.path,
                json!(self.placement),
            )?);
        }
        *self.sampler.lock().unwrap() = Some(Sampler::start(target, self.controls, self.display)?);
        Ok(())
    }
    fn running(&self, active: bool) {
        if let Some(s) = self.sampler.lock().unwrap().as_ref() {
            s.running(active);
        }
        if let Some(c) = self.camera.lock().unwrap().as_ref() {
            c.running(active);
        }
    }
    fn finish_pointer(&self) -> Result<PointerTrack> {
        #[cfg(all(test,feature="capture-check"))]
        if joint::active(){return Ok(joint::pointer())}
        self.sampler
            .lock()
            .unwrap()
            .take()
            .map(Sampler::finish)
            .ok_or_else(|| "指针记录未启动".into())
    }
    fn finish_camera(&self) -> Result<Option<Value>> {
        let Some(feed) = &self.feed else { return Ok(None) };
        let camera = self.camera.lock().unwrap().take();
        feed.finish_recording(camera)
    }
    fn dispose(&self) {
        self.sampler.lock().unwrap().take();
        let camera = self.camera.lock().unwrap().take();
        if let Some(encoder) = camera {
            encoder.cancel_and_wait();
        }
        if let Some(feed) = &self.feed {
            feed.close();
        }
    }
}

fn next_path(folder: &Path) -> Result<(PathBuf, fs::File)> {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut now);
    }
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    reserve_path(
        folder,
        [
            now.wYear,
            now.wMonth,
            now.wDay,
            now.wHour,
            now.wMinute,
            now.wSecond,
        ],
    )
}

// The capture worker requires a nonexistent MP4. Claim its stem separately
// before starting any encoders, including when two instances finish a
// countdown in the same second. Windows drops the claim on process exit.
fn reserve_path(folder: &Path, stamp: [u16; 6]) -> Result<(PathBuf, fs::File)> {
    use std::{collections::HashSet, io::ErrorKind, os::windows::fs::OpenOptionsExt};
    use windows_sys::Win32::{
        Foundation::ERROR_SHARING_VIOLATION,
        Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_FLAG_DELETE_ON_CLOSE},
    };
    let mut busy = HashSet::new();
    loop {
        let path = recording_name(folder, stamp, |p| busy.contains(p) || p.exists());
        let marker = path.with_extension("recorduo.lock");
        match fs::File::options().write(true).create_new(true).share_mode(0)
            .attributes(FILE_ATTRIBUTE_HIDDEN).custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(&marker)
        {
            // A previous owner may have committed and released between the
            // initial search and our successful claim.
            Ok(file) if !path.try_exists().map_err(|e| e.to_string())? => return Ok((path, file)),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists
                || e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) || marker.exists() => {}
            Err(e) => return Err(e.to_string()),
        }
        busy.insert(path);
    }
}
fn warnings(recording: &Recording, missing_system: bool, en: bool) -> Vec<String> {
    let messages = [
        (
            recording.microphone_error.is_some(),
            "麦克风录制中断。录屏已保留，请检查麦克风连接和权限。",
            "Microphone interrupted. Screen capture saved. Check the microphone connection and permissions.",
        ),
        (
            recording.speakers_error.is_some(),
            "系统声音录制中断。已保留画面和中断前的声音，请检查播放设备。",
            "System audio interrupted. Video and earlier audio were kept. Check the playback device.",
        ),
        (
            missing_system && recording.speakers_error.is_none(),
            "未录到系统声音，请检查播放设备。",
            "System audio missing. Check the playback device.",
        ),
        (
            recording.camera_error.is_some(),
            "摄像头录制中断。屏幕录制已保留，不完整的摄像头文件未加入工程。",
            "Camera interrupted. Screen capture saved. The incomplete camera file was left out of the project.",
        ),
        (
            recording.recovery_reason.is_some(),
            "已恢复录制。设备未正常结束，最后几秒可能缺失，请检查片尾。",
            "Recording recovered. Check the end of the recording for missing frames.",
        ),
    ];
    messages
        .into_iter()
        .filter(|(show, _, _)| *show)
        .map(|(_, zh, english)| if en { english } else { zh }.to_owned())
        .collect()
}
fn source_error(error: String, en: bool) -> String {
    if !en { return error }
    match error.as_str() {
        mio_capture::source::OFFSCREEN_WINDOW =>
            "Move the selected window back onto a display before recording.".into(),
        "所选窗口或显示器不可用" => "The selected window or display is unavailable.".into(),
        "录制区域过小或不可用" => "The capture area is too small or unavailable.".into(),
        "所选显示器已移除" => "The selected display was disconnected.".into(),
        _ => error,
    }
}
fn interrupted(e: String, path: &Path, en: bool) -> String {
    let mut message = if e.contains("超时") || e.to_ascii_lowercase().contains("timeout") {
        if en {
            "A capture device did not respond in time."
        } else {
            "设备未在限定时间内响应。"
        }
        .to_owned()
    } else {
        source_error(e, en)
    };
    if path.exists() {
        let warning = if en {
            "The recording was retained and may be incomplete."
        } else {
            "已保留录制文件，部分片段可能不完整。"
        };
        message.push_str(&format!("\n{warning}\n{}", path.display()));
    }
    message
}
fn take_files(recording: &Recording, path: &Path, stage: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut files = vec![(recording.path.clone(), path.to_owned())];
    let camera = recording
        .camera
        .as_ref()
        .and_then(|v| v["Path"].as_str())
        .map(PathBuf::from);
    let expected_camera = mio_capture::files::camera(path);
    let expected_mic = if recording.microphone.as_deref() == Some(stage) {
        stage.to_owned()
    } else {
        mio_capture::files::microphone(path)
    };
    if let Some(mic) = &recording.microphone {
        files.push((mic.clone(), expected_mic));
    }
    if let Some(cam) = camera {
        files.push((cam, expected_camera));
    }
    files
}
fn discard(recording: &Recording, path: &Path, stage: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    for (actual, expected) in take_files(recording, path, stage) {
        if actual != expected {
            warnings.push("文件名与本次录制不一致，已保留文件".to_owned());
        } else if let Err(e) = fs::remove_file(actual) {
            warnings.push(e.to_string());
        }
    }
    warnings
}
fn save_project(
    host: &Host,
    recording: &Recording,
    prefs: &Preferences,
    speakers: bool,
    en: bool,
) -> Result<(PathBuf, Vec<String>)> {
    let path = &recording.path;
    let info = host.codecs()?.probe(path)?;
    let pointer = path.with_extension("miopointer");
    let project = path.with_extension("recorduo");
    if pointer.exists() || project.exists() {
        return Err("录制期间有其他文件占用了工程名称，已保留录制视频".into());
    }
    let mut doc = store::import(path, info)?.to_document();
    doc["PointerPath"] = json!(pointer);
    doc["SystemAudio"] = json!(info.has_audio);
    if let Some(mic) = &recording.microphone {
        doc["Microphone"] = json!({"Path":mic,"Volume":1.0,"Muted":false});
    }
    if let Some(camera) = &recording.camera {
        let mut item = camera.clone();
        item["Roundness"] = json!(prefs.webcam_roundness);
        item["Mirror"] = json!(prefs.webcam_mirror);
        item["Margin"] = json!(prefs.webcam_margin);
        item["AvoidCursor"] = true.into();
        doc["Webcam"] = item;
    }
    let mut doc = prefs.apply_new(&Model::parse(doc)?, true)?.to_document();
    if !recording.pointer.keys.is_empty() {
        doc["Cursor"]["ShowKeys"] = true.into();
    }
    if recording
        .pointer
        .display_keys
        .as_ref()
        .is_some_and(|k| !k.is_empty())
    {
        doc["ShowAllKeys"] = true.into();
        doc["Cursor"]["ShowKeys"] = true.into();
    }
    let model = Model::parse(doc)?;
    // Commit a new sidecar without replacing a file created during recording.
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let id = u128::from_ne_bytes(nonce);
    let unique = path.with_added_extension(format!("{id:032x}.miopointer"));
    if unique.exists() {
        return Err("录制临时文件冲突".into());
    }
    mio_pointer::save(&unique, &recording.pointer, info.duration)?;
    let link = fs::hard_link(&unique, &pointer);
    if let Err(e) = link {
        if pointer.exists() {
            return Err(format!("指针保存在 {}，无法提交 {e}", unique.display()));
        }
        let bytes = fs::read(&unique).map_err(|e| e.to_string())?;
        store::write_new(&pointer, &bytes)?;
    }
    let _ = fs::remove_file(&unique);
    store::save_copy(&model, &project)?;
    Ok((project, warnings(recording, speakers && !info.has_audio, en)))
}
#[cfg(test)]
fn project(
    host: &Host,
    recording: &Recording,
    prefs: &Preferences,
    speakers: bool,
    en: bool,
) -> Result<(Value, Vec<String>)> {
    let (path, notes) = save_project(host, recording, prefs, speakers, en)?;
    Ok((host.install(path)?, notes))
}

fn run(

    host: &Host,
    take: &Arc<Take>,
    controls:isize,
    prefs: Preferences,
    feed: Option<Arc<Feed>>,
) -> Result<(Value, Vec<String>)> {
    let ready = Instant::now();
    while !take.ready.load(Ordering::Acquire) && take.pending() {
        if ready.elapsed() > Duration::from_secs(12) {
            return Err("录制控制条未就绪".into());
        }
        thread::sleep(Duration::from_millis(15));
    }
    if !take.pending(){return Ok((Value::Null,vec![]))}
    let _keys = hud::keys(controls, take.clone())?;
    restart::series(host, take, controls, prefs, feed)
}

struct Segment {
    recording: Arc<Recording>,
    path: PathBuf,
    mic_stage: PathBuf,
}

fn segment(
    host: &Host,
    take: &Take,
    controls: isize,
    prefs: &mut Preferences,
    mut feed: Option<Arc<Feed>>,
    again: bool,
    notes: &mut Vec<String>,
) -> Result<Option<(Segment, fs::File)>> {
    take.countdown();
    if !take.pending() {
        return Ok(None);
    }
    let folder = match host.videos.clone() {
        Some(portable) => portable,
        None=>PathBuf::from(std::env::var_os("USERPROFILE").ok_or("无法定位视频目录")?).join("Videos/Recorduo"),
    };
    let (path, reservation) = next_path(&folder)?;
    let o = &take.options;
    let request = Request::new(
        &o.source,
        &path,
        o.fps,
        o.microphone.clone(),
        o.speakers.clone(),
    )?;
    if again {
        o.source.checked_bounds(&SystemDesktop)
            .map_err(|e| source_error(e, o.language == "en"))?;
        if !take.pending() { return Ok(None); }
        // The previous capture closed its feed. Only reopen the exact device
        // selected for this session. Audio IDs go straight to the new worker.
        feed = camera::selected(host, &host.recorder, o, &host.ffmpeg_dir(), prefs)?;
    }
    let side = Arc::new(Sides {
        sampler: Mutex::new(None),
        camera: Mutex::new(None),
        feed,
        dir: host.ffmpeg_dir(),
        placement: prefs.webcam,
        controls,
        display: o.display_keys,
    });
    let en = o.language == "en";
    let retained = |e| interrupted(e, &path, en);
    let mic_stage = mio_capture::files::stage(&path, request.take);
    if !take.pending() { return Ok(None); }
    let recorder = take.recorder();
    if let Err(e) = recorder.start(request, side) {
        if !take.pending() && e == "录制已取消" {
            // A slow worker may already have opened a destination. Don't
            // publish a tiny project or discard a file without provenance.
            let text = if en { "Recording start cancelled." } else { "已取消启动录制。" };
            if path.exists() { notes.push(retained(text.to_owned())); }
            return Ok(None);
        }
        return Err(retained(e));
    }
    while take.pending() {
        if recorder.status().stage == Stage::Error {
            take.choose(true);
            break;
        }
        thread::sleep(Duration::from_millis(30));
    }
    *take.saving.lock().unwrap() = Some(Instant::now());
    if !take.restarting() { hud::restore(controls); }
    let recording = recorder.stop().map_err(retained)?;
    Ok(Some((Segment { recording, path, mic_stage }, reservation)))
}
pub(crate) fn capture_start(

    state: &crate::Shared,
    options: Options,
) -> Result<Value> {
    #[cfg(all(test,feature="capture-check"))]
    if joint::active(){joint::check_defaults(&state,&options)?}else{interactive(&state)?}
    #[cfg(not(all(test,feature="capture-check")))]
    interactive(&state)?;
    if ![0, 3, 5, 10].contains(&options.countdown) || ![30, 60].contains(&options.fps) {
        return Err("录制设置无效".into());
    }
    let host = state.clone();
    blocking(move || {
        if host.editor.lock().unwrap().is_some() {
            return Err("请先返回首页再进行录制".into());
        }
        let hub = &host.recorder;
        let _switch = hub.switching.lock().unwrap();
        if hub.current().is_ok() {
            return Err("已有录制正在进行".into());
        }
        let dir = host.ffmpeg_dir();
        options.source.checked_bounds(&SystemDesktop)
            .map_err(|e| source_error(e, options.language == "en"))?;
        hub.require_ready(&options)?;
        let source = last_source::remember(&options.source);
        let main=host.window.load(Ordering::Acquire);
        host.update_prefs(|p| {
            p.capture_fps = options.fps as i32;
            p.countdown = options.countdown as i32;
            p.show_all_keys_on_capture = options.display_keys;
            Ok(())
        })?;
        let mut prefs = host.prefs()?;
        let feed = camera::selected(&host, hub, &options, &dir, &mut prefs)?;
        let take = Arc::new(Take {
            countdown: Mutex::new((options.countdown, None)),
            options,
            recorder: Mutex::new(Arc::new(Recorder::new(dir))),
            choice: AtomicU8::new(0),
            saving: Mutex::new(None),
            hotkeys: AtomicU8::new(0),
            changing: AtomicBool::new(false),
            pause_worker: Mutex::default(),
            ready: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        });
        *hub.active.lock().unwrap() = Some(take.clone());
        if hub.quitting.load(Ordering::Acquire){take.choose(true)}
        hub.stop_meters();
        let operation = || -> Result<(Value, Vec<String>)> {
            drop(_switch);
            if !take.pending(){return Ok((Value::Null,vec![]))}
            if unsafe{windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(main as _,0x8002,0,0)}==0{
                return Err("无法显示录制控制条".into())
            }
            run(&host,&take,main,prefs,feed.clone())
        };
        let outcome = operation();
        take.closed.store(true, Ordering::Release);
        take.recorder().dispose();
        // A failed HUD, cancelled countdown or invalid destination can return
        // before the recorder has taken ownership of its companions.
        if let Some(feed) = feed {
            feed.close();
        }
        if let Some(worker)=take.pause_worker.lock().unwrap().take(){let _=worker.join();}
        *hub.active.lock().unwrap() = None;
        let payload = match outcome {
            Ok((session, mut warnings)) => {
                if session.is_object() {
                    *hub.last_source.lock().unwrap() = Some(source);
                    if host.update_prefs(|p| {
                        p.last_recording = take.options.device_settings();
                        Ok(())
                    }).is_err() {
                        warnings.push(if take.options.language == "en" {
                            "The recording was saved, but its settings could not be remembered."
                        } else {
                            "录制已保存，但未能记住本次录制设置。"
                        }.to_owned());
                    }
                }
                json!({"session":session,"warnings":warnings,"error":null})
            }
            Err(error) => json!({"session":null,"warnings":[],"error":error}),
        };
        Ok(payload)
    })
    
}

#[cfg(test)]
mod tests {
    use super::*;
    use mio_pointer::{KeyEvent, PointerSample};
    #[test]
    #[ignore = "Checks primary monitor identity only, without capturing pixels or opening devices."]
    fn last_recording_local_region_and_device_settings_roundtrip() {
        use mio_capture::source::{Bounds, Desktop};
        let d = SystemDesktop.displays().unwrap().into_iter().find(|d| d.primary).unwrap();
        let screen = d.screen;
        let rect = Bounds { left:screen.left,top:screen.top,
            right:screen.left + 320,bottom:screen.top + 180 };
        let display = Target { name:"display".into(), source:Source::Display {
            device:d.name.clone(), monitor:d.handle, screen } };
        let options = Options {
            source: Source::Region { device:d.name, monitor:d.handle, screen, rect },
            microphone: Some("test microphone".into()), speakers: None,
            camera: Some(Device {name:"do not save".into(),id:"test camera".into()}),
            display_keys:true, countdown:5, fps:30, theme:"dark".into(), language:"en".into(),
        };
        let (host, _) = crate::captions::test_files::generated_project();
        let saved = options.device_settings();
        assert!(host.prefs().unwrap().last_recording.is_null());
        host.update_prefs(|p| {p.last_recording=saved.clone(); Ok(())}).unwrap();
        let last = host.prefs().unwrap().last_recording;
        assert!(!last.to_string().contains("do not save"));
        assert_eq!(last["devices"],json!({"camera":"test camera","microphone":"test microphone","speakers":null}));
        assert!(last.get("source").is_none());
        let source = last_source::remember(&options.source);
        // Simulate a profile from a version that persisted the recording region.
        host.update_prefs(|p| {p.last_recording["source"]=source.clone(); Ok(())}).unwrap();
        let targets = [display];
        let startup = target_choices(&host, &targets, true).unwrap();
        assert!(startup.get("previous").is_none());
        assert_eq!(startup["devices"], last["devices"]);
        *host.recorder.last_source.lock().unwrap() = Some(source);
        let again = target_choices(&host, &targets, true).unwrap();
        assert_eq!(again["previous"]["source"], json!(options.source));
        assert!(target_choices(&host, &targets, false).unwrap().get("previous").is_none());
    }
    #[test]
    fn synthetic_take_saves_sidecars_and_reopens() {
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let codecs = mio_media::Codecs::open(&dir).unwrap();
        let folder = std::env::temp_dir().join(format!(
            "recording-project-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&folder).unwrap();
        let host = Host {
            home: folder.clone(),
            smoke: true,
            ..Default::default()
        };
        host.codecs.set(Ok(codecs)).ok().unwrap();
        let (path, reservation) = next_path(&folder).unwrap();
        let mic = mio_capture::files::microphone(&path);
        let camera = mio_capture::files::camera(&path);
        let mut cmd = std::process::Command::new(dir.join("ffmpeg.exe"));
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000)
            .current_dir(&dir)
            .env_remove("FFREPORT")
            .args([
                "-v",
                "error",
                "-n",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "color=s=320x180:r=30:d=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=2",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .args(["-map", "1:a", "-c:a", "flac"])
            .arg(&mic)
            .args([
                "-map",
                "0:v",
                "-an",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-vf",
                "scale=720:720",
            ])
            .arg(&camera);
        assert!(cmd.status().unwrap().success());
        let pointer = PointerTrack {
            samples: vec![
                PointerSample {
                    time: 0.,
                    x: 0.4,
                    y: 0.2,
                    ..Default::default()
                },
                PointerSample {
                    time: 2.,
                    x: 0.4,
                    y: 0.2,
                    ..Default::default()
                },
            ],
            display_keys: Some(vec![KeyEvent {
                time: 0.5,
                text: "Demo".into(),
            }]),
            typing: Some(vec![]),
            ..Default::default()
        };
        let captured = Recording {
            path: path.clone(),
            microphone: Some(mic.clone()),
            camera: Some(
                json!({"Path":camera,"Duration":2.,"Keys":[{"Time":0.,"Placement":Placement::default()}]}),
            ),
            pointer,
            microphone_error: None,
            speakers_error: None,
            camera_error: None,
            recovery_reason: None,
        };
        let mut prefs = Preferences::new_user();
        let mut custom = prefs.styles.starter().unwrap().clone();
        custom["Name"] = json!("Recording");
        custom["Cursor"]["Size"] = json!(4.5);
        prefs.styles.set("All1".into(), custom).unwrap();
        assert!(prefs.set_default_preset(Some("All1")));
        let restored = Preferences::decode(&prefs.encode().unwrap()).unwrap();
        let (session, warnings) =
            project(&host, &captured, &restored, true, false).unwrap();
        assert_eq!(session["initial"],"inset");
        assert!(warnings.is_empty());
        let model = store::load(&path.with_extension("recorduo")).unwrap();
        assert_eq!(model.metadata["Source"], json!(path));
        assert_eq!(model.metadata["Microphone"]["Path"], json!(mic));
        assert_eq!(model.metadata["Webcam"]["Path"], json!(camera));
        assert_eq!(model.metadata["Webcam"]["AvoidCursor"], true);
        assert_eq!(model.metadata["SystemAudio"], true);
        assert_eq!(model.metadata["Scene"]["Padding"].as_f64(),Some(0.));
        assert_eq!(model.metadata["ShowAllKeys"], true);
        assert_eq!(model.metadata["Cursor"]["ShowKeys"], true);
        assert_eq!(model.metadata["Shortcuts"]["Animation"], "island");
        assert_eq!(model.metadata["Shortcuts"]["IslandTopMargin"].as_f64(), Some(10.));
        assert_eq!(model.metadata["Shortcuts"]["Hold"], 1.5);
        assert_eq!(model.metadata["Cursor"]["Size"], 4.5);
        assert!(model.visual[0].is_empty());
        assert_eq!(
            mio_pointer::load(&path.with_extension("miopointer"), model.source_duration).unwrap(),
            captured.pointer
        );
        assert!(project(&host, &captured, &Preferences::new_user(), true, false).is_err());
        drop(host);
        drop(reservation);
        for file in [
            path.with_extension("recorduo"),
            path.with_extension("miopointer"),
            mic,
            camera,
            path,
        ] {
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(folder).unwrap();
    }
}

#[cfg(test)]
mod controls {
    use super::*;
    #[test]
    fn timestamp_collision_checks_each_sidecar_before_allocating_take(){
        let root=std::env::temp_dir().join(format!("take-names-{}",std::process::id()));
        fs::create_dir(&root).unwrap();
        let reserve=||reserve_path(&root,[2026,12,27,1,2,3]).unwrap();
        let (first,claim)=reserve();
        assert_eq!(first.file_name().unwrap(),"20261227-010203.mp4");
        assert!(!first.exists());
        assert_eq!(reserve().0,root.join("20261227-010203-2.mp4"));
        drop(claim);
        assert_eq!(reserve().0,first);
        for (i,ext) in ["camera.mp4","mic.flac","miopointer","recorduo","mp4"].iter().enumerate(){
            fs::write(reserve().0.with_extension(ext),b"reserved").unwrap();
            assert_eq!(reserve().0,root.join(format!("20261227-010203-{}.mp4",i+2)));
        }
        assert_eq!(fs::read_dir(root).unwrap().count(),5);
    }
    pub(super) fn countdown_fixture()->Take {
        let options: Options = serde_json::from_value(
            json!({"source":{"kind":"window","owner":1,"handle":2},"fps":60,"countdown":3}),
        )
        .unwrap();
        Take {
            options,
            countdown: Mutex::new((3, None)),
            recorder: Mutex::new(Arc::new(Recorder::new(PathBuf::new()))),
            choice: AtomicU8::new(0),
            saving: Mutex::new(None),
            hotkeys: AtomicU8::new(0),
            changing: AtomicBool::new(false),
            pause_worker: Mutex::default(),
            ready: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        }
    }
    #[test]
    fn capture_status_counts_down_locks_startup_then_tracks_separate_save_time(){
        let hub=Hub::default();
        let mut t=countdown_fixture();t.options.display_keys=true;
        let take=Arc::new(t);
        *hub.active.lock().unwrap()=Some(take.clone());
        let status=||hud::capture_status(&hub).unwrap();
        take.hotkeys.store(3,Ordering::Release);
        assert_eq!(status()["displayKeys"],true);
        assert_eq!(status()["hotkeys"],3);
        assert!(!hud::capture_pause(&hub,true).unwrap());
        let start=Instant::now();
        thread::scope(|scope|{
            scope.spawn(||take.countdown());
            let mut previous=3;
            let mut final_tick = None;
            while previous>0{
                let (snapshot, deadline) = hud::timed_status(&hub).unwrap();
                let remaining=snapshot["countdown"].as_u64().unwrap();
                assert_eq!(deadline.is_some(), remaining == 1);
                if let Some(end) = deadline {
                    assert!(end >= start + Duration::from_secs(3));
                    assert_eq!(*final_tick.get_or_insert(end), end);
                }
                if remaining!=previous{
                    assert_eq!(remaining+1,previous);
                    assert!(start.elapsed()>=Duration::from_secs(3-remaining));
                    previous=remaining;
                }
                assert!(start.elapsed()<Duration::from_secs(7));
                thread::sleep(Duration::from_millis(12))
            }
            assert!(Instant::now() >= final_tick.unwrap());
        });
        assert_eq!(take.recorder().status().stage,Stage::Startup);
        assert_eq!(status()["saving"],false);
        hud::capture_stop(&hub).unwrap();
        *take.saving.lock().unwrap()=Some(Instant::now()-Duration::from_secs(6));
        let saved=status();
        assert_eq!(saved["saving"],true);
        assert!(saved["savingTime"].as_f64().unwrap()>=6.);
        assert_eq!(saved["elapsed"],0.);
        assert_eq!(take.choice.load(Ordering::Acquire),1);
        *hub.active.lock().unwrap()=None;
        assert!(hud::capture_status(&hub).is_err())
    }
    #[test]
    fn countdown_cancellable_winner_is_final() {
        let take=countdown_fixture();
        let start = Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| take.countdown());
            while take.countdown.lock().unwrap().0 == 3 {
                assert!(start.elapsed() < Duration::from_secs(3));
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(*take.countdown.lock().unwrap(), (2, None));
            assert!(start.elapsed() >= Duration::from_secs(1));
            take.choose(false);
            take.choose(true);
        });
        assert_eq!(*take.countdown.lock().unwrap(), (0, None));
        assert_eq!(take.choice.load(Ordering::Acquire), 2);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(take.recorder().status().stage, Stage::Startup);
    }
    struct FakeEndpoint;
    impl device::Endpoint for FakeEndpoint {
        fn active(&self) -> Result<bool> {
            Ok(true)
        }
        fn muted(&self) -> Result<bool> {
            Ok(true)
        }
        fn drain_packet(&mut self) -> Result<bool> {
            Ok(false)
        }
        fn peak(&self) -> Result<f32> {
            Ok(0.5)
        }
    }
    #[test]
    fn paired_meter_shutdown_is_independent_and_invalid_switch_leaves_no_endpoint(){
        let hub=Hub::default();
        let start=|kind,_|Meter::launch(kind,||Ok(FakeEndpoint));
        hub.switch_meter(Kind::Microphone,Some("mic".into()),start).unwrap();
        hub.switch_meter(Kind::Speakers,Some("speakers".into()),start).unwrap();
        let end=Instant::now()+Duration::from_secs(2);
        while capture_levels(&hub)["microphone"]["state"]!="muted"||capture_levels(&hub)["speakers"]["state"]!="muted"{
            assert!(Instant::now()<end);thread::yield_now()
        }
        hub.switch_meter(Kind::Speakers,None,|_,_|panic!()).unwrap();
        let after=capture_levels(&hub);
        assert_eq!(after["speakers"]["state"],"unavailable");assert_eq!(after["microphone"]["state"],"muted");
        assert!(hub.switch_meter(Kind::Microphone,Some("other".into()),|_,_|Err("simulated missing endpoint".into())).is_err());
        assert_eq!(capture_levels(&hub)["microphone"]["state"],"unavailable");
        hub.switch_meter(Kind::Microphone,Some("new".into()),start).unwrap();
        hub.shutdown();
        assert!(hub.meters.lock().unwrap().iter().all(Option::is_none));
    }
    #[test]
    fn readiness_bound_to_the_selected_id() {
        let hub = Hub::default();
        let mut options: Options = serde_json::from_value(
            json!({"source":{"kind":"window","owner":1,"handle":2},"fps":60}),
        )
        .unwrap();
        assert!(hub.require_ready(&options).is_ok());
        options.speakers = Some("simulated-output".into());
        assert!(hub.require_ready(&options).is_err());
        let (send, gate) = std::sync::mpsc::channel();
        let meter = Meter::launch(Kind::Speakers, move || {
            gate.recv().unwrap();
            Ok(FakeEndpoint)
        })
        .unwrap();
        hub.meters.lock().unwrap()[1] = Some(("simulated-output".into(), meter));
        assert!(hub.require_ready(&options).is_err());
        send.send(()).unwrap();
        let end = Instant::now() + Duration::from_secs(2);
        while hub.require_ready(&options).is_err() {
            assert!(Instant::now() < end);
            thread::yield_now();
        }
        options.speakers = Some("other-output".into());
        assert!(hub.require_ready(&options).is_err());
        options.speakers = Some("simulated-output".into());
        options.microphone = Some("simulated-output".into());
        assert!(hub.require_ready(&options).is_err());
        hub.stop_meters();
        assert!(hub.meters.lock().unwrap().iter().all(Option::is_none));
    }
    #[test]
    fn interrupted_recovered_and_discard_only_the_reserved_take() {
        let offscreen = mio_capture::source::OFFSCREEN_WINDOW;
        assert_eq!(source_error(offscreen.into(), false), offscreen);
        assert!(source_error(offscreen.into(), true).contains("display"));
        assert_eq!(source_error("I/O error".into(), true), "I/O error");
        let folder = std::env::temp_dir().join(format!(
            "take-simulated-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("synthetic.mp4");
        let mic = mio_capture::files::microphone(&path);
        let camera = mio_capture::files::camera(&path);
        let stage = folder.join(".test-stage.flac");
        let prior = folder.join("prior.mp4");
        for p in [&path, &mic, &camera, &stage, &prior] {
            fs::write(p, b"fixture").unwrap();
        }
        let mut take = Recording {
            path: path.clone(),
            pointer: Default::default(),
            microphone: Some(mic.clone()),
            camera: Some(json!({"Path":camera})),
            microphone_error: Some("audio".into()),
            speakers_error: None,
            camera_error: Some("camera".into()),
            recovery_reason: Some("timeout".into()),
        };
        let zh = warnings(&take, true, false);
        let en = warnings(&take, true, true);
        assert_eq!(zh.len(), 4);
        assert!(
            zh[0].contains("麦克风")
                && zh[1].contains("系统声音")
                && zh[2].contains("摄像头")
                && zh[3].contains("最后几秒")
        );
        assert!(
            en[0].contains("Microphone")
                && en[1].contains("System audio")
                && en[2].contains("Camera")
                && en[3].contains("recovered")
        );
        take.speakers_error=Some("fake-private-endpoint".into());
        for missing in [true,false] {
            let zh=warnings(&take,missing,false);
            let en=warnings(&take,missing,true);
            assert_eq!((zh.len(),en.len()),(4,4));
            assert!(zh[1].contains("系统声音录制中断") && en[1].contains("System audio interrupted"));
            assert!(zh.iter().chain(&en).all(|v| !v.contains("fake-private-endpoint")));
        }
        let warn = interrupted("超时".into(), &path, false);
        assert!(
            warn.contains("限定时间")
                && warn.contains("部分片段")
                && warn.contains("synthetic.mp4")
        );
        assert!(discard(&take, &path, &stage).is_empty());
        assert!(
            !path.exists() && !mic.exists() && !camera.exists() && prior.exists() && stage.exists()
        );
        fs::write(&path, b"fixture").unwrap();
        take.microphone = Some(stage.clone());
        take.camera = Some(json!({"Path":prior}));
        assert_eq!(discard(&take, &path, &stage).len(), 1);
        assert!(!stage.exists() && !path.exists());
        assert_eq!(fs::read(&prior).unwrap(), b"fixture");
        fs::remove_file(&prior).unwrap();
        fs::remove_dir(folder).unwrap();
    }
}

pub fn hud_ready(h:&Hub){if let Ok(t)=h.current(){t.ready.store(true, Ordering::Release);}}
pub fn discard_take(h:&Hub){if let Ok(t)=h.current(){t.choose(false);}}
