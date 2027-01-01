//! Exercise synchronous WM_SIZE delivery without moving a physical pointer or
//! switching desktops. No outer pump or UI tick runs between the drag samples.
use super::native_tests::{isolated_window, private_desktop, queued_input};
use super::resize::{self, Window};
use super::*;
use std::time::Duration;
use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};

fn set_size(hwnd: HWND, w: u32, h: u32) {
    unsafe {
        assert_ne!(
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                w as i32,
                h as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
            ),
            0
        );
        let mut client = RECT::default();
        assert_ne!(GetClientRect(hwnd, &mut client), 0);
        assert_eq!((client.right as u32, client.bottom as u32), (w, h));
    }
}

fn draw_exact(frame: &mut Window) {
    let size = update(&mut frame.ui);
    let layer = frame.ui.host.preview.layer.lock().unwrap().clone();
    assert!(layer.is_some(), "Tour has no video surface");
    let gpu = frame.gpu.as_mut().unwrap();
    resize::draw(&mut frame.ui, gpu, size, layer, false).unwrap();
    assert_eq!(gpu.surface_size(), Some(size));
    frame.entry.sync(&frame.ui);
}

fn verify_layout(frame: &Window, w: u32, h: u32) {
    let ui = &frame.ui;
    assert!(!ui.force_reset, "resize failed to present");
    assert!((ui.w * ui.dpi - w as f32).abs() < 0.01);
    assert!((ui.h * ui.dpi - h as f32).abs() < 0.01);
    let (bw, bh) = frame.gpu.as_ref().unwrap().surface_size().unwrap();
    assert!((w..w + 128).contains(&bw) && (h..h + 128).contains(&bh));
    let target = |id: &str| {
        let r = ui.hits.iter().find(|v| v.id == id).unwrap_or_else(|| panic!("missing {id}")).r;
        assert_eq!(ui.hit(r.x(), r.y()).unwrap().id, id);
        assert!(r.0 >= 0. && r.1 >= 0. && r.right() <= ui.w && r.bottom() <= ui.h);
        r
    };
    // Layout must follow actual client pixels even inside a single texture bucket.
    assert!((target("close").right() - (ui.w - 8.)).abs() < 0.01);
    assert!((target("timeline_div").right() - (ui.w - 12.)).abs() < 0.01);
    let stage = target("stage");
    assert!(stage.bottom() < target("scrub").1);
    for edge in stage.abs() {
        let px = edge * ui.dpi;
        assert!((px - px.round()).abs() < 0.01);
    }
}

#[test]
#[ignore = "Private desktop, bundled Tour and real DComp. No capture or audio devices."]
fn private_editor_reflows_inside_native_resize_and_releases_spare_surface() {
    private_desktop(|| {
        isolated_window(|hwnd, fixture| unsafe {
            let host = fixture.host.clone();
            assert!(host.smoke);
            let mut frame = Window::new(Ui::new(host.clone()).unwrap());
            frame.gpu = Some(Painter::new(hwnd as isize).unwrap());
            crate::preview::Preview::start(host.clone(), hwnd as isize).unwrap();
            frame.ui.file(host.home.join("Tour/示例工程.recorduo").to_string_lossy().into_owned());
            let deadline = Instant::now() + Duration::from_secs(14);
            loop {
                frame.ui.tick();
                let status = frame.ui.status();
                assert!(frame.ui.status_error.is_empty(), "{}", frame.ui.status_error);
                assert!(status["error"].is_null(), "{status}");
                if frame.ui.editing() && !frame.ui.busy && status["ready"] == true {
                    break;
                }
                assert!(Instant::now() < deadline, "Tour preview timeout: {status}");
                std::thread::sleep(Duration::from_millis(5));
            }
            EDITOR.set(true);
            let rev = frame.ui.rev();
            let (w, h) = update(&mut frame.ui);
            let scale = GetDpiForWindow(hwnd) as f32 / 96.;
            let w = w.max(1160).max((840. * scale).ceil() as u32).next_multiple_of(128);
            let h = h.max(740).max((560. * scale).ceil() as u32).next_multiple_of(128);
            set_size(hwnd, w, h);
            draw_exact(&mut frame);
            verify_layout(&frame, w, h);
            let start = frame.ui.frame_count;
            let mut count = start;
            queued_input();
            frame = resize::during_dispatch(frame, || {
                SendMessageW(hwnd, WM_ENTERSIZEMOVE, 0, 0);
                assert!(resize::active(hwnd));
                let mut previous = None;
                for (dw, dh) in [(17, 11), (195, 149), (203, 155), (37, 23)] {
                    set_size(hwnd, w + dw, h + dh);
                    resize::with_frame(|f| {
                        assert!(resize::with_frame(|_| ()).is_none(), "nested mutable borrow");
                        assert!(f.ui.frame_count > count, "no synchronous frame for +{dw},+{dh}");
                        count = f.ui.frame_count;
                        verify_layout(f, w + dw, h + dh);
                        let backing = f.gpu.as_ref().unwrap().surface_size();
                        if dw == 203 {
                            assert_eq!(backing, previous);
                        }
                        previous = backing;
                    })
                    .unwrap();
                }
                assert!(!queued_input().iter().any(|m| m.0 == WM_SIZE));
                SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            });
            assert!(!resize::active(hwnd));
            assert!(resize::with_frame(|_| ()).is_none());
            assert!(queued_input().iter().any(|m| m.0 == WM_SIZE));
            assert!(frame.ui.frame_count >= start + 4);
            verify_layout(&frame, w + 37, h + 23);
            draw_exact(&mut frame);

            // A child EDIT has its own HWND outside the composition tree.
            frame.ui.test_entry("rename", "合成片段", R::default(), false);
            draw_exact(&mut frame);
            let field = frame.entry.handle;
            assert!(!field.is_null());
            SendMessageW(field, EM_SETSEL, 1, 3);
            frame = resize::during_dispatch(frame, || {
                SendMessageW(hwnd, WM_ENTERSIZEMOVE, 0, 0);
                set_size(hwnd, w + 113, h + 91);
                resize::with_frame(|f| {
                    assert_eq!(f.entry.handle, field);
                    assert_eq!(GetFocus(), field);
                    assert_eq!(SendMessageW(field, EM_GETSEL, 0, 0), 1 | (3 << 16));
                    let mut origin = POINT::default();
                    MapWindowPoints(field, hwnd, &mut origin, 1);
                    let (_, r) = f.ui.field().unwrap();
                    assert_eq!([origin.x, origin.y], [r.0, r.1].map(|v| (v * f.ui.dpi).round() as i32));
                })
                .unwrap();
                SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            });
            frame.ui.test_end_entry();
            draw_exact(&mut frame);
            assert_eq!(frame.ui.rev(), rev);
            assert_eq!(IsWindow(field), 0);
            host.preview.invalidate(true);
            host.preview.join();
        })
    });
}
