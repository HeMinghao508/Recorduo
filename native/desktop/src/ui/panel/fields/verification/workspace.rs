use super::*;

fn frame(ui: &mut Ui, s: &Surface) {
    s.draw_surface(ui, 1., true)
}
fn pick(ui: &mut Ui, s: &Surface, id: &str) {
    click(ui, id);
    frame(ui, s)
}
#[test]
fn property_pages_follow_caption_ctrl_escape_and_empty_track_without_an_edit() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("property-fallback");
    let screen = Surface::new(1420, 1000);
    ui.resize(1320, 840, 1.);
    edit(&mut ui, |e| {
        let mut doc = e.history.current().to_document();
        doc["Audio"] = json!([{"Start":0.,"In":0.,"Out":2.,"Speed":1.,"Path":doc["Source"],"Volume":0.75}]);
        e.commit(mio_core::model::Model::parse(doc).unwrap());
    });
    let revision = ui.rev();
    ui.show_panel("motion", false);
    for (lane, page) in [(0, "video"), (1, "zoom"), (4, "mix")] {
        ui.choose(lane, 0, false, false);
        ui.selected_panel(lane);
        assert_eq!(ui.screen.right.page, page);
        assert_eq!(ui.screen.music_properties, lane == 4);
        ui.choose(2, 0, false, false);
        ui.selected_panel(2);
        assert_eq!(ui.screen.left.page, "caption");
        assert_eq!(ui.screen.active_panel, "caption");
        assert_eq!(ui.screen.right.page, "motion");
        assert!(!ui.screen.music_properties);
        assert_eq!(ui.screen.timeline.selection, [(2, 0)]);
        ui.choose(lane, 0, false, false);
        ui.selected_panel(lane);
        ui.choose(lane, 0, true, false);
        assert!(ui.screen.timeline.selection.is_empty());
        assert_eq!(ui.screen.right.page, "motion");
        assert_eq!(ui.screen.active_panel, "motion");
    }
    ui.choose(1, 0, false, false);
    ui.selected_panel(1);
    let first_start = ui.screen.right.values["start"].clone();
    ui.choose(1, 1, true, false);
    ui.selected_panel(1);
    assert_ne!(ui.screen.right.values["start"], first_start);
    ui.choose(1, 1, true, false);
    assert_eq!(ui.screen.right.page, "zoom");
    assert_eq!(ui.screen.right.values["start"], first_start);
    ui.run_action("clear", Value::Null);
    assert_eq!(ui.screen.right.page, "motion");
    ui.choose(0, 1, false, false);
    ui.selected_panel(0);
    ui.screen.timeline.selection.clear();
    frame(&mut ui, &screen);
    assert_eq!(ui.screen.right.page, "motion");
    assert!(!has(&ui,"slide:video:Speed"));
    ui.show_panel("mix", true);
    ui.load_panel();
    assert_eq!(ui.screen.right.page, "mix");
    assert!(!ui.screen.music_properties);
    ui.choose(4, 0, false, false);
    ui.selected_panel(4);
    frame(&mut ui, &screen);
    pick(&mut ui, &screen, "panel:mix");
    assert!(ui.screen.music_properties && has(&ui, "music_all"));
    pick(&mut ui, &screen, "music_all");
    assert!(!ui.screen.music_properties);
    assert_eq!(ui.rev(), revision);
    ui.shutdown();
}

#[test]
fn selected_right_rail_icon_keeps_the_open_panel_and_scroll_position() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("rail-reselect");
    let s = Surface::new(1320, 840);
    ui.resize(1320, 840, 1.);
    ui.effects = true;
    frame(&mut ui, &s);
    for id in navigation::RIGHT {
        let page = id.strip_prefix("panel:").unwrap();
        click(&mut ui, id);
        s.draw_surface(&mut ui, 0.035, true);
        let elapsed = ui.screen.right.elapsed;
        press(&mut ui, id, true, false);
        assert_eq!(ui.screen.right.page, page);
        assert_eq!(ui.screen.right.elapsed, elapsed);
        frame(&mut ui, &s);
        ui.screen.right.y = ui.screen.right.max;
        let offset = ui.screen.right.y;
        if page == "motion" { assert!(offset > 0.); }
        ui.screen.stage_pending = false;
        click(&mut ui, id);
        assert!(!ui.screen.stage_pending);
        assert_eq!(ui.screen.right.page, page);
        assert_eq!(ui.screen.right.y, offset);
        assert_eq!(ui.screen.right.amount, 1.);
    }
    pick(&mut ui, &s, "panel_close:motion");
    assert!(ui.screen.right.page.is_empty());
    pick(&mut ui, &s, "panel:motion");
    assert_eq!(ui.screen.right.page, "motion");
    pick(&mut ui, &s, "panel:caption");
    pick(&mut ui, &s, "panel:caption");
    assert!(ui.screen.left.page.is_empty());
    ui.shutdown();
}

#[test]
fn icon_only_rails_keep_localized_hover_titles() {
    let mut ui = fixture("rail-titles");
    let s = Surface::new(1320, 840);
    for (lang, w, h) in [("zh", 840, 512), ("en", 1320, 840), ("fr", 1320, 840)] {
        ui.prefs["language"] = json!(lang);
        ui.resize(w, h, 1.);
        frame(&mut ui, &s);
        for (page, title) in [
            ("caption", "字幕|Captions"), ("speech", "口播|Speech"),
            ("scene", "画布|Canvas"), ("cursor", "光标|Cursor"),
            ("input", "按键|Keys"), ("mark", "标注|Markup"),
            ("inset", "摄像头|Camera"), ("mix", "音频|Audio"),
            ("motion", "设置|Settings"),
        ] {
            let id = format!("panel:{page}");
            let button = hit(&ui, &id);
            ui.hover(button.r.x(), button.r.y());
            assert_eq!(ui.pt.hover, id);
            assert_eq!(button.tip, ui.text(title), "{id} {lang}");
        }
    }
    ui.shutdown();
}

#[test]
fn short_rails_arrows_dual_docks_review_and_last_selected_item_fallback() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("rails");
    let s = Surface::new(1420, 1000);
    ui.resize(840, 512, 1.);
    frame(&mut ui, &s);
    let h = ui.screen.right.area.3;
    assert!(h < 256.);
    let settings = hit(&ui, "panel:motion");
    let camera = hit(&ui, "panel:inset");
    let audio = hit(&ui, "panel:mix");
    assert_eq!(settings.r.x(), (camera.r.x() + audio.r.x()) * 0.5);
    assert!(settings.r.1 > audio.r.1 && !settings.tip.is_empty());
    ui.pt.focus = "panel:scene".into();
    for (key, id) in [
        (39, "panel:cursor"),
        (40, "panel:mark"),
        (37, "panel:input"),
        (37, "panel:input"),
        (35, "panel:motion"),
        (39, "panel:motion"),
        (38, "panel:inset"),
        (39, "panel:mix"),
        (40, "panel:motion"),
        (36, "panel:scene"),
    ] {
        ui.key(key);
        assert_eq!(ui.pt.focus, id);
    }
    ui.resize(1320, 840, 1.);
    ui.show_panel("caption", false);
    ui.show_panel("cursor", false);
    frame(&mut ui, &s);
    assert!(has(&ui, "left_div") && has(&ui, "right_div"));
    ui.screen.left.y = 19.;
    ui.screen.review = json!({"active":"sentinel","cuts":[]});
    ui.screen.progress = json!({"op":"verify","generation":7});
    ui.busy = true;
    press(&mut ui, "panel:scene", false, false);
    assert_eq!(ui.screen.right.page, "cursor");
    assert_eq!(ui.screen.progress["generation"], 7);
    ui.busy = false;
    ui.screen.progress = Value::Null;
    for id in ["scene", "mark", "input", "motion"] {
        ui.show_panel(id, false);
        assert_eq!(ui.screen.left.page, "caption");
        assert_eq!(ui.screen.review["active"], "sentinel");
        assert_eq!(ui.screen.left.y, 19.);
    }
    ui.screen.review = Value::Null;
    ui.choose(0, 0, false, false);
    ui.choose(0, 1, true, false);
    ui.selected_panel(0);
    assert_eq!(ui.item(), (0, 1));
    assert_eq!(ui.screen.timeline.selection, [(0, 0), (0, 1)]);
    ui.show_panel("video", true);
    assert!(ui.screen.right.page.is_empty());
    ui.selected_panel(0);
    assert_eq!(ui.screen.right.page, "video");
    ui.choose(1, 0, false, false);
    ui.selected_panel(1);
    assert_eq!(ui.screen.right.page, "zoom");
    ui.change("zoom", "scale", json!(3.65));
    settle(&mut ui);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert!(ui.screen.timeline.selection.is_empty());
    assert_eq!(ui.screen.right.page, "motion");
    assert_eq!(ui.screen.left.page, "caption");
    ui.shutdown();
}
#[test]
fn both_inspectors_width_drag_reset_minimum_stage_and_timeline_height() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("dividers");
    let s = Surface::new(1980, 1180);
    ui.show_panel("caption", false);
    ui.show_panel("scene", false);
    for (width, target) in [
        (835, 268.),
        // Shell width excludes both 12 DIP workspace gutters.
        (964, 268.),
        (965, 288.),
        (1224, 288.),
        (1225, 306.),
        (1624, 368.),
        (1960, 418.),
    ] {
        ui.resize(width, 890, 1.);
        frame(&mut ui, &s);
        let (l, r) = (ui.screen.left.area, ui.screen.right.area);
        near(ui.screen.left.width as f64, target);
        near(ui.screen.right.width as f64, target);
        assert!(r.0 - l.right() - 94. >= 257.99);
        let rail=hit(&ui,"panel:scene").r;
        assert!(rail.0>l.right()&&rail.right()<r.0);
        assert_eq!(has(&ui, "left_div"), l.2 >= 268.);
        assert_eq!(has(&ui, "right_div"), r.2 >= 268.);
        assert!(ui.screen.timeline.rail.1 > l.bottom() + 41.);
    }
    ui.resize(1960, 1100, 1.);
    frame(&mut ui, &s);
    // The right splitter keeps its hit target without painting a handle.
    let split = hit(&ui, "right_div").r;
    let stripe = split.center(8., 48.);
    let idle = s.pixels(stripe, ui.dpi);
    assert!(idle.iter().all(|p| *p == idle[0]));
    ui.hover(split.x(), split.y());
    frame(&mut ui, &s);
    assert_eq!(idle, s.pixels(stripe, ui.dpi));
    for (key, dx, dy, value) in [
        ("left_div", 90., 0., 508.),
        ("right_div", -90., 0., 508.),
        ("timeline_div", 0., -104.7, 0.357),
    ] {
        let r = hit(&ui, key).r;
        ui.down(r.x(), r.y(), false, false);
        ui.hover(r.x() + dx, r.y() + dy);
        ui.up(r.x() + dx, r.y() + dy);
        near(num(&ui.prefs[key]), value);
        frame(&mut ui, &s);
        press(&mut ui, key, true, false);
        frame(&mut ui, &s);
        assert!(ui.prefs.get(key).is_none());
        near(ui.screen.divider as f64, 0.257);
        near(ui.screen.left.width as f64, 418.);
        near(ui.screen.right.width as f64, 418.);
    }
    ui.screen.divider = 0.005;
    frame(&mut ui, &s);
    let min = ui.screen.timeline.minimum_height(&ui.prefs);
    near(
        (ui.h - hit(&ui, "timeline_div").r.1 - 23.) as f64,
        min as f64,
    );
    ui.screen.divider = 1.;
    frame(&mut ui, &s);
    near(ui.screen.left.area.3 as f64, 189.);
    ui.shutdown();
}
#[test]
fn splitter_drags_start_at_the_visible_limit_with_two_audio_rows_and_compressed_docks() {
    let mut ui = fixture("visible-splits");
    let s = Surface::new(1200, 720);
    ui.show_panel("caption", false);
    ui.show_panel("scene", false);
    ui.screen.timeline.index = json!({"recorded":[{"id":1},{"id":2,"mic":true}]});
    ui.screen.timeline.expanded = true;
    ui.prefs["left_div"] = json!(600.);
    ui.prefs["right_div"] = json!(600.);
    ui.resize(1200, 720, 1.);
    let revision = ui.rev();
    let height = |ui: &Ui| ui.h - hit(ui, "timeline_div").r.1 - 23.;
    for (ratio, shown, direction) in [(0.257, 239., -1.), (0.65, 402., 1.)] {
        ui.prefs.as_object_mut().unwrap().remove("timeline_height");
        ui.prefs["timeline_div"] = json!(ratio);
        ui.restore_sizes();
        frame(&mut ui, &s);
        assert_eq!(height(&ui), shown);
        let r = hit(&ui, "timeline_div").r;
        ui.down(r.x(), r.y(), false, false);
        for offset in [6., 60., 17.] {
            ui.hover(r.x(), r.y() + offset * direction);
            frame(&mut ui, &s);
            assert!((height(&ui) - (shown - offset * direction)).abs() < 0.001);
        }
        ui.abort();
        frame(&mut ui, &s);
        assert_eq!(height(&ui), shown);
        assert_eq!(ui.prefs["timeline_div"], ratio);

        // A coalesced drag may deliver its displacement only at button-up.
        ui.down(r.x(), r.y(), false, false);
        ui.up(r.x(), r.y() + 60. * direction);
        ui.restore_sizes();
        frame(&mut ui, &s);
        let expected = shown - 60. * direction;
        assert!((height(&ui) - expected).abs() < 0.001);
        near(num(&ui.prefs["timeline_div"]), expected as f64 / 667.);
    }
    for (id, dx) in [("left_div", -20.), ("right_div", 20.)] {
        let r = hit(&ui, id).r;
        assert_eq!((ui.screen.left.area.2, ui.screen.right.area.2), (331., 331.));
        ui.down(r.x(), r.y(), false, false);
        ui.hover(r.x() + dx, r.y());
        frame(&mut ui, &s);
        assert_eq!(hit(&ui, id).r.x(), r.x() + dx);
        ui.abort();
        frame(&mut ui, &s);
        assert_eq!(hit(&ui, id).r, r);
        assert_eq!(ui.prefs[id], 600.);
    }
    assert_eq!(ui.rev(), revision);
    ui.shutdown();
}
#[test]
fn timeline_height_uses_full_workspace_range_and_survives_resize_and_dpi() {
    let mut ui = fixture("timeline-height-dips");
    let s = Surface::new(1760, 1480);
    let shown = |ui: &Ui| ui.h - hit(ui,"timeline_div").r.1 - 23.;
    ui.resize(1600, 1400, 1.);
    frame(&mut ui, &s);
    let r = hit(&ui,"timeline_div").r;
    ui.down(r.x(),r.y(),false,false);
    ui.up(r.x(),r.y()-1000.);
    frame(&mut ui, &s);
    assert!((shown(&ui)-1082.).abs() < 0.001);
    assert!(num(&ui.prefs["timeline_div"])>0.65);
    assert!((num(&ui.prefs["timeline_height"])-1082.).abs() < 0.001);
    // Choose 430 DIP. A shorter window may constrain the visible row but
    // must not overwrite its saved user height.
    let r = hit(&ui,"timeline_div").r;
    ui.down(r.x(),r.y(),false,false);
    ui.up(r.x(),r.y()+652.);
    std::fs::create_dir_all(ui.host.profile()).unwrap();
    crate::store::remember_ui(&ui.host.profile(),&ui.prefs).unwrap();
    ui.prefs=crate::store::ui_settings(&ui.host.profile());
    for (h,dpi,want) in [(1250,1.25,430.),(720,1.,402.),(1440,1.5,430.),(1400,1.,430.)] {
        ui.resize(1600,h,dpi);
        frame(&mut ui, &s);
        assert!((shown(&ui)-want).abs() < 0.001);
    }
    press(&mut ui, "timeline_div", true, false);
    assert!(ui.prefs.get("timeline_height").is_none());
    frame(&mut ui,&s);
    assert!((shown(&ui)-1347.*0.257).abs() < 0.001);
    ui.shutdown();
}

#[test]
fn left_rail_annotation_tools_fit_both_layouts_and_keep_shortcuts() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("annotation-rail");
    let s = Surface::new(1480, 900);
    ui.prefs["keys"]["tool:arrow"] = "Ctrl+F7".into();
    ui.show_panel("caption", false);
    ui.show_panel("scene", false);
    let tools = ["arrow", "line", "rect", "ellipse", "text", "blur", "spotlight", "loupe"];
    for (width, height, columns) in [(840, 512, 2), (1480, 900, 1)] {
        ui.resize(width, height, 1.);
        frame(&mut ui, &s);
        let (left, right) = (ui.screen.left.area, ui.screen.right.area);
        if width == 840 {
            near((right.0 - left.right() - 94.) as f64, 258.);
        }
        let center = (left.right() + right.0 - 70.) * 0.5;
        assert!((ui.screen.scene.x() - center).abs() <= 0.5);
        for id in ["tools", "toggle_inspector", "quality", "fps", "slide:monitor", "mute_monitor", "monitor_error"] {
            assert!(!has(&ui, id), "{id}");
        }
        let caption = hit(&ui, "panel:caption").r;
        let mic = hit(&ui, "panel:speech").r;
        assert!(caption.x() == mic.x() && caption.bottom() <= mic.1);
        assert!(!ui.hits.iter().any(|h| h.id.starts_with("rail_tool:")));
        pick(&mut ui, &s, "rail_marks");
        let group = hit(&ui, "rail_marks").r;
        assert!(group.x() == mic.x() && group.1 >= mic.bottom());
        let mut positions: Vec<R> = Vec::new();
        for (i, tool) in tools.into_iter().enumerate() {
            let id = format!("rail_tool:{tool}");
            let h = hit(&ui, &id);
            let r = h.r;
            assert!(r.0 >= 0. && r.right() <= left.0 && r.1 >= group.bottom() && r.bottom() <= left.bottom());
            assert_eq!(ui.hit(r.x(), r.y()).unwrap().id, id);
            assert!(!h.tip.is_empty());
            if tool == "arrow" { assert!(h.tip.contains("Ctrl+F7")); }
            if columns == 1 { assert_eq!(r.x(), mic.x()); }
            if i >= columns {
                let above = positions[i - columns];
                assert!(r.x() == above.x() && r.1 >= above.bottom());
            }
            if i % columns != 0 {
                let previous = positions[i - 1];
                assert!(r.y() == previous.y() && r.0 >= previous.right());
            }
            positions.push(r);
        }
        pick(&mut ui, &s, "rail_marks");
        assert!(!ui.hits.iter().any(|h| h.id.starts_with("rail_tool:")));
        for r in positions {
            assert!(!ui.hit(r.x(), r.y()).is_some_and(|h| h.id.starts_with("rail_tool:")));
        }
    }
    pick(&mut ui, &s, "panel_close:scene");
    assert!(ui.screen.right.page.is_empty() && ui.screen.left.page == "caption");
    pick(&mut ui, &s, "panel_close:caption");
    assert!(ui.screen.left.page.is_empty());
    pick(&mut ui, &s, "panel:caption");
    assert_eq!(ui.screen.left.page, "caption");
    pick(&mut ui, &s, "rail_marks");
    pick(&mut ui, &s, "rail_tool:arrow");
    assert_eq!(ui.screen.right.page, "mark");
    assert_eq!(ui.screen.tool, "arrow");
    pick(&mut ui, &s, "rail_marks");
    assert!(!has(&ui, "rail_tool:arrow"));
    assert_eq!(ui.screen.tool, "arrow");
    ui.shutdown();
}
#[test]
fn workspace_preferences_guides_quality_and_theme_survive_rebuild() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("workspace-prefs");
    let s = Surface::new(1600, 1080);
    ui.resize(1540, 1000, 1.);
    ui.show_panel("caption", false);
    ui.show_panel("motion", false);
    ui.transport("seek", false);
    frame(&mut ui, &s);
    ui.screen.right.y = ui.screen.right.max;
    frame(&mut ui, &s);
    let revision = ui.rev();
    for (id, setting, index, expected) in [("quality","divisor",2,2), ("fps","fps",2,30)] {
        let trigger=hit(&ui,id).r;
        assert!(ui.screen.right.area.contains(trigger.x(),trigger.y()));
        click(&mut ui,id);
        assert_eq!(ui.pop.menu[index].2,json!(expected));
        ui.key(36);
        for _ in 0..index { ui.key(40); }
        ui.key(13);
        settle(&mut ui);
        assert_eq!(ui.screen.quality[setting],expected);
        frame(&mut ui,&s);
    }
    let volume=hit(&ui,"slide:monitor").r;
    assert!(ui.screen.right.area.contains(volume.x(),volume.y()));
    click(&mut ui,"slide:monitor");
    near(ui.screen.volume as f64,0.5);
    click(&mut ui, "safe_guides");
    ui.refresh_stage();
    assert!(ui.host.preview.inspector_snapshot().1);
    assert_eq!(ui.prefs["safe_guides"], true);
    let old = ui.screen.quality["stillBlur"].clone();
    click(&mut ui, "still_blur");
    assert_ne!(ui.screen.quality["stillBlur"], old);
    for (id, expected) in [("scale", 6), ("theme", 3), ("language", crate::ui::locale::LANGUAGES.len())] {
        frame(&mut ui, &s);
        click(&mut ui, id);
        assert_eq!(ui.pop.menu.len(), expected);
        ui.key(35);
        ui.key(13);
        assert_eq!(ui.screen.left.page, "caption");
        assert_eq!(ui.screen.right.page, "motion");
    }
    assert_eq!(ui.prefs["theme"], "system");
    assert_eq!(ui.language(),"fr");
    near(ui.scale() as f64, 1.35);
    ui.transport("play", false);
    assert!(!ui.host.preview.inspector_snapshot().1);
    ui.transport("pause", false);
    ui.refresh_stage();
    assert!(ui.host.preview.inspector_snapshot().1);
    ui.show_panel("cursor", false);
    ui.refresh_stage();
    assert!(!ui.host.preview.inspector_snapshot().1);
    assert_eq!(ui.rev(), revision);
    frame(&mut ui, &s);
    for (key, dx, dy) in [
        ("left_div", 100., 0.),
        ("right_div", -280., 0.),
        ("timeline_div", 0., -94.7),
    ] {
        let r = hit(&ui, key).r;
        ui.down(r.x(), r.y(), false, false);
        ui.hover(r.x() + dx, r.y() + dy);
        ui.up(r.x() + dx, r.y() + dy);
        frame(&mut ui, &s);
    }
    near(num(&ui.prefs["right_div"]), 600.);
    near(num(&ui.prefs["timeline_div"]), 0.357);
    crate::store::remember_ui(&ui.host.profile(), &ui.prefs).unwrap();
    let saved = crate::store::ui_settings(&ui.host.profile());
    for key in ["theme", "scale", "language", "safe_guides"] {
        assert_eq!(saved[key], ui.prefs[key])
    }
    let original = ui.screen.doc["fileName"].clone();
    let quality = ui.screen.quality.clone();
    let doc = ui.screen.doc.clone();
    ui.prefs = saved.clone();
    ui.install(doc, true);
    for file in ["示例工程.mp4", "示例工程.recorduo"] {
        let next = ui
            .host
            .install(ui.host.home.join("Tour").join(file))
            .unwrap();
        ui.install(next, true);
        assert_eq!(
            ui.screen.doc["fileName"] == original,
            file.ends_with(".recorduo")
        );
        assert_eq!(ui.screen.quality, quality);
        for key in ["theme", "scale", "language", "safe_guides"] {
            assert_eq!(saved[key], ui.prefs[key])
        }
        near(ui.screen.left.width as f64, num(&saved["left_div"]));
        near(ui.screen.right.width as f64, num(&saved["right_div"]));
        near(ui.screen.divider as f64, num(&saved["timeline_div"]));
    }
    ui.shutdown();
}

#[test]
fn generated_pause_review_survives_appearance_and_dock_changes_then_expires_after_split() {
    use mio_transcription::{activity::PauseResult, native::Analysis};
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("stage-review");
    ui.show_panel("speech", false);
    let request = json!({"revision":ui.rev(),"head":0.,"generation":1,"op":"review"});
    let pauses = Analysis::Pauses(PauseResult {
        has_speech: true,
        cuts: vec![(0.25, 0.5), (1.75, 2.)],
    });
    let response = crate::speech::generated_analysis(&ui.host, &request, pauses).unwrap();
    let plan = response["plan"].clone();
    assert_eq!(array(&plan["cuts"]).len(), 2);
    ui.screen.review = plan.clone();
    let valid = |u: &Ui| {
        crate::speech::review::speech_review(&u.host, u.rev(), "matches".into(), None, 0.).unwrap()
            ["valid"]
            == true
    };
    for panel in ["motion", "cursor", "scene"] {
        ui.show_panel(panel, false);
        assert_eq!(ui.screen.left.page, "speech");
        assert_eq!(ui.screen.review, plan);
        assert!(valid(&ui));
    }
    ui.change("scene", "Padding", json!(0.16));
    settle(&mut ui);
    assert_eq!(ui.screen.review, plan);
    assert!(valid(&ui));
    ui.seek_event(1.);
    ui.run_action("split", Value::Null);
    settle(&mut ui);
    assert!(ui.screen.review.is_null() && !valid(&ui));
    assert_eq!(ui.screen.review_page, 0);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert!(ui.screen.review.is_null() && !valid(&ui));
    ui.shutdown();
}
#[test]
fn audio_failure_only_marks_settings_meter_and_clears_on_recovery() {
    let mut ui = fixture("monitor-fault");
    let s = Surface::new(1720, 900);
    for width in [1720, 840] {
        ui.resize(width, 860, 1.);
        ui.show_panel("caption", false);
        ui.show_panel("scene", false);
        ui.screen.status.audio_error = Some("Audio endpoint disconnected".into());
        frame(&mut ui, &s);
        for id in ["mute_monitor", "slide:monitor", "monitor_error"] { assert!(!has(&ui, id)); }
        pick(&mut ui, &s, "panel:motion");
        ui.screen.right.y = ui.screen.right.max;
        frame(&mut ui, &s);
        for id in ["mute_monitor", "slide:monitor", "monitor_error"] {
            let r = hit(&ui, id).r;
            assert!(ui.screen.right.area.contains(r.x(), r.y()));
        }
        let h = hit(&ui, "monitor_error");
        assert!(h.tip.contains("Audio endpoint disconnected"));
        assert!(!access::focusable(&h));
        assert!(access::focusable(&hit(&ui, "mute_monitor")));
        let r=h.r;
        let red = |px: &&u32| (**px >> 16) > ((**px >> 8) & 255) + 45;
        assert!(s.pixels(r, 1.).iter().filter(red).count() > 3);
        ui.screen.status.audio_error = None;
        frame(&mut ui, &s);
        assert!(!has(&ui, "monitor_error"));
        assert!(!hit(&ui, "mute_monitor").tip.contains("disconnected"));
        assert_eq!(s.pixels(r, 1.).iter().filter(red).count(), 0);
    }
    ui.shutdown();
}

