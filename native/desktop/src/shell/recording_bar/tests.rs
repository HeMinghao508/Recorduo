use super::*;
use crate::shell::native_tests::{isolated_window, private_desktop, queued_input};
use mio_capture::source::{Desktop, SystemDesktop, target_display, work_area};
use windows_sys::Win32::System::Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources};

fn flush(hwnd: HWND) {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
    }
}
fn correct(hwnd: HWND, bar: &mut Bar) {
    flush(hwnd);
    for (msg, _, _) in queued_input() {
        if matches!(
            msg,
            WM_EXITSIZEMOVE | WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED | WM_SIZE
        ) {
            bar.reposition()
        }
    }
    flush(hwnd);
}
fn region(hwnd: HWND, expected: bool) {
    unsafe {
        let tmp = CreateRectRgn(0, 0, 1, 1);
        assert!(!tmp.is_null());
        let kind = GetWindowRgn(hwnd, tmp);
        let mut r = RECT::default();
        assert_ne!(GetWindowRect(hwnd, &mut r), 0);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut inside = vec![];
        for (x, y) in [
            (0, 0),
            (w - 1, 0),
            (0, h - 1),
            (w - 1, h - 1),
            (w / 2, 2),
            (w / 2, h - 3),
            (2, h / 2),
            (w - 3, h / 2),
        ] {
            inside.push(PtInRegion(tmp, x, y) != 0);
        }
        assert_ne!(DeleteObject(tmp), 0);
        if expected {
            assert_eq!(kind, COMPLEXREGION);
            assert_eq!(inside, [false, false, false, false, true, true, true, true]);
        } else {
            assert_eq!(kind, 0)
        }
    }
}

#[test]
fn scaled_hud_drag_boundaries_keep_the_controls_clickable() {
    for dpi in [1_f32, 1.25, 1.5, 1.75, 2.] {
        let px = |v: f32| (v * dpi).ceil() as i32;
        let left = -2441;
        assert_eq!(hit(left, left + px(26.) - 1, dpi), HTCAPTION);
        assert_eq!(hit(left, left + px(26.), dpi), HTCLIENT);
        assert_eq!(hit(left, left + px(285.), dpi), HTCLIENT);
    }
}

#[test]
#[ignore = "Private Win32 desktop only. Synthetic status, no capture source is opened."]
fn isolated_recording_bar_clamp_minimize_restore_affinity_and_region_release() {
    private_desktop(|| {
        isolated_window(|hwnd, ui| unsafe {
            // Give this private fixture the production unowned top-level style.
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_TOOLWINDOW) as i32);
            let style = || GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let extra = || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let affinity = || {
                let mut code = 0;
                assert_ne!(GetWindowDisplayAffinity(hwnd, &mut code), 0);
                code
            };
            let bounds = || SystemDesktop.window_rect(hwnd as isize).unwrap();
            let source = Source::Window {
                handle: hwnd as isize,
                owner: std::process::id(),
            };
            let home = bounds();
            let initial = style() & FRAME;
            let mut chrome = frame::Frame::default();
            let resources = || {
                GdiFlush();
                GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS)
            };
            let mut baseline = 0;
            for i in 0..10 {
                if i == 1 {
                    ShowWindow(hwnd, SW_MAXIMIZE);
                }
                let mut bar = Bar::open(hwnd, source.clone(), true).unwrap();
                assert_eq!(IsWindowVisible(hwnd), 0);
                bar.reveal();
                ui.proof_hud("recording");
                chrome.sync(ui);
                let mut text = [0; 32];
                let n = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
                assert_eq!(
                    String::from_utf16_lossy(&text[..n as usize]),
                    "Recorduo • REC"
                );
                assert_eq!(style() & FRAME, WS_POPUP);
                assert_eq!(style() & WS_MINIMIZEBOX, WS_MINIMIZEBOX);
                assert_eq!(
                    extra() & (WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE),
                    WS_EX_TOPMOST
                );
                assert!(GetWindow(hwnd, GW_OWNER).is_null());
                assert!(HUD.get());
                assert_eq!(affinity(), WDA_EXCLUDEFROMCAPTURE);
                let dpi = GetDpiForWindow(hwnd) as f32 / 96.;
                DPI.set(dpi);
                let work = work_area(&SystemDesktop, hwnd as isize, Some(&source));
                let screen = target_display(&SystemDesktop, hwnd as isize, Some(&source)).unwrap().screen;
                correct(hwnd, &mut bar);
                let countdown = bounds();
                assert_eq!((countdown.width(), countdown.height()),
                    ((176. * dpi).round() as i32, (144. * dpi).round() as i32));
                region(hwnd, false);
                let corner = (countdown.left + 2) as u16 as isize
                    | (((countdown.top + 2) as u16 as isize) << 16);
                assert_eq!(SendMessageW(hwnd, WM_NCHITTEST, 0, corner), HTTRANSPARENT as isize);
                assert_eq!(countdown.left, screen.left + (screen.width() - countdown.width()) / 2);
                assert_eq!(countdown.top, screen.top + (screen.height() - countdown.height()) / 2);
                bar.sync_phase(None);
                assert_eq!(bounds(), countdown);
                assert!(bar.sync_phase(Some(false)));
                assert_eq!(IsWindowVisible(hwnd), 0);
                bar.reveal();
                correct(hwnd, &mut bar);
                let rect = bounds();
                let (w, h) = (rect.width(), rect.height());
                assert_eq!(
                    (w, h),
                    ((288. * dpi).round() as i32, (60. * dpi).round() as i32)
                );
                assert_eq!(rect.right, work.right);
                assert_eq!(rect.top, screen.top + (screen.height() - h) / 2);
                assert!(bar.sync_phase(Some(true)));
                bar.reveal();
                assert_eq!(bounds(), countdown);
                region(hwnd, false);
                assert!(bar.sync_phase(Some(false)));
                bar.reveal();
                assert_eq!(bounds(), rect);
                region(hwnd, true);
                let hit = |x: f32, y: f32| {
                    let l = (rect.left + (x * dpi).round() as i32) as u16 as isize
                        | (((rect.top + (y * dpi).round() as i32) as u16 as isize) << 16);
                    SendMessageW(hwnd, WM_NCHITTEST, 0, l) as u32
                };
                for y in [7., 30., 52.] {
                    assert_eq!(hit(14., y), HTCAPTION);
                    for x in [27., 140., 189., 238., 270.] {
                        assert_eq!(hit(x, y), HTCLIENT);
                    }
                }
                if i == 0 {
                    ui.resize(w as u32, h as u32, dpi);
                    let raster = crate::ui::Raster::new(w as u32, h as u32);
                    let draw = |ui: &mut Ui| {
                        raster.ink_frame(dpi, |ink| { ui.draw(ink, false); });
                    };
                    draw(ui);
                    for id in ["stop_capture", "pause_capture", "restart_capture", "discard_capture", "min"] {
                        let r = ui.hits.iter().find(|h| h.id == id).unwrap().r;
                        assert_eq!(ui.hit(r.x(), r.y()).unwrap().id, id);
                        assert_eq!(hit(r.x(), r.y()), HTCLIENT);
                        assert!(r.0 >= 26.);
                    }
                    let button = |ui: &Ui, id: &str| {
                        let r = ui.hits.iter().find(|h| h.id == id).unwrap().r;
                        assert!(r.contains(r.x(), 33.));
                        assert_eq!(hit(r.x(), 33.), HTCLIENT);
                        r.x()
                    };
                    for name in ["discard_capture", "restart_capture"] {
                        let x = button(ui, name);
                        ui.down(x, 33., false, false);
                        ui.up(x, 33.);
                        assert_eq!(ui.popup(), "confirm");
                        TITLE.set(ui.title_blocked());
                        draw(ui);
                        assert!(ui.hit(x, 33.).is_none_or(|h| h.id != "ok"));
                        assert_eq!(hit(144., 7.), HTCLIENT);
                        assert_eq!(hit(14., 30.), HTCAPTION);
                        assert_eq!(hit(285., 33.), HTCLIENT);
                        assert_eq!(hit(144., 58.), HTCLIENT);
                        let cancel = button(ui, "cancel");
                        button(ui, "ok");
                        ui.down(cancel, 33., false, false);
                        ui.up(cancel, 33.);
                        assert!(ui.popup().is_empty());
                        TITLE.set(ui.title_blocked());
                        draw(ui);
                    }
                    let leave = windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
                    ui.hover(140., 33.);
                    draw(ui);
                    SendMessageW(hwnd, leave, 0, 0);
                    assert!(queued_input().iter().any(|m| m.0 == leave));
                    ui.toolbar_leave_pointer();
                    assert!(ui.dirty);
                }
                SendMessageW(hwnd, WM_NCLBUTTONDBLCLK, HTCAPTION as usize, 0);
                assert_eq!(IsZoomed(hwnd), 0);
                let move_to = |x, y| {
                    assert_ne!(
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            x,
                            y,
                            0,
                            0,
                            SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE
                        ),
                        0
                    );
                    SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
                };
                move_to(work.left + 31, work.top + 35);
                correct(hwnd, &mut bar);
                let parked = bounds();
                bar.sync_phase(Some(false));
                assert_eq!(bounds(), parked);
                assert_eq!((parked.left, parked.top), (work.left + 31, work.top + 35));
                // Simulate the registered F11 path and the saving worker's restore.
                hud::toggle_window(&(hwnd as isize));
                correct(hwnd, &mut bar);
                assert_ne!(IsIconic(hwnd), 0);
                if i % 2 == 0 {
                    hud::toggle_window(&(hwnd as isize))
                } else {
                    hud::restore(hwnd as isize)
                }
                correct(hwnd, &mut bar);
                assert_eq!(IsIconic(hwnd), 0);
                assert_eq!(bounds(), parked);
                assert_eq!(affinity(), WDA_EXCLUDEFROMCAPTURE);
                for event in [WM_SETTINGCHANGE, WM_DISPLAYCHANGE] {
                    move_to(work.left - 10, work.top - 9);
                    SendMessageW(hwnd, event, 0, 0);
                    correct(hwnd, &mut bar);
                    assert_eq!((bounds().left, bounds().top), (work.left, work.top));
                }
                move_to(GetSystemMetrics(SM_XVIRTUALSCREEN) - 1200, work.top);
                let nearest = target_display(&SystemDesktop, hwnd as isize, None).unwrap();
                correct(hwnd, &mut bar);
                assert_eq!(bounds().right, nearest.work.right);
                assert_eq!(bounds().top, nearest.screen.top + (nearest.screen.height() - h) / 2);
                let same = RECT {
                    left: work.left - 8,
                    top: work.top - 9,
                    right: work.left - 8 + w,
                    bottom: work.top - 9 + h,
                };
                SendMessageW(hwnd, WM_DPICHANGED, 0, (&raw const same) as isize);
                correct(hwnd, &mut bar);
                assert_eq!((bounds().left, bounds().top), (work.left, work.top));
                let proposed = RECT {
                    left: work.left + 5,
                    top: work.top + 5,
                    right: work.left + 5 + w + 8,
                    bottom: work.top + 5 + h + 6,
                };
                SendMessageW(hwnd, WM_DPICHANGED, 0, (&raw const proposed) as isize);
                correct(hwnd, &mut bar);
                region(hwnd, true);
                assert_eq!(bar.shape[..2], [w + 8, h + 6]);
                assert_eq!(affinity(), WDA_EXCLUDEFROMCAPTURE);
                if i == 2 {
                    chrome.open_recording(bar);
                    assert_ne!(IsZoomed(hwnd), 0);
                    assert_eq!(affinity(), WDA_NONE);
                    assert_eq!(extra() & WS_EX_TOPMOST, 0);
                    region(hwnd, false);
                    // The next pump pass receives the editor-open message.
                    let editor = bounds();
                    chrome.transition(hwnd, true);
                    assert_eq!(bounds(), editor);
                    chrome.transition(hwnd, false);
                } else {
                    drop(bar);
                }
                ui.proof_hud("");
                chrome.sync(ui);
                flush(hwnd);
                assert!(!HUD.get());
                assert_eq!(extra() & WS_EX_TOPMOST, 0);
                assert_eq!(affinity(), WDA_NONE);
                assert_eq!(style() & FRAME, initial);
                region(hwnd, false);
                if i == 1 {
                    assert_ne!(IsZoomed(hwnd), 0);
                    ShowWindow(hwnd, SW_RESTORE);
                }
                assert_eq!(bounds(), home);
                if i == 3 {
                    baseline = resources()
                }
            }
            let final_count = resources();
            eprintln!("U041/42 recorder cycles 10, warm GDI {baseline}, final {final_count}");
            assert_eq!(baseline, final_count);
        })
    });
}
