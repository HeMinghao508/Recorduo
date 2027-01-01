use super::*;
use mio_core::{model::Cue, preferences::drawing};

const KINDS: [&str; 10] = [
    "text",
    "rect",
    "spotlight",
    "blur",
    "magnify",
    "loupe",
    "dashed",
    "ellipse",
    "arrow",
    "line",
];
fn annotations(name: &str) -> Ui {
    let mut ui = fixture(name);
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        m.visual[2] = KINDS
            .map(|kind| Cue {
                start: 0.,
                end: 1.,
                detail: Arc::new(drawing::fresh(kind)),
            })
            .into();
        e.commit(m);
    });
    ui.screen.clock = 0.41;
    ui
}
fn select(ui: &mut Ui, s: &Surface, i: usize) {
    ui.screen.timeline.selection = vec![(3, i)];
    ui.show_panel("mark", false);
    s.draw(ui, 1.);
    assert_eq!(ui.screen.right.values["Kind"], KINDS[i]);
    for id in [
        "prop:mark:Rounded",
        "prop:mark:Animate",
        "slide:mark:ShadowSoftness",
        "number:mark:ShadowSoftness",
        "slide:mark:ShadowDistance",
        "number:mark:ShadowDistance",
    ] {
        assert!(!has(ui, id), "{} still exposes {id}", KINDS[i]);
    }
    assert_eq!(has(ui, "slide:mark:CornerRadius"), matches!(KINDS[i], "rect" | "dashed" | "blur"));
    assert_eq!(has(ui, "slide:mark:BlurStrength"), KINDS[i] == "blur");
}
fn number(ui: &mut Ui, s: &Surface, key: &str, v: f64) {
    click(ui, &format!("number:mark:{key}"));
    ui.input(if key == "Width" {
        format!("{}%", v * 100.)
    } else {
        v.to_string()
    });
    ui.key(13);
    settle(ui);
    s.draw(ui, 1.);
    near(num(&hit(ui, &format!("number:mark:{key}")).meta[3]), v);
}
#[test]
fn selecting_text_on_canvas_or_timeline_focuses_the_inline_field_only_on_release() {
    let _keyboard = Keyboard::isolated();
    let mut ui = annotations("mark-typing");
    let surface = Surface::new(1120, 960);
    let revision = ui.rev();
    let r = ui.screen.scene;
    ui.screen.stage = json!({"marks":[{"index":0,"kind":"box","rect":[100,50,220,120]}]});
    ui.screen.stage_pending = false;
    ui.hits.push(Hit { id:"stage".into(), r, ..Default::default() });
    ui.down(r.0 + 150., r.1 + 90., false, false);
    assert!(ui.popup().is_empty());
    ui.up(r.0 + 150., r.1 + 90.);
    surface.draw(&mut ui, 1.);
    assert_eq!(ui.input_kind(), "edit_mark");
    assert!(ui.field().is_some() && !has(&ui, "dialog_title"));
    let field = hit(&ui, "edit_text").r;
    let id = ui.input_id();
    ui.down(field.0 + 2., field.y(), false, false);
    ui.up(field.0 + 2., field.y());
    assert!(ui.field().is_some() && ui.input_id() == id);
    ui.key(27);
    surface.draw(&mut ui, 1.);
    press(&mut ui, "edit_text", false, false);
    assert_eq!(ui.entry_point(), Some([field.x(),field.y()]));
    ui.key(27);
    ui.run_action("clip:3:0", Value::Null);
    surface.draw(&mut ui, 1.);
    assert!(ui.annotation_input() && ui.entry_point().is_none());
    ui.input("修改标注".into());
    ui.blur_inline();
    settle(&mut ui);
    assert_eq!(ui.rev(), revision + 1);
    assert_eq!(ui.screen.right.values["Text"], "修改标注");
    assert!(!ui.annotation_input());
    ui.run_action("clip:3:1", Value::Null);
    assert!(!ui.annotation_input());
    ui.shutdown();
}

#[test]
fn multiline_annotation_reverted_draft_does_not_rewrite_line_endings() {
    let mut ui = annotations("mark-line-endings");
    let source = "原文🎬\n\n尾行\n";
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        let mark = &mut Arc::make_mut(&mut m.visual[2])[0];
        Arc::make_mut(&mut mark.detail)["Text"] = source.into();
        e.commit(m);
    });
    ui.screen.timeline.selection = vec![(3, 0)];
    ui.show_panel("mark", false);
    let revision = ui.rev();
    ui.run_action("edit_text", Value::Null);
    assert_eq!(ui.input_kind(), "edit_mark");
    ui.input("临时输入".into());
    ui.input("原文🎬\r\n\r\n尾行\r\n".into());
    ui.run_action("ok", Value::Null);
    assert!(!ui.busy);
    assert_eq!(ui.rev(), revision);
    assert_eq!(ui.screen.right.values["Text"], source);
    ui.run_action("edit_text", Value::Null);
    ui.input("原文🎬\r\n\r\n尾行".into());
    ui.run_action("ok", Value::Null);
    settle(&mut ui);
    assert_eq!(ui.rev(), revision + 1);
    assert_eq!(ui.screen.right.values["Text"], "原文🎬\r\n\r\n尾行");
    ui.shutdown();
}

#[test]
fn mark_sizes_glow_shadow_defaults_swatches_and_reset() {
    let _keyboard = Keyboard::isolated();
    let mut ui = annotations("mark-style");
    let s = Surface::new(1120, 960);
    for i in [0, 1, 6, 7, 8, 9] {
        select(&mut ui, &s, i);
        let text = i == 0;
        assert_eq!(has(&ui, "edit_text"), text);
        assert_eq!(ui.screen.right.values["Animate"], true);
        for key in ["ShadowSoftness", "ShadowDistance"] {
            near(num(&ui.screen.right.values[key]), 3.);
        }
        check(
            &ui,
            "slide:mark:Size",
            if text { [18., 160., 1.] } else { [1., 26., 1.] },
        );
        for key in ["Glow", "Shadow"] {
            check(&ui, &format!("slide:mark:{key}"), [0., 1., 0.01]);
        }
        number(&mut ui, &s, "Size", if text { 81. } else { 18. });
        press(&mut ui, "reset:mark:Size", true, false);
        settle(&mut ui);
        near(
            num(&ui.screen.right.values["Size"]),
            if text { 56. } else { 2. },
        );
    }
    select(&mut ui, &s, 0);
    for color in [
        "FFFFFF", "19191B", "FF655F", "FFCE53", "4FD6A5", "649DFF", "AD82FA", "FF93C2",
    ] {
        let id = format!("option:mark:Color:#{color}");
        click(&mut ui, &id);
        s.draw(&mut ui, 1.);
        assert_eq!(ui.screen.right.values["Color"], format!("#{color}"));
        assert!(hit(&ui, &id).checked);
        assert_eq!(
            ui.hits
                .iter()
                .filter(|h| h.id.starts_with("option:mark:Color:") && h.checked)
                .count(),
            1
        );
    }
    press(&mut ui, "reset:mark:Color", true, false);
    settle(&mut ui);
    assert_eq!(ui.screen.right.values["Color"], "#FFCE53");
    ui.shutdown();
}
#[test]
fn box_radius_and_blur_strength_preserve_geometry_and_reset() {
    let _keyboard = Keyboard::isolated();
    let mut ui = annotations("mark-radius");
    let s = Surface::new(1120, 960);
    for i in [1, 6, 3] {
        select(&mut ui, &s, i);
        let dimensions = |ui: &Ui| ["Width", "Height"].map(|key| num(&ui.screen.right.values[key]));
        let before = dimensions(&ui);
        check(&ui, "slide:mark:CornerRadius", [0., 100., 1.]);
        assert_eq!(ui.screen.right.values["CornerRadius"].as_f64(), Some(0.));
        number(&mut ui, &s, "CornerRadius", 100.);
        if KINDS[i] == "blur" {
            assert!(!has(&ui, "slot:1") && !has(&ui, "color:mark:Color"));
            for prefix in ["slide:mark:", "number:mark:"] {
                assert_eq!(ui.hits.iter().filter(|h| h.id.starts_with(prefix)).count(), 2);
            }
            check(&ui, "slide:mark:BlurStrength", [1., 40., 1.]);
            near(num(&ui.screen.right.values["BlurStrength"]), 9.);
            number(&mut ui, &s, "BlurStrength", 1.);
            number(&mut ui, &s, "BlurStrength", 40.);
            press(&mut ui, "reset:mark:BlurStrength", true, false);
            settle(&mut ui);
            s.draw(&mut ui, 1.);
            near(num(&ui.screen.right.values["BlurStrength"]), 9.);
        }
        near(num(&ui.screen.right.values["CornerRadius"]), 100.);
        press(&mut ui, "reset:mark:CornerRadius", true, false);
        settle(&mut ui);
        near(num(&ui.screen.right.values["CornerRadius"]), 0.);
        assert_eq!(dimensions(&ui), before);
        assert_eq!(ui.screen.right.values["Animate"], true);
    }
    ui.shutdown();
}
#[test]
fn blur_resizes_from_the_canvas_corner_without_changing_its_style() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("mark-blur-grip");
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        let mut detail = drawing::fresh("blur");
        detail["CornerRadius"] = json!(38);
        detail["BlurStrength"] = json!(23);
        m.visual = Default::default();
        m.visual[2] = [Cue { start: 0., end: 1., detail: Arc::new(detail) }].into();
        e.commit(m);
    });
    ui.screen.clock = 0.41;
    ui.screen.timeline.selection = vec![(3, 0)];
    ui.show_panel("mark", false);
    ui.transport("seek", false);
    ui.refresh_stage();
    let area = ui.screen.scene;
    ui.hits.push(Hit { id: "stage".into(), r: area, ..Default::default() });
    let rect = &ui.screen.stage["marks"][0]["rect"];
    let x = area.0 + num(&rect[2]) as f32;
    let y = area.1 + num(&rect[3]) as f32;
    let rev = ui.rev();
    let before = ui.screen.right.values.clone();
    ui.down(x, y, false, false);
    assert_eq!(ui.pt.st["handle"], "bottomRight");
    ui.hover(x + 24., y + 12.);
    ui.up(x + 24., y + 12.);
    settle(&mut ui);
    assert_eq!(ui.rev(), rev + 1);
    let after = &ui.screen.right.values;
    assert!(num(&after["Width"]) > num(&before["Width"]));
    assert!(num(&after["Height"]) > num(&before["Height"]));
    near(num(&after["CornerRadius"]), 38.);
    near(num(&after["BlurStrength"]), 23.);
    ui.shutdown();
}
#[test]
fn old_magnifier_follow_shape_and_loupe_controls_track_nested_state() {
    let _keyboard = Keyboard::isolated();
    let mut ui = annotations("mark-fx");
    let s = Surface::new(1120, 960);
    select(&mut ui, &s, 4);
    assert!(!has(&ui, "slot:1") && has(&ui, "color:mark:Color"));
    for k in ["Width", "Height"] {
        check(&ui, &format!("slide:mark:{k}"), [0.01, 1., 0.01])
    }
    click(&mut ui, "option:mark:Color:#649DFF");
    assert_eq!(ui.screen.right.values["Color"], "#649DFF");
    select(&mut ui, &s, 2);
    for shape in ["ellipse", "rect", "circle"] {
        let id = format!("option:mark:Shape:{shape}");
        click(&mut ui, &id);
        s.draw(&mut ui, 1.);
        assert!(hit(&ui, &id).checked);
        assert_eq!(ui.screen.right.values["Spot"]["Shape"], shape);
        assert_eq!(has(&ui, "slide:mark:Height"), shape != "circle");
    }
    check(&ui, "slide:mark:Speed", [0.35, 2., 0.05]);
    check(&ui, "slide:mark:Darkness", [0., 1., 0.01]);
    check(&ui, "slide:mark:Feather", [0., 0.85, 0.01]);
    for follow in [false, true] {
        click(&mut ui, "prop:mark:Follow");
        s.draw(&mut ui, 1.);
        assert_eq!(ui.screen.right.values["Spot"]["Follow"], follow);
        assert_eq!(has(&ui, "slide:mark:Speed"), follow);
    }
    select(&mut ui, &s, 5);
    assert!(!has(&ui, "slide:mark:Height") && !has(&ui, "slot:1"));
    check(&ui, "slide:mark:Width", [0.01, 1., 0.01]);
    check(&ui, "slide:mark:Zoom", [1., 6., 0.05]);
    for k in ["Shadow", "Refraction"] {
        check(&ui, &format!("slide:mark:{k}"), [0., 1., 0.01])
    }
    number(&mut ui, &s, "Zoom", 3.75);
    number(&mut ui, &s, "Width", 0.33);
    let aspect = mio_player::aspect(
        ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current(),
    );
    near(num(&ui.screen.right.values["Height"]), 0.33 * aspect);
    near(num(&ui.screen.right.values["Loupe"]["Zoom"]), 3.75);
    assert_eq!(ui.screen.right.values["Animate"], true);
    ui.shutdown();
}
#[test]
fn slots_single_double_context_keyboard_samples_feedback_and_multi_selection() {
    let _keyboard = Keyboard::isolated();
    let mut ui = annotations("mark-slots");
    let s = Surface::new(1120, 960);
    for i in 0..4 {
        select(&mut ui, &s, i % 2);
        let id = format!("slot:{}", i + 1);
        click(&mut ui, &id);
        assert_eq!(ui.pop.menu.len(), 1);
        assert_eq!(ui.pop.menu[0].1, "slot_action:saveStyle");
        ui.key(13);
        settle(&mut ui);
        s.draw(&mut ui, 1.);
        let h = hit(&ui, &id);
        let sample = s.pixels(R(h.r.x() - 7., h.r.y() - 10.5, 29., 21.), 1.);
        assert!(sample.iter().any(|c| (*c >> 16) > 215 && (*c & 255) < 140));
        assert!(h.tip.contains(if i % 2 == 0 {
            ui.text("字号|Font")
        } else {
            ui.text("线宽|Stroke")
        }));
        assert!(ui.screen.right.values["Slots"][i].is_object());
    }
    let rev = ui.rev();
    click(&mut ui, "option:mark:Color:#FF655F");
    s.draw(&mut ui, 1.);
    click(&mut ui, "slot:2");
    assert_eq!(ui.pt.focus, "slot:2");
    assert_eq!(ui.rev(), rev + 1);
    assert!(ui.pop.menu.is_empty());
    ui.key(13);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.values["Color"], "#FFCE53");
    click(&mut ui, "option:mark:Color:#649DFF");
    s.draw(&mut ui, 1.);
    press(&mut ui, "slot:2", false, true);
    assert_eq!(ui.pop.menu.len(), 3);
    ui.key(40);
    ui.key(13);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.values["Slots"][1]["Color"], "#649DFF");
    press(&mut ui, "slot:4", true, false);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.values["Color"], "#FFCE53");
    press(&mut ui, "slot:2", false, true);
    ui.key(35);
    ui.key(13);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    assert!(ui.screen.right.values["Slots"][1].is_null());
    let (_, msg, failed) = ui.screen.style_feedback.as_ref().expect("style feedback");
    assert!(!failed);
    assert_eq!(msg, &ui.text("已清空预设 {i}|Cleared style {i}").replace("{i}", "2"));
    ui.screen.style_feedback.as_mut().unwrap().0 -= Duration::from_millis(2001);
    ui.tick();
    assert!(ui.screen.style_feedback.is_none());
    ui.screen.timeline.selection.push((3, 0));
    ui.load_panel();
    s.draw(&mut ui, 1.);
    assert!(!has(&ui, "slot:1"));
    ui.shutdown();
}
