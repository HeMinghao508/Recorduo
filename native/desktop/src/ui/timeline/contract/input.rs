use super::*;

#[test]
fn packed_heights_roundtrip_compact_dividers_and_cancel() {
    let (mut ui, c) = make();
    assert_eq!(ui.screen.timeline.row_counts, [1, 2, 1, 2, 1]);
    assert_eq!(point(&ui, "row:1:0").3, 42.);
    assert_eq!(point(&ui, "row:3:1").3, 30.);
    let range = [Some(1.), Some(1.5)];
    ui.screen.timeline.range = range;
    let title = point(&ui, "row:0:0");
    assert_eq!((title.0, title.2), (0., 14.));
    let divider = point(&ui, "row_size:0:0");
    assert_eq!((divider.0, divider.2), (title.0, title.2));
    assert!((divider.3 - 10.).abs() < 0.001);
    let y = title.bottom();
    for delta in [-5., -4., 0., 4., 5.] {
        assert_eq!(
            ui.hit(title.x(), y + delta).unwrap().id,
            "row_size:0:0",
            "delta {delta}"
        )
    }
    for (id, pixels, expected) in [("0:0", 120., 116.), ("1:1", -99., 24.), ("3:1", 130., 144.)] {
        let h = point(&ui, &format!("row_size:{id}"));
        ui.down(h.x(), h.y(), false, false);
        ui.hover(h.x(), h.y() + pixels);
        ui.up(h.x(), h.y() + pixels);
        assert_eq!(ui.prefs["rows"][id], expected);
        c.render(&mut ui, AREA);
    }
    let grip = point(&ui, "row_size:1:0");
    ui.down(grip.x(), grip.y(), false, false);
    ui.hover(grip.x(), grip.y() + 25.);
    assert_eq!(ui.screen.timeline.row_height(&ui.prefs, 1, 0), 67.);
    ui.abort();
    assert_eq!(ui.screen.timeline.row_height(&ui.prefs, 1, 0), 42.);
    assert_eq!(ui.screen.timeline.range, range);
    ui.run_action("track_mode", json!(true));
    c.render(&mut ui, AREA);
    let grip = point(&ui, "row_size:compact");
    ui.down(grip.x(), grip.y(), false, false);
    ui.up(grip.x(), grip.y() + 18.);
    assert_eq!(ui.prefs["rows"]["compact"], 52.);
    let root = ui.host.profile();
    crate::store::remember_ui(&root, &ui.prefs).unwrap();
    let prefs = crate::store::ui_settings(&root);
    let rows = LaneState::default();
    for (l, i, height) in [
        (0, 0, 116.),
        (1, 0, 42.),
        (1, 1, 24.),
        (3, 0, 30.),
        (3, 1, 144.),
    ] {
        assert_eq!(rows.row_height(&prefs, l, i), height)
    }
    assert_eq!(ui.screen.timeline.row_height(&prefs, 0, 0), 52.);
    ui.down(grip.x(), grip.y(), true, false);
    assert_eq!(ui.screen.timeline.row_height(&ui.prefs, 0, 0), 34.);
    assert_eq!(ui.prefs["rows"]["0:0"], 116.);
    for width in [719., 720., AREA.2] {
        c.render(&mut ui, R(0., 0., width, 440.));
        assert_eq!(ui.screen.timeline.tracks.0, 14.);
        assert_eq!(ui.screen.timeline.tracks.right(), width - 13.);
        assert_eq!(ui.screen.timeline.rail.3, 30.);
    }
    ui.shutdown()
}

#[test]
fn wheel_multistep_and_thumb_grab_with_pan_and_pinned_video() {
    let (mut ui, c) = make();
    ui.screen.timeline.zoom = 3.;
    ui.prefs["rows"] = json!({"1:0":130,"1:1":30,"3:0":144});
    let area = R(0., 0., AREA.2, 236.);
    c.render(&mut ui, area);
    let top = point(&ui, "clip:0:0");
    let r = ui.screen.timeline.scroll_area;
    let page = r.3 - 8.;
    for expected in [page, 130., 160.] {
        ui.wheel(-1., r.x(), r.y(), 0);
        near(ui.screen.timeline.vertical as f64, expected as f64);
        c.render(&mut ui, area);
        assert_eq!(point(&ui, "clip:0:0"), top);
    }
    ui.wheel(-2., r.x(), r.y(), 0);
    near(
        ui.screen.timeline.vertical as f64,
        (160. + 2. * page).min(ui.screen.timeline.limit) as f64,
    );
    ui.screen.timeline.vertical = 0.;
    ui.wheel(-0.25, r.x(), r.y(), 0);
    near(ui.screen.timeline.vertical as f64, page as f64);
    ui.wheel(-1., r.x(), r.y(), 4);
    near(ui.screen.timeline.scroll, 0.42);
    ui.screen.timeline.vertical = 100.;
    ui.transport("play", false);
    assert!(ui.playing());
    assert!(ui.middle_down(r.x(), r.y()));
    assert!(!ui.playing());
    ui.hover(r.x() - 270., r.y() - 25.);
    near(ui.screen.timeline.scroll, 1.42);
    assert_eq!(ui.screen.timeline.vertical, 125.);
    ui.up(r.x() - 270., r.y() - 25.);
    c.render(&mut ui, area);
    for id in ["t_scroll", "v_scroll"] {
        let h = ui.hits.iter().find(|h| h.id == id).unwrap().clone();
        let vert = id == "v_scroll";
        let max = if vert {
            ui.screen.timeline.limit as f64
        } else {
            8.
        };
        let [a, size, travel] = std::array::from_fn(|i| num(&h.meta[i]) as f32);
        let before = if vert {
            ui.screen.timeline.vertical as f64
        } else {
            ui.screen.timeline.scroll
        };
        let (x, y) = if vert {
            (h.r.x(), h.r.1 + a + size * 0.25)
        } else {
            (h.r.0 + a + size * 0.25, h.r.y())
        };
        ui.transport("play", false);
        assert!(ui.playing());
        ui.down(x, y, false, false);
        assert!(!ui.playing());
        near(if vert { ui.screen.timeline.vertical as f64 } else { ui.screen.timeline.scroll }, before);
        let (u, v) = if vert {
            (x, y + travel * 0.25)
        } else {
            (x + travel * 0.25, y)
        };
        ui.hover(u, v);
        ui.up(u, v);
        let after = if vert {
            ui.screen.timeline.vertical as f64
        } else {
            ui.screen.timeline.scroll
        };
        assert!(
            (after - before - max * 0.25).abs() < 0.0001,
            "{id}: {before} {after}, {max}"
        );
        let (u, v) = if vert {
            (x, h.r.1 + 1.)
        } else {
            (h.r.0 + 1., y)
        };
        ui.down(u, v, false, false);
        ui.up(u, v);
        near(
            if vert {
                ui.screen.timeline.vertical as f64
            } else {
                ui.screen.timeline.scroll
            },
            0.,
        );
    }
    ui.shutdown()
}

#[test]
fn same_batch_row_grip_vertical_thumb_and_fit_edge_use_live_geometry() {
    let (mut ui, c) = make();
    let area = R(0., 0., AREA.2, 236.);
    c.render(&mut ui, area);
    let edge = area.bottom() - 9.;
    let x = px(3.);
    assert!(ui.hit(x, edge).is_none());
    ui.wheel(2., px(0.), edge, 8);
    let bar = ui.hit(x, edge).unwrap();
    assert_eq!(bar.id, "t_scroll");
    c.render(&mut ui, area);
    let actual = ui.hit(x, edge).unwrap();
    assert_eq!((bar.r, bar.meta), (actual.r, actual.meta));
    let vertical = point(&ui, "v_scroll");
    let top = vertical.1;
    let gutter = point(&ui, "row:1:0").x();
    ui.wheel(-2., x, top + 15., 0);
    assert_eq!(ui.screen.timeline.vertical, 84.);
    let row = ui.hit(gutter, top + 15.).unwrap();
    let grip = ui.hit(gutter, top + 31.).unwrap();
    assert_eq!(row.id, "row:2:0");
    assert_eq!(grip.id, "row_size:2:0");
    let thumb = ui.hit(vertical.x(), top + 34.).unwrap();
    assert_eq!(thumb.id, "v_scroll");
    ui.down(vertical.x(), top + 34., false, false);
    assert_eq!(ui.drag(), "v_scroll");
    assert_eq!(ui.screen.timeline.vertical, 84.);
    ui.up(vertical.x(), top + 34.);
    c.render(&mut ui, area);
    for h in [row, grip, thumb] {
        let actual = ui.hit(h.r.x(), h.r.y()).unwrap();
        assert_eq!((h.id, h.r, h.meta), (actual.id, actual.r, actual.meta));
    }
    ui.zoom(0., x);
    assert!(ui.hit(x, edge).is_none());
    ui.shutdown()
}

#[test]
fn same_batch_row_and_horizontal_scroll_match_the_next_render_and_keep_video_pinned() {
    let (mut ui, c) = make();
    ui.screen.timeline.zoom = 2.;
    let area = R(0., 0., AREA.2, 236.);
    c.render(&mut ui, area);
    let x = px(5.);
    let y = point(&ui, "clip:1:0").y();
    let video_y = point(&ui, "clip:0:0").y();
    assert_eq!(ui.hit(x, y).unwrap().id, "clip:1:0");
    for (steps, mods, expected) in [
        (-1., 0, "clip:1:1"), (-1., 0, "clip:2:0"),
        (-2., 4, "scrub_area"), (2., 0, "zoom_gap"),
    ] {
        ui.wheel(steps, x, y, mods);
        let current = ui.hit(x, y).unwrap();
        assert_eq!(current.id, expected);
        assert_eq!(ui.hit(x, video_y).unwrap().id, "clip:0:0");
        c.render(&mut ui, area);
        let next = ui.hit(x, y).unwrap();
        assert_eq!((current.id, current.r, current.meta), (next.id, next.r, next.meta));
    }
    ui.shutdown();
}

#[test]
fn pointer_radius_click_through_head_drag_and_handle_priority() {
    let (mut ui, c) = make();
    let r = point(&ui, "clip:0:1");
    ui.screen.clock = 6.;
    ui.screen.timeline.selection = vec![(1, 1)];
    let rev = ui.rev();
    ui.down(px(6.), r.y(), false, false);
    assert_eq!(ui.drag(), "scrub");
    ui.up(px(6.), r.y());
    assert_eq!(ui.screen.timeline.selection, [(0, 1)]);
    ui.screen.timeline.selection = vec![(1, 1)];
    ui.down(px(6.) + 3., r.y(), false, false);
    ui.hover(px(6.) + 5., r.y() + 2.);
    assert!(!ui.pt.moved);
    ui.hover(px(6.) + 5.5, r.y() + 2.);
    assert!(ui.pt.moved);
    ui.up(px(6.5), r.y());
    near(ui.time(), 6.5);
    assert_eq!(ui.screen.timeline.selection, [(1, 1)]);
    ui.screen.clock = 4.;
    ui.down(r.0 + 1., r.y(), false, false);
    assert_eq!(ui.drag(), "clip:0:1");
    assert_eq!(ui.pt.st["grip"], "left");
    ui.abort();
    assert_eq!(ui.screen.timeline.selection, [(1, 1)]);
    near(ui.time(), 4.);
    ui.down(px(4.5), r.y(), false, false);
    ui.up(px(4.5), r.y());
    near(ui.time(), 4.5);
    assert_eq!(ui.screen.timeline.selection, [(0, 1)]);
    c.render(&mut ui, AREA);
    let item = ui.hit(px(4.5), r.y()).unwrap();
    assert_eq!(ui.clip_cursor(Some(&item), px(4.5)), 1);
    assert_eq!(ui.clip_cursor(Some(&item), px(4.8)), 3);
    assert_eq!(ui.clip_cursor(Some(&item), r.0 + 0.5), 1);
    assert_eq!(ui.rev(), rev);
    ui.shutdown()
}

#[test]
fn bidirectional_shift_marks_single_end_and_ripple_then_undo() {
    let (mut ui, c) = make();
    let y = ui.screen.timeline.rail.y();
    for (a, b) in [(4., 8.), (8., 4.)] {
        ui.mouse_modifiers(4);
        ui.down(px(a), y, false, false);
        ui.up(px(b), y);
        assert_eq!(ui.screen.timeline.range, [Some(4.), Some(8.)]);
        near(ui.time(), b);
    }
    ui.mouse_modifiers(0);
    ui.down(px(4.) + 4.5, y, false, false);
    ui.hover(px(5.), y);
    ui.up(px(5.), y);
    assert_eq!(ui.screen.timeline.range, [Some(5.), Some(8.)]);
    ui.down(px(5.) + 5., y, false, false);
    assert_eq!(ui.drag(), "scrub");
    ui.abort();
    ui.down(px(8.), y, false, false);
    ui.up(px(3.), y);
    assert_eq!(ui.screen.timeline.range, [Some(3.), Some(5.)]);
    let rev = ui.rev();
    ui.run_action("delete", Value::Null);
    finish(&mut ui);
    assert_eq!(ui.rev(), rev + 1);
    near(ui.time(), 3.);
    near(ui.duration(), 10.);
    assert_eq!(ui.screen.timeline.range, [None, None]);
    ui.screen.clock = 6.;
    ui.mark_range(1);
    ui.screen.clock = 7.;
    ui.mark_range(0);
    assert_eq!(ui.screen.timeline.range, [Some(7.), None]);
    ui.screen.clock = 7.;
    ui.mark_range(1);
    assert_eq!(ui.screen.timeline.range, [None, Some(7.)]);
    ui.run_action("undo", Value::Null);
    finish(&mut ui);
    c.render(&mut ui, AREA);
    near(ui.duration(), 12.);
    assert_eq!(ui.screen.timeline.range, [None, None]);
    ui.shutdown();
}
