use super::*;

#[test]
fn tooltip_waits_400ms_and_restarts_when_hover_changes() {
    let start = Instant::now();
    let first = start + Duration::from_millis(400);
    assert!(!tooltip_due(Some(start), first - Duration::from_nanos(1)));
    assert!(tooltip_due(Some(start), first));
    let next = first - Duration::from_millis(1);
    assert!(!tooltip_due(Some(next), first));
    assert!(tooltip_due(Some(next), next + Duration::from_millis(400)));
    assert!(!tooltip_due(None, first));
}

#[test]
fn project_hover_keeps_paths_private_in_both_views() {
    use crate::ui::tests::raster::{Raster, isolated};
    let mut ui = isolated("project-tooltip");
    ui.start_toolbar();
    ui.lobby.expanded = true;
    ui.effects = false;
    ui.resize(992, 656, 1.);
    ui.lobby.entries = vec![json!({
        "name":"Demo", "path":r"C:\Projects\Demo.recorduo", "missing":true
    })];
    let raster = Raster::new(992, 656);
    let draw = |ui: &mut Ui| raster.ink_frame(1., |ink| { ui.draw(ink, false); });
    for list in [false, true] {
        ui.prefs["historyList"] = json!(list);
        draw(&mut ui);
        for id in ["recent:0", "more:0"] {
            let hit = ui.hits.iter().find(|h| h.id == id).unwrap();
            assert!(ui.current_library_hit(hit));
            ui.pt.x = hit.r.x();
            ui.pt.y = hit.r.y();
            ui.pt.hover = id.into();
            ui.pt.entered = Some(Instant::now());
            let before = draw(&mut ui);
            ui.pt.entered = None;
            let after = draw(&mut ui);
            assert_eq!(before.data == after.data, id == "recent:0", "{id}, list={list}");
        }
    }
    ui.shutdown();
}
