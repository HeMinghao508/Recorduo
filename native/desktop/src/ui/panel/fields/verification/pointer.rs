use super::*;
use mio_pointer::{CursorAsset, KeyEvent, PointerSample, PointerTrack};

fn panel_proof(screen: &Surface, ui: &Ui, file: &str) {
    if let Some(dir) = std::env::var_os("MIO_HUD_PROOF") {
        let area = ui.screen.right.area;
        let (w, h) = (area.2 as usize, area.3 as usize);
        let bytes: Vec<_> = screen.pixels(area, 1.).iter().flat_map(|c| c.to_le_bytes()).collect();
        crate::verify::observe::save(&PathBuf::from(dir).join(file), &bytes, w, h, w * 4).unwrap();
    }
}

fn track(ui: &mut Ui, shape: &'static str, assets: bool) {
    edit(ui, |e| {
        let mut t = PointerTrack::default();
        if !shape.is_empty() {
            t.samples.push(PointerSample {
                shape: shape.into(),
                asset: if assets { 0 } else { -1 },
                ..Default::default()
            })
        }
        if assets {
            let mut png = Vec::new();
            let mut enc = png::Encoder::new(&mut png, 32, 24);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&[0x3du8, 0x3d, 0x3d, 255].repeat(32 * 24))
                .unwrap();
            t.assets.push(CursorAsset {
                width: 32,
                height: 24,
                hot_x: 4,
                hot_y: 6,
                png,
            });
        }
        e.automatic.full = Arc::new(t)
    });
    ui.show_panel("cursor", false);
}

#[test]
fn cursor_states_five_family_thumbnails_and_fold_travel_match_native_hits() {
    let mut ui = fixture("roles");
    let screen = Surface::new(470, 960);
    mio_scene::configure_native_assets(&ui.host.home).unwrap();
    for (shape, editable) in [("", false), ("hidden", false), ("arrow", true)] {
        track(&mut ui, shape, false);
        screen.draw(&mut ui, 1.);
        assert_eq!(has(&ui, "prop:cursor:Visible"), editable);
        assert_eq!(has(&ui, "fold:more"), editable);
        assert!(!has(&ui, "prop:cursor:DragReleaseScale"));
        assert!(!has(&ui, "prop:cursor:HideWhileTyping"));
        assert!(!has(&ui, "prop:cursor:LoopCursor"));
        assert_eq!(ui.screen.right.values["empty"], shape.is_empty());
        assert!(!has(&ui, "prop:cursor:UseReal") && !has(&ui, "prop:cursor:OriginalPrimary"));
        assert!(!has(&ui, "panel:input"));
    }
    assert!(hit(&ui, "fold:more").r.1 > hit(&ui, "fold:movement").r.1);
    click(&mut ui, "fold:more");
    screen.draw(&mut ui, 1.);
    assert!(!has(&ui, "prop:cursor:Shadow") && has(&ui, "prop:cursor:FilterChanges"));
    assert_eq!(ui.screen.right.values["defaults"]["Shadow"], true);
    assert!(!has(&ui, "prop:cursor:OriginalPrimary"));
    assert!(!hit(&ui, "prop:cursor:HideWhileTyping").tip.is_empty());
    assert!(hit(&ui, "prop:cursor:LoopCursor").tip.contains("首帧"));
    assert_eq!(ui.screen.right.values["defaults"]["LoopCursor"], false);
    for key in ["DragReleaseScale", "HideWhileTyping", "LoopCursor"] {
        let initial = flag(&ui.screen.right.values["style"][key]);
        for enabled in [!initial, initial] {
            click(&mut ui, &format!("prop:cursor:{key}"));
            screen.draw(&mut ui, 1.);
            assert_eq!(ui.screen.right.values["style"][key], enabled);
        }
    }
    for (action, enabled) in [("undo", true), ("redo", false)] {
        ui.run_action(action, Value::Null);
        settle(&mut ui);
        screen.draw(&mut ui, 1.);
        assert_eq!(ui.screen.right.values["style"]["LoopCursor"], enabled);
    }
    track(&mut ui, "custom", true);
    screen.draw(&mut ui, 1.);
    if !has(&ui, "prop:cursor:OriginalPrimary") {
        click(&mut ui, "prop:cursor:UseReal");
        screen.draw(&mut ui, 1.);
    }
    assert!(has(&ui, "prop:cursor:OriginalPrimary"));
    if ui.screen.right.values["style"]["OriginalPrimary"] != true {
        click(&mut ui, "prop:cursor:OriginalPrimary");
        screen.draw(&mut ui, 1.);
    }
    // Exercise both saved looks without relying on a shadow toggle.
    for shadow in [false, true] {
        if ui.screen.right.values["style"]["Shadow"] != shadow {
            edit(&mut ui, |e| {
                let mut m = e.history.current().as_ref().clone();
                Arc::make_mut(&mut m.metadata)["Cursor"]["Shadow"] = json!(shadow);
                e.commit(m);
            });
            ui.load_panel();
            screen.draw(&mut ui, 1.);
        }
        assert!(!has(&ui, "prop:cursor:Shadow"));
        assert_eq!(ui.screen.right.values["style"]["Shadow"], shadow);
        let mut left = 0.;
        for key in crate::inspector::pointer::FAMILIES {
            let button = format!("option:cursor:Style:{key}");
            let r = hit(&ui, &button).r;
            assert!(r.0 > left);
            left = r.right();
            click(&mut ui, &button);
            assert_eq!(ui.screen.right.values["family"], key);
            assert_eq!(ui.screen.right.values["style"]["OriginalPrimary"], false);
            ui.fill_media();
            spin(&mut ui, |ui| {
                ui.images
                    .keys()
                    .filter(|k| k.starts_with("asset/role/"))
                    .count()
                    == 6
            });
            assert!(
                ui.images
                    .keys()
                    .filter(|k| k.starts_with("asset/family/"))
                    .count()
                    <= 10
            );
            screen.draw(&mut ui, 1.);
            assert!(
                screen
                    .pixels(R(r.x() - 14., r.1 + 4., 28., 32.), 1.)
                    .iter()
                    .any(|&v| v != Theme::new(ui.light()).tint)
            );
        }
    }
    check(&ui, "slide:cursor:Size", [0.5, 10., 0.05]);
    check(&ui, "slide:cursor:Blur", [0., 2., 0.05]);
    assert!(!ui.hits.iter().any(|h| h.id.ends_with(":cursor:Sharpness")));
    let switches = ["FilterChanges", "OriginalPrimary", "DragReleaseScale", "HideWhileTyping", "LoopCursor"];
    let mut y = hit(&ui, "fold:more").r.bottom();
    for key in switches {
        let row = hit(&ui, &format!("prop:cursor:{key}")).r;
        assert!(row.1 >= y);
        y = row.bottom();
    }
    panel_proof(&screen, &ui, "cursor-open.png");
    click(&mut ui, "fold:more");
    screen.draw(&mut ui, 0.02);
    for key in switches {
        assert!(!has(&ui, &format!("prop:cursor:{key}")));
    }
    screen.draw(&mut ui, 1.);
    panel_proof(&screen, &ui, "cursor-closed.png");
    let header = hit(&ui, "fold:clicks").r;
    assert_eq!(header.3, 36.);
    let y = hit(&ui, "fold:movement").r.1;
    assert!(!has(&ui, "slide:cursor:Press"));
    click(&mut ui, "fold:clicks");
    screen.draw(&mut ui, 0.13);
    near((hit(&ui, "fold:movement").r.1 - y) as f64, 38. * 0.9375);
    screen.draw(&mut ui, 0.13);
    near((hit(&ui, "fold:movement").r.1 - y) as f64, 38.);
    assert!(!has(&ui,"slide:cursor:Press") && !has(&ui,"slide:cursor:PressDurationMs"));
    click(&mut ui, "fold:press");
    screen.draw(&mut ui, 1.);
    near((hit(&ui, "fold:movement").r.1 - y) as f64, 188.);
    let spacing = hit(&ui, "slide:cursor:PressDurationMs").r.1 - hit(&ui,"slide:cursor:Press").r.1;
    near(spacing as f64, 83.);
    check(&ui, "slide:cursor:PressDurationMs", [60., 800., 5.]);
    for (ms, down, up) in [(800, "384 ms", "416 ms"), (500, "240 ms", "260 ms")] {
        ui.change("cursor", "PressDurationMs", ms.into());
        settle(&mut ui);
        screen.draw(&mut ui, 1.);
        let timing = hit(&ui, "slide:cursor:PressDurationMs");
        assert!(timing.tip.contains(down) && timing.tip.contains(up), "{}", timing.tip);
    }
    check(&ui, "slide:cursor:Press", [0., 1., 0.01]);
    near(num(&hit(&ui, "reset:cursor:Press").meta), 2. / 3.5);
    near(num(&hit(&ui, "reset:cursor:PressDurationMs").meta), 290.);
    for effect in ["none", "ripple", "halo", "optical"] {
        click(&mut ui, &format!("option:cursor:Effect:{effect}"));
        screen.draw(&mut ui, 1.);
        assert_eq!(ui.screen.right.values["style"]["Effect"], effect);
        for control in ["slide", "number", "reset"] {
            assert_eq!(has(&ui, &format!("{control}:cursor:OpticalStrength")), effect == "optical");
            assert_eq!(has(&ui, &format!("{control}:cursor:OpticalRange")), effect == "optical");
        }
    }
    check(&ui, "slide:cursor:OpticalStrength", [0., 2., 0.01]);
    near(num(&hit(&ui, "reset:cursor:OpticalStrength").meta), 1.);
    assert_eq!(hit(&ui, "number:cursor:OpticalStrength").meta[4], true);
    check(&ui, "slide:cursor:OpticalRange", [0.25, 2., 0.01]);
    near(num(&hit(&ui, "reset:cursor:OpticalRange").meta), 1.);
    assert_eq!(hit(&ui, "number:cursor:OpticalRange").meta[4], true);
    near((hit(&ui, "fold:movement").r.1 - y) as f64, 308.);
    assert!(hit(&ui, "slide:cursor:OpticalRange").r.bottom() <= hit(&ui, "fold:press").r.1);
    panel_proof(&screen, &ui, "cursor-clicks.png");
    let before = ui.screen.right.values["style"].clone();
    {
        let _keyboard = Keyboard::isolated();
        click(&mut ui, "number:cursor:OpticalStrength");
        ui.input("175%".into());
        ui.key(13);
        settle(&mut ui);
    }
    screen.draw(&mut ui, 1.);
    near(num(&hit(&ui, "slide:cursor:OpticalStrength").meta[3]), 1.75);
    for key in ["Press", "PressDurationMs"] {
        assert_eq!(ui.screen.right.values["style"][key], before[key]);
    }
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    screen.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.values["style"], before);
    {
        let _keyboard = Keyboard::isolated();
        click(&mut ui, "number:cursor:OpticalRange");
        ui.input("75%".into());
        ui.key(13);
        settle(&mut ui);
    }
    screen.draw(&mut ui, 1.);
    near(num(&hit(&ui, "slide:cursor:OpticalRange").meta[3]), 0.75);
    for key in ["OpticalStrength", "Press", "PressDurationMs"] {
        assert_eq!(ui.screen.right.values["style"][key], before[key]);
    }
    click(&mut ui, "fold:movement");
    screen.draw(&mut ui, 1.);
    check(&ui, "slide:cursor:Smooth", [0., 1., 0.01]);
    check(&ui, "slide:cursor:Sway", [0., 1.5, 0.01]);
    click(&mut ui, "fold:clicks");
    screen.draw(&mut ui, 0.02);
    assert!(!has(&ui, "slide:cursor:OpticalRange") && has(&ui, "slide:cursor:Press"));
    screen.draw(&mut ui, 1.);
    click(&mut ui, "fold:press");
    screen.draw(&mut ui, 0.02);
    assert!(!has(&ui, "slide:cursor:Press"));
    ui.show_panel("input", false);
    ui.show_panel("cursor", false);
    screen.draw(&mut ui, 1.);
    assert!(has(&ui, "slide:cursor:Smooth") && !has(&ui, "slide:cursor:Press"));
    ui.shutdown();
}

#[test]
fn library_rows_hotspot_corner_clicks_pixel_centers_and_escape() {
    let mut ui = fixture("hotspot");
    let screen = Surface::new(1260, 1120);
    track(&mut ui, "custom", true);
    screen.draw_surface(&mut ui, 1., true);
    let dock_width = ui.screen.right.area.2;
    assert!(has(&ui, "stage") && has(&ui, "right_div"));
    click(&mut ui, "panel:library");
    screen.draw_surface(&mut ui, 1., true);
    assert_eq!(ui.popup(), "cursor_library");
    assert_eq!(ui.screen.right.page, "cursor");
    assert_eq!(ui.screen.right.area.2, dock_width);
    let title = hit(&ui, "dialog_title").r;
    near(title.x() as f64, (ui.w / 2.) as f64);
    for id in ["stage", "right_div", "panel:input", "panel:library", "play"] {
        assert!(!has(&ui, id), "background control {id} is still active");
    }
    assert_eq!(array(&ui.pop.form["rows"]).len(), 1);
    ui.fill_media();
    spin(&mut ui, |ui| {
        ui.images
            .keys()
            .filter(|k| k.starts_with("asset/role/"))
            .count()
            == 10
    });
    screen.draw_surface(&mut ui, 1., true);
    ui.w = 620.;
    ui.h = 540.;
    ui.screen.right.area = R(12., 12., dock_width, 510.);
    screen.draw(&mut ui, 1.);
    assert!(has(&ui, "asset:hotspot:0") && !has(&ui, "asset:restore:0"));
    let rev = ui.rev();
    click(&mut ui, "asset:hotspot:0");
    assert_eq!(ui.popup(), "hotspot");
    for dpi in [1., 1.25, 2.] {
        ui.dpi = dpi;
        screen.draw(&mut ui, 1.);
        let target = hit(&ui, "hotspot_pick").r;
        near(target.2 as f64, 196.);
        near(target.3 as f64, 147.);
        for (x, y) in [(0u32, 0u32), (31, 0), (31, 23), (0, 23), (17, 8)] {
            let (px, py) = (
                target.0 + (x as f32 + 0.5) * 196. / 32.,
                target.1 + (y as f32 + 0.5) * 147. / 24.,
            );
            ui.down(px, py, false, false);
            ui.up(px, py);
            assert_eq!(
                (ui.pop.form["x"].as_u64(), ui.pop.form["y"].as_u64()),
                (Some(x as u64), Some(y as u64))
            );
            screen.draw(&mut ui, 1.);
            // At integer intersections 1.5px antialiasing blends the two 75% samples.
            let center = screen.pixels(R(px - 1., py - 1., 2.5, 2.5), dpi);
            assert!(
                center.iter().any(|&c| c >> 16 >= 239
                    && ((c >> 8) & 255).abs_diff(202) <= 15
                    && (c & 255).abs_diff(88) <= 15),
                "{x},{y} @ {dpi} {center:x?}"
            );
        }
    }
    ui.key(27);
    assert_eq!(ui.rev(), rev);
    assert!(ui.pop.pointer_image.is_none());
    assert_eq!(ui.popup(), "cursor_library");
    screen.draw(&mut ui, 1.);
    click(&mut ui, "asset:hotspot:0");
    screen.draw(&mut ui, 1.);
    let r = hit(&ui, "hotspot_pick").r;
    ui.down(r.x(), r.y(), false, false);
    ui.hover(-100., 800.);
    ui.up(-100., 800.);
    assert_eq!(ui.pop.form["x"], 0);
    assert_eq!(ui.pop.form["y"], 23);
    click(&mut ui, "ok");
    screen.draw(&mut ui, 1.);
    assert_eq!(ui.rev(), rev + 1);
    assert!(has(&ui, "asset:restore:0"));
    assert_eq!(ui.popup(), "cursor_library");
    assert_eq!(ui.pop.form["rows"][0]["y"], 23);
    click(&mut ui, "asset:restore:0");
    assert_eq!(ui.pop.form["rows"][0]["y"], 6);
    ui.key(27);
    assert!(ui.popup().is_empty());
    assert_eq!(ui.pt.focus, "panel:library");
    screen.draw(&mut ui, 1.);
    assert!(has(&ui, "panel:library") && !has(&ui, "asset:hotspot:0"));
    ui.shutdown();
}

#[test]
fn retained_key_states_paging_jump_island_legacy_position_and_palette() {
    let mut ui = fixture("keys");
    let screen = Surface::new(900, 960);
    for typing in [false, true] {
        edit(&mut ui, |e| {
            let mut t = PointerTrack::default();
            if typing {
                t.taps
                    .push(e.history.current().timeline.clips()[0].input + 0.25)
            }
            e.automatic.full = Arc::new(t);
        });
        ui.show_panel("input", false);
        screen.draw(&mut ui, 1.);
        assert_eq!(ui.screen.right.values["typing"], typing);
        assert!(!has(&ui, "prop:input:ShowKeys") && !has(&ui, "prop:input:ShowAllKeys"));
    }
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        let clip = &m.timeline.clips()[0];
        let keys = (0..121)
            .map(|i| KeyEvent {
                time: clip.input + i as f64 * (clip.out - clip.input) / 121.,
                text: format!("Key {i}"),
            })
            .collect();
        e.automatic.full = Arc::new(PointerTrack {
            display_keys: Some(keys),
            ..Default::default()
        });
        let d = Arc::make_mut(&mut m.metadata);
        d["Cursor"]["ShowKeys"] = false.into();
        d["ShowAllKeys"] = false.into();
        d["Shortcuts"] =
            json!({"Animation":"island","Position":"auto","Size":1.,"Hold":1.,"IslandStroke":true});
        d["Scene"]["Aspect"] = json!(16. / 9.);
        e.commit(m);
    });
    ui.show_panel("input", false);
    screen.draw(&mut ui, 1.);
    assert!(has(&ui, "prop:input:ShowKeys") && has(&ui, "prop:input:ShowAllKeys"));
    assert!(!has(&ui, "key_time:0"));
    click(&mut ui, "prop:input:ShowAllKeys");
    screen.draw(&mut ui, 1.);
    assert!(flag(&ui.screen.right.values["show"]) && flag(&ui.screen.right.values["showAll"]));
    check(&ui, "slide:input:Size", [0.55, 2., 0.05]);
    check(&ui, "slide:input:Hold", [0.2, 3., 0.05]);
    assert!(!has(&ui, "option:input:Animation:slide"));
    assert_eq!(ui.screen.right.values["style"]["IslandColor"], "#39393C");
    check(&ui, "slide:input:IslandTopMargin", [0., 300., 1.]);
    near(num(&hit(&ui, "slide:input:IslandTopMargin").meta[3]), 47.);
    assert!(
        ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .metadata["Shortcuts"]
            .get("IslandTopMargin")
            .is_none()
    );
    for (key, value) in [("IslandTopMargin", 10.), ("Size", 0.9), ("Hold", 1.5)] {
        let id = format!("reset:input:{key}");
        near(num(&hit(&ui, &id).meta), value);
        press(&mut ui, &id, true, false);
        settle(&mut ui);
        screen.draw(&mut ui, 1.);
        near(num(&hit(&ui, &format!("slide:input:{key}")).meta[3]), value);
    }
    panel_proof(&screen, &ui, "shortcuts-island.png");
    for (i, color) in crate::ui::actions::COLORS[..8].iter().enumerate() {
        click(&mut ui, &format!("option:input:IslandColor:{i}"));
        assert_eq!(
            ui.screen.right.values["style"]["IslandColor"],
            format!("#{color:06X}")
        );
    }
    for (index, (value, _)) in INPUT_POSITIONS.iter().enumerate() {
        screen.draw(&mut ui, 1.);
        click(&mut ui, "input_position");
        assert_eq!(ui.pop.menu.len(), 5);
        ui.key(36);
        for _ in 0..index {
            ui.key(40)
        }
        ui.key(13);
        settle(&mut ui);
        screen.draw(&mut ui, 1.);
        assert_eq!(ui.screen.right.values["style"]["Position"], *value);
        assert_eq!(
            has(&ui, "slide:input:IslandTopMargin"),
            matches!(*value, "auto" | "top")
        );
    }
    for mode in ["dissolve", "fade", "island"] {
        click(&mut ui, &format!("option:input:Animation:{mode}"));
        screen.draw(&mut ui, 1.);
        assert_eq!(ui.screen.right.values["style"]["Animation"], mode);
        assert_eq!(has(&ui, "prop:input:IslandStroke"), mode == "island");
    }
    for (page, len) in [(0usize, 60usize), (1, 60), (2, 1)] {
        if page > 0 {
            click(&mut ui, "event_page:next");
            near(ui.screen.right.y as f64, ui.screen.input_heading as f64);
            screen.draw(&mut ui, 1.)
        }
        assert_eq!(ui.screen.input_page, page);
        assert_eq!(array(&ui.screen.right.values["rows"]).len(), len);
        assert_eq!(has(&ui, "event_page:prev"), page > 0);
        assert_eq!(has(&ui, "event_page:next"), page < 2);
        assert_eq!(
            ui.screen.right.values["rows"][0]["label"],
            format!("Key {}", 60 * page)
        );
        let target = (num(&ui.screen.right.values["rows"][0]["at"]) + 0.22).min(ui.duration());
        click(&mut ui, "key_time:0");
        near(ui.time(), target);
    }
    ui.screen.right.y = 0.;
    screen.draw(&mut ui, 1.);
    click(&mut ui, "prop:input:ShowAllKeys");
    assert_eq!(ui.screen.right.values["show"], true);
    assert_eq!(ui.screen.right.values["showAll"], false);
    assert_eq!(ui.screen.input_page, 0);
    ui.shutdown();
}
#[test]
fn four_key_animations_render_reference_motion_and_reverse_seek_pixels() {
    let mut ui = fixture("keys-frames");
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        m.visual = Default::default();
        let d = Arc::make_mut(&mut m.metadata);
        d["Webcam"] = Value::Null;
        d["Cursor"]["ShowKeys"] = true.into();
        d["ShowAllKeys"] = false.into();
        d["Scene"]["Background"] = "solid".into();
        d["Shortcuts"] = json!({"Animation":"slide","Position":"auto","Size":1.5,"Hold":0.4});
        let mut p = PointerTrack::default();
        p.keys.push(KeyEvent {
            time: m.timeline.locate(0.5).1,
            text: "Ctrl+K".into(),
        });
        e.automatic.full = Arc::new(p);
        e.commit(m);
    });
    ui.show_panel("input", false);
    let src = [40u8, 47, 66, 255].repeat(576 * 360);
    // Slide is only loaded from old projects, never picked in the inspector.
    for mode in ["slide", "dissolve", "fade", "island"] {
        if mode != "slide" {
            ui.change("input", "Animation", mode.into());
            settle(&mut ui);
        }
        let (m, full) = {
            let lock = ui.host.editor.lock().unwrap();
            let e = lock.as_ref().unwrap();
            (e.history.current().clone(), e.automatic.full.clone())
        };
        assert_eq!(m.metadata["Shortcuts"]["Animation"], mode);
        let mut renderer =
            mio_scene::NativeRenderer::new_with_pointer(m, &Default::default(), full, 576, 360)
                .unwrap();
        let mut draw = |t| {
            let mut pixels = vec![0; 576 * 360 * 4];
            renderer
                .render_bgra(t, &src, 576, 360, 576 * 4, &mut pixels, 576 * 4)
                .unwrap();
            pixels
        };
        let blank = draw(0.25);
        let centroid = |pixels: &[u8]| {
            let (mut total, mut x, mut y) = (0f64, 0f64, 0f64);
            for (i, (a, b)) in pixels
                .chunks_exact(4)
                .zip(blank.chunks_exact(4))
                .enumerate()
            {
                let delta = (0..3).map(|j| a[j].abs_diff(b[j]) as f64).sum::<f64>();
                total += delta;
                x += delta * (i % 576) as f64;
                y += delta * (i / 576) as f64;
            }
            (total, x / total, y / total)
        };
        let entered = draw(0.66);
        let hold = draw(0.88);
        let (a, x, y) = centroid(&entered);
        let (b, _, late_y) = centroid(&hold);
        assert!(a > 1000. && b > 1000., "no {mode} pixels: {a}, {b}");
        // Frozen ShortcutPainter rise uses elapsed / lifetime and a cubic
        // 375 ms entrance for Slide. Plain Fade never translates.
        let rise = |elapsed: f64| {
            if mode == "fade" {
                return 0.;
            }
            let slide = mode == "slide";
            let lifetime = 0.9 + if slide { 0.375 } else { 0. };
            let v = (1. - elapsed / 0.375).max(0.);
            200. * (1. - (1. - elapsed / lifetime).powi(2))
                - if slide { 110. * v.powi(3) } else { 0. }
        };
        if mode == "island" {
            assert!(x > 190. && x < 386. && y < 130., "island {x}, {y}");
        } else {
            assert!(x < 200. && y > 180., "{mode} location {x}, {y}");
            let expected = (rise(0.38) - rise(0.16)) * 0.45;
            assert!(
                (y - late_y - expected).abs() < 5.,
                "{mode} {} vs {expected}",
                y - late_y
            );
        }
        // Compare each rendered 24 fps interval through the full entry, hold
        // and exit. Revisit the preceding frame after each step to expose
        // state leaking across backwards seeks without retaining a movie.
        let mut previous = draw(0.5);
        let end = match mode {
            "slide" => 1.275,
            "fade" => 0.76,
            "island" => 0.93,
            _ => 0.9,
        };
        for i in 1..=33 {
            let elapsed = i as f64 / 24.;
            let current = draw(0.5 + elapsed);
            let (weight, x, y) = centroid(&current);
            if (0.125..=0.375).contains(&elapsed) {
                assert!(weight > 1000., "{mode} dropped frame {i}");
                if mode == "island" {
                    assert!((x - 288.).abs() < 20. && y < 130., "island {i} at {x} {y}");
                } else {
                    let delta = late_y - y - (rise(elapsed) - rise(0.38)) * 0.45;
                    assert!(
                        delta.abs() < 5.,
                        "{mode} frame {i} displacement error {delta}"
                    );
                }
            }
            if elapsed > end {
                assert!(current == blank, "{mode} stale at {i}")
            }
            assert!(
                draw(0.5 + (i - 1) as f64 / 24.) == previous,
                "{mode} backward step {i}"
            );
            previous = current;
        }
        assert!(draw(2.3) == blank, "stale {mode}");
        assert!(draw(0.88) == hold, "reverse {mode}");
        assert!(draw(0.66) == entered, "seek {mode}");
    }
    ui.shutdown();
}
#[test]
fn cursor_file_choice_cancel_invalid_replacement_hotspot_restore_and_undo() {
    use crate::inspector::picker;
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("cursor-choice");
    let screen = Surface::new(1120, 960);
    track(&mut ui, "custom", true);
    screen.draw(&mut ui, 1.);
    click(&mut ui, "panel:library");
    screen.draw(&mut ui, 1.);
    let profile = ui.host.profile();
    std::fs::create_dir_all(&profile).unwrap();
    let png = profile.join("replacement.png");
    let before = ui.rev();
    picker::expect(&profile, None);
    click(&mut ui, "asset:replace:0");
    assert_eq!(ui.popup(), "cursor_library");
    assert_eq!(ui.rev(), before);
    std::fs::write(&png, b"not a png").unwrap();
    picker::expect(&profile, Some(&png));
    press(&mut ui, "asset:replace:0", false, false);
    spin(&mut ui, |u| !u.busy);
    assert!(!ui.status_error.is_empty() && ui.popup() == "cursor_library");
    ui.status_error.clear();
    assert_eq!(ui.rev(), before);
    {
        let mut enc = png::Encoder::new(std::fs::File::create(&png).unwrap(), 96, 48);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[32u8, 152, 246, 255].repeat(96 * 48))
            .unwrap();
    }
    for commit in [false, true] {
        picker::expect(&profile, Some(&png));
        click(&mut ui, "asset:replace:0");
        screen.draw(&mut ui, 1.);
        assert_eq!(ui.popup(), "hotspot");
        assert_eq!(ui.pop.form["x"], 12);
        assert_eq!(ui.pop.form["y"], 12);
        if commit {
            click(&mut ui, "ok")
        } else {
            ui.key(27);
            assert_eq!(ui.rev(), before)
        }
        screen.draw(&mut ui, 1.);
    }
    assert_eq!(ui.rev(), before + 1);
    let row = &ui.pop.form["rows"][0];
    assert_eq!(row["width"], 96);
    assert_eq!(row["height"], 48);
    click(&mut ui, "asset:restore:0");
    screen.draw(&mut ui, 1.);
    assert_eq!(ui.pop.form["rows"][0]["width"], 32);
    click(&mut ui, "ok");
    assert!(ui.popup().is_empty());
    assert_eq!(ui.pt.focus, "panel:library");
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    screen.draw(&mut ui, 1.);
    click(&mut ui, "panel:library");
    screen.draw(&mut ui, 1.);
    assert_eq!(ui.pop.form["rows"][0]["width"], 96);
    click(&mut ui, "dialog_close");
    assert!(ui.popup().is_empty());
    ui.shutdown();
}

#[test]
fn cursor_project_reopen_tracks_empty_hidden_vector_and_embedded_png() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("cursor-documents");
    let surface = Surface::new(1440, 960);
    let dir = ui.host.profile();
    std::fs::create_dir_all(&dir).unwrap();
    ui.resize(1420, 920, 1.);
    for (stem, shape, png, editable) in [
        ("none", "", false, false),
        ("masked", "hidden", false, false),
        ("vector", "arrow", false, true),
        ("captured", "custom", true, true),
    ] {
        track(&mut ui, shape, png);
        let (mut doc, raw) = {
            let lock = ui.host.editor.lock().unwrap();
            let e = lock.as_ref().unwrap();
            (
                e.history.current().as_ref().clone(),
                e.automatic.full.clone(),
            )
        };
        let sidecar = dir.join(format!("{stem}.miopointer"));
        let file = dir.join(format!("{stem}.recorduo"));
        let path = if shape.is_empty() {
            Value::Null
        } else {
            mio_pointer::save(&sidecar, &raw, doc.source_duration).unwrap();
            json!(sidecar)
        };
        let d = Arc::make_mut(&mut doc.metadata);
        d["PointerPath"] = path;
        d["Cursor"]["UseReal"] = true.into();
        d["Cursor"]["ShowKeys"] = true.into();
        d["Cursor"]["DragReleaseScale"] = false.into();
        d["Cursor"]["HideWhileTyping"] = false.into();
        d["Cursor"]["LoopCursor"] = true.into();
        d["Cursor"]["PressDurationMs"] = 800.into();
        d["Cursor"]["Effect"] = "optical".into();
        d["Cursor"]["OpticalStrength"] = json!(1.25);
        d["Cursor"]["OpticalRange"] = json!(0.75);
        d["Cursor"]["Shadow"] = false.into();
        crate::store::save_copy(&doc, &file).unwrap();
        let loaded = ui.host.install(file).unwrap();
        ui.install(loaded, true);
        ui.show_panel("cursor", false);
        surface.draw_surface(&mut ui, 1., true);
        assert_eq!(ui.screen.right.values["empty"], shape.is_empty());
        assert_eq!(ui.screen.right.values["style"]["DragReleaseScale"], false);
        assert_eq!(ui.screen.right.values["style"]["HideWhileTyping"], false);
        assert_eq!(ui.screen.right.values["style"]["LoopCursor"], true);
        assert_eq!(ui.screen.right.values["style"]["PressDurationMs"], 800);
        assert_eq!(ui.screen.right.values["style"]["Effect"], "optical");
        near(num(&ui.screen.right.values["style"]["OpticalStrength"]), 1.25);
        near(num(&ui.screen.right.values["style"]["OpticalRange"]), 0.75);
        assert_eq!(ui.screen.right.values["style"]["Shadow"], false);
        assert_eq!(has(&ui, "prop:cursor:Visible"), editable);
        assert_eq!(has(&ui, "prop:cursor:UseReal"), png);
        assert_eq!(has(&ui, "fold:more"), editable);
        assert!(!has(&ui, "prop:cursor:OriginalPrimary"));
        assert_eq!(ui.hits.iter().filter(|h| h.id == "panel:input").count(), 1);
        if png {
            let old = ui.screen.right.values["style"].clone();
            click(&mut ui, "prop:cursor:Reset");
            assert_eq!(ui.screen.right.values["style"]["Shadow"], true);
            assert_eq!(ui.screen.right.values["style"]["HideWhileTyping"], true);
            assert_eq!(ui.screen.right.values["style"]["LoopCursor"], false);
            for field in ["UseReal", "ShowKeys", "Library"] {
                assert_eq!(ui.screen.right.values["style"][field], old[field]);
            }
        }
        click(&mut ui, "panel:input");
        assert_eq!(ui.screen.right.page, "input");
    }
    ui.shutdown();
}
