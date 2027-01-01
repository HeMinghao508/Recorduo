use super::*;

#[test]
fn free_selection_is_even_at_negative_coordinates_and_includes_outer_pixels() {
    let screen = Bounds {
        left: -1920,
        top: -200,
        right: 0,
        bottom: 880,
    };
    for (start, end) in [((-1920, -200), (-1, 879)), ((-1, 879), (-1920, -200))] {
        assert_eq!(selection(screen, start, end, None), Some(screen));
    }
    assert_eq!(
        selection(screen, (-200, 100), (-501, -51), None),
        Some(Bounds {
            left: -500,
            top: -50,
            right: -200,
            bottom: 100
        }),
    );
    assert_eq!(selection(screen, (-200, 100), (-199, 140), None), None);
    assert_eq!(selection(screen, (-200, 100), (-200, 100), None), None);
    assert_eq!(selection(screen, (0, 0), (-200, 100), None), None);
}

#[test]
fn fixed_aspect_survives_reverse_and_cross_monitor_drags() {
    let screen = Bounds {
        left: -1920,
        top: -200,
        right: 0,
        bottom: 880,
    };
    assert_eq!(aspect_step((1920, 1080)), Some((32, 18)));
    assert_eq!(aspect_step((0, 1)), None);
    assert_eq!(aspect_step((u32::MAX, 1)), None);
    for ratio in [(1, 1), (4, 3), (16, 9), (9, 16), (3, 2)] {
        for end in [(700, -1080), (-4000, 1080), (-1300, -190), (-8, 542)] {
            let r = selection(screen, (-923, 305), end, aspect_step(ratio)).unwrap();
            assert!(
                r.valid()
                    && screen.contains(r.left, r.top)
                    && screen.contains(r.right - 1, r.bottom - 1)
            );
            assert_eq!(r.width() % 2 + r.height() % 2, 0);
            assert_eq!(r.width() * ratio.1 as i32, r.height() * ratio.0 as i32);
            assert_eq!(if end.0 < -923 { r.right } else { r.left }, -923);
            assert_eq!(if end.1 < 305 { r.bottom } else { r.top }, 305);
        }
    }
}

#[test]
#[ignore = "Synthetic picker messages on a private Win32 desktop."]
fn private_drag_move_resize_and_confirm_or_cancel_restore_the_toolbar() {
    use crate::shell::native_tests::{isolated_window, private_desktop};
    private_desktop(|| {
        isolated_window(|owner, _| unsafe {
            let displays = SystemDesktop.displays().unwrap();
            let monitor = displays.iter().find(|s| s.primary).unwrap();
            let screen = monitor.screen;
            let (x, y) = (screen.left + 30, screen.top + 30);
            for finish in [VK_RETURN, VK_ESCAPE, 0] {
                let session = Session::open(owner).unwrap();
                let hwnd = session.hwnd;
                assert_eq!(IsWindowVisible(owner), 0);
                let post = |msg, sx, sy| {
                    let mut p = POINT { x: sx, y: sy };
                    assert_ne!(ScreenToClient(hwnd, &mut p), 0);
                    let pos = ((p.y as u16 as u32) << 16) | p.x as u16 as u32;
                    assert_ne!(PostMessageW(hwnd, msg, 0, pos as isize), 0);
                };
                post(WM_LBUTTONDOWN, x, y);
                post(WM_MOUSEMOVE, x + 200, y + 100);
                if finish == 0 {
                    // Release a free rectangle, click portrait, then landscape.
                    // Read actual button positions for the desktop DPI.
                    post(WM_LBUTTONUP, x + 320, y + 180);
                    let initial = Area {
                        display: monitor,
                        rect: selection(screen, (x, y), (x + 320, y + 180), None).unwrap(),
                    };
                    let mut probe = PickOverlay::area("Free");
                    let mut area = initial;
                    for index in [2, 1] {
                        area.show(&mut probe, hwnd, "Adjust", true).unwrap();
                        let (sx, sy) = probe.ratio_center(index);
                        assert_eq!(probe.ratio_at((sx, sy)), Some(index));
                        post(WM_LBUTTONDOWN, sx, sy);
                        post(WM_LBUTTONUP, sx, sy);
                        area = initial.fitted(RATIOS[index].1.and_then(aspect_step));
                    }
                } else {
                    // Two half-detents during a free drag lock the live selection
                    // to 16:9 even when the pointer is below its diagonal.
                    for _ in 0..2 {
                        let w = (-60i16 as u16 as usize) << 16;
                        assert_ne!(PostMessageW(hwnd, WM_MOUSEWHEEL, w, 0), 0);
                    }
                    post(WM_LBUTTONUP, x + 320, y + 184);
                }
                // Neither release should commit. Re-grab inside, move, then
                // resize the bottom-right corner by two locked aspect steps.
                post(WM_LBUTTONDOWN, x + 100, y + 80);
                post(WM_MOUSEMOVE, x + 120, y + 96);
                post(WM_LBUTTONUP, x + 120, y + 96);
                post(WM_LBUTTONDOWN, x + 340, y + 196);
                post(WM_MOUSEMOVE, x + 372, y + 214);
                post(WM_LBUTTONUP, x + 404, y + 236);
                assert_ne!(PostMessageW(hwnd, WM_KEYDOWN, VK_RIGHT as usize, 0), 0);
                if finish == 0 {
                    post(WM_LBUTTONDBLCLK, x + 110, y + 100);
                } else {
                    assert_ne!(PostMessageW(hwnd, WM_KEYDOWN, finish as usize, 0), 0);
                }
                assert_ne!(PostMessageW(hwnd, CANCEL, 0, 0), 0);
                let target = session
                    .run(&displays, ["Adjust", "Resize", "Free", "Select", "Scroll"])
                    .unwrap();
                if finish == VK_ESCAPE {
                    assert!(target.is_none());
                } else {
                    let selected = target.unwrap().source;
                    assert!(matches!(selected, Source::Region { .. }));
                    assert_eq!(
                        selected.checked_bounds(&SystemDesktop).unwrap(),
                        Bounds {
                            left: x + 21,
                            top: y + 16,
                            right: x + 405,
                            bottom: y + 232
                        },
                    );
                }
                drop(session);
                assert!(GetCapture().is_null());
                assert_eq!(IsWindow(hwnd), 0);
                assert_ne!(IsWindowVisible(owner), 0);
            }
        })
    });
}
