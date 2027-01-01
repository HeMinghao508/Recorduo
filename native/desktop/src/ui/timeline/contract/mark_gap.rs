use super::*;

#[test]
fn mark_gap_plus_is_row_local_and_inserts_one_undoable_annotation() {
    let keys = crate::ui::tests::raster::LocalKeys::clear();
    let (mut ui, canvas) = make();
    let session = {
        let mut lock = ui.host.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let mut d = e.history.current().to_document();
        // Deliberately out of order. The middle item is on the next visual row.
        d["Annotations"] = json!([
            {"Kind":"blur","Start":4.,"End":5.},
            {"Kind":"rect","Start":1.,"End":2.},
            {"Kind":"ellipse","Start":1.5,"End":3.5},
            {"Kind":"arrow","Start":5.1,"End":6.}
        ]);
        e.commit(mio_core::model::Model::parse(d).unwrap());
        e.session()
    };
    ui.install(session, false);
    ui.screen.clock = 10.;
    canvas.render(&mut ui, AREA);
    let y = point(&ui, "clip:3:1").y();
    let x = px(3.);
    let rev = ui.rev();
    assert!(ui.mark_gap_at(x, point(&ui, "clip:3:2").y()).is_none());
    assert!(ui.mark_gap_at(px(5.05), y).is_none());
    assert!(ui.mark_gap_at(px(7.), y).is_none());
    let before = canvas.pixels().rgb(x, y);
    ui.hover(x, y);
    canvas.render(&mut ui, AREA);
    assert!(ui.mark_gap_at(x, y).is_some_and(|(_, plus)| plus));
    assert_ne!(before, canvas.pixels().rgb(x, y));
    if let Some(dir) = std::env::var_os("MIO_LAYER_PROOF") {
        let data = canvas.pixels();
        let bytes: Vec<_> = data.data.iter().flat_map(|p| p.to_le_bytes()).collect();
        crate::verify::observe::save(&std::path::PathBuf::from(dir).join("gap.png"), &bytes,
            AREA.2 as usize, AREA.3 as usize, data.width * 4).unwrap();
    }
    keys.set(&[18]);
    ui.down(x, y, false, false);
    ui.up(x, y);
    keys.set(&[]);
    ui.hover(x - 32., y);
    ui.down(x - 32., y, false, false);
    ui.up(x - 32., y);
    finish(&mut ui);
    assert_eq!(ui.rev(), rev);
    ui.hover(x, y);
    canvas.render(&mut ui, AREA);
    ui.down(x, y, false, false);
    ui.up(x, y);
    finish(&mut ui);
    assert_eq!(ui.rev(), rev + 1);
    assert_eq!(ui.screen.timeline.selection, [(3, 4)]);
    let mark = ui.span(3, 4).unwrap();
    near(num(&mark["start"]), 2.);
    near(num(&mark["end"]), 4.);
    assert_eq!(mark["label"], ui.span(3, 1).unwrap()["label"]);
    ui.run_action("undo", Value::Null);
    finish(&mut ui);
    assert!(ui.span(3, 4).is_none());
    ui.shutdown();
}
