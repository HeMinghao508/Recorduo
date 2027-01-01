//! Real HWND, EDIT and WARP. The message DPI is injected, not a monitor change.
use super::*;
use crate::ui::Raster;

fn target(ui: &Ui, id: &str) -> R {
    ui.hits.iter().find(|hit| hit.id == id)
        .unwrap_or_else(|| panic!("missing {id}, popup={} {}", ui.popup(), ui.status_error)).r
}

fn render(ui: &mut Ui, surface: &Raster) {
    let mut stage = R::default();
    let pixels = surface.frame(ui.dpi, ui.light(), ui.en(), |b| {
        stage = ui.draw(b.k, true);
    });
    if ui.editing() {
        assert_eq!(target(ui, "stage"), stage);
        for v in [stage.0, stage.1, stage.right(), stage.bottom()] {
            let physical = v * ui.dpi;
            assert!((physical - physical.round()).abs() < 0.001);
        }
        assert_eq!(pixels.at(stage.x(), stage.y()), 0);
        assert_eq!(pixels.at(stage.0 + 0.25 / ui.dpi, stage.1 + 0.25 / ui.dpi) >> 24, 255);
        assert!(!ui.hits.iter().any(|hit| hit.id == "toggle_inspector"));
        for id in ["panel:motion", "panel:speech", "rail_marks"] {
            let r = target(ui, id);
            assert!(r.0 >= 0. && r.1 >= 0. && r.right() <= ui.w && r.bottom() <= ui.h, "{id}");
            if id == "rail_marks" {
                assert!(r.right() <= stage.0, "annotation drawer must stay left of the preview");
            }
        }
    }
}

fn click(ui: &mut Ui, surface: &Raster, id: &str) {
    let r = target(ui, id);
    ui.down(r.x(), r.y(), false, false);
    ui.up(r.x(), r.y());
    settle(ui, surface, id);
}

fn settle(ui: &mut Ui, surface: &Raster, id: &str) {
    let deadline = Instant::now() + std::time::Duration::from_secs(8);
    while ui.busy {
        assert!(Instant::now() < deadline, "{id} timed out");
        ui.tick();
        thread::sleep(std::time::Duration::from_millis(4));
    }
    render(ui, surface);
}

fn same_pixels(ui: &mut Ui, surface: &Raster, dpi: usize, size: [u32; 2]) {
    let owner = ui.hwnd();
    let mut rect = RECT::default();
    let packed = dpi | (dpi << 16);
    unsafe {
        queued_input();
        assert_ne!(GetWindowRect(owner, &mut rect), 0);
        SendMessageW(owner, WM_DPICHANGED, packed, (&raw const rect) as isize);
        assert_ne!(GetClientRect(owner, &mut rect), 0);
    }
    assert_eq!([rect.right as u32, rect.bottom as u32], size);
    let changes = queued_input().into_iter()
        .filter(|&(msg, _, _)| msg == WM_DPICHANGED).collect::<Vec<_>>();
    assert_eq!(changes, [(WM_DPICHANGED, packed, 0)]);
    // Sending a message cannot change GetDpiForWindow. Use the injected
    // device DPI for this redraw only, leaving the real monitor alone.
    let [w, h] = size;
    let device = (changes[0].1 & 0xffff) as f32 / 96.;
    let scale = workspace_scale(w, h, device, ui.scale());
    DPI.set(scale);
    ui.resize(w, h, scale);
    render(ui, surface);
    assert!((ui.w * scale - w as f32).abs() < 0.001);
    assert!((ui.h * scale - h as f32).abs() < 0.001);
}

#[test]
#[ignore = "Private desktop only. Synthetic DPI messages, native EDIT, packaged Tour."]
fn private_same_pixel_dpi_change_refreshes_home_editor_and_keeps_hex_selection() {
    private_desktop(|| isolated_window(|owner, ui| unsafe {
        assert!(!HUD.get());
        assert_ne!(SetWindowPos(owner, null_mut(), 0, 0, 1680, 1120,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE), 0);
        let mut client = RECT::default();
        assert_ne!(GetClientRect(owner, &mut client), 0);
        let size = [client.right as u32, client.bottom as u32];
        let surface = Raster::new(size[0], size[1]);
        for dpi in [96, 120, 144, 192, 96] {
            ui.tick();
            same_pixels(ui, &surface, dpi, size);
            let mut bounds = RECT::default();
            assert_ne!(GetWindowRect(owner, &mut bounds), 0);
            for (y, expected) in [(38., HTCAPTION), (42., HTCLIENT)] {
                let x = bounds.left + (180. * ui.dpi).round() as i32;
                let y = bounds.top + (y * ui.dpi).round() as i32;
                let point = x as u16 as isize | ((y as u16 as isize) << 16);
                assert_eq!(SendMessageW(owner, WM_NCHITTEST, 0, point) as u32, expected);
            }
            for id in ["min", "max", "close", "search", "record"] {
                let r = target(ui, id);
                assert_eq!(ui.hit(r.x(), r.y()).unwrap().id, id);
                assert!(r.0 >= 0. && r.right() <= ui.w && r.bottom() <= ui.h);
            }
        }
        ui.proof_open_tour().unwrap();
        settle(ui, &surface, "open Tour fixture");
        assert!(ui.editing());
        assert!(!ui.hits.iter().any(|h| h.id.starts_with("rail_tool:")));
        EDITOR.set(true);
        if ui.proof()["right"] != "scene" {
            click(ui, &surface, "panel:scene");
        }
        if ui.proof()["background"] != "solid" {
            click(ui, &surface, "option:scene:Background:solid");
        }
        let revision = ui.rev();
        let field = "hexfield:scene:Color";
        click(ui, &surface, field);
        let mut entry = Entry {
            handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0,
        };
        entry.sync(ui);
        let child = entry.handle;
        assert!(!child.is_null());
        assert_eq!(SendMessageW(child, EM_GETLIMITTEXT, 0, 0), 7);
        SendMessageW(child, EM_REPLACESEL, 1, wide("#13ADBE").as_ptr() as isize);
        entry.save(ui);
        SendMessageW(child, EM_SETSEL, 2, 5);
        for dpi in [120, 144, 192, 96] {
            same_pixels(ui, &surface, dpi, size);
            entry.sync(ui);
            assert_eq!(entry.handle, child);
            assert_eq!(GetFocus(), child);
            assert_eq!(SendMessageW(child, EM_GETSEL, 0, 0), 2 | (5 << 16));
            let (text, r) = ui.field().unwrap();
            assert_eq!(text, "#13ADBE");
            assert!(target(ui, field).contains(r.x(), r.y()));
            let mut origin = POINT::default();
            MapWindowPoints(child, owner, &mut origin, 1);
            let mut rect = RECT::default();
            assert_ne!(GetClientRect(child, &mut rect), 0);
            assert_eq!([origin.x, origin.y, rect.right, rect.bottom],
                [r.0, r.1, r.2, r.3].map(|v| (v * ui.dpi).round() as i32));
            let mut font = LOGFONTW::default();
            assert_ne!(GetObjectW(entry.font, size_of::<LOGFONTW>() as i32,
                (&raw mut font).cast()), 0);
            assert_eq!(font.lfHeight, -(13. * ui.dpi).round() as i32);
        }
        assert!(entry.intercept_key(ui, 27));
        entry.sync(ui);
        assert_eq!(ui.rev(), revision);
        assert_eq!(GetFocus(), owner);
        assert_eq!(IsWindow(child), 0);
        assert_eq!(ui.test_focus(), field);
    }));
}
