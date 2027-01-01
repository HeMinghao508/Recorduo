use super::*;
fn project(ui: &mut Ui, speed: f64, volume: f64) {
    let session = {
        let mut lock = ui.host.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let mut d = e.history.current().to_document();
        d["SourceDuration"] = json!(36000.);
        d["Clips"] = json!([{"In":0.,"Out":36000.,"Speed":1.}]);
        d["Zooms"] = json!([{"Start":31000.125,"End":31002.125,"Scale":2.},{"Start":31005.025,"End":31007.025,"Scale":1.5}]);
        d["Annotations"] = json!([]);
        d["Captions"] = json!([{"Start":31003.,"End":31003.8,"Text":"Cue"}]);
        d["Audio"] = json!([
           {"Path":"Pulse.wav","In":12.,"Out":225.,"Speed":1.,"Volume":1.,"Start":0.},
           {"Path":"PULSE.wav","In":64012.,"Out":64100.,"Speed":speed,"Volume":volume,"Start":31000.}]);
        e.commit(mio_core::model::Model::parse(d).unwrap());
        e.session()
    };
    ui.install(session, false);
    ui.screen.timeline.zoom = 3000.;
    ui.screen.timeline.scroll = 31000.;
}
#[test]
fn ten_hour_scrub_single_clip_group_anchor_and_one_frame_motion() {
    let (mut ui, c) = make();
    project(&mut ui, 1., 1.);
    c.render(&mut ui, AREA);
    let bar = ui.hits.iter().find(|h| h.id == "t_scroll").unwrap().clone();
    assert_eq!(bar.meta[1], 25.);
    let y = bar.r.y();
    ui.down(bar.r.0 + 270., y, false, false);
    near(ui.screen.timeline.scroll, 9000. - 6.);
    ui.hover(bar.r.0 + 810., y);
    near(ui.screen.timeline.scroll, 27000. - 6.);
    ui.abort();
    let x = bar.r.0 + num(&bar.meta[0]) as f32 + 3.;
    ui.down(x, y, false, false);
    near(ui.screen.timeline.scroll, 31000.);
    ui.hover(x + 16., y);
    near(ui.screen.timeline.scroll, 31000. + 16. * 35988. / 1055.);
    ui.abort();
    near(ui.screen.timeline.scroll, 31000.);
    let video = point(&ui, "clip:0:0");
    let rev = ui.rev();
    ui.down(px(2.), video.y(), false, false);
    assert_eq!(ui.drag(), "scrub");
    ui.hover(px(11.), video.y());
    near(ui.time(), 31011.);
    ui.up(px(11.), video.y());
    assert_eq!(ui.rev(), rev);
    ui.screen.timeline.selection = vec![(1, 0), (1, 1)];
    let second = point(&ui, "clip:1:1");
    ui.down(px(6.), second.y(), false, false);
    ui.hover(px(6.) + 16., second.y());
    ui.drag_items(16., px(6.) + 16., true);
    let anchor = 31005.025_f64;
    near(
        ui.pt.drag,
        ((anchor + 16. / 90.) * 60.).round() / 60. - anchor,
    );
    ui.screen.timeline.scroll += 1.125;
    ui.drag_items(16., px(6.) + 16., true);
    near(
        ui.pt.drag,
        ((anchor + 16. / 90. + 1.125) * 60.).round() / 60. - anchor,
    );
    ui.abort();
    near(ui.screen.timeline.scroll, 31000.);
    ui.screen.timeline.zoom = gestures::zoom_limit(ui.duration(), 60., 1080.);
    ui.screen.timeline.scroll = 31003.;
    ui.screen.timeline.no_snap = true;
    ui.screen.timeline.selection = vec![];
    c.render(&mut ui, AREA);
    let cue = point(&ui, "clip:2:0");
    ui.down(cue.0 + 50., cue.y(), false, false);
    ui.hover(cue.0 + 86., cue.y());
    near(ui.pt.drag, 1. / 60.);
    ui.up(cue.0 + 86., cue.y());
    finish(&mut ui);
    near(num(&ui.span(2, 0).unwrap()["start"]), 31003. + 1. / 60.);
    ui.shutdown();
}
#[test]
fn warp_selected_caption_block_enters_as_ghost_then_rehits_only_after_commit() {
    let (mut ui, c) = make();
    project(&mut ui, 1., 1.);
    // #511 ends a full second before the viewport. Its entire block starts
    // outside, while #512 is the first visible caption and the drag anchor.
    let start = |i: usize| 31000. + 2. * (i as f64 - 512.);
    let session = {
        let mut lock = ui.host.editor.lock().unwrap();
        let editor = lock.as_mut().unwrap();
        let mut doc = editor.history.current().to_document();
        doc["Captions"] = Value::Array((0..1024).map(|i| {
            json!({"Start":start(i),"End":start(i)+1.,"Text":format!("Cue {i}")})
        }).collect());
        editor.commit(mio_core::model::Model::parse(doc).unwrap());
        editor.session()
    };
    ui.install(session, false);
    ui.mouse_modifiers(crate::shell::MOUSE_ALT_PRESENT);
    ui.screen.timeline.no_snap = true;
    c.render(&mut ui, AREA);
    click(&mut ui, "row:2:0");
    let selection: Vec<(usize, usize)> = (0..1024).map(|i| (2, i)).collect();
    assert_eq!(ui.screen.timeline.selection, selection);
    let rev = ui.rev();
    let y = point(&ui, "clip:2:512").y();
    let target = R(px(1.) + 12., y - 8., 64., 16.);
    let blue = |p: &Pixels| p.count(target, |rgb| {
        (rgb & 255) > (rgb >> 16) + 60 && (rgb & 255) > ((rgb >> 8) & 255) + 30
    });
    let gap = |ui: &Ui| {
        assert_eq!(ui.hit(px(1.5), y).unwrap().id, "scrub_area");
        assert!(!ui.hits.iter().any(|h| h.id == "clip:2:511"));
    };
    c.render(&mut ui, AREA);
    gap(&ui);
    assert_eq!(blue(&c.pixels()), 0);
    for cancel in [true, false] {
        ui.down(px(0.5), y, false, false);
        assert_eq!(ui.drag(), "clip:2:512");
        ui.hover(px(3.5), y);
        near(ui.pt.drag, 3.);
        c.render(&mut ui, AREA);
        assert!(blue(&c.pixels()) > 600, "missing translated caption");
        gap(&ui);
        assert_eq!(ui.rev(), rev);
        near(num(&ui.span(2, 511).unwrap()["start"]), start(511));
        if cancel {
            ui.abort(); // WM_CAPTURECHANGED uses this same cancellation path.
            c.render(&mut ui, AREA);
            assert!(ui.drag().is_empty() && !ui.busy);
            assert_eq!(ui.screen.timeline.selection, selection);
            assert_eq!(ui.rev(), rev);
            near(ui.screen.timeline.scroll, 31000.);
            assert_eq!(blue(&c.pixels()), 0);
            gap(&ui);
        } else {
            ui.up(px(3.5), y);
            finish(&mut ui);
        }
    }
    c.render(&mut ui, AREA);
    assert_eq!(ui.rev(), rev + 1);
    assert_eq!(ui.screen.timeline.selection, selection);
    assert_eq!(ui.hit(px(1.5), y).unwrap().id, "clip:2:511");
    assert_eq!(ui.hit(px(3.5), y).unwrap().id, "clip:2:512");
    assert_eq!(ui.hit(px(0.5), y).unwrap().id, "scrub_area");
    assert!(blue(&c.pixels()) > 600);
    {
        let lock = ui.host.editor.lock().unwrap();
        let cues = &lock.as_ref().unwrap().history.current().visual[1];
        assert_eq!(cues.len(), selection.len());
        for (i, cue) in cues.iter().enumerate() {
            near(cue.start, start(i) + 3.);
            near(cue.end, start(i) + 4.);
        }
    }
    ui.shutdown();
}
#[test]
fn duplicate_music_path_survives_many_speed_and_fader_edits_at_hour_seventeen() {
    let (mut ui, c) = make();
    project(&mut ui, 1., 1.);
    let id = ui.screen.timeline.index["music"][1]["id"].as_u64().unwrap();
    ui.screen.timeline.waves.insert(id, vec![0.25; 2600]);
    let original = ui.screen.timeline.waves[&id].as_ptr();
    for (speed, volume) in [(2., 0.5), (0.5, 0.6), (1.25, 0.8), (4., 0.25), (1., 1.)] {
        project(&mut ui, speed, volume);
        let music = &ui.screen.timeline.index["music"];
        assert_eq!(music[0]["id"], id);
        assert_eq!(music[1]["id"], id);
        near(num(&music[1]["speed"]), speed);
        near(num(&music[1]["gain"]), volume);
        near(num(&music[1]["input"]), 64000.);
        near(num(&music[1]["duration"]), 64088.);
        c.render(&mut ui, AREA);
        assert!(point(&ui, "clip:4:1").2 > 1000.);
        let mut pending = vec![];
        ui.screen.timeline.queue_media(|i| {
            pending.push(i);
            true
        });
        assert!(!pending.contains(&id));
        assert_eq!(ui.screen.timeline.waves[&id].as_ptr(), original);
    }
    ui.shutdown();
}
