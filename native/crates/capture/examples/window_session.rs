//! Opt in with --generated-window-test. The fixture, controller and real WGC
//! worker are three separate processes of this executable. No device, input
//! sampler, hotkey, hook, desktop enumeration or profile is used.
use mio_capture::{
    Result,
    protocol::{Request, SWITCH, Stage},
    screen,
    session::{Companions, Recorder},
    source::Source,
    worker,
};
use mio_pointer::PointerTrack;
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

const BLUE: u32 = 0xff0000;
const RED: u32 = 0x0000ff;
const GREEN: u32 = 0x00ff00;
const CLOSE: u32 = 0xffffffff;
const PREFIX: &str = "MioCaptureFixture-";

fn sleep(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

unsafe extern "system" fn paint(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        if msg == WM_PAINT {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let brush = CreateSolidBrush(GetWindowLongPtrW(h, GWLP_USERDATA) as u32);
            FillRect(dc, &ps.rcPaint, brush);
            DeleteObject(brush);
            EndPaint(h, &ps);
            return 0;
        }
        if msg == WM_MOUSEACTIVATE {
            return MA_NOACTIVATE as isize;
        }
        DefWindowProcW(h, msg, w, l)
    }
}

fn target(id: Uuid) {
    let name = format!("{PREFIX}{id}\0").encode_utf16().collect::<Vec<_>>();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = WNDCLASSW {
            lpfnWndProc: Some(paint),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let h = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            name.as_ptr(),
            name.as_ptr(),
            WS_POPUP,
            80,
            120,
            320,
            180,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        assert!(!h.is_null());
        SetWindowLongPtrW(h, GWLP_USERDATA, BLUE as isize);
        ShowWindow(h, SW_SHOWNOACTIVATE);
        UpdateWindow(h);
        println!("{}", h as isize);
        std::io::stdout().flush().unwrap();
        let mut m = MSG::default();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(40) {
            // Handle fixture messages and repaint requests only.
            if PeekMessageW(&mut m, h, WM_APP, WM_APP, PM_REMOVE) != 0 {
                match m.wParam as u32 {
                    CLOSE => break,
                    color @ (RED | GREEN) => {
                        SetWindowLongPtrW(h, GWLP_USERDATA, color as isize);
                        InvalidateRect(h, null(), 0);
                        UpdateWindow(h);
                    }
                    _ => {}
                }
            }
            if PeekMessageW(&mut m, h, WM_PAINT, WM_PAINT, PM_REMOVE) != 0 {
                DispatchMessageW(&m);
            }
            sleep(4);
        }
        DestroyWindow(h);
    }
}

fn check(req: &Request) -> Result<()> {
    let stem = req
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let Some(id) = stem
        .strip_prefix(PREFIX)
        .and_then(|id| Uuid::parse_str(id).ok())
    else {
        return Err("未识别测试夹具".into());
    };
    if id.is_nil()
        || req.window == 0
        || req.window_owner == 0
        || req.display.is_some()
        || req.speakers.is_some()
        || req.microphone.is_some()
    {
        return Err("只允许无声的合成窗口测试".into());
    }
    let mut pid = 0;
    let mut name = [0u16; 96];
    let h = req.window as HWND;
    let len = unsafe {
        GetWindowThreadProcessId(h, &mut pid);
        GetClassNameW(h, name.as_mut_ptr(), name.len() as i32)
    };
    if pid != req.window_owner
        || len <= 0
        || String::from_utf16_lossy(&name[..len as usize]) != stem
    {
        return Err("夹具窗口或所属进程已改变".into());
    }
    Ok(())
}

struct Fixture(Child);
impl Fixture {
    fn send(&self, req: &Request, color: u32) {
        check(req).unwrap();
        assert_eq!(req.window_owner, self.0.id());
        assert_ne!(
            unsafe { PostMessageW(req.window as HWND, WM_APP, color as usize, 0) },
            0
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[derive(Default)]
struct Phases(Mutex<Vec<bool>>);
impl Companions for Phases {
    fn begin(&self, r: &Request) -> Result<()> {
        check(r)
    }
    fn running(&self, value: bool) {
        self.0.lock().unwrap().push(value);
    }
    fn finish_pointer(&self) -> Result<PointerTrack> {
        Ok(PointerTrack::default())
    }
    fn dispose(&self) {}
}

fn codecs() -> PathBuf {
    PathBuf::from(env::var_os("MIO_FFMPEG_DIR").expect("MIO_FFMPEG_DIR"))
}

fn verify(path: &Path, fault: bool, elapsed: f64) {
    let dir = codecs();
    let info = mio_media::Codecs::open(&dir).unwrap().probe(path).unwrap();
    assert!(!info.has_audio);
    assert_eq!((info.width, info.height), (320, 180));
    assert!((info.fps - 30.).abs() < 0.1);
    assert!(
        (info.duration - elapsed).abs() < 0.20,
        "{info:?} vs {elapsed}"
    );
    let output = Command::new(dir.join("ffmpeg.exe"))
        .creation_flags(0x08000000)
        .current_dir(&dir)
        .env_remove("FFREPORT")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(path)
        .args([
            "-vf",
            "crop=32:32,scale=1:1",
            "-pix_fmt",
            "rgb24",
            "-fps_mode",
            "passthrough",
            "-frames:v",
            "360",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut counts = [0usize; 3];
    for c in output.stdout.chunks_exact(3) {
        match c {
            [0..=50, 0..=50, 200..=255] => counts[0] += 1,
            [0..=50, 200..=255, 0..=50] => counts[1] += 1,
            [200..=255, 0..=50, 0..=50] => counts[2] += 1,
            _ => panic!("unexpected frame color {c:?}"),
        }
    }
    println!(
        "recovery={fault}, active={elapsed:.4}s, file={:.4}s, blue/green/paused red={counts:?}",
        info.duration
    );
    assert_eq!(counts[2], 0);
    assert!(counts[0] >= 12);
    assert!(if fault {
        counts[1] == 0
    } else {
        counts[1] >= 12
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    PauseResume,
    CloseRecording,
    ClosePaused,
}

fn run(root: &Path, scenario: Scenario) {
    let fault = scenario != Scenario::PauseResume;
    println!("testing {scenario:?}");
    let id = Uuid::new_v4();
    let mut fixture = Fixture(
        Command::new(env::current_exe().unwrap())
            .args(["--fixture", &id.to_string()])
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(fixture.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let source = Source::Window {
        handle: line.trim().parse().unwrap(),
        owner: fixture.0.id(),
    };
    let path = root.join(format!("{PREFIX}{id}.mp4"));
    let request = Request::new(&source, &path, 30, None, None).unwrap();
    check(&request).unwrap();
    let rec = Recorder::new(codecs());
    let phases = Arc::new(Phases::default());
    rec.start(request.clone(), phases.clone()).unwrap();
    assert_eq!(rec.status().stage, Stage::Recording);
    assert!(!rec.cancel_startup());
    if fault {
        sleep(3000);
        if scenario == Scenario::ClosePaused {
            assert!(rec.pause(true));
            let paused = rec.status();
            assert_eq!(paused.stage, Stage::Paused);
            fixture.send(&request, RED);
            sleep(350);
            assert_eq!(paused.elapsed, rec.status().elapsed);
        }
        fixture.send(&request, CLOSE);
        let start = Instant::now();
        assert!(fixture.0.wait().unwrap().success());
        assert!(check(&request).is_err(), "fixture was not closed");
        while rec.status().stage != Stage::Error && start.elapsed() < Duration::from_secs(6) {
            sleep(20);
        }
        println!(
            "source-close acknowledgement in {:.3}s, stage={:?}",
            start.elapsed().as_secs_f64(),
            rec.status().stage
        );
        assert_eq!(rec.status().stage, Stage::Error);
    } else {
        sleep(750);
        assert!(rec.pause(true));
        let paused = rec.status();
        assert_eq!(paused.stage, Stage::Paused);
        fixture.send(&request, RED);
        sleep(450);
        assert_eq!(paused.elapsed, rec.status().elapsed);
        fixture.send(&request, GREEN);
        sleep(80);
        assert!(rec.pause(false));
        assert_eq!(rec.status().stage, Stage::Recording);
        // Repaint in case Windows suppresses updates of static windows.
        fixture.send(&request, GREEN);
        sleep(1200);
    }
    let recording = rec.stop().unwrap();
    assert!(Arc::ptr_eq(&recording, &rec.stop().unwrap()));
    let status = rec.status();
    assert_eq!(status.stage, Stage::Done);
    assert!(
        recording.camera.is_none()
            && recording.microphone.is_none()
            && recording.pointer.samples.is_empty()
    );
    assert_eq!(recording.recovery_reason.is_some(), fault);
    assert_eq!(
        phases.0.lock().unwrap().as_slice(),
        if fault {
            &[true, false][..]
        } else {
            &[true, false, true, false][..]
        }
    );
    if !fault {
        fixture.send(&request, CLOSE);
    }
    assert!(fixture.0.wait().unwrap().success());
    rec.dispose();
    verify(&recording.path, fault, status.elapsed);
}

fn main() {
    match env::args().nth(1).as_deref() {
        Some(SWITCH) => std::process::exit(worker::run(|r, ctl| {
            check(&r)?;
            screen::record(r, ctl, &codecs())
        })),
        Some("--fixture") => target(env::args().nth(2).unwrap().parse().unwrap()),
        Some("--generated-window-test") => {
            mio_media::Codecs::open(&codecs()).unwrap();
            let dir = env::temp_dir().join(format!("mio-session-{}", Uuid::new_v4().simple()));
            fs::create_dir(&dir).unwrap();
            println!("Synthetic window fixtures at {}", dir.display());
            for scenario in [
                Scenario::PauseResume,
                Scenario::CloseRecording,
                Scenario::ClosePaused,
            ] {
                run(&dir, scenario);
            }
        }
        _ => eprintln!("Explicit opt-in required: --generated-window-test"),
    }
}
