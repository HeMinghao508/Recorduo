//! Manually selected Win32 test. Never switch the input desktop, open a
//! camera, sample input, or read pixels from any screen/window.
use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
};
use windows_sys::Win32::{
    Foundation::RECT,
    System::StationsAndDesktops::*,
    System::Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources},
    UI::{HiDpi::*, Input::KeyboardAndMouse::GetActiveWindow},
};

fn nonce() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).unwrap();
    format!("MioFixture-{:032x}", u128::from_le_bytes(bytes))
}

#[test]
#[ignore = "Opt-in isolated Win32 desktop. Synthetic BGRA only."]
fn isolated_overlay_affinity_mirror_hide_and_destroy() {
    private_desktop(verify_overlay)
}

#[test]
#[ignore = "Opt-in isolated Win32 desktop. Synthetic BGRA only."]
fn isolated_overlay_retarget_negative_drag_close_saves_physical_placement() {
    private_desktop(verify_retarget)
}

fn private_desktop(check: fn()) {
    // All fixture HWNDs live on a dedicated thread. Request no right to
    // switch desktops, register hooks or read the interactive desktop.
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || {
        let name = nonce().encode_utf16().chain([0]).collect::<Vec<_>>();
        let desktop = unsafe {
            CreateDesktopW(
                name.as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_CREATEWINDOW
                    | DESKTOP_CREATEMENU
                    | DESKTOP_READOBJECTS
                    | DESKTOP_WRITEOBJECTS,
                null(),
            )
        };
        assert!(
            !desktop.is_null(),
            "CreateDesktopW: {}",
            std::io::Error::last_os_error()
        );
        tx.send(desktop as usize).unwrap();
        unsafe {
            assert_ne!(
                SetThreadDesktop(desktop),
                0,
                "SetThreadDesktop: {}",
                std::io::Error::last_os_error()
            );
            assert!(
                !SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null()
            );
        }
        check();
    });
    let result = worker.join();
    if let Ok(handle) = rx.try_recv() {
        // The thread and every window have already exited, even on panic.
        assert_ne!(unsafe { CloseDesktop(handle as HDESK) }, 0);
    }
    result.unwrap();
}

struct Target(HWND);
impl Target {
    fn new() -> Self {
        let h = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows_sys::w!("STATIC"),
                windows_sys::w!("Mio generated target"),
                WS_POPUP,
                80,
                60,
                1280,
                720,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        assert!(!h.is_null());
        unsafe {
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        Self(h)
    }
}
impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

const BLUE: [u8; 4] = [241, 24, 12, 255];
const RED: [u8; 4] = [12, 24, 241, 255];
fn synthetic_frame(dst: &mut [u8], version: &mut u64) -> Result<bool, String> {
    assert_eq!(dst.len(), BYTES);
    for (i, p) in dst.chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(if i % EDGE < EDGE / 2 { &BLUE } else { &RED });
    }
    *version += 1;
    Ok(true)
}

fn check_display(view: &Floating, mirrored: bool) {
    let b = view.buf.as_ref().unwrap();
    let side = b.side as usize;
    // Check our own premultiplied DIB passed to UpdateLayeredWindow. No
    // screen capture, screen DC, PrintWindow or desktop pixel readback.
    let pixels = unsafe { std::slice::from_raw_parts(b.pixels, side * side * 4) };
    let pixel = |x: usize| {
        let offset = (side * (side / 2) + x) * 4;
        &pixels[offset..offset + 4]
    };
    assert_eq!(pixel(side / 4), if mirrored { &RED } else { &BLUE });
    assert_eq!(pixel(3 * side / 4), if mirrored { &BLUE } else { &RED });
    assert_eq!(&pixels[..4], &[0; 4]);
    let mut rect = RECT::default();
    let mut affinity = 0;
    unsafe {
        assert_ne!(IsWindowVisible(view.hwnd), 0);
        assert_ne!(GetWindowRect(view.hwnd, &mut rect), 0);
        assert_eq!(view.last, Some((rect.left, rect.top, b.side)));
        assert_eq!(
            (rect.right - rect.left, rect.bottom - rect.top),
            (b.side, b.side)
        );
        assert_ne!(
            GetWindowDisplayAffinity(view.hwnd, &mut affinity),
            0,
            "GetWindowDisplayAffinity: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE);
        assert_eq!(GetObjectType(b.dib), OBJ_BITMAP as u32);
        assert_eq!(GetObjectType(b.dc), OBJ_MEMDC as u32);
        assert_eq!(GetCurrentObject(b.dc, OBJ_BITMAP as u32), b.dib);
    }
    println!("overlay side={side}, mirrored={mirrored}, display affinity={affinity:#x}");
}

// GetObjectType can report stale type tags (OBJ_BITMAP/OBJ_DC) even when
// the handles are unusable and the process has zero live GDI objects.
// Check identity before release, then the object data and DC association.
struct Handles(HBITMAP, HDC);
impl Handles {
    fn bitmap(&self) -> Option<BITMAP> {
        let mut bitmap = BITMAP::default();
        let len = size_of::<BITMAP>() as i32;
        let n = unsafe { GetObjectW(self.0, len, (&raw mut bitmap).cast()) };
        assert!(n == 0 || n == len);
        (n == len).then_some(bitmap)
    }
    fn live(buf: &Buffer) -> Self {
        let handles = Self(buf.dib, buf.dc);
        let bitmap = handles.bitmap().expect("missing live DIB");
        assert_eq!((bitmap.bmWidth, bitmap.bmHeight), (buf.side, buf.side));
        assert_eq!(bitmap.bmBits, buf.pixels.cast());
        assert_eq!(
            unsafe { GetCurrentObject(buf.dc, OBJ_BITMAP as u32) },
            buf.dib
        );
        handles
    }
    fn assert_released(&self) {
        unsafe {
            assert_ne!(GdiFlush(), 0);
            assert!(self.bitmap().is_none(), "DIB still readable");
            assert!(
                GetCurrentObject(self.1, OBJ_BITMAP as u32).is_null(),
                "DC still has a bitmap"
            );
        }
    }
}
fn gdi_count() -> u32 {
    unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
}

fn verify_retarget() {
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(dir.parent().unwrap()).unwrap();
    let home = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join(nonce());
    fs::create_dir(&home).unwrap();
    // Only the normal placement writer is enabled here. All files go to
    // this generated profile. The copy callback is always synthetic.
    let host = Arc::new(crate::Host {
        data: Some(home.join("profile")),
        home,
        ..Default::default()
    });
    host.update_prefs(|p| {
        p.webcam = Placement {
            x: 0.5,
            y: 0.5,
            size: 0.30,
        };
        p.webcam_mirror = false;
        p.webcam_roundness = 1.;
        p.webcam_margin = 0.;
        Ok(())
    })
    .unwrap();
    let one = Target::new();
    let two = Target::new();
    unsafe {
        assert_ne!(
            SetWindowPos(
                two.0,
                null_mut(),
                160,
                120,
                960,
                540,
                SWP_NOACTIVATE | SWP_NOZORDER
            ),
            0
        )
    }
    let selection = |target: &Target| {
        serde_json::to_value(Source::Window {
            handle: target.0 as isize,
            owner: std::process::id(),
        })
        .unwrap()
    };
    let active = unsafe { GetActiveWindow() };
    let mut overlay = Floating::new(&host).unwrap();
    assert!(
        overlay
            .refresh_with(&host, &selection(&one), false.into(), synthetic_frame)
            .unwrap()
    );
    assert_eq!(overlay.last, Some((648, 348, 144)));
    let first = Handles::live(overlay.buf.as_ref().unwrap());
    // Reuse the old frame at the new target size, without sampling a camera.
    EVENT.set(Input {
        dpi_changed: true,
        ..Default::default()
    });
    assert!(
        overlay
            .refresh_with(&host, &selection(&two), false.into(), |_, _| Ok(false))
            .unwrap()
    );
    assert_eq!(overlay.last, Some((586, 336, 108)));
    first.assert_released();
    check_display(&overlay, false);
    let mut event = Input {
        grip: Some((13, 17)),
        ..Default::default()
    };
    event.drag_to(POINT { x: 420, y: 360 });
    EVENT.set(event);
    assert!(
        overlay
            .refresh_with(&host, &selection(&two), false.into(), |_, _| Ok(false))
            .unwrap()
    );
    assert_eq!(overlay.last, Some((407, 343, 108)));
    let edited = overlay.placement;
    assert_ne!(edited.x, 0.5);
    assert_eq!(host.prefs().unwrap().webcam.x, 0.5);
    unsafe {
        SendMessageW(overlay.hwnd, WM_CLOSE, 0, 0);
    }
    assert!(
        !overlay
            .refresh_with(&host, &selection(&two), false.into(), |_, _| panic!())
            .unwrap()
    );
    assert_eq!(unsafe { IsWindowVisible(overlay.hwnd) }, 0);
    let saved = host.prefs().unwrap().webcam;
    assert_eq!(
        (saved.x, saved.y, saved.size),
        (edited.x, edited.y, edited.size)
    );
    drop(overlay);
    let mut reopened = Floating::new(&host).unwrap();
    assert!(
        reopened
            .refresh_with(&host, &selection(&two), false.into(), synthetic_frame)
            .unwrap()
    );
    assert_eq!(reopened.last, Some((407, 343, 108)));
    let before = reopened.hwnd;
    drop(reopened);
    unsafe {
        assert_eq!(IsWindow(before), 0);
        assert_eq!(GetActiveWindow(), active);
    }
    println!(
        "U040 target 1280x720 -> 960x540, DIB 144 -> 108, grip retained, reopened (407,343), HWND destroyed"
    );
}
fn verify_overlay() {
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(dir.parent().unwrap()).unwrap();
    let home = std::env::temp_dir().join(nonce());
    fs::create_dir(&home).unwrap();
    let host = Arc::new(crate::Host {
        data: Some(home.join("profile")),
        home,
        smoke: true,
        ..Default::default()
    });
    let target = Target::new();
    let selection = serde_json::to_value(Source::Window {
        handle: target.0 as isize,
        owner: std::process::id(),
    })
    .unwrap();
    // GetActiveWindow observes this test thread's queue only.
    let active = unsafe { GetActiveWindow() };
    for mirror in [false, true] {
        host.update_prefs(|p| {
            p.webcam_mirror = mirror;
            p.webcam_roundness = 1.;
            p.webcam = Placement {
                x: 0.5,
                y: 0.5,
                size: 0.30,
            };
            Ok(())
        })
        .unwrap();
        let mut view = Floating::new(&host).unwrap();
        let hwnd = view.hwnd;
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let expected = WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
            assert_eq!(style & expected, expected);
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert_eq!(
                SendMessageW(hwnd, WM_MOUSEACTIVATE, target.0 as usize, 0),
                MA_NOACTIVATE as isize
            );
        }
        assert!(!view.ready());
        // The actual preview feed is absent. The loading frame must still
        // reach the layered HWND via the production display path.
        assert!(view.refresh(&host, &selection, false.into()).unwrap());
        assert!(!view.ready());
        let initial = Handles::live(view.buf.as_ref().unwrap());
        assert!(
            view.refresh_with(&host, &selection, false.into(), synthetic_frame)
                .unwrap()
        );
        assert!(view.ready());
        assert_eq!(initial.0, view.buf.as_ref().unwrap().dib);
        check_display(&view, mirror);
        assert_eq!(unsafe { GetActiveWindow() }, active);

        // A synthetic wheel message resizes the inset. Reuse the same frame
        // with no new device data and ensure the previous DIB was released.
        let original = view.buf.as_ref().unwrap().side;
        unsafe {
            SendMessageW(hwnd, WM_MOUSEWHEEL, 120 << 16, 0);
        }
        assert!(
            view.refresh_with(&host, &selection, false.into(), |_, _| Ok(false))
                .unwrap()
        );
        assert!(view.buf.as_ref().unwrap().side > original);
        initial.assert_released();
        check_display(&view, mirror);
        let handles = Handles::live(view.buf.as_ref().unwrap());
        let before = gdi_count();
        assert!(before >= 2);
        if mirror {
            // Explicit close must stop presenting even before the owner
            // drops the window. The other branch tests direct release.
            unsafe {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            for _ in 0..2 {
                assert!(
                    !view
                        .refresh_with(&host, &selection, false.into(), |_, _| panic!("late frame"))
                        .unwrap()
                );
            }
            assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
            assert!(view.buf.is_none() && !view.ready() && view.frame.is_empty());
        }
        drop(view);
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
        handles.assert_released();
        let after = gdi_count();
        assert_eq!(before - 2, after, "DIB and memory DC must both be released");
        assert_eq!(unsafe { GetActiveWindow() }, active);
        println!(
            "overlay closed, active window unchanged, DIB and DC inaccessible, GDI {before} -> {after}"
        );
    }
}
