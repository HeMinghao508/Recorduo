use super::*;
fn menu(ui: &mut Ui, at: f64, y: f32) -> Vec<String> {
    ui.down(px(at), y, false, true);
    ui.up(px(at), y);
    assert!(
        ui.pop.locked && !ui.pop.menu.is_empty(),
        "no menu at {at} {y}"
    );
    assert!(ui.pop.menu.iter().all(|(_, id, _)|
        !matches!(id.as_str(), "mark_in" | "mark_out" | "fit")));
    ui.pop.menu.iter().map(|(_, id, _)| id.clone()).collect()
}
fn invoke(ui: &mut Ui, id: &str) {
    ui.pop.selected = ui.pop.menu.iter().position(|(_, op, _)| op == id).unwrap();
    ui.key(13);
    finish(ui);
    assert!(ui.pop.menu.is_empty());
}
#[test]
fn clip_context_and_remapped_shortcuts_match_every_shared_action() {
    // Test the same retained project via the menu and a locally rebound
    // shortcut. The thread has no hooks and never sends keyboard input.
    let (mut ui, c) = make();
    let gap = point(&ui, "clip:2:0").y();
    assert_eq!(ui.hit(px(5.), gap).unwrap().id, "scrub_area");
    ui.down(px(5.), gap, false, true);
    ui.up(px(5.), gap);
    assert!(ui.pop.menu.is_empty());

    // Range markers and Fit remain rebindable outside the context menu.
    for id in ["mark_in", "mark_out", "fit"] {
        ui.prefs["keys"] = json!({id:"F8"});
        ui.screen.timeline.range = [None, None];
        ui.screen.timeline.zoom = if id == "fit" { 1.25 } else { 1. };
        ui.screen.timeline.scroll = 0.;
        c.render(&mut ui, AREA);
        let clip = point(&ui, "clip:0:0");
        menu(&mut ui, 2.003, clip.y());
        near(ui.time(), if id == "fit" { 1.6 } else { 2. });
        ui.key(27);
        ui.key(0x77);
        finish(&mut ui);
        match id {
            "mark_in" => assert_eq!(ui.screen.timeline.range, [Some(2.), None]),
            "mark_out" => assert_eq!(ui.screen.timeline.range, [None, Some(2.)]),
            _ => assert_eq!(ui.screen.timeline.zoom, 1.),
        }
    }
    let commands = [
        "split",
        "trimLeft",
        "trimRight",
        "copy",
        "duplicate",
        "delete",
        "clear",
        "paste",
    ];
    for id in commands {
        let mut outcomes = Vec::new();
        for by_key in [false, true] {
            ui.screen.timeline.range = if id == "clear" {
                [Some(0.5), None]
            } else {
                [None, None]
            };
            ui.screen.timeline.zoom = 1.;
            ui.screen.timeline.scroll = 0.;
            ui.screen.timeline.selection = vec![(3, 0)];
            ui.prefs["keys"] = json!({id:"F8"});
            c.render(&mut ui, AREA);
            let r = point(&ui, "clip:0:0");
            let before = ui.rev();
            let entries = menu(&mut ui, 2.003, r.y());
            assert!(entries.contains(&id.to_owned()), "{id}: {entries:?}");
            assert_eq!(ui.screen.timeline.selection, [(0, 0)]);
            let hint = ui.pop.menu.iter().find(|(_, op, _)| op == id).unwrap();
            assert!(hint.0.ends_with("\tF8"), "{}", hint.0);
            near(ui.time(), 2.);
            if by_key {
                ui.key(27);
                ui.key(0x77);
                finish(&mut ui);
            } else {
                invoke(&mut ui, id)
            }
            let changed = ui.rev() != before;
            outcomes.push((
                ui.screen.doc["clips"].clone(),
                ui.screen.timeline.range,
                ui.time(),
                ui.screen.timeline.zoom,
                ui.screen.timeline.selection.clone(),
            ));
            if changed {
                assert_eq!(ui.rev(), before + 1);
                ui.run_action("undo", Value::Null);
                finish(&mut ui);
                assert_eq!(ui.rev(), before + 2);
            }
        }
        assert_eq!(outcomes[0], outcomes[1], "menu and shortcut for {id}");
    }
    c.render(&mut ui, AREA);
    let row = point(&ui, "clip:2:0");
    ui.screen.timeline.range = [Some(2.), Some(3.)];
    let entries = menu(&mut ui, 5., row.y());
    assert_eq!(entries, ["paste", "delete", "clear"]);
    assert!(ui.pop.menu[1].0.starts_with("删除区间"));
    ui.key(27);
    ui.screen.timeline.range = [None, None];
    let entries = menu(&mut ui, 2., row.y());
    assert!(entries.contains(&"cue:split".to_owned()) && entries.contains(&"cue:merge".to_owned()));
    ui.key(27);
    ui.shutdown();
}

#[test]
fn subframe_boundaries_advance_both_ways_without_rounding_back_to_the_same_frame() {
    let (mut ui, c) = make();
    let session = {
        let mut lock = ui.host.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let mut doc = e.history.current().to_document();
        doc["Captions"] = json!([{"Start":1.005,"End":2.010,"Text":"Off grid"}]);
        e.commit(mio_core::model::Model::parse(doc).unwrap());
        e.session()
    };
    ui.install(session, false);
    ui.screen.timeline.selection = vec![(2, 0)];
    ui.screen.timeline.zoom = 12.;
    for (from, action, boundaries) in [
        (1., "next_cut", [1.005, 2.010]),
        (121. / 60., "previous_cut", [2.010, 1.005]),
    ] {
        ui.screen.timeline.scroll = 0.;
        ui.screen.clock = from;
        c.render(&mut ui, AREA);
        for at in boundaries {
            ui.run_action(action, Value::Null);
            near(ui.time(), at);
            near(ui.host.preview.snapshot(ui.rev()).unwrap().time, at);
            near(ui.screen.timeline.scroll, at - 0.4);
        }
    }
    ui.shutdown()
}

#[test]
fn zoom_then_context_delete_before_paint_uses_current_clip_and_preserves_overlays() {
    let (mut ui, _) = make();
    let x = px(5.);
    let y = point(&ui, "clip:0:1").y();
    assert_eq!(ui.hit(x, y).unwrap().id, "clip:0:1");
    ui.wheel(2., px(0.), y, 8);
    let cut = px(0.) + (4. * ui.screen.timeline.pps) as f32;
    let tab = ui.hit(cut + 1., y).unwrap();
    assert_eq!(tab.id, "clip:0:1");
    assert_eq!(ui.clip_cursor(Some(&tab), cut + 1.), 1);
    assert_eq!(ui.hit(cut, y).unwrap().id, "scrub_area");
    ui.hits.push(Hit { id: "dismiss".into(), r: AREA, ..Default::default() });
    assert_eq!(ui.hit(x, y).unwrap().id, "dismiss");
    ui.hits.pop();
    ui.hover(x, y);
    assert_eq!(ui.pt.hover, "clip:0:0");
    assert!(menu(&mut ui, 5., y).iter().any(|s| s == "delete"));
    assert_eq!(ui.screen.timeline.selection, [(0, 0)]);
    assert!(!ui.hit(x, y).unwrap().id.starts_with("clip:"));
    invoke(&mut ui, "delete");
    assert_eq!(array(&ui.screen.doc["clips"]).len(), 2);
    near(num(&ui.screen.doc["clips"][0]["inPoint"]), 8.);
    near(num(&ui.screen.doc["clips"][1]["inPoint"]), 24.);
    ui.shutdown()
}

#[test]
fn same_batch_keyboard_menu_tracks_the_focused_clip_and_skips_hidden_items() {
    let (mut ui, _c) = make();
    let old = point(&ui, "clip:0:1");
    ui.pt.focus = "clip:0:2".into();
    ui.wheel(2., px(0.), old.y(), 8);
    assert_eq!(ui.hit(old.x(), old.y()).unwrap().id, "clip:0:0");
    ui.key(93);
    assert!(ui.pop.menu.is_empty());
    ui.pt.focus = "clip:0:1".into();
    ui.key(93);
    assert_eq!(ui.screen.timeline.selection, [(0, 1)]);
    assert_eq!(ui.pt.focus, "clip:0:1");
    invoke(&mut ui, "delete");
    assert_eq!(array(&ui.screen.doc["clips"]).len(), 2);
    near(num(&ui.screen.doc["clips"][0]["inPoint"]), 4.);
    near(num(&ui.screen.doc["clips"][1]["inPoint"]), 24.);
    ui.shutdown()
}

#[test]
fn layer_cut_and_trim_target_last_selection_and_reveal_boundary_at_forty_percent() {
    let (mut ui, c) = make();
    for (id, target) in [("trimLeft", 2.), ("trimRight", 2.), ("split", 2.)] {
        ui.screen.clock = 2.;
        ui.screen.timeline.selection = if id == "split" {
            vec![(2, 0)]
        } else {
            vec![(1, 0), (2, 0)]
        };
        let rev = ui.rev();
        ui.run_action(id, Value::Null);
        finish(&mut ui);
        assert_eq!(ui.rev(), rev + 1);
        near(ui.time(), target);
        let (_, index) = *ui.screen.timeline.selection.last().unwrap();
        if id == "split" {
            near(num(&ui.span(2, index).unwrap()["start"]), 2.);
            near(num(&ui.span(2, index).unwrap()["end"]), 3.25);
        } else {
            let item = ui.span(2, index).unwrap();
            near(
                num(&item[if id == "trimLeft" { "start" } else { "end" }]),
                target,
            );
            near(num(&ui.span(1, 0).unwrap()["start"]), 0.5);
        }
        ui.run_action("undo", Value::Null);
        finish(&mut ui);
    }
    for (direction, at, expected) in [(true, 3.25, 6.), (false, 6., 3.25)] {
        ui.screen.clock = at;
        ui.screen.timeline.selection = vec![(2, 0)];
        ui.screen.timeline.zoom = 12.;
        ui.screen.timeline.scroll = at - 0.1;
        c.render(&mut ui, AREA);
        ui.jump_cut(direction);
        near(ui.time(), expected);
        near(ui.screen.timeline.scroll, expected - 0.4);
    }
    ui.screen.timeline.selection.clear();
    ui.screen.clock = 5.;
    ui.jump_cut(true);
    near(ui.time(), 8.);
    ui.screen.timeline.selection = vec![(0, 2)];
    ui.screen.clock = 2.;
    ui.run_action("trimLeft", Value::Null);
    finish(&mut ui);
    assert_eq!(ui.screen.timeline.selection, [(0, 0)]);
    near(ui.time(), 0.);
    near(ui.duration(), 10.);
    ui.shutdown()
}

#[test]
fn internal_group_paste_reveals_new_layers_and_exit_drops_clipboard() {
    let (mut ui, c) = make();
    ui.screen.timeline.selection = vec![(1, 0), (2, 0)];
    ui.run_action("copy", Value::Null);
    finish(&mut ui);
    assert!(ui.host.clipboard.lock().unwrap().is_some());
    let area = R(0., 0., AREA.2, 215.);
    ui.screen.timeline.zoom = 4.;
    ui.screen.timeline.scroll = 0.;
    ui.screen.clock = 8.001;
    c.render(&mut ui, area);
    ui.run_action("paste", Value::Null);
    finish(&mut ui);
    assert_eq!(ui.screen.timeline.selection.len(), 2);
    near(ui.time(), 8.);
    c.render(&mut ui, area);
    near(ui.screen.timeline.scroll, 8. - 3. * 0.12);
    assert!(ui.screen.timeline.vertical > 0.);
    let (l, i) = *ui.screen.timeline.selection.last().unwrap();
    let r = point(&ui, &format!("clip:{l}:{i}"));
    assert!(r.3 > 0. && r.2 > 0.);
    ui.run_action("undo", Value::Null);
    finish(&mut ui);
    assert!(ui.host.clipboard.lock().unwrap().is_some());
    ui.screen.timeline.selection = vec![(1, 0), (2, 0)];
    ui.run_action("duplicate", Value::Null);
    finish(&mut ui);
    near(ui.time(), 3.25);
    let weak =
        std::sync::Arc::downgrade(&ui.host.clipboard.lock().unwrap().as_ref().unwrap().source);
    crate::shelf::return_home(&ui.host).unwrap();
    assert!(ui.host.clipboard.lock().unwrap().is_none());
    ui.shutdown();
    assert!(weak.upgrade().is_none());
}
