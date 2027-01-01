//! Only pass HWNDs created here to WGC. Never enumerate or capture the desktop,
//! query input state, register a hotkey, or read a real device.
use super::{Capture, Gpu, Runtime, Source, sink::Sink};
use crate::{
    pointer::caret_point,
    source::{Bounds, SystemDesktop, exclude_from_capture},
};
use std::{
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    w,
};

#[path = "workflow_tests.rs"]
mod workflow;
#[path = "numbered_tests.rs"]
mod numbered;

unsafe extern "system" fn solid(h: HWND, msg: u32, p: usize, l: isize) -> isize {
    unsafe {
        if msg == WM_PAINT {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut paint);
            let brush = CreateSolidBrush(GetWindowLongPtrW(h, GWLP_USERDATA) as u32);
            FillRect(dc, &paint.rcPaint, brush);
            DeleteObject(brush);
            EndPaint(h, &paint);
            return 0;
        }
        DefWindowProcW(h, msg, p, l)
    }
}
struct Fixture(HWND);
impl Fixture {
    fn new(dpi: DPI_AWARENESS_CONTEXT, x: i32, y: i32, w: i32, h: i32, color: u32) -> Self {
        unsafe {
            let old = SetThreadDpiAwarenessContext(dpi);
            assert!(!old.is_null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(solid),
                hInstance: GetModuleHandleW(null()),
                lpszClassName: w!("MioCaptureSyntheticFixture"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.lpszClassName,
                w!("Recorduo Synthetic Test"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                class.hInstance,
                null(),
            );
            SetThreadDpiAwarenessContext(old);
            assert!(!hwnd.is_null());
            let window = Self(hwnd);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            window.paint(color);
            window
        }
    }
    fn source(&self) -> Source {
        Source::Window {
            handle: self.0 as isize,
            owner: std::process::id(),
        }
    }
    fn paint(&self, color: u32) {
        unsafe {
            SetWindowLongPtrW(self.0, GWLP_USERDATA, color as isize);
            InvalidateRect(self.0, null(), 0);
            UpdateWindow(self.0);
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
fn pump() {
    unsafe {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    thread::sleep(Duration::from_millis(4));
}

#[test]
#[ignore = "opens a disposable generated HWND and captures only that HWND"]
fn generated_window_moves_with_excluded_overlay() {
    let _rt = Runtime::init().unwrap();
    let gpu = Gpu::create().unwrap();
    let folder = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let codecs = mio_media::Codecs::open(&folder).unwrap();
    let path = std::env::temp_dir().join(format!("generated-{}.mp4", uuid::Uuid::new_v4()));
    let old = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let target = Fixture::new(
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        80,
        120,
        320,
        180,
        0x00ff00,
    );
    let hud = Fixture::new(
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        150,
        180,
        100,
        60,
        0x0000ff,
    );
    exclude_from_capture(hud.0 as isize).unwrap();
    let mut affinity = 0;
    assert_ne!(unsafe { GetWindowDisplayAffinity(hud.0, &mut affinity) }, 0);
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE);
    let mut capture = Capture::open(&gpu, &target.source(), 60).unwrap();
    assert!(!capture.session.IsCursorCaptureEnabled().unwrap());
    assert_eq!((capture.width, capture.height), (320, 180));
    let mut sink = Sink::new(&gpu, &path, capture.width, capture.height, 60, false).unwrap();
    capture.start().unwrap();
    let mut events = 0;
    let mut latest = None;
    let mut schedule = Instant::now();
    for i in 0..126 {
        if i >= 36 && i < 96 {
            assert_ne!(
                unsafe {
                    SetWindowPos(
                        target.0,
                        null_mut(),
                        80 + i - 36,
                        120 + i / 6,
                        320,
                        180,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                },
                0
            );
            target.paint(0xff0000);
        }
        loop {
            pump();
            if let Some(frame) = capture.latest(&gpu).unwrap() {
                events += 1;
                latest = Some(frame);
            }
            if latest.is_some() && Instant::now() >= schedule {
                break;
            }
            assert!(
                Instant::now() < schedule + Duration::from_secs(4),
                "WGC failed to return the test window"
            );
        }
        if i == 0 {
            schedule = Instant::now();
        }
        sink.frame(latest.as_ref().unwrap()).unwrap();
        schedule += Duration::from_secs_f64(1. / 60.);
    }
    sink.finish().unwrap();
    drop(target);
    let end = Instant::now() + Duration::from_secs(2);
    while !capture.closed.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < end {
        pump();
    }
    assert!(capture.latest(&gpu).is_err());
    drop(capture);
    drop(hud);
    unsafe {
        SetThreadDpiAwarenessContext(old);
    }
    let probe = codecs.probe(&path).unwrap();
    assert_eq!(
        (probe.width, probe.height, probe.has_audio),
        (320, 180, false)
    );
    assert!((probe.fps - 60.).abs() < 0.01);
    assert!(
        std::fs::read(&path)
            .unwrap()
            .windows(4)
            .any(|b| b == b"moof")
    );
    let decoded = crate::files::ffmpeg(&folder)
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(&path)
        .args([
            "-map", "0:v:0", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1",
        ])
        .stdout(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(decoded.status.success());
    let frames: Vec<_> = decoded.stdout.chunks_exact(320 * 180 * 3).collect();
    assert_eq!(frames.len(), 126);
    for (i, frame) in frames.iter().enumerate() {
        for p in frame.chunks_exact(3) {
            assert!(p[0] < 48, "unexpected overlay or pointer at {i}: {p:?}");
            assert!(p[1] > 200 || p[2] > 200, "unexpected color at {i}: {p:?}");
            if (12..36).contains(&i) {
                assert!(p[1] > 200);
            }
            if (88..126).contains(&i) {
                assert!(p[2] > 200);
            }
        }
    }
    eprintln!(
        "WGC events={events}, verified {} pixels",
        decoded.stdout.len() / 3
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
#[ignore = "opens generated HWNDs, supplies fictional caret metadata"]
fn generated_window_caret_contexts() {
    for dpi in [
        DPI_AWARENESS_CONTEXT_UNAWARE,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    ] {
        let target = Fixture::new(dpi, 80, 120, 320, 180, 0x00ff00);
        let foreign = Fixture::new(dpi, 100, 150, 60, 30, 0xff0000);
        let source = target.source();
        let bounds = source.checked_bounds(&SystemDesktop).unwrap();
        let before = unsafe { GetThreadDpiAwarenessContext() };
        let mut gui = GUITHREADINFO {
            hwndActive: target.0,
            hwndCaret: target.0,
            rcCaret: RECT {
                left: 159,
                top: 80,
                right: 161,
                bottom: 100,
            },
            ..Default::default()
        };
        let point = |info| caret_point(0.125, target.0, &source, bounds, info);
        let actual = point(Some(gui)).unwrap();
        assert!((actual.x.unwrap() - 0.5).abs() < 0.01);
        assert!((actual.y.unwrap() - 0.5).abs() < 0.01);
        assert_ne!(
            unsafe { AreDpiAwarenessContextsEqual(before, GetThreadDpiAwarenessContext()) },
            0
        );
        assert!(caret_point(0.125, target.0, &source, Bounds::default(), Some(gui)).is_none());
        gui.hwndActive = foreign.0;
        assert!(point(Some(gui)).is_none());
        gui.hwndActive = target.0;
        for mode in [2, 4, 8, 16] {
            gui.flags = mode;
            assert!(point(Some(gui)).is_none());
        }
        gui.flags = 0;
        for h in [foreign.0, null_mut()] {
            gui.hwndCaret = h;
            for info in [None, Some(gui)] {
                let anon = point(info).unwrap();
                assert_eq!((anon.time, anon.x, anon.y), (0.125, None, None));
            }
        }
        gui.hwndCaret = target.0;
        gui.rcCaret.bottom = gui.rcCaret.top;
        assert!(point(Some(gui)).unwrap().x.is_none());
    }
    // Cross a synthetic 150% monitor on the left and preserve letterboxing.
    let original = Bounds {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let other = Bounds {
        left: -1920,
        top: -90,
        right: 0,
        bottom: 1350,
    };
    let map = |x, y| crate::pointer::map(original, other, x, y);
    assert_eq!(map(-960, 630), Some((0.5, 0.5)));
    assert_eq!(map(-1920, -90), Some((0.125, 0.)));
    for (x, y) in [(-1921, 0), (-1, -91), (0, 0), (-1, 1350)] {
        assert!(map(x, y).is_none());
    }
}
