use super::*;

#[test]
fn saved_order_cannot_move_or_duplicate_the_video_track() {
    let (mut ui, c) = make();
    let video = point(&ui, "row:0:0");
    let rows = [(4, 0), (3, 1), (1, 0), (2, 0), (1, 1), (3, 0)];
    for position in [None, Some(0), Some(3), Some(rows.len())] {
        let mut saved = rows.to_vec();
        if let Some(i) = position {
            saved.insert(i, (0, 0));
            saved.push((0, 0));
        }
        ui.prefs["trackOrder"] = json!(saved);
        ui.screen.timeline.order = Default::default();
        c.render(&mut ui, AREA);
        assert_eq!(point(&ui, "row:0:0"), video);
        assert_eq!(ui.hits.iter().filter(|h| h.id == "row:0:0").count(), 1);
        let mut edge = video.bottom();
        for (i, (lane, row)) in rows.into_iter().enumerate() {
            assert_eq!(ui.screen.timeline.row_at(i), Some((lane, row)));
            let hit = point(&ui, &format!("row:{lane}:{row}"));
            assert_eq!(hit.1, edge);
            edge = hit.bottom();
        }
        assert!(ui.screen.timeline.row_at(rows.len()).is_none());
    }
    click(&mut ui, "row:0:0");
    assert_eq!(ui.screen.timeline.selection, [(0, 0), (0, 1), (0, 2)]);
    ui.mouse_modifiers(8);
    click(&mut ui, "row:0:0");
    assert!(ui.screen.timeline.selection.is_empty());
    ui.shutdown();
}

#[test]
fn vertical_drag_moves_only_the_row_and_round_trips() {
    let (mut ui,c) = make();
    let original = ui.screen.doc.clone();
    let before = ui.time();
    let first = point(&ui,"clip:0:0");
    let caption = point(&ui,"clip:2:0");
    ui.down(caption.x(),caption.y(),false,false);
    ui.hover(caption.x()+1.,first.y());
    assert_eq!(ui.drag(),"row:2:0");
    c.render(&mut ui,AREA);
    ui.up(caption.x()+1.,first.y());
    c.render(&mut ui,AREA);
    assert_eq!(ui.screen.doc,original);
    assert_eq!(ui.time(),before);
    assert_eq!(point(&ui,"clip:0:0"),first);
    let moved = point(&ui,"clip:2:0");
    assert!(first.bottom() <= moved.1 && moved.bottom() <= point(&ui,"clip:1:0").1);
    assert_eq!(ui.hit(moved.x(),moved.y()).unwrap().id,"clip:2:0");

    // Reordering individual overlap rows must not reorder their siblings.
    let sub = point(&ui,"row:3:1");
    let second = point(&ui,"row:1:1");
    ui.down(sub.x(),sub.y(),false,false);
    ui.up(sub.x(),second.y());
    c.render(&mut ui,AREA);
    assert!(point(&ui,"row:1:0").y() < point(&ui,"row:3:1").y());
    assert!(point(&ui,"row:3:1").y() < point(&ui,"row:1:1").y());
    let saved = ui.prefs["trackOrder"].clone();
    let sub = point(&ui,"row:3:1");
    ui.down(sub.x(),sub.y(),false,false);
    ui.hover(sub.x(),moved.y());
    ui.key(27);
    ui.up(sub.x(),moved.y());
    assert_eq!(ui.prefs["trackOrder"],saved);
    let mut restored = LaneState { row_counts:ui.screen.timeline.row_counts,..Default::default() };
    restored.sync_order(&ui.prefs);
    assert_eq!(restored.row_at(0),Some((2,0)));
    assert_eq!(restored.row_at(2),Some((3,1)));

    let video = point(&ui,"row:0:0");
    ui.down(video.x(),video.y(),false,false);
    ui.hover(video.x(),moved.y());
    ui.up(video.x(),moved.y());
    c.render(&mut ui,AREA);
    assert_eq!(ui.prefs["trackOrder"], saved);
    assert_eq!(point(&ui,"clip:0:0"),first);

    // Neither scrolling nor a vertical clip drag may move the pinned row.
    let narrow = R(AREA.0, AREA.1, AREA.2, 216.);
    c.render(&mut ui, narrow);
    ui.screen.timeline.vertical = ui.screen.timeline.limit;
    c.render(&mut ui, narrow);
    let last = point(&ui,"row:4:0");
    assert!(ui.screen.timeline.vertical > 0.);
    assert_eq!(point(&ui, "clip:0:0"), first);
    ui.screen.timeline.selection = vec![(0,0), (0,2)];
    ui.down(first.x(), first.y(), false, false);
    ui.hover(first.x(), last.y());
    assert_ne!(ui.drag(), "row:0:0");
    ui.up(first.x(), last.y());
    assert!(!ui.busy);
    c.render(&mut ui, narrow);
    assert_eq!(point(&ui, "clip:0:0"), first);
    assert_eq!(ui.prefs["trackOrder"], saved);
    assert_eq!(ui.screen.doc["clips"], original["clips"]);
    ui.shutdown();
}
