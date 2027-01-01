use super::*;

fn loaded(ui: &mut Ui) {
    spin(ui, |u| {
        u.screen.crop.is_some() || u.pop.form["failed"] == true
    });
    assert!(ui.screen.crop.is_some(), "{}", ui.status_error);
}
fn disabled(ui: &mut Ui, s: &Surface) {
    s.draw(ui, 1.);
    for id in ["crop_ratio", "crop_reset", "crop_box", "ok"] {
        assert!(!has(ui, id), "premature {id}");
    }
    ui.key(13);
    assert_eq!(ui.popup(), "crop");
}
fn ratio(ui: &Ui) -> f64 {
    let [l, t, r, b] = ui.screen.crop_box;
    let [w, h] = ui.crop_source();
    (r - l) * w / ((b - t) * h)
}
#[test]
fn crop_worker_maps_retimed_source_disables_loading_and_drops_failure_after_close() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("crop-worker");
    let s = Surface::new(1120, 960);
    edit(&mut ui, |e| e.edit("speed", 0, 0., 2.).unwrap());
    ui.screen.clock = 1.123;
    let rev = ui.rev();
    let token = ui.host.crop.reserve();
    let from_ui = crate::inspector::crop::crop_frame(&ui.host, ui.time(), rev, token).unwrap();
    let (file, time, recording) = ui
        .host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .source(ui.time(), rev)
        .unwrap();
    near(time, 2. * ui.time());
    let direct = ui
        .host
        .codecs()
        .unwrap()
        .frame_png_cancellable(&file, 2. * ui.time(), recording, &Default::default())
        .unwrap();
    assert_eq!(from_ui.0.len(), direct.len());
    assert!(from_ui.0 == direct);
    ui.run_action("crop", Value::Null);
    disabled(&mut ui, &s);
    ui.key(27);
    assert_eq!(ui.screen.token, 0);
    assert!(ui.screen.crop.is_none());
    ui.run_action("crop", Value::Null);
    loaded(&mut ui);
    ui.key(27);
    assert_eq!(ui.rev(), rev);
    let missing = ui.host.profile().join("missing-test-source.mp4");
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        Arc::make_mut(&mut m.metadata)["Source"] = json!(missing);
        e.commit(m);
    });
    ui.run_action("crop", Value::Null);
    spin(&mut ui, |u| u.pop.form["failed"] == true);
    assert!(ui.screen.crop.is_none());
    disabled(&mut ui, &s);
    ui.key(27);
    assert!(ui.popup().is_empty());
    ui.shutdown();
}
#[test]
fn crop_shade_grid_all_handles_clamp_and_reenter_at_fractional_and_double_dpi() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("crop-render");
    let s = Surface::new(2240, 1920);
    ui.dialog("crop", json!({"aspect":0.}));
    ui.screen.crop = Some(Picture::new((
        64,
        40,
        [120u8, 120, 120, 255].repeat(64 * 40),
    )));
    let start = [0.2, 0.2, 0.8, 0.8];
    for dpi in [1., 1.25, 1.5, 2.] {
        ui.dpi = dpi;
        ui.screen.crop_box = start;
        s.draw(&mut ui, 1.);
        let full = hit(&ui, "crop_box").r.pad(9.);
        let rect = full.project(start.map(|v| v as f32));
        let patch = |x, y| s.pixels(R(x - 2., y - 2., 4., 4.), dpi);
        let shade = patch(full.0 + full.2 * 0.1, full.y());
        assert!(!shade.is_empty() && shade.iter().all(|rgb| (*rgb & 255).abs_diff(41) <= 1));
        assert!(patch(rect.x(), rect.y()).iter().all(|c| *c == 0x787878));
        assert!(
            patch(rect.0 + rect.2 / 3., rect.y())
                .iter()
                .any(|c| (*c & 255) > 140)
        );
        let [w, h] = ui.crop_source();
        for (x, y, handle, cursor) in [
            (rect.0, rect.1, "topLeft", 6),
            (rect.x(), rect.1, "top", 2),
            (rect.right(), rect.1, "topRight", 7),
            (rect.right(), rect.y(), "right", 1),
            (rect.right(), rect.bottom(), "bottomRight", 6),
            (rect.x(), rect.bottom(), "bottom", 2),
            (rect.0, rect.bottom(), "bottomLeft", 7),
            (rect.0, rect.y(), "left", 1),
            (rect.x(), rect.y(), "move", 5),
        ] {
            assert_eq!(ui.canvas_cursor("crop_box", x, y), cursor);
            ui.down(x, y, false, false);
            assert_eq!(ui.pt.st["handle"], handle);
            for sign in [1., -1.] {
                ui.hover(x + sign * 1800., y + sign * 1200.);
                let [l, t, r, b] = ui.screen.crop_box;
                assert!(
                    0. <= l
                        && 0. <= t
                        && r <= 1.
                        && b <= 1.
                        && r - l >= 0.019999
                        && b - t >= 0.019999
                );
                near(ratio(&ui), w / h);
                ui.hover(x, y);
                for (a, b) in ui.screen.crop_box.into_iter().zip(start) {
                    near(a, b)
                }
            }
            ui.up(x, y);
            assert!(ui.drag().is_empty());
        }
    }
    ui.key(27);
    ui.shutdown();
}
#[test]
fn crop_nine_ratios_cancel_layers_reset_commit_reopen_and_undo() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("crop-commit");
    let s = Surface::new(1120, 960);
    let rev = ui.rev();
    ui.run_action("crop", Value::Null);
    loaded(&mut ui);
    let initial = ui.screen.crop_box;
    s.draw(&mut ui, 1.);
    click(&mut ui, "crop_ratio");
    assert_eq!(ui.pop.menu.len(), 9);
    ui.key(27);
    assert_eq!(ui.popup(), "crop");
    assert!(ui.pop.menu.is_empty());
    s.draw(&mut ui, 1.);
    let rect = hit(&ui, "crop_box")
        .r
        .pad(9.)
        .project(initial.map(|v| v as f32));
    ui.down(rect.0, rect.1, false, false);
    ui.hover(rect.0 + 80., rect.1 + 80.);
    assert_ne!(ui.screen.crop_box, initial);
    ui.key(27);
    assert_eq!(ui.screen.crop_box, initial);
    assert_eq!(ui.popup(), "crop");
    for i in [2, 3, 4, 5, 6, 7, 8, 1, 0, 5] {
        s.draw(&mut ui, 1.);
        click(&mut ui, "crop_ratio");
        let a = ui.pop.menu[i].2.clone();
        ui.key(36);
        for _ in 0..i {
            ui.key(40)
        }
        ui.key(13);
        assert_eq!(ui.pop.form["aspect"], a);
        if let Some(n) = a.as_f64() {
            let [w, h] = ui.crop_source();
            near(ratio(&ui), if n == 0. { w / h } else { n })
        }
        assert_eq!(ui.rev(), rev);
    }
    let saved = ui.screen.crop_box;
    s.draw(&mut ui, 1.);
    click(&mut ui, "ok");
    assert_eq!(ui.rev(), rev + 1);
    ui.run_action("crop", Value::Null);
    loaded(&mut ui);
    for (a, b) in ui.screen.crop_box.into_iter().zip(saved) {
        near(a, b)
    }
    near(num(&ui.pop.form["aspect"]), 1.);
    s.draw(&mut ui, 1.);
    click(&mut ui, "crop_reset");
    assert_eq!(ui.screen.crop_box, [0., 0., 1., 1.]);
    assert!(ui.pop.form["aspect"].is_null());
    ui.key(27);
    assert_eq!(ui.rev(), rev + 1);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert_eq!(ui.rev(), rev + 2);
    ui.run_action("crop", Value::Null);
    assert_eq!(ui.screen.crop_box, initial);
    ui.key(27);
    ui.shutdown();
}

#[test]
fn crop_grid_and_grips_have_distinct_thresholds_and_source_pixel_readout() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("crop-thresholds");
    let s = Surface::new(2240, 1920);
    ui.dialog("crop", json!({"aspect":null}));
    ui.screen.crop = Some(Picture::new((
        64,
        40,
        [120u8, 120, 120, 255].repeat(64 * 40),
    )));
    ui.dpi = 2.;
    ui.screen.crop_box = [0.125, 0.125, 0.625, 0.625];
    assert_eq!(ui.crop_pixel_label([81., 43.]), "40 × 22 px");
    assert_eq!(ui.crop_pixel_label([1., 1.]), "1 × 1 px");
    s.draw(&mut ui, 1.);
    let full = hit(&ui, "crop_box").r.pad(9.);
    let sample = |x, y| {
        s.pixels(R(x, y, 1., 2.), 2.)
            .into_iter()
            .map(|c| c & 255)
            .max()
            .unwrap()
    };
    for (w, h) in [
        (47.5, 80.),
        (48., 80.),
        (80., 47.5),
        (80., 48.),
        (69.5, 70.),
        (70., 69.5),
    ] {
        ui.screen.crop_box = [0., 0., w / full.2 as f64, h / full.3 as f64];
        s.draw(&mut ui, 1.);
        let r = full.project(ui.screen.crop_box.map(|a| a as f32));
        let grid = sample(r.0 + r.2 / 3. - 0.5, r.y() - 1.) > 140;
        let left = sample(r.0 + 0.5, r.y() - 1.) > 235;
        let top = s
            .pixels(R(r.x() - 1., r.1 + 0.5, 2., 1.), 2.)
            .contains(&0xffffff);
        assert_eq!(
            (grid, left, top),
            (w.min(h) >= 48., h >= 70., w >= 70.),
            "{r:?}"
        );
    }
    ui.key(27);
    ui.shutdown();
}
