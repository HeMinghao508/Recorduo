use super::*;
use crate::ui::navigation::{chord, command};

fn send(ui: &mut Ui, keys: &mut Keyboard, mods: &[usize], vk: u32) {
    keys.modifiers(mods);
    ui.key(vk);
    keys.modifiers(&[]);
}
#[test]
fn editor_shortcut_aliases_repeat_undo_clear_override_and_fast_zoom_anchor() {
    let mut keys = Keyboard::isolated();
    let mut ui = fixture("alias");
    let screen = Surface::new(1200, 960);
    screen.draw_surface(&mut ui, 1., true);
    ui.screen.clock = 1.;
    let rev = ui.rev();
    send(&mut ui, &mut keys, &[17], 66);
    settle(&mut ui);
    assert_eq!(ui.rev(), rev + 1);
    send(&mut ui, &mut keys, &[17], 90);
    settle(&mut ui);
    assert_eq!(array(&ui.screen.doc["clips"]).len(), 4);
    send(&mut ui, &mut keys, &[17, 16], 90);
    settle(&mut ui);
    assert_eq!(array(&ui.screen.doc["clips"]).len(), 5);
    ui.prefs["keys"]["redo"] = "F6".into();
    send(&mut ui, &mut keys, &[17], 90);
    settle(&mut ui);
    send(&mut ui, &mut keys, &[17, 16], 90);
    assert!(!ui.busy);
    assert_eq!(array(&ui.screen.doc["clips"]).len(), 4);
    ui.key(117);
    settle(&mut ui);
    assert_eq!(array(&ui.screen.doc["clips"]).len(), 5);
    ui.prefs["keys"]["redo"] = "Ctrl+Y".into();
    ui.prefs["keys"]["tool:ellipse"] = "Ctrl+Shift+Z".into();
    send(&mut ui, &mut keys, &[17, 16], 90);
    assert_eq!(ui.screen.tool, "ellipse");
    ui.key(27);
    let rev = ui.rev();
    ui.prefs["keys"]["clear"] = "".into();
    ui.screen.timeline.range = [Some(1.), Some(2.)];
    ui.key(27);
    assert_eq!(ui.screen.timeline.range, [Some(1.), Some(2.)]);
    ui.prefs["keys"]["clear"] = "F8".into();
    ui.key(119);
    assert_eq!(ui.screen.timeline.range, [None, None]);
    screen.draw_surface(&mut ui, 1., true);
    let r = ui.screen.timeline.tracks;
    ui.hover(r.x(), r.y());
    ui.key(70);
    keys.shift(true);
    assert!(ui.command_repeats(187));
    for _ in 0..4 {
        ui.key(187)
    }
    keys.shift(false);
    near(ui.screen.timeline.zoom, 1.5_f64.powi(4));
    ui.key(189);
    near(ui.screen.timeline.zoom, 1.5_f64.powi(3));
    ui.prefs["keys"]["tool:rect"] = "Shift+=".into();
    keys.shift(true);
    assert!(!ui.command_repeats(187));
    ui.key(187);
    keys.shift(false);
    assert_eq!(ui.screen.tool, "rect");
    assert_eq!(ui.rev(), rev);
    ui.shutdown();
}
#[test]
fn file_commands_home_scope_and_menu_entry_busy_gesture_priority() {
    let mut keys = Keyboard::isolated();
    let mut ui = fixture("key-priority");
    let screen = Surface::new(1120, 960);
    for (key, shift, id) in [
        (79, false, "open"),
        (83, false, "save"),
        (83, true, "save_as"),
        (69, false, "export"),
    ] {
        let value = chord(key, true, false, shift);
        assert_eq!(command(&ui.prefs["keys"], &value, true), Some(id));
        assert_eq!(
            command(&ui.prefs["keys"], &value, false),
            (id == "open").then_some(id)
        );
    }
    for (id, key) in [
        ("split", "Ctrl+B"),
        ("delete", "Delete"),
        ("duplicate", "Ctrl+D"),
        ("copy", "Ctrl+C"),
        ("paste", "Ctrl+V"),
        ("select_all", "Ctrl+A"),
        ("trimLeft", "Q"),
        ("trimRight", "W"),
        ("mark_in", "I"),
        ("mark_out", "O"),
        ("tool:arrow", "A"),
        ("add_zoom", "Z"),
    ] {
        assert_eq!(command(&ui.prefs["keys"], key, true), Some(id));
        assert_eq!(command(&ui.prefs["keys"], key, false), None);
    }
    let before = ui.rev();
    ui.busy = true;
    ui.key(65);
    ui.busy = false;
    assert!(ui.screen.tool.is_empty());
    ui.run_action("stage_menu", Value::Null);
    send(&mut ui, &mut keys, &[17], 66);
    assert!(!ui.busy && !ui.pop.menu.is_empty());
    ui.key(27);
    ui.prompt("test", "edit_mark", "输入草稿", Value::Null);
    for k in [65, 229, 231, 90] {
        ui.key(k)
    }
    send(&mut ui, &mut keys, &[17], 66);
    assert_eq!(ui.popup(), "input");
    assert!(!ui.busy);
    assert!(ui.screen.tool.is_empty());
    ui.key(27);
    ui.pt.focus.clear();
    ui.key(65);
    screen.draw_surface(&mut ui, 1., true);
    let stage = hit(&ui, "stage").r;
    ui.down(stage.x(), stage.y(), false, false);
    assert_eq!(ui.drag(), "stage");
    send(&mut ui, &mut keys, &[17], 66);
    assert!(!ui.busy);
    ui.key(27);
    assert!(ui.drag().is_empty() && ui.screen.tool.is_empty());
    assert_eq!(ui.rev(), before);
    ui.shutdown();
}
#[test]
fn bindings_reject_reserved_and_conflict_cancel_reset_persist_and_update_hints() {
    let mut keys = Keyboard::isolated();
    let mut ui = fixture("key-edit");
    let s = Surface::new(1420, 1060);
    ui.prefs["keys"] = json!({"play":"F6","tool:arrow":"Ctrl+F7"});
    let old = ui.prefs["keys"].clone();
    ui.run_action("keys_dialog", Value::Null);
    s.draw(&mut ui, 1.);
    click(&mut ui, "bind:play");
    assert_eq!(ui.pop.action, "play");
    for (mods, key) in [
        (vec![], 16),
        (vec![], 20),
        (vec![], 9),
        (vec![], 93),
        (vec![], 229),
        (vec![], 231),
        (vec![18], 115),
        (vec![18], 32),
        (vec![16], 121),
        (vec![91], 65),
    ] {
        send(&mut ui, &mut keys, &mods, key);
        assert_eq!(ui.pop.action, "play");
        assert_eq!(ui.pop.form["play"], "F6");
    }
    send(&mut ui, &mut keys, &[17], 66);
    assert_eq!(ui.pop.action, "play");
    assert!(ui.pop.input.contains("Ctrl+B") && ui.pop.input.contains("分割"));
    send(&mut ui, &mut keys, &[16,17], 90);
    assert!(ui.pop.input.contains("Ctrl+Shift+Z") && ui.pop.input.contains("重做"));
    assert_eq!(ui.pop.form["play"], "F6");
    ui.key(27);
    assert!(ui.pop.input.is_empty());
    assert_eq!(ui.popup(), "keys");
    assert!(!ui.listening_for_shortcut());
    click(&mut ui, "key_reset");
    ui.key(27);
    assert_eq!(ui.prefs["keys"], old);
    ui.run_action("keys_dialog", Value::Null);
    s.draw(&mut ui, 1.);
    click(&mut ui, "key_reset");
    click(&mut ui, "bind:play");
    ui.key(117);
    assert_eq!(ui.pop.form["play"], "F6");
    for _ in 0..3 {
        click(&mut ui, "page_next");
        s.draw(&mut ui, 1.)
    }
    click(&mut ui, "unbind:add_zoom");
    click(&mut ui, "bind:tool:arrow");
    send(&mut ui, &mut keys, &[16, 17], 118);
    click(&mut ui, "ok");
    assert_eq!(
        ui.prefs["keys"],
        json!({"play":"F6","add_zoom":"","tool:arrow":"Ctrl+Shift+F7"})
    );
    assert_eq!(ui.shortcut("next"), "Right");
    assert_eq!(ui.shortcut("add_zoom"), "");
    ui.resize(1350, 910, 1.);
    s.draw_surface(&mut ui, 1., true);
    assert!(!has(&ui, "rail_tool:arrow"));
    click(&mut ui, "rail_marks");
    s.draw_surface(&mut ui, 1., true);
    assert!(hit(&ui, "rail_tool:arrow").tip.ends_with("Ctrl+Shift+F7"));
    ui.run_action("add", Value::Null);
    assert!(
        ui.pop
            .menu
            .iter()
            .find(|x| x.1 == "tool:arrow")
            .unwrap()
            .0
            .ends_with("\tCtrl+Shift+F7")
    );
    assert!(!ui.pop.menu[0].0.contains('\t'));
    ui.key(27);
    std::fs::create_dir_all(ui.host.profile()).unwrap();
    crate::store::remember_ui(&ui.host.profile(), &ui.prefs).unwrap();
    let saved = crate::store::ui_settings(&ui.host.profile());
    assert_eq!(saved["keys"], ui.prefs["keys"]);
    ui.shutdown();
}
