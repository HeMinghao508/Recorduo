use super::*;

fn isolated() -> Ui {
    let dir = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(dir.parent().unwrap()).unwrap();
    let (host, _) = crate::captions::test_files::generated_project();
    let doc = host.editor.lock().unwrap().as_ref().unwrap().session();
    let mut ui = Ui::new(host).unwrap();
    ui.screen.doc = doc;
    ui.screen.right = Dock {
        page: "motion".into(),
        width: 301.,
        amount: 1.,
        y: 71.,
        ..Default::default()
    };
    ui
}

fn open(ui: &mut Ui) {
    let mut rows = vec![json!({"name":"默认","key":"Starter"})];
    for i in 1..21 {
        rows.push(json!({"name":format!("Custom {i}"),"key":format!("All{i}")}));
    }
    let area = bounds(ui.w, ui.h, rows.len());
    let values = json!({"name":"New","key":"All21","rows":rows});
    let max = 56. * 21. - preset_list(area).3;
    let card = Dock {
        area,
        max,
        page: "presets".into(),
        values,
        opacity: 1.,
        ..Default::default()
    };
    park(&mut ui.screen.right, card);
    ui.pt.focus = "preset_save".into();
}

#[test]
fn tab_cycles_entire_virtual_list_with_nested_rename_and_confirmation() {
    let mut ui = isolated();
    open(&mut ui);
    assert!(ui.preset_tab(true));
    assert_eq!(ui.pt.focus, "preset:delete:20");
    assert!(ui.screen.right.y > 700.);
    assert!(ui.preset_tab(false));
    assert_eq!(ui.pt.focus, "preset_save");
    let mut visited = std::collections::HashSet::new();
    for _ in 0..(2 + 5 * 21) {
        assert!(visited.insert(ui.pt.focus.clone()));
        assert!(ui.preset_tab(false));
    }
    assert_eq!(ui.pt.focus, "preset_save");
    assert!(visited.contains("preset:apply:0"));
    assert!(visited.contains("preset:default:0"));
    assert!(visited.contains("preset:delete:0"));
    assert!(visited.contains("preset:rename:20"));
    ui.preset_tab(true);
    ui.preset_tab(true);
    ui.key(113);
    assert!(ui.pop.dialog == "input" && ui.pop.action == "preset_name");
    ui.input("Draft".into());
    for back in [false, true] {
        assert!(ui.preset_entry_tab(back));
        assert_eq!(ui.pt.focus, if back { "ok" } else { "cancel" });
        assert!(ui.preset_tab(back));
        assert_eq!(ui.pt.focus, if back { "cancel" } else { "ok" });
        assert!(ui.preset_tab(back));
        assert!(ui.pt.focus.is_empty());
        assert_eq!(ui.pop.input, "Draft");
    }
    ui.key(27);
    assert_eq!(ui.pt.focus, "preset:apply:20");
    assert_eq!(ui.screen.right.values["rows"][20]["name"], "Custom 20");
    ui.key(46);
    assert_eq!(ui.pt.focus, "preset:confirm:20");
    ui.preset_tab(false);
    assert_eq!(ui.pt.focus, "preset:cancel:20");
    ui.preset_tab(true);
    assert_eq!(ui.pt.focus, "preset:confirm:20");
    ui.key(27);
    assert_eq!(ui.pt.focus, "preset:apply:20");
    ui.key(27);
    assert_eq!(ui.pt.focus, "panel:presets");
    assert_eq!(ui.screen.right.page, "motion");
    ui.shutdown();
}

#[test]
fn draft_survives_tab_and_resize_retires_nested_editor_only_on_change() {
    let mut ui = isolated();
    ui.open_presets();
    assert_eq!(ui.pt.focus, "preset_save");
    ui.run_action("preset_save", Value::Null);
    ui.input("Temporary".into());
    assert!(ui.preset_entry_tab(false));
    assert_eq!(ui.pt.focus, "preset:add:0");
    assert_eq!(ui.screen.right.values["draft"], "Temporary");
    ui.run_action("preset_save", Value::Null);
    assert_eq!(ui.pop.input, "Temporary");
    ui.resize(912, 520, 1.);
    assert!(ui.creating_preset());
    ui.resize(1280, 720, 1.25);
    assert!(ui.field().is_none() && ui.pop.dialog.is_empty() && ui.pop.input.is_empty());
    assert!(ui.screen.right.presets.is_none());
    assert_eq!(ui.pt.focus, "panel:presets");
    assert_eq!(ui.screen.right.page, "motion");
    ui.shutdown();
}

#[test]
fn inactive_and_removed_anchor_release_hits_and_gestures_for_120_cycles() {
    let mut ui = isolated();
    for i in 0..120 {
        ui.effects = i % 4 < 2;
        open(&mut ui);
        let r = preset_list(ui.screen.right.area);
        ui.hits = vec![
            Hit {
                id: "stage".into(),
                r: R(0., 0., ui.w, ui.h),
                ..Default::default()
            },
            Hit {
                id: "preset_backdrop".into(),
                ..Default::default()
            },
            Hit {
                id: "scroll:presets".into(),
                r,
                meta: json!([0.25, 800., 0.]),
                ..Default::default()
            },
        ];
        ui.down(r.x(), r.y(), false, false);
        assert_eq!(ui.drag(), "scroll:presets");
        assert!(ui.preset_tab(true));
        assert_ne!(ui.pt.focus, "preset:delete:20");
        if i % 2 == 0 {
            ui.deactivate_controls();
        }
        ui.retire_presets(false);
        assert!(ui.drag().is_empty() && ui.pt.focus.is_empty() && ui.pt.hover.is_empty());
        assert_eq!(ui.hits.len(), 1);
        assert_eq!(ui.hits[0].id, "stage");
        assert!(ui.screen.right.presets.is_none());
        assert_eq!(ui.screen.right.y, 71.);
        assert_eq!(ui.screen.right.page, "motion");
    }
    for effects in [true, false] {
        ui.effects = effects;
        open(&mut ui);
        ui.run_action("preset_save", Value::Null);
        ui.input("Transient edit".into());
        assert!(ui.creating_preset());
        ui.deactivate_controls();
        ui.retire_presets(false);
        assert!(ui.pop.input.is_empty() && ui.pop.field.is_empty() && ui.pt.focus.is_empty());
        assert!(ui.screen.right.presets.is_none());
    }
    ui.shutdown();
}
