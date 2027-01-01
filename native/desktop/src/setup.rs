//! U020. Bootstrap before opening the editor, a media session or any capture
//! device. Offline probes never call ensure. Only the explicit download
//! button can start it, and a worker process has no UI or download path.
use crate::{ink::Ink, layout::R, view::Painter};
use mio_media::Codecs;
use mio_runtime::{Cancel, Layout, Progress, Verified};
use std::{
    io,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::ValidateRect,
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(super) struct Runtime {
    pub directory: PathBuf,
    pub codecs: Codecs,
    _verified: Verified,
}

fn activate(layout: &Layout, verified: Verified) -> Result<Runtime, String> {
    let directory = layout.ffmpeg().to_owned();
    // Codecs validates the exact binaries for both local and downloaded layouts.
    let codecs = Codecs::open(&directory)?;
    if !codecs.component_root().join("SceneCompat/libSkiaSharp.dll").is_file() {
        return Err("缺少图形组件".into());
    }
    Ok(Runtime {
        directory,
        codecs,
        _verified: verified,
    })
}

fn cache_base() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("Recorduo-Desktop"))
}
fn local_layout(home: &Path) -> io::Result<Layout> {
    // Keep this app's non-portable cache separate from the previous edition.
    Layout::resolve(home, cache_base().map(PathBuf::into_os_string), true)
}

pub(super) fn offline(home: &Path, smoke: bool) -> Result<Runtime, String> {
    let check = |layout: Layout| {
        let lease = layout.playback_lease().map_err(|e| e.to_string())?;
        activate(&layout, lease)
    };
    let bundled = Layout::resolve(home, None, false).map_err(|e| e.to_string())?;
    match check(bundled) {
        Err(_) if smoke && std::env::var_os("RECORDUO_STARTUP_ONLY").is_some() => {
            // The packaging check uses only the disposable copy's verified cache.
            let local = home.join("smoke").into_os_string();
            check(Layout::resolve(home, Some(local), true).map_err(|e| e.to_string())?)
        }
        Err(_) if !smoke => {
            let local = local_layout(home).map_err(|e| e.to_string())?;
            // Only installed builds can reuse the old cache. Verify it with
            // the same pins and leases; new installs always use local_layout.
            let base = cache_base().filter(|p| local.root().starts_with(p));
            check(local).or_else(|error| {
                let Some(base) = base else { return Err(error) };
                let previous = base.with_file_name("MioStudio-Desktop");
                let legacy = Layout::legacy_cache(home, previous.into_os_string()).map_err(|e| e.to_string())?;
                check(legacy).map_err(|_| error)
            })
        }
        result => result,
    }
}

pub(super) fn prepare(home: &Path, smoke: bool) -> Result<Option<Runtime>, String> {
    match offline(home, smoke) {
        Ok(runtime) => Ok(Some(runtime)),
        Err(error) if smoke => Err(error),
        Err(_) => dialog(home),
    }
}

type Latest = Arc<Mutex<Option<Progress>>>;
type Outcome = Result<Runtime, String>;
fn install(home: &Path, cancel: Cancel, latest: Latest) -> Outcome {
    let layout = local_layout(home).map_err(|e| e.to_string())?;
    if let Some(parent) = cache_base().filter(|p| layout.root().starts_with(p)) {
        // The runtime owns all child directories inside this namespace.
        match std::fs::create_dir(&parent) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.to_string()),
        }
        use std::os::windows::fs::MetadataExt;
        let meta = parent.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("无效的组件目录".into());
        }
    }
    let lease = layout
        .ensure(&cancel, |p| {
            if !cancel.cancelled() {
                *latest.lock().unwrap() = Some(p);
            }
        })
        .map_err(|e| e.to_string())?;
    if cancel.cancelled() {
        return Err("已取消".into());
    }
    activate(&layout, lease)
}

#[derive(Default)]
struct Session {
    token: Cancel,
    progress: Latest,
    worker: Option<JoinHandle<Outcome>>,
    error: Option<String>,
}
impl Session {
    fn begin(&mut self, work: impl FnOnce(Cancel, Latest) -> Outcome + Send + 'static) {
        if self.worker.is_some() {
            return;
        }
        self.error = None;
        self.token = Cancel::default();
        self.progress = Latest::default();
        let (token, latest) = (self.token.clone(), self.progress.clone());
        match std::thread::Builder::new()
            .name("mio-runtime".into())
            .spawn(move || work(token, latest))
        {
            Ok(worker) => self.worker = Some(worker),
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    fn poll(&mut self) -> Option<Runtime> {
        if !self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        let result = self
            .worker
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err("组件准备任务异常退出".into()));
        if self.token.cancelled() {
            return None;
        }
        match result {
            Ok(runtime) => Some(runtime),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.token.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn progress(p: Progress, en: bool) -> (String, Option<f32>) {
    if p.verifying {
        return (
            if en {
                format!("Verifying {}…", p.name)
            } else {
                format!("正在校验 {}…", p.name)
            },
            None,
        );
    }
    let mb = p.bytes as f64 / 1e6;
    if let Some(total) = p.total.filter(|&v| v != 0) {
        (
            format!("{}   ·   {mb:.1} / {:.1} MB", p.name, total as f64 / 1e6),
            Some((p.bytes as f32 / total as f32).clamp(0., 1.)),
        )
    } else {
        (format!("{}   ·   {mb:.1} MB", p.name), None)
    }
}

const CLOSE: u32 = WM_APP + 45;
const BUTTONS: [R; 2] = [R(252., 174., 84., 31.), R(346., 174., 84., 31.)];
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // The event loop owns Session. Never re-enter its mutable state while
    // changing DPI, moving the window or processing the title bar's close.
    unsafe {
        match msg {
            WM_CLOSE => {
                PostMessageW(hwnd, CLOSE, 0, 0);
                0
            }
            WM_DPICHANGED => {
                let bounds = *(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                ValidateRect(hwnd, null());
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

struct Dialog(HWND);
impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl Dialog {
    fn create() -> Result<Self, String> {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = GetModuleHandleW(null_mut());
            let name = wide("Recorduo.Desktop.Setup");
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hIcon: crate::shell::app_icon(instance),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error().to_string());
            }
            let scale = GetDpiForSystem() as f32 / 96.;
            let mut work = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
            let (w, h) = ((456. * scale).round() as i32, (268. * scale).round() as i32);
            let hwnd = CreateWindowExW(
                0,
                name.as_ptr(),
                wide("Recorduo").as_ptr(),
                WS_CAPTION | WS_SYSMENU,
                (work.left + work.right - w) / 2,
                (work.top + work.bottom - h) / 2,
                w,
                h,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error().to_string());
            }
            Ok(Self(hwnd))
        }
    }
}

#[derive(Default)]
struct Controls {
    focus: usize,
    pressed: Option<usize>,
    hot: Option<usize>,
}

fn paint(ink: &Ink, job: &Session, ui: &Controls, en: bool, light: bool, phase: f32) {
    let theme = crate::ui::Theme::new(light);
    let (panel, text, accent, field) = (theme.panel, theme.text, theme.selected, theme.control);
    let label = |s: &str, y, size, strong, color, alpha| {
        let _ = ink.text(s, R(26., y, 404., 25.), size, strong, 0, color, alpha);
    };
    ink.rect(R(0., 0., 500., 300.), panel, 1., 0.);
    let lines = if en {
        [
            "Preparing recording and editing tools",
            "FFmpeg from Gyan and SkiaSharp from NuGet (incl. Adobe DNG).",
            "Up to 197 MB. Verified locally for offline use.",
        ]
    } else {
        [
            "准备录制和剪辑组件",
            "从 Gyan 下载 FFmpeg，从 NuGet 下载 SkiaSharp（含 Adobe DNG）。",
            "最多约 197 MB，完成 SHA-256 校验后即可离线使用。",
        ]
    };
    label(lines[0], 18., 19., true, text, 1.);
    label(lines[1], 51., 12., false, text, 0.78);
    label(lines[2], 71., 12., false, text, 0.78);
    let active = job.worker.is_some();
    let cancelling = job.token.cancelled();
    let fail = job.error.is_some();
    let (status, amount) = if cancelling {
        (
            (if en {
                "Cancelling…"
            } else {
                "正在取消…"
            })
            .into(),
            None,
        )
    } else if let Some(error) = &job.error {
        (error.replace(['\n', '\r'], " "), Some(0.))
    } else if let Some(p) = *job.progress.lock().unwrap() {
        progress(p, en)
    } else if active {
        (
            (if en {
                "Checking local files…"
            } else {
                "正在检查本地组件…"
            })
            .into(),
            None,
        )
    } else {
        (
            (if en {
                "Local tools are missing or invalid."
            } else {
                "未找到可用的本地组件。"
            })
            .into(),
            Some(0.),
        )
    };
    let track = R(26., 109., 404., 8.);
    ink.rect(track, field, 1., 4.);
    match amount {
        Some(t) => ink.rect(R(track.0, track.1, track.2 * t, 8.), accent, 1., 4.),
        None => ink.rect(
            R(track.0 + phase * (track.2 - 84.), track.1, 84., 8.),
            accent,
            1.,
            4.,
        ),
    }
    label(
        &status,
        123.,
        12.,
        false,
        if fail { 0xe25350 } else { text },
        0.88,
    );
    for (i, rect) in BUTTONS.into_iter().enumerate() {
        if active && i == 1 {
            continue;
        }
        let caption = match (i, en, fail) {
            (0, true, _) => "Cancel",
            (0, false, _) => "取消",
            (_, true, true) => "Retry",
            (_, false, true) => "重试",
            (_, true, false) => "Download",
            (_, false, false) => "下载",
        };
        let alpha = if cancelling {
            0.34
        } else if ui.pressed == Some(i) {
            0.68
        } else {
            1.
        };
        let rect = rect.center(rect.2, 24.);
        ink.button_fill(rect, if i == 1 { accent } else { field }, alpha);
        if !cancelling && ui.hot == Some(i) {
            ink.button_fill(rect, text, 0.09);
        }
        if !cancelling && ui.focus == i {
            ink.edge(rect.pad(-2.), accent, 0.90, 8., 1.5);
        }
        let _ = ink.text(
            caption,
            rect,
            13.,
            true,
            1,
            if i == 1 { 0xffffff } else { text },
            alpha,
        );
    }
}

fn dialog(home: &Path) -> Result<Option<Runtime>, String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    let dialog = Dialog::create()?;
    let hwnd = dialog.0;
    let mut painter = Painter::new(hwnd as isize).map_err(|e| e.to_string())?;
    let mut job = Session::default();
    let mut ui = Controls::default();
    let en = unsafe { GetUserDefaultUILanguage() & 0x3ff != 4 };
    let light = crate::shell::light();
    let start = Instant::now();
    let mut visible = false;
    unsafe {
        let mut animations = 1i32;
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animations as *mut i32).cast(),
            0,
        );
        loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return Ok(None);
                }
                let active = job.worker.is_some();
                let mut action = None;
                if msg.hwnd == hwnd {
                    match msg.message {
                        CLOSE => action = Some(0),
                        WM_KEYDOWN if msg.lParam & (1 << 30) == 0 => match msg.wParam as u16 {
                            VK_ESCAPE => action = Some(0),
                            VK_TAB | VK_LEFT | VK_RIGHT if !active => ui.focus ^= 1,
                            VK_RETURN | VK_SPACE => action = Some(ui.focus),
                            _ => (),
                        },
                        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
                            let d = GetDpiForWindow(hwnd) as f32 / 96.;
                            let x = msg.lParam as i16 as f32 / d;
                            let y = (msg.lParam >> 16) as i16 as f32 / d;
                            ui.hot = BUTTONS
                                .iter()
                                .position(|r| r.contains(x, y))
                                .filter(|&i| i == 0 || !active);
                            if msg.message == WM_LBUTTONDOWN
                                && let Some(i) = ui.hot
                            {
                                SetCapture(hwnd);
                                ui.focus = i;
                                ui.pressed = Some(i);
                            } else if msg.message == WM_LBUTTONUP {
                                if GetCapture() == hwnd {
                                    if ui.pressed == ui.hot {
                                        action = ui.hot;
                                    }
                                    ReleaseCapture();
                                }
                                ui.pressed = None;
                            }
                        }
                        _ => (),
                    }
                }
                match action {
                    Some(0) if !active => return Ok(None),
                    Some(0) => job.token.cancel(),
                    Some(1) if !active => {
                        let root = home.to_owned();
                        job.begin(move |cancel, progress| install(&root, cancel, progress));
                        ui.focus = 0;
                        ui.hot = None;
                    }
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            if let Some(runtime) = job.poll() {
                return Ok(Some(runtime));
            }
            if job.worker.is_none() && job.token.cancelled() {
                return Ok(None);
            }
            if GetCapture() != hwnd {
                ui.pressed = None;
            }
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r);
            let dpi = GetDpiForWindow(hwnd) as f32 / 96.;
            let phase = if animations != 0 {
                (start.elapsed().as_secs_f32() % 2. - 1.).abs()
            } else {
                0.5
            };
            painter
                .render(
                    r.right.max(1) as u32,
                    r.bottom.max(1) as u32,
                    dpi,
                    |ink| {
                        paint(ink, &job, &ui, en, light, phase);
                        R::default()
                    },
                    None,
                )
                .and_then(|_| painter.submit(None, None, None))
                .map_err(|e| e.to_string())?;
            if !visible {
                ShowWindow(hwnd, SW_SHOWNORMAL);
                visible = true;
            }
            let wait = if job.worker.is_some() { 33 } else { u32::MAX };
            if MsgWaitForMultipleObjectsEx(0, null(), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                == WAIT_FAILED
            {
                return Err(io::Error::last_os_error().to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_smoke_package_never_prepares_or_writes_a_cache() {
        let home = std::env::temp_dir().join(format!("setup-missing-{}", std::process::id()));
        assert!(!home.exists());
        assert!(prepare(&home, true).is_err());
        assert!(!home.exists());
    }

    #[test]
    fn consent_screen_renders_before_component_installation() {
        // Only the Windows compositor and text renderer are available at this point.
        let window = Dialog::create().unwrap();
        let mut painter = Painter::new(window.0 as isize).unwrap();
        let job = Session::default();
        let controls = Controls::default();
        painter.render(456, 230, 1., |ink| {
            paint(ink, &job, &controls, false, false, 0.);
            R::default()
        }, None).unwrap();
        painter.submit(None, None, None).unwrap();
        assert!(job.worker.is_none());
    }

    #[test]
    fn cancellation_waits_for_worker_and_rejects_reentry() {
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let signal = done.clone();
        let mut session = Session::default();
        session.begin(move |token, _| {
            while !token.cancelled() {
                std::thread::yield_now();
            }
            signal.store(true, std::sync::atomic::Ordering::Release);
            Err("cancelled".into())
        });
        assert!(session.worker.is_some());
        let id = session.worker.as_ref().unwrap().thread().id();
        session.begin(|_, _| panic!("concurrent request"));
        assert_eq!(id, session.worker.as_ref().unwrap().thread().id());
        drop(session);
        assert!(done.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn failed_attempt_can_retry_without_stale_progress() {
        let mut session = Session::default();
        let p = Progress {
            name: "FFmpeg",
            bytes: 15_000_000,
            total: Some(30_000_000),
            verifying: false,
        };
        assert_eq!(
            progress(p, false),
            ("FFmpeg   ·   15.0 / 30.0 MB".into(), Some(0.5))
        );
        assert_eq!(progress(Progress { total: None, ..p }, true).1, None);
        assert!(
            progress(
                Progress {
                    verifying: true,
                    ..p
                },
                false
            )
            .0
            .contains("校验")
        );
        for error in ["disk full", "access denied"] {
            session.begin(move |token, latest| {
                assert!(!token.cancelled());
                assert!(latest.lock().unwrap().replace(p).is_none());
                Err(error.into())
            });
            while session.worker.is_some() {
                assert!(session.poll().is_none());
                std::thread::yield_now();
            }
            assert_eq!(session.error.as_deref(), Some(error));
        }
    }
}

#[cfg(test)]
pub(crate) fn verify_native_window(){
    unsafe{
        let dialog=Dialog::create().unwrap();
        let hwnd=dialog.0;
        let mut work=RECT::default();
        let mut bounds=RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA,0,std::ptr::from_mut(&mut work).cast(),0);
        assert_ne!(GetWindowRect(hwnd,&mut bounds),0);
        let dpi=GetDpiForWindow(hwnd)as f32/96.;
        assert_eq!(bounds.right-bounds.left,(456.*dpi).round()as i32);
        assert!((bounds.left+bounds.right-work.left-work.right).abs()<=1);
        assert!((bounds.top+bounds.bottom-work.top-work.bottom).abs()<=1);
        let changed=RECT{left:45,top:55,right:957,bottom:591};
        SendMessageW(hwnd,WM_DPICHANGED,192|(192<<16),std::ptr::from_ref(&changed)as isize);
        GetWindowRect(hwnd,&mut bounds);
        assert_eq!([bounds.left,bounds.top,bounds.right,bounds.bottom],[45,55,957,591]);
        SendMessageW(hwnd,WM_CLOSE,0,0);
        let mut msg=MSG::default();
        assert_ne!(PeekMessageW(&mut msg,hwnd,CLOSE,CLOSE,PM_REMOVE),0);
    }
}

#[test]
fn warp_bootstrap_known_unknown_verifying_error_and_retry_in_two_languages(){
    let s=crate::ui::Raster::new(912,536);
    let mut job=Session::default();
    let controls=Controls::default();
    let p=Progress{name:"FFmpeg",bytes:2_000_000,total:Some(4_000_000),verifying:false};
    for dpi in [1.,1.25,1.5,2.]{
        for light in [false,true]{
            let accent=0x3478f6;
            for en in [false,true]{
                let frame=|job:&Session,t|s.ink_frame(dpi,|ink|paint(ink,job,&controls,en,light,t));
                job.error=None;
                *job.progress.lock().unwrap()=Some(p);
                let image=frame(&job,0.);
                assert_eq!(image.rgb(200.,113.),accent);
                assert_ne!(image.rgb(258.,113.),accent);
                *job.progress.lock().unwrap()=Some(Progress{total:None,..p});
                let start=frame(&job,0.);
                let end=frame(&job,1.);
                assert_eq!(start.rgb(40.,113.),accent);
                assert_ne!(end.rgb(40.,113.),accent);
                assert_eq!(end.rgb(400.,113.),accent);
                *job.progress.lock().unwrap()=Some(Progress{verifying:true,..p});
                let check=frame(&job,0.);
                assert!(check.data!=start.data);
                job.error=Some("Network disconnected".into());
                let failed=frame(&job,0.);
                assert!(failed.count(R(26.,123.,404.,25.),|p|(p>>16)>(p&255)+55)>5);
                assert!(failed.count(BUTTONS[1],|p|p==accent)>300);
            }
        }
    }
}
