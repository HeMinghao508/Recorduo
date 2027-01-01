use super::*;

fn scene(name: &str) -> Ui {
    let mut ui = fixture(name);
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        m.visual = Default::default();
        Arc::make_mut(&mut m.metadata)["Webcam"] = Value::Null;
        e.commit(m);
    });
    ui.transport("seek", false);
    ui.hits.push(Hit {
        id: "stage".into(),
        r: ui.screen.scene,
        ..Default::default()
    });
    ui
}
fn marks(ui: &Ui) -> Arc<[mio_core::model::Cue]> {
    ui.host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .visual[2]
        .clone()
}
#[test]
fn dynamic_tools_preview_press_slide_action_add_layer_and_busy_guards() {
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("stage-menu");
    let s = Surface::new(1120, 960);
    ui.prefs["keys"]["tool:arrow"] = json!("Ctrl+Shift+Q");
    ui.show_panel("mark", false);
    s.draw(&mut ui, 1.);
    assert!(hit(&ui, "tool:arrow").tip.contains("Ctrl+Shift+Q"));
    for (name, _) in TOOLS {
        assert!(has(&ui, &format!("tool:{name}")))
    }
    let id = |id: &str, r: R| Hit {
        id: id.into(),
        r,
        ..Default::default()
    };
    ui.hits.push(id("tools", R(410., 20., 110., 28.)));
    ui.hits.push(id("stage", ui.screen.scene));
    ui.busy = true;
    for action in ["tools", "stage_menu", "add", "tool:arrow"] {
        ui.run_action(action, Value::Null);
        assert!(ui.pop.menu.is_empty() && ui.screen.tool.is_empty());
    }
    ui.busy = false;
    ui.down(580., 230., false, true);
    assert_eq!(ui.pop.menu.len(), 9);
    for (i, (key, _)) in TOOLS.iter().enumerate() {
        assert_eq!(ui.pop.menu[i].1, format!("tool:{key}"))
    }
    assert!(ui.pop.menu[1].0.ends_with("\tCtrl+Shift+Q"));
    ui.key(27);
    ui.down(440., 34., false, false);
    assert_eq!(ui.pop.menu.len(), 9);
    let rect = ui.pop.rect;
    let y = rect.1 + 47.;
    ui.hover(rect.x(), y);
    assert_eq!(ui.pop.selected, 1);
    ui.up(rect.x(), y);
    assert_eq!(ui.screen.tool, "arrow");
    assert!(ui.pop.menu.is_empty());
    ui.run_action("tools", Value::Null);
    assert_eq!(ui.pop.menu.len(),9);
    ui.key(27);
    assert_eq!(ui.screen.tool, "arrow");
    ui.key(27);
    assert!(ui.screen.tool.is_empty());
    ui.run_action("add", Value::Null);
    let rows = ui
        .pop
        .menu
        .iter()
        .map(|item| item.1.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            "add_zoom",
            "add_caption",
            "tool:loupe",
            "tool:text",
            "tool:arrow",
            "tool:rect",
            "tool:line",
            "tool:spotlight",
            "tool:blur",
            "music"
        ]
    );
    ui.key(27);
    ui.shutdown();
}
#[test]
fn stationary_shift_release_abort_and_dpi_transition_commit_once() {
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("stage-draw");
    let start = ui.rev();
    ui.run_action("tool:rect", Value::Null);
    ui.down(560., 220., false, false);
    ui.hover(690., 245.);
    assert_eq!(ui.drag(), "stage");
    assert!(ui.screen.draw_pending.take().is_some());
    ui.key(16);
    assert_eq!(ui.pt.st["shift"], true);
    let (_, x, y) = ui.screen.draw_pending.take().unwrap();
    assert_eq!([x, y], [690., 245.]);
    ui.shift_drawing(false);
    assert_eq!(ui.pt.st["shift"], false);
    assert!(ui.screen.draw_pending.take().is_some());
    ui.abort();
    ui.up(x, y);
    assert!(ui.screen.tool.is_empty() && ui.drag().is_empty() && marks(&ui).is_empty());
    ui.run_action("tool:rect", Value::Null);
    ui.down(560., 220., false, false);
    ui.hover(690., 245.);
    ui.dpi = 1.5;
    ui.screen.scene = R(280., 80., 480., 300.);
    ui.hover(490., 180.);
    ui.key(16);
    ui.up(490., 180.);
    settle(&mut ui);
    assert_eq!(ui.rev(), start + 1);
    let snapshot = marks(&ui);
    assert_eq!(snapshot.len(), 1);
    let aspect = mio_player::aspect(
        ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current(),
    );
    let mark = &snapshot[0];
    near(mark.start, 0.);
    near(mark.end, 3.);
    let d = mark.detail.as_ref();
    near(num(&d["Width"]) * aspect, num(&d["Height"]));
    near(num(&d["X"]) - num(&d["Width"]) / 2., 0.25);
    near(num(&d["Y"]) - num(&d["Height"]) / 2., 0.25);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert!(marks(&ui).is_empty());
    ui.shutdown();
}
#[test]
fn text_click_centers_live_draft_without_drawing_or_empty_history() {
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("stage-type");
    let s = Surface::new(1120, 960);
    let revision = ui.rev();
    ui.show_panel("mark", false);
    s.draw(&mut ui, 1.);
    click(&mut ui, "tool:text");
    s.draw(&mut ui, 1.);
    assert!(ui.screen.tool.is_empty() && ui.drag().is_empty());
    assert_eq!(ui.input_kind(), "mark_text");
    assert!(!ui.field().unwrap().0.is_empty() && !has(&ui, "dialog_title"));
    ui.preview_inline();
    let draft = ui.host.preview.inspector_snapshot().0;
    let initial = &draft.visual[2][0].detail;
    near(num(&initial["X"]), 0.5);
    near(num(&initial["Y"]), 0.5);
    assert_eq!(initial["Text"], ui.pop.input);
    ui.input("即刻输入".into());
    ui.preview_inline();
    assert_eq!(ui.host.preview.inspector_snapshot().0.visual[2][0].detail["Text"], "即刻输入");
    ui.key(27);
    assert!(ui.field().is_none() && marks(&ui).is_empty());
    ui.run_action("tool:text", Value::Null);
    ui.input("  ".into());
    ui.blur_inline();
    assert!(!ui.busy && ui.rev() == revision && marks(&ui).is_empty());
    ui.shutdown();
}
#[test]
fn drawing_profiles_retain_per_tool_dimensions_and_follow_without_text_or_project_content() {
    use mio_core::preferences::drawing;
    let mut ui = scene("stage-reopen");
    ui.run_action("tool:text", Value::Null);
    assert_eq!(ui.pop.action, "mark_text");
    ui.input("line | 1\n第二行".into());
    ui.run_action("ok", Value::Null);
    settle(&mut ui);
    let original = marks(&ui)[0].detail.clone();
    assert_eq!(original["Text"], "line | 1\n第二行");
    // Only an explicit resize should populate the tool's size memory.
    ui.host.remember_mark(&original, true, true).unwrap();
    let mut changed = original.as_ref().clone();
    changed["Color"] = "#FF655F".into();
    changed["Width"] = json!(0.99);
    ui.host.remember_mark(&changed, false, true).unwrap();
    let mut rect = drawing::fresh("rect");
    rect["Width"] = json!(0.41);
    rect["Height"] = json!(0.67);
    ui.host.remember_mark(&rect, true, true).unwrap();
    let mut loupe = drawing::fresh("loupe");
    loupe["Loupe"]["Follow"] = true.into();
    ui.host.remember_mark(&loupe, false, true).unwrap();
    loupe["Loupe"]["Follow"] = false.into();
    ui.host.remember_mark(&loupe, false, false).unwrap();
    ui.host.flush_tools().unwrap();
    let host = crate::Host {
        home: ui.host.home.clone(),
        data: Some(ui.host.profile()),
        smoke: true,
        ..Default::default()
    };
    ui.shutdown();
    let text = host.tool_defaults("text").unwrap();
    near(num(&text["Width"]), num(&original["Width"]));
    assert_eq!(text["Look"]["Color"], "#FF655F");
    assert!(!text.to_string().contains("第二行") && text.get("Text").is_none());
    near(num(&host.tool_defaults("rect").unwrap()["Width"]), 0.41);
    assert!(host.tool_defaults("line").unwrap().is_null());
    assert_eq!(
        host.tool_defaults("loupe").unwrap()["Loupe"]["Follow"],
        true
    );
    let mut next = drawing::fresh("text");
    drawing::reuse(&mut next, &text, false, true, 1.6);
    assert_eq!(next["Text"], "");
    assert_eq!(next["Color"], "#FF655F");
    near(num(&next["Width"]), num(&original["Width"]));
}
fn document(ui: &Ui) -> Arc<mio_core::model::Model> {
    ui.host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone()
}
fn render(ui: &Ui, m: Arc<mio_core::model::Model>, t: f64) -> Vec<u8> {
    let mut r = mio_scene::NativeRenderer::new(m, &Default::default(), 640, 400).unwrap();
    r.set_wallpaper_dir(&ui.host.home.join("Wallpapers"));
    let src = [18u8, 38, 59, 255].repeat(640 * 400);
    let mut pixels = vec![0; 640 * 400 * 4];
    r.render_bgra(t, &src, 640, 400, 640 * 4, &mut pixels, 640 * 4)
        .unwrap();
    pixels
}
#[test]
fn fresh_loupe_stays_visible_while_dragging_inspector_sliders_at_entry() {
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("fresh-loupe");
    let panel = Surface::new(1120, 960);
    let at = ui.time();
    let plain = render(&ui, document(&ui), at);
    ui.run_action("tool:loupe", Value::Null);
    settle(&mut ui);
    ui.refresh_stage();
    assert_eq!(marks(&ui)[0].start, at);
    assert!(render(&ui, ui.host.preview.inspector_snapshot().0, at) != plain);

    for (i, field) in ["Zoom", "Width", "Refraction", "Shadow", "Zoom"].into_iter().enumerate() {
        let release = if i == 4 {
            // Repeat the first adjustment after selecting another layer.
            for lane in [0, 3] {
                ui.choose(lane, 0, false, false);
                ui.selected_panel(lane);
                ui.refresh_stage();
            }
            -45.
        } else {
            45.
        };
        panel.draw(&mut ui, 1.);
        let slider = hit(&ui, &format!("slide:mark:{field}")).r;
        let saved = document(&ui);
        let rev = ui.rev();
        ui.down(slider.x(), slider.y(), false, false);
        for dx in [30., -24., release] {
            ui.hover(slider.x() + dx, slider.y());
            ui.preview_scalar();
            let (draft, _, playing) = ui.host.preview.inspector_snapshot();
            let d = &draft.visual[2][0].detail;
            let value = if field == "Width" { &d[field] } else { &d["Loupe"][field] };
            near(num(value), ui.screen.drag_value.as_ref().unwrap().1);
            assert!(!playing && Arc::ptr_eq(&saved, &document(&ui)));
            assert!(render(&ui, draft.clone(), at) != plain, "missing loupe during {field}");
            assert_eq!(d["Animate"], false);
        }
        ui.up(slider.x() + release, slider.y());
        settle(&mut ui);
        assert_eq!(ui.rev(), rev + 1);
        assert_eq!(marks(&ui)[0].detail["Animate"], true);
    }
    ui.transport("play", false);
    let (playing, guides, active) = ui.host.preview.inspector_snapshot();
    assert!(active && !guides && Arc::ptr_eq(&playing, &document(&ui)));
    assert!(render(&ui, playing, at) == plain);
    ui.shutdown();
}
#[test]
fn paused_mark_uses_temporary_guide_only_and_playback_matches_clean_composition() {
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("stage-pose");
    ui.run_action("tool:rect", Value::Null);
    ui.down(550., 190., false, false);
    ui.up(870., 390.);
    settle(&mut ui);
    let original = document(&ui);
    assert_eq!(original.visual[2][0].detail["Animate"], true);
    let raw = original.to_document();
    let at = 0.016;
    ui.screen.clock = at;
    ui.transport("seek", false);
    ui.refresh_stage();
    let (paused, guides, play) = ui.host.preview.inspector_snapshot();
    assert!(guides && !play);
    assert_eq!(paused.visual[2][0].detail["Animate"], false);
    assert_eq!(ui.screen.stage["selected"], 0);
    let saved = render(&ui, original.clone(), at);
    assert!(render(&ui, paused, at) != saved);
    ui.transport("play", false);
    let (playing, guides, play) = ui.host.preview.inspector_snapshot();
    assert!(play && !guides && Arc::ptr_eq(&original, &playing));
    assert!(render(&ui, playing, at) == saved);
    ui.transport("pause", false);
    ui.refresh_stage();
    assert!(ui.host.preview.inspector_snapshot().1);
    ui.screen.clock = 3.;
    ui.transport("seek", false);
    ui.refresh_stage();
    let (past, guides, play) = ui.host.preview.inspector_snapshot();
    assert!(!guides && !play && Arc::ptr_eq(&original, &past));
    assert!(document(&ui).to_document() == raw);
    ui.shutdown();
}
#[test]
fn manual_lens_drag_under_crop_padding_undo_play_and_resume() {
    use mio_core::{camera::ZoomClip, model::Cue};
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("stage-lens");
    let zoom = ZoomClip {
        start: 0.,
        end: 3.,
        scale: 2.4,
        follow: false,
        ..Default::default()
    };
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        assert!(num(&m.metadata["Scene"]["CropRight"]) > 0.);
        m = m.with_layout(1.6, 0.1).unwrap();
        m.visual[0] = Arc::from([Cue {
            start: zoom.start,
            end: zoom.end,
            detail: Arc::new(json!(zoom)),
        }]);
        e.commit(m);
    });
    ui.screen.timeline.selection = vec![(1, 0)];
    ui.show_panel("zoom", false);
    ui.screen.clock = 1.5;
    ui.transport("seek", false);
    ui.refresh_stage();
    assert_eq!(ui.screen.stage["lens"], true);
    let original = document(&ui);
    let (edit_view, guides, play) = ui.host.preview.inspector_snapshot();
    assert!(guides && !play && edit_view.visual[0].is_empty());
    ui.down(720., 320., false, false);
    assert_eq!(ui.canvas_cursor("stage", 720., 320.), 5);
    ui.hover(760., 330.);
    ui.up(760., 330.);
    settle(&mut ui);
    let changed = document(&ui);
    let view = &changed.visual[0][0].detail;
    assert!(num(&view["X"]) > zoom.x as f64 && num(&view["Y"]) > zoom.y as f64);
    assert_eq!(changed.metadata["Scene"], original.metadata["Scene"]);
    ui.transport("play", false);
    let (live, guides, play) = ui.host.preview.inspector_snapshot();
    assert!(!guides && play && Arc::ptr_eq(&changed, &live));
    ui.transport("pause", false);
    ui.refresh_stage();
    assert!(ui.host.preview.inspector_snapshot().1);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert!(Arc::ptr_eq(&original, &document(&ui)));
    ui.shutdown();
}
#[test]
fn selected_loupe_and_spotlight_grabs_freeze_follow_only_after_commit() {
    let _keyboard = Keyboard::isolated();
    for (kind, key) in [("loupe", "Loupe"), ("spotlight", "Spot")] {
        let mut ui = scene(&format!("grab-{kind}"));
        ui.screen.clock = 0.43;
        ui.run_action(&format!("tool:{kind}"), Value::Null);
        settle(&mut ui);
        if ui.screen.right.values[key]["Follow"] != true {
            ui.change("mark", "Follow", true.into());
            settle(&mut ui);
        }
        ui.transport("seek", false);
        ui.refresh_stage();
        let rect = &ui.screen.stage["marks"][0]["rect"];
        let x = ui.screen.scene.0 + ((num(&rect[0]) + num(&rect[2])) * 0.5) as f32;
        let y = ui.screen.scene.1 + ((num(&rect[1]) + num(&rect[3])) * 0.5) as f32;
        let original = document(&ui);
        let rev = ui.rev();
        let dx = if x > ui.screen.scene.x() { -12. } else { 12. };
        for cancel in [true, false] {
            ui.down(x, y, false, false);
            assert_eq!(ui.pt.st["handle"], "move");
            ui.hover(x + dx, y);
            let (h, a, b) = ui.screen.draw_pending.take().unwrap();
            ui.stage_update(&h, a, b, false);
            let (temp, guides, _) = ui.host.preview.inspector_snapshot();
            assert!(guides);
            assert_eq!(temp.visual[2][0].detail[key]["Follow"], false);
            assert!(Arc::ptr_eq(&original, &document(&ui)));
            if cancel {
                ui.abort();
                ui.refresh_stage();
                assert_eq!(ui.rev(), rev);
            } else {
                ui.up(x + dx, y);
                settle(&mut ui);
                let d = &document(&ui).visual[2][0].detail;
                assert_eq!(d[key]["Follow"], false);
                assert_eq!(d["X"], temp.visual[2][0].detail["X"]);
                assert_eq!(d["Y"], temp.visual[2][0].detail["Y"]);
                assert_eq!(ui.rev(), rev + 1);
            }
        }
        ui.shutdown();
    }
}
#[test]
fn loupe_uses_visible_hotspot_rejects_crop_exterior_and_breathes_without_zoom_drift() {
    use mio_core::camera::{Pose, Rect};
    use mio_pointer::{PointerSample, PointerTrack};
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("stage-glass");
    let source = document(&ui);
    let (w, h) = mio_player::preview_size(&source, ui.edge());
    let frame = Rect::frame_from_model(&source, w, h).unwrap();
    let crop = Rect::crop_from_model(&source).unwrap();
    let y = crop.top + 0.6 * crop.height();
    let x = crop.left + 0.22 * crop.width();
    assert!(crop.right < 0.99);
    for (i, (px, shape, expect)) in [
        (
            x,
            "arrow",
            [
                frame.left + 0.22 * frame.width(),
                frame.top + 0.6 * frame.height(),
            ],
        ),
        (0.99, "arrow", [0.5, 0.5]),
        (x, "hidden", [0.5, 0.5]),
    ]
    .into_iter()
    .enumerate()
    {
        edit(&mut ui, |e| {
            let mut track = PointerTrack::default();
            track.samples.push(PointerSample {
                x: px,
                y,
                shape: shape.into(),
                ..Default::default()
            });
            e.automatic.full = Arc::new(track);
        });
        ui.screen.clock = i as f64 * 3.;
        ui.run_action("tool:loupe", Value::Null);
        settle(&mut ui);
        let m = marks(&ui);
        let d = m[i].detail.as_ref();
        near(num(&d["X"]), expect[0] as f64);
        near(num(&d["Y"]), expect[1] as f64);
        near(num(&d["Width"]) * mio_player::aspect(&source), 0.8);
        near(num(&d["Height"]), 0.8);
    }
    let m = document(&ui);
    let pose = Pose {
        scale: 1.,
        offset: [0., 0.],
        frame,
        crop,
        webcam_progress: 0.,
    };
    let size = mio_gpu::FrameSize::new(1280, 800).unwrap();
    let optical = mio_scene::optics::Track::new(&m, &Default::default()).unwrap();
    let at = |i, t| optical.at(i, &m.visual[2][i], t, pose, size);
    let radius = num(&m.visual[2][0].detail["Width"]) as f32 * 640.;
    let mut extrema = [f32::MAX, f32::MIN];
    for i in 42..144 {
        let lens = at(0, i as f64 / 60.);
        near(lens.zoom as f64, 2.);
        near(lens.bend as f64, 0.72);
        assert!(
            (lens.radius - radius).abs() <= radius * 0.00701,
            "{radius} vs {}",
            lens.radius
        );
        extrema = [extrema[0].min(lens.radius), extrema[1].max(lens.radius)];
    }
    assert!(extrema[1] - extrema[0] > 1.);
    let before = at(0, 3. - 1e-6);
    let after = at(1, 3.);
    assert!((before.center[0] - after.center[0]).abs() < 0.01);
    let rest = at(1, 4.4);
    assert!(rest.center[0] > before.center[0] + 80.);
    assert!((1..60).any(|n| {
        let p = at(1, 3. + n as f64 / 60.);
        p.amount > 0.99 && p.center[0] > before.center[0] + 2. && p.center[0] < rest.center[0] - 2.
    }));
    ui.shutdown();
}
#[test]
fn actual_stage_all_resize_handles_pin_opposite_anchors_and_delay_inspector() {
    let _keyboard = Keyboard::isolated();
    let mut ui = scene("stage-anchors");
    ui.run_action("tool:rect", Value::Null);
    ui.down(560., 220., false, false);
    ui.up(800., 340.);
    settle(&mut ui);
    let original = marks(&ui);
    let dimension = |d: &Value| ["X", "Y", "Width", "Height"].map(|k| num(&d[k]));
    let before = dimension(&original[0].detail);
    for (sx, sy, cursor) in [
        (-1., -1., 6),
        (0., -1., 2),
        (1., -1., 7),
        (1., 0., 1),
        (1., 1., 6),
        (0., 1., 2),
        (-1., 1., 7),
        (-1., 0., 1),
    ] {
        ui.show_panel("scene", false);
        ui.transport("seek", false);
        ui.refresh_stage();
        let r = ui.screen.scene;
        let x = 680. + sx * 120.;
        let y = 280. + sy * 60.;
        assert_eq!(ui.canvas_cursor("stage", x, y), cursor);
        let rev = ui.rev();
        ui.down(x, y, false, false);
        ui.hover(x + sx * 17., y + sy * 13.);
        ui.key(16);
        assert_eq!(ui.screen.right.page, "scene");
        assert_eq!(ui.screen.scene.0, r.0);
        let (h, a, b) = ui.screen.draw_pending.take().unwrap();
        ui.stage_update(&h, a, b, false);
        let (draft, guides, _) = ui.host.preview.inspector_snapshot();
        assert!(guides);
        ui.up(a, b);
        settle(&mut ui);
        assert_eq!(ui.screen.right.page, "mark");
        assert_eq!(ui.rev(), rev + 1);
        let next = marks(&ui);
        let after = dimension(&next[0].detail);
        assert_eq!(after, dimension(&draft.visual[2][0].detail));
        near(after[2] / after[3], before[2] / before[3]);
        for (i, sign) in [sx, sy].into_iter().enumerate() {
            near(
                after[i] - sign as f64 * after[i + 2] * 0.5,
                before[i] - sign as f64 * before[i + 2] * 0.5,
            );
        }
        ui.run_action("undo", Value::Null);
        settle(&mut ui);
    }
    ui.shutdown();
}

#[test]
fn pointer_release_then_undo_in_same_batch_only_reverts_the_committed_gesture() {
    let mut keys = Keyboard::isolated();
    let mut ui = scene("instant-undo");
    let original = document(&ui);
    let rev = ui.rev();
    let shortcut = |k: &mut Keyboard, ui: &mut Ui, code: u32| {
        k.modifiers(&[17]);
        ui.key(code);
        k.modifiers(&[]);
    };
    ui.run_action("tool:rect", Value::Null);
    ui.down(560., 220., false, false);
    ui.up(800., 340.);
    assert!(ui.busy);
    shortcut(&mut keys, &mut ui, 90);
    settle(&mut ui);
    assert_eq!(ui.rev(), rev + 2);
    assert!(Arc::ptr_eq(&document(&ui), &original));
    shortcut(&mut keys, &mut ui, 89);
    settle(&mut ui);
    let created = document(&ui);
    assert_eq!(created.visual[2].len(), 1);

    for redo in [false,true] {
        ui.transport("seek", false);
        ui.refresh_stage();
        ui.down(680., 280., false, false);
        ui.hover(702., 310.);
        ui.up(702., 310.);
        assert!(ui.busy);
        shortcut(&mut keys, &mut ui, 90);
        if redo { shortcut(&mut keys, &mut ui, 89); }
        settle(&mut ui);
        assert_eq!(Arc::ptr_eq(&document(&ui), &created), !redo);
    }
    let last = document(&ui);
    let revision = ui.rev();
    // A zero-distance release must not consume the preceding edit.
    ui.transport("seek", false);
    ui.refresh_stage();
    ui.down(702., 310., false, false);
    ui.hover(724., 320.);
    ui.up(702., 310.);
    assert!(ui.busy);
    shortcut(&mut keys, &mut ui, 90);
    settle(&mut ui);
    assert_eq!(ui.rev(), revision);
    assert!(Arc::ptr_eq(&document(&ui), &last));
    assert!(ui.screen.canvas_commit.is_none());
    ui.shutdown();
}

