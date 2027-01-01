use super::*;
use crate::ui::tests::raster::{Raster, isolated};

fn same_pose(a: [f32; 3], b: [f32; 3]) {
    for (actual, expected) in a.into_iter().zip(b) {
        assert!((actual - expected).abs() < 1e-6, "{a:?} vs {b:?}");
    }
}

#[test]
fn repeated_popup_reversals_keep_alpha_scale_and_travel_until_settled() {
    let mut now = Instant::now();
    let mut open = CardMotion::show(None, now, true);
    same_pose(open.sample(now, true, true).0, opening(0.));
    for ms in [11, 23, 53, 79, 120, 150] {
        now += Duration::from_millis(ms);
        let pose = open.sample(now, true, true).0;
        let exit = open.hide(now);
        same_pose(exit.sample(now, false, true).0, pose);
        now += Duration::from_millis(37);
        let (part, moving) = exit.sample(now, false, true);
        assert!(moving && part[0] < pose[0]);
        open = CardMotion::show(Some(exit), now, true);
        same_pose(open.sample(now, true, true).0, part);
        assert!(open.sample(now + Duration::from_millis(1), true, true).0[0] > part[0]);
    }
    now += Duration::from_millis(150);
    assert_eq!(open.sample(now, true, true), ([1., 1., 0.], false));
    let exit = open.hide(now);
    assert_eq!(exit.sample(now, false, false), ([0., 0.985, 0.], false));
    now += Duration::from_millis(100);
    assert!(!exit.sample(now, false, true).1);
    same_pose(CardMotion::show(Some(exit), now, true).sample(now, true, true).0, opening(0.));
    let instant = CardMotion::show(Some(exit), now, false);
    assert_eq!(instant.sample(now, true, true), ([1., 1., 0.], false));
}

#[test]
fn reopening_a_menu_only_resumes_the_same_anchor_and_items_without_highlight() {
    let mut ui = isolated("menu-reversal");
    ui.effects = true;
    ui.hits = vec![Hit { id: "theme".into(), r: R(40., 80., 80., 30.), ..Default::default() }];
    let items = vec![choice("A", "dismiss"), choice("B", "dismiss")];
    let pose = closing([1., 1., 0.], 0.43);
    ui.menu("theme", items.clone());
    for mode in 0..3 {
        ui.dismiss_menu();
        assert!(ui.pop.menu.is_empty() && !ui.pop.exit_menu.is_empty());
        // Freeze at a known exit pose, even on a slow test machine.
        ui.pop.menu_motion = CardMotion { since: Some(Instant::now()+Duration::from_secs(2)), from: pose };
        ui.pt.hover = "menu:1".into();
        ui.pop.menu_focus = true;
        if mode == 1 { ui.hits[0].r.0 += 3.; }
        ui.menu("theme", if mode == 2 { vec![choice("C", "dismiss")] } else { items.clone() });
        same_pose(ui.pop.menu_motion.from, if mode == 0 { pose } else { opening(0.) });
        assert!(ui.pop.exit_menu.is_empty() && !ui.pop.menu_focus && ui.pt.hover.is_empty());
        let r = ui.pop.rect;
        assert_eq!(ui.hit(r.x(), r.1+16.).unwrap().id, "menu:0");
    }
    ui.effects = false;
    ui.cancel();
    assert!(ui.pop.menu.is_empty() && ui.pop.exit_menu.is_empty());
    ui.shutdown();
}

#[test]
fn warp_dialog_enters_as_one_layer_with_stable_edit_and_immediate_controls() {
    use macstyle_ui_native::modal::{BACKDROP_DURATION as DURATION, SIGMA};
    let mut ui = isolated("modal-opacity");
    let raster = Raster::new(912, 520);
    let draw = |ui: &mut Ui, dt: f32| raster.frame(1., false, false, |b| {
        b.dt = dt;
        ui.overlays(b);
        ui.hits = std::mem::take(&mut b.hits);
    });
    let hit = |ui: &Ui, id: &str| ui.hits.iter().find(|h| h.id == id).unwrap().r;
    ui.effects = true;
    ui.prompt("编辑|Edit", "rename", "字", Value::Null);
    ui.pop.entered = Some(Instant::now() + Duration::from_secs(2));
    let first = draw(&mut ui, 0.05);
    assert_eq!(raster.ink.take_modal_blur(), 0.);
    let field = ui.field().unwrap().1;
    let title = hit(&ui, "dialog_title");
    let ok = hit(&ui, "ok");
    assert_eq!(ui.hit(ok.x(), ok.y()).unwrap().id, "ok");
    first.near(title.0+10., title.1+50., Theme::new(false).panel, 115);
    first.near(ok.0+12., ok.y(), Theme::new(false).selected, 115);
    ui.pop.entered = None;
    draw(&mut ui, DURATION / 3.);
    assert!((0.01..SIGMA).contains(&raster.ink.take_modal_blur()));
    let full = draw(&mut ui, DURATION);
    assert_eq!(raster.ink.take_modal_blur(), SIGMA);
    assert_eq!(field, ui.field().unwrap().1);
    assert_eq!(title, hit(&ui, "dialog_title"));
    full.near(ok.0+12., ok.y(), Theme::new(false).selected, 255);
    ui.dialog("unsaved", Value::Null);
    assert!(ui.pop.entered.is_none());
    let replacement = draw(&mut ui, 0.016);
    assert_eq!(raster.ink.take_modal_blur(), SIGMA);
    replacement.near(12., 12., 0, 110);
    ui.key(27);
    assert!(ui.popup().is_empty());
    draw(&mut ui, 0.016);
    assert_eq!(raster.ink.take_modal_blur(), SIGMA);
    assert!(ui.hits.is_empty() && ui.field().is_none());
    draw(&mut ui, DURATION / 3.);
    let halfway = raster.ink.take_modal_blur();
    assert!((0.01..SIGMA).contains(&halfway));
    ui.start_toolbar();
    ui.dialog("unsaved", Value::Null);
    draw(&mut ui, 0.016);
    assert_eq!(raster.ink.take_modal_blur(), halfway);
    draw(&mut ui, 0.016);
    assert!(raster.ink.take_modal_blur() > halfway);
    ui.key(27);
    draw(&mut ui, 0.016);
    assert!(!ui.compact_home() && raster.ink.take_modal_blur() > 0.);
    let clear = raster.frame(1., false, false, |b| {
        b.dt = DURATION;
        b.hit(R(0., 0., 40., 20.), "behind", "", Value::Null);
        ui.overlays(b);
        assert!(ui.compact_home() && b.hits.is_empty() && b.more);
    });
    assert_eq!(raster.ink.take_modal_blur(), 0.);
    clear.near(12., 12., 0, 0);
    ui.shutdown();
}
