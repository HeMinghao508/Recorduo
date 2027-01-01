//! No desktop switch, screen capture, physical input or user windows. The
//! target must be in another process because the picker rejects our own HWNDs.
use crate::shell::{
    native_tests::{isolated_window, private_desktop},
    pick_overlay::PickOverlay,
    wide,
};
use mio_capture::source::{Source, SystemDesktop};
use std::{
    os::windows::process::CommandExt,
    process::Command,
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::GetFocus, WindowsAndMessaging::*},
};

const FIXTURE: &str = "MIO_PICKER_WINDOW_FIXTURE";
const CLASS: &str = "Mio.PickerFixture";

fn title(pid: u32) -> String {
    format!("合成窗口 · Picker {pid}")
}

fn target_process() {
    unsafe {
        let class = wide(CLASS);
        let instance = GetModuleHandleW(null_mut());
        let wc = WNDCLASSW {
            hInstance: instance,
            hIcon: LoadIconW(null_mut(), IDI_INFORMATION),
            lpfnWndProc: Some(DefWindowProcW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST, class.as_ptr(), wide(&title(std::process::id())).as_ptr(),
            WS_OVERLAPPEDWINDOW, 90, 90, 480, 320, null_mut(), null_mut(), instance, null_mut(),
        );
        assert!(!hwnd.is_null());
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        // Self-expire even if the parent exits early.
        let start = Instant::now();
        let mut msg = MSG::default();
        while IsWindow(hwnd) != 0 && start.elapsed() < Duration::from_secs(12) {
            if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        UnregisterClassW(class.as_ptr(), instance);
    }
}

fn wait_for(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(4), "picker fixture timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "Private Win32 desktop only. Synthetic window and transparent picker overlay."]
fn private_window_picker_hits_through_overlay_and_rejects_minimized_or_closed_target() {
    let test = thread::current().name().unwrap().to_owned();
    private_desktop(move || {
        if std::env::var_os(FIXTURE).is_some() {
            target_process();
            return;
        }
        isolated_window(|owner, ui| unsafe {
            // Inherit the current MIO_PRIVATE_DESKTOP_CHECK so the fixture's
            // GUI thread joins this same never-activated desktop.
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test, "--ignored", "--test-threads=1", "--nocapture"])
                .env(FIXTURE, "1")
                .creation_flags(0x08000000)
                .spawn().unwrap();
            let name = title(child.id());
            let (class, caption) = (wide(CLASS), wide(&name));
            let mut hwnd = null_mut();
            wait_for(|| {
                hwnd = FindWindowW(class.as_ptr(), caption.as_ptr());
                !hwnd.is_null() && IsWindowVisible(hwnd) != 0
            });
            let (x,y) = (320, 230);
            let desktop = SystemDesktop;
            let (target, b) = desktop.window_at(x,y).expect("missing generated window");
            assert_eq!(target.name, name);
            assert_eq!(target.source, Source::Window { handle: hwnd as isize, owner: child.id() });
            assert_eq!(target.source.checked_bounds(&desktop).unwrap(), b);
            ui.proof_selected_window(&target);
            let rect = RECT { left: b.left, top: b.top, right: b.right, bottom: b.bottom };
            let focus = GetFocus();
            let mut overlay = PickOverlay::default();
            let size = [b.width() as u32, b.height() as u32];
            let visible = || {
                let mut layers = Vec::new();
                let mut layer = null_mut();
                loop {
                    layer = FindWindowExW(null_mut(), layer, windows_sys::w!("Mio.Native.WindowPicker"), null_mut());
                    if layer.is_null() { break; }
                    if GetWindow(layer, GW_OWNER) == owner && IsWindowVisible(layer) != 0 {
                        layers.push(layer);
                    }
                }
                layers
            };
            let alpha = |layer| {
                let mut value = 0;
                assert_ne!(GetLayeredWindowAttributes(layer, null_mut(), &mut value, null_mut()), 0);
                value
            };
            let covers = |layer, px, py| {
                let mut bounds = RECT::default();
                assert_ne!(GetWindowRect(layer, &mut bounds), 0);
                let region = CreateRectRgn(0, 0, 0, 0);
                assert!(!region.is_null());
                assert_ne!(GetWindowRgn(layer, region), 0);
                let inside = PtInRegion(region, px - bounds.left, py - bounds.top) != 0;
                DeleteObject(region);
                inside
            };
            overlay.dim(owner).unwrap();
            let layers = visible();
            assert_eq!(layers.len(), 1);
            let shade = layers[0];
            assert_eq!(alpha(shade), 97);
            assert!(covers(shade, x, y));
            assert_eq!(desktop.window_at(x, y), Some((target.clone(), b)));
            overlay.show(owner, rect, &name, size).unwrap();
            let layers = visible();
            assert_eq!(layers.len(), 7);
            assert_eq!(layers[6], shade);
            let tint = layers[5];
            assert_eq!(alpha(tint), 18);
            assert!(covers(shade, 10, 10) && !covers(shade, x, y));
            assert!(covers(tint, x, y) && !covers(tint, 10, 10));
            assert_eq!(GetFocus(), focus);
            for point in [(x,y), (b.left + 1, y)] {
                assert_eq!(desktop.window_at(point.0, point.1), Some((target.clone(), b)));
            }
            overlay.dim(owner).unwrap();
            assert_eq!(visible(), [shade]);
            assert!(covers(shade, x, y));
            overlay.hide();
            assert!(visible().is_empty());
            overlay.show(owner, rect, &name, size).unwrap();
            assert_eq!(visible()[5], tint);
            assert!(overlay.show(owner, RECT::default(), &name, size).is_err());
            assert!(visible().is_empty());
            assert_eq!(GetFocus(), focus);
            assert_ne!(ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE), 0);
            wait_for(|| IsIconic(hwnd) != 0);
            assert!(!target.source.available(&desktop));
            assert!(desktop.window_at(x,y).is_none());
            assert_ne!(PostMessageW(hwnd, WM_CLOSE, 0, 0), 0);
            wait_for(|| child.try_wait().unwrap().is_some());
            assert!(child.wait().unwrap().success());
            assert!(!target.source.available(&desktop));
            assert!(desktop.window_at(x,y).is_none());
        });
    });
}
