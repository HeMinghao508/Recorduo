//! Never switch desktops or synthesize global input. The fixture uses a smoke
//! profile, the real window procedure and an offscreen WARP drawing surface.
use super::native_tests::{isolated_window, private_desktop};
use super::*;
use crate::ui::Raster;
use std::time::Duration;

#[test]
#[ignore = "Private desktop, native caption move messages and D3D composition"]
fn private_toolbar_grip_paints_during_move_and_releases() {
    private_desktop(|| isolated_window(|hwnd, fixture| unsafe {
        let mut frame = resize::Window::new(Ui::new(fixture.host.clone()).unwrap());
        frame.gpu = Some(Painter::new(hwnd as isize).unwrap());
        frame.ui.start_toolbar();
        let mut dock = toolbar::Dock::default();
        assert!(dock.sync(&mut frame.ui));
        update(&mut frame.ui);
        let open = frame.cursors.hand(hwnd, false);
        let closed = frame.cursors.hand(hwnd, true);
        assert!(!open.is_null() && !closed.is_null() && open != closed);
        let client = CURSOR.get();
        let caption = || SendMessageW(hwnd, WM_SETCURSOR, hwnd as _, HTCAPTION as _);
        frame = resize::during_dispatch(frame, || {
            assert_eq!(caption(), 1);
            assert_eq!(GetCursor(), open);
            SendMessageW(hwnd, WM_ENTERSIZEMOVE, 0, 0);
            assert_eq!(GetCursor(), closed);
            SetCursor(LoadCursorW(null_mut(), IDC_SIZEALL));
            let mut bounds = RECT::default();
            GetWindowRect(hwnd, &mut bounds);
            SendMessageW(hwnd, WM_MOVING, 0, (&mut bounds as *mut RECT) as _);
            assert_eq!(GetCursor(), closed);
            for _ in 0..9 {
                if resize::with_frame(|f| f.ui.grip_settled()).unwrap() { break }
                std::thread::sleep(Duration::from_millis(16));
                SendMessageW(hwnd, WM_TIMER, grip::TIMER, 0);
            }
            resize::with_frame(|f| {
                assert!(f.ui.frame_count > 0 && !f.ui.force_reset && f.ui.grip_settled());
                assert!(!f.ui.dirty);
            }).unwrap();
            SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            assert_ne!(GetCursor(), closed);
            caption();
            assert_eq!(GetCursor(), open);
            assert_eq!(CURSOR.get(), client);
            // A queued timer must not re-press the grip after release.
            SendMessageW(hwnd, WM_TIMER, grip::TIMER, 0);
        });
        assert!(frame.ui.dirty && frame.ui.drag().is_empty());
        dock.leave(hwnd);
        frame.ui.proof_hud("recording");
        HUD.set(true);
        let _frame = resize::during_dispatch(frame, || {
            caption();
            assert_eq!(GetCursor(), open);
            SendMessageW(hwnd, WM_ENTERSIZEMOVE, 0, 0);
            caption();
            assert_eq!(GetCursor(), closed);
            SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            SendMessageW(hwnd, WM_SETCURSOR, hwnd as _, HTCLIENT as _);
            assert_eq!(GetCursor(), LoadCursorW(null_mut(), IDC_HAND));
        });
        HUD.set(false);
    }));
}

#[test]
#[ignore = "Private Win32 desktop only. Generated toolbar, no capture endpoints."]
fn private_toolbar_drag_countdown_menu_escape_and_restore() {
    private_desktop(|| {
        isolated_window(|hwnd, ui| unsafe {
            assert!(ui.host.smoke);
            let bounds = || {
                let mut r = RECT::default();
                assert_ne!(GetWindowRect(hwnd, &mut r), 0);
                [r.left, r.top, r.right - r.left, r.bottom - r.top]
            };
            let hit = |x: i32, y: i32| {
                let [left, top, ..] = bounds();
                let point = (left + x) as u16 as isize | (((top + y) as u16 as isize) << 16);
                SendMessageW(hwnd, WM_NCHITTEST, 0, point) as u32
            };
            let inside = |x, y| {
                let r = CreateRectRgn(0, 0, 0, 0);
                assert!(!r.is_null());
                assert_ne!(GetWindowRgn(hwnd, r), 0);
                let included = PtInRegion(r, x, y) != 0;
                DeleteObject(r);
                included
            };
            let styles = || {
                (
                    GetWindowLongW(hwnd, GWL_STYLE) as u32 & (WS_OVERLAPPEDWINDOW | WS_POPUP),
                    GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW),
                )
            };
            let mut dock = toolbar::Dock::default();
            update(ui);
            let home = (bounds(), styles());
            ui.start_toolbar();
            assert!(dock.sync(ui));
            update(ui);
            let [left, top, width, height] = bounds();
            assert_ne!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & COMPOSITION_STYLE, 0);
            assert_eq!(width, (Ui::TOOLBAR_WIDTH * ui.dpi).round() as i32);
            let bar = (Ui::TOOLBAR_HEIGHT * ui.dpi).round() as i32;
            let mid = BAR_Y.get() + bar / 2;
            assert!(height > bar && inside(width / 2, mid));
            assert!(!inside(width / 2, height / 2), "blank area intercepted input");
            assert_eq!(styles().0 & (WS_THICKFRAME | WS_CAPTION), 0);
            assert_ne!(styles().0 & WS_POPUP, 0);
            assert_ne!(styles().1 & WS_EX_TOPMOST, 0);
            assert_eq!(hit((13. * ui.dpi).round() as i32, mid), HTCAPTION);
            for y in [4., 50.] {
                assert_eq!(hit(width / 2, BAR_Y.get() + (y * ui.dpi).round() as i32), HTCAPTION);
            }
            for x in [92., 178., 220., 260., 300., 340., 382., 420.] {
                assert_eq!(hit((x * ui.dpi).round() as i32, mid), HTCLIENT, "button at {x} DIP");
            }

            let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as _, ..Default::default() };
            assert_ne!(GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor), 0);
            let work = monitor.rcWork;
            let x = work.left + (work.right - work.left - width).max(0) / 3;
            let y = work.top + (work.bottom - work.top - height).max(0) / 3;
            assert_ne!([x, y], [left, top]);
            assert_ne!(
                SetWindowPos(hwnd, null_mut(), x, y, 0, 0, SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE),
                0
            );
            SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            if dock.sync(ui) {
                update(ui);
            }
            let parked = [x, y, width, height];
            assert_eq!(bounds(), parked);

            let draw = |ui: &mut Ui| {
                let raster = Raster::new((ui.w * ui.dpi).round() as u32, (ui.h * ui.dpi).round() as u32);
                raster.ink_frame(ui.dpi, |ink| {
                    ui.draw(ink, false);
                })
            };
            let open_countdown = |ui: &mut Ui, dock: &mut toolbar::Dock| {
                draw(ui);
                assert!(!ui.hits.iter().any(|h| h.id == "countdown"));
                let more = ui.hits.iter().find(|h| h.id == "toolbar_more").unwrap().r;
                ui.down(more.x(), more.y(), false, false);
                ui.up(more.x(), more.y());
                assert_eq!(ui.proof_menu("countdown").as_deref(), Some("menu:1"));
                assert!(dock.sync(ui));
                update(ui);
                draw(ui);
                let option = ui.hits.iter().find(|h| h.id == "menu:1").unwrap().r;
                assert_eq!(ui.hit(option.x(), option.y()).unwrap().id, "menu:1");
                ui.down(option.x(), option.y(), false, false);
                ui.up(option.x(), option.y());
                assert!(ui.proof_menu("capture_pref:countdown").is_some());
                if dock.sync(ui) { update(ui); }
                more
            };
            let more = open_countdown(ui, &mut dock);
            assert_eq!(bounds(), parked);
            assert!(!inside(20, height / 2));
            std::thread::sleep(Duration::from_millis(160));
            let pixels = draw(ui);
            for id in ["menu:0", "menu:1", "menu:2", "menu:3"] {
                let r = ui.hits.iter().find(|h| h.id == id).expect("missing countdown option").r;
                assert!(r.0 >= 0. && r.1 >= 0. && r.right() <= ui.w && r.bottom() <= ui.h);
                assert!(r.bottom() < more.1);
                assert_eq!(ui.hit(r.x(), r.y()).unwrap().id, id);
                assert!(inside((r.x() * ui.dpi) as i32, (r.y() * ui.dpi) as i32));
                assert_eq!(hit((r.x() * ui.dpi) as i32, (r.y() * ui.dpi) as i32), HTCLIENT);
                assert!(pixels.at(r.x(), r.y()) >> 24 > 0, "transparent countdown row {id}");
            }

            let row = ui.hits.iter().find(|h| h.id == "menu:0").unwrap().r;
            ui.key(27);
            assert!(ui.proof_menu("capture_pref:countdown").is_none());
            if dock.sync(ui) {
                update(ui);
            }
            ui.tick();
            // Only the menu input region retires after the animation.
            std::thread::sleep(Duration::from_millis(115));
            draw(ui);
            if dock.sync(ui) {
                update(ui);
            }
            assert_eq!(bounds(), parked);
            draw(ui);
            assert!(!inside((row.x() * ui.dpi) as i32, (row.y() * ui.dpi) as i32));
            assert_eq!(ui.hit(more.x(), more.y()).unwrap().id, "toolbar_more");
            assert!(!ui.hits.iter().any(|h| h.id.starts_with("menu:")));

            // Drag the visible strip to the top of the work area. The same
            // menu must now open below, without moving the strip or its hits.
            let visible_y = work.top + 10;
            assert_ne!(SetWindowPos(hwnd, null_mut(), x, visible_y - BAR_Y.get(), 0, 0,
                SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE), 0);
            SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            if dock.sync(ui) { update(ui); }
            let upper = bounds();
            assert_eq!(upper[1] + BAR_Y.get(), visible_y);
            assert_eq!(BAR_Y.get(), 0);
            let more = open_countdown(ui, &mut dock);
            draw(ui);
            let row = ui.hits.iter().find(|h| h.id == "menu:0").unwrap().r;
            assert!(row.1 > more.bottom() && inside((row.x() * ui.dpi) as i32, (row.y() * ui.dpi) as i32));
            assert_eq!(ui.hit(row.x(), row.y()).unwrap().id, "menu:0");
            assert_eq!(bounds(), upper);
            ui.key(27);
            assert!(ui.proof_menu("capture_pref:countdown").is_none());

            dock.leave(hwnd);
            assert_eq!((bounds(), styles()), home);
        })
    });
}
