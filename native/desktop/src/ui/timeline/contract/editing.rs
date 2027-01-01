use super::*;

fn stroke(ui: &mut Ui, x: f32, y: f32, dx: f32, dy: f32) {
    ui.down(x, y, false, false);
    ui.hover(x + dx, y + dy);
    ui.up(x + dx, y + dy)
}
#[test]
fn free_layer_follows_trim_and_move_without_a_stationary_copy() {
    let _keys = crate::ui::tests::raster::LocalKeys::clear();
    let (mut ui, c) = make();
    ui.screen.clock = 10.;
    let clip = point(&ui, "clip:3:0");
    let y = clip.y();
    let snap = |c:&Canvas, name:&str| {
        if let Some(dir) = std::env::var_os("MIO_LAYER_PROOF") {
            let data = c.pixels();
            let bytes: Vec<_> = data.data.iter().flat_map(|p|p.to_le_bytes()).collect();
            crate::verify::observe::save(&std::path::PathBuf::from(dir).join(format!("{name}.png")),
                &bytes, AREA.2 as usize, AREA.3 as usize, data.width * 4).unwrap();
        }
    };
    let anchor = ui.stroke().unwrap().head;
    let rev = ui.rev();
    for left in [true, false] {
        let x = if left {clip.0+2.} else {clip.right()-2.};
        ui.hover(x,y);
        ui.down(x,y,false,false);
        ui.hover(x+if left {-45.} else {45.},y);
        c.render(&mut ui, AREA);
        let resized = point(&ui, "clip:3:0");
        assert_eq!(resized.2,clip.2+45.);
        if left {assert_eq!(resized.right(),clip.right())} else {assert_eq!(resized.0,clip.0)}
        assert_eq!(ui.stroke().unwrap().head,anchor);
        assert!(ui.guide().is_some());
        if !left {snap(&c,"trim")}
        ui.abort();
        c.render(&mut ui, AREA);
        assert_eq!(point(&ui,"clip:3:0"),clip);
        near(ui.time(),10.);
    }
    ui.hover(px(1.75),y);
    ui.down(px(1.75),y,false,false);
    ui.hover(px(4.75),y);
    c.render(&mut ui, AREA);
    let moved = point(&ui, "clip:3:0");
    assert_eq!(moved.0,clip.0+270.);
    // Intersecting a translated rectangle rounds both endpoints in DIPs.
    assert!((moved.2-clip.2).abs()<0.001);
    let p=c.pixels();
    assert_eq!(p.rgb(px(1.75),y),p.rgb(px(3.75),y));
    assert_eq!(ui.rev(),rev);
    near(ui.time(),4.75);
    snap(&c,"move");
    ui.up(px(4.75),y);
    c.render(&mut ui,AREA);
    assert_eq!(point(&ui,"clip:3:0"),moved);
    finish(&mut ui);
    assert!(ui.screen.timeline.pending_shift.is_none());
    near(num(&ui.span(3,0).unwrap()["start"]),4.25);
    assert_eq!(ui.rev(),rev+1);
    ui.shutdown();
}

#[test]
fn split_hovered_layer_uses_guide_and_keeps_other_tracks_intact() {
    let (mut ui,c)=make();
    ui.screen.clock=10.;
    let rev=ui.rev();
    let y=point(&ui,"clip:3:0").y();
    ui.hover(px(1.75),y);
    assert!(ui.split_hovered_layer());
    finish(&mut ui);
    c.render(&mut ui,AREA);
    assert_eq!(ui.rev(),rev+1);
    assert_eq!(array(&ui.screen.doc["clips"]).len(),3);
    near(num(&ui.span(3,0).unwrap()["end"]),1.75);
    let (lane,index)=ui.item();
    assert_eq!(lane,3);
    near(num(&ui.span(lane,index).unwrap()["start"]),1.75);
    ui.run_action("undo",Value::Null);
    finish(&mut ui);
    near(num(&ui.span(3,0).unwrap()["end"]),2.25);
    ui.shutdown();
}
#[test]
fn drag_group_reorder_midpoint_body_trim_and_actual_undo_landing() {
    let (mut ui, c) = make();
    let initial = ui.rev();
    let row = point(&ui, "clip:0:0");
    ui.screen.timeline.selection = vec![(0, 0), (0, 1)];
    ui.down(px(1.), row.y(), false, false);
    for (at, slot, guide) in [(9.99, 2, 8.), (10., 3, 12.)] {
        ui.hover(px(at), row.y());
        let g = ui.pt.gesture.as_ref().unwrap();
        assert_eq!(g.slot, Some(slot));
        assert_eq!(g.guide, Some(guide));
        near(ui.pt.drag, at - 1.);
    }
    ui.up(px(10.), row.y());
    finish(&mut ui);
    assert_eq!(ui.rev(), initial + 1);
    assert_eq!(ui.screen.timeline.selection, [(0, 1), (0, 2)]);
    near(ui.time(), 4.);
    assert_eq!(ui.screen.doc["clips"][0]["inPoint"], 24.);
    ui.run_action("undo", Value::Null);
    finish(&mut ui);
    c.render(&mut ui, AREA);
    let zoom = point(&ui, "clip:1:0");
    ui.screen.timeline.selection = vec![(1, 0), (1, 1)];
    stroke(&mut ui, zoom.right() - 1., zoom.y(), 45., 0.);
    finish(&mut ui);
    near(ui.time(), 3.5 - 1. / 60.);
    near(num(&ui.span(1, 1).unwrap()["end"]), 4.5);
    near(num(&ui.span(1, 0).unwrap()["end"]), 3.5);
    ui.run_action("undo", Value::Null);
    finish(&mut ui);
    c.render(&mut ui, AREA);
    ui.screen.timeline.selection = vec![(1, 0), (1, 1)];
    stroke(&mut ui, px(1.), zoom.y(), 90., 0.);
    finish(&mut ui);
    near(ui.time(), 2.);
    near(num(&ui.span(1, 0).unwrap()["start"]), 1.5);
    near(num(&ui.span(1, 1).unwrap()["start"]), 3.);
    ui.shutdown()
}
#[test]
fn marquee_origin_lane_ctrl_toggle_shift_and_scrolled_extent() {
    let (mut ui, c) = make();
    let video = point(&ui, "clip:0:0");
    let zoom = point(&ui, "clip:1:0");
    let caption = point(&ui, "clip:2:0");
    let mark = point(&ui, "clip:3:0");
    ui.screen.clock = 10.;
    let at = (px(1.), zoom.y());
    ui.mouse_modifiers(8);
    stroke(&mut ui, at.0, at.1, 0., 0.);
    assert_eq!(ui.screen.timeline.selection, [(1, 0)]);
    stroke(&mut ui, px(7.5), zoom.y(), 0., 0.);
    assert_eq!(ui.screen.timeline.selection, [(1, 0), (1, 2)]);
    near(ui.time(), 10.);
    stroke(&mut ui, at.0, at.1, 0., 0.);
    assert_eq!(ui.screen.timeline.selection, [(1, 2)]);
    ui.mouse_modifiers(4);
    stroke(&mut ui, at.0, at.1, 0., 0.);
    assert_eq!(ui.screen.timeline.selection, [(1, 2), (1, 1), (1, 0)]);
    ui.mouse_modifiers(0);
    stroke(&mut ui, at.0, at.1, 0., 0.);
    assert_eq!(ui.screen.timeline.selection, [(1, 0)]);
    ui.screen.timeline.selection = vec![(0, 1)];
    ui.mouse_modifiers(8);
    ui.down(px(5.), caption.y(), false, false);
    ui.hover(px(1.), video.y());
    assert!(ui.screen.timeline.selection.contains(&(2, 0)));
    assert!(!ui.screen.timeline.selection.iter().any(|i| i.0 == 0));
    ui.abort();
    assert_eq!(ui.screen.timeline.selection, [(0, 1)]);
    ui.mouse_modifiers(0);
    ui.screen.timeline.zoom = 2.;
    ui.screen.timeline.scroll = 0.;
    c.render(&mut ui, AREA);
    ui.down(px(0.2), caption.y(), false, false);
    ui.hover(px(8.), mark.y());
    ui.screen.timeline.scroll = 5.;
    c.render(&mut ui, AREA);
    ui.hover(px(7.5), mark.y());
    ui.up(px(7.5), mark.y());
    let ids = &ui.screen.timeline.selection;
    for id in [(2, 0), (2, 1), (3, 0)] {
        assert!(ids.contains(&id), "{ids:?}")
    }
    assert!(!ids.iter().any(|i| i.0 < 2));
    ui.shutdown();
}
#[test]
fn seven_pixel_snap_alt_grid_bounds_auto_pan_and_single_frame() {
    let (mut ui, c) = make();
    let zoom = point(&ui, "clip:1:2");
    ui.screen.clock = 6.;
    ui.down(px(7.5), zoom.y(), false, false);
    ui.hover(px(7.5) + 3., zoom.y());
    assert!(!ui.pt.moved);
    assert!(ui.pt.gesture.as_ref().unwrap().guide.is_none());
    assert_eq!(ui.pt.gesture.as_ref().unwrap().snap_targets(), 0);
    ui.hover(px(7.5) + 7., zoom.y());
    assert!(ui.pt.moved);
    assert!(ui.pt.gesture.as_ref().unwrap().snap_targets() > 3);
    // Both ends tie at exactly 7 DIP. The second edge wins, as in SnapDelta.
    ui.drag_items(-83., px(7.5) - 83., false);
    near(ui.pt.drag, -1.);
    assert_eq!(ui.pt.gesture.as_ref().unwrap().guide, Some(8.));
    ui.drag_items(-83., px(7.5) - 83., true);
    near(ui.pt.drag, -55. / 60.);
    assert_eq!(ui.pt.gesture.as_ref().unwrap().guide, None);
    ui.drag_items(-82.9, px(7.5) - 82.9, false);
    assert_eq!(ui.pt.gesture.as_ref().unwrap().guide, None);
    ui.abort();
    let zoom = point(&ui, "clip:1:0");
    ui.down(zoom.right() - 1., zoom.y(), false, false);
    ui.drag_items(-270., zoom.right() - 271., false);
    near(ui.pt.drag, -2.46);
    assert_eq!(ui.pt.gesture.as_ref().unwrap().guide, None);
    ui.abort();
    ui.screen.timeline.zoom = 2.;
    c.render(&mut ui, AREA);
    let rail = ui.screen.timeline.rail;
    let x = rail.right() + 100.;
    ui.down(rail.x(), rail.y(), false, false);
    ui.hover(x, rail.y());
    let start = Instant::now();
    for (ms, steps) in [(0, 0), (23, 0), (24, 1), (47, 1), (48, 2), (150, 3)] {
        ui.pan_tick(start + Duration::from_millis(ms));
        near(ui.screen.timeline.scroll, steps as f64 * 42. / 180.);
    }
    ui.hover(rail.x(), rail.y());
    ui.pan_tick(start + Duration::from_millis(180));
    assert!(ui.screen.timeline.pan_at.is_none());
    ui.abort();
    near(ui.screen.timeline.scroll, 0.);
    let start = 11. + 59. / 60.;
    assert_eq!(gap(&ui.screen.doc, start, 12., 60.), Some(12.));
    assert!(gap(&ui.screen.doc, start + 0.001, 12., 60.).is_none());
    ui.shutdown();
}
