use super::*;
use mio_core::motion::{Motion, Response, Spring, Tuning};
use mio_pointer::{PointerSample, PointerTrack, TypingPoint};

fn state(ui: &Ui) -> &Value {
    &ui.screen.right.values
}
fn click_draw(ui: &mut Ui, s: &Surface, id: &str) {
    click(ui, id);
    s.draw(ui, 1.);
}
fn set(ui: &mut Ui, s: &Surface, id: &str, value: Value) {
    let (page, key) = id.split_once(':').unwrap();
    ui.change(page, key, value);
    settle(ui);
    s.draw(ui, 1.);
}
#[test]
fn super_resolution_switches_and_video_engine_bind_to_the_current_project() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("sr-ui");
    let s = Surface::new(1120, 960);
    ui.show_panel("motion", false);
    s.draw(&mut ui, 1.);
    ui.screen.right.y = ui.screen.right.max;
    s.draw(&mut ui, 1.);
    let video = "prop:motion:VideoSR";
    let cursor = "prop:motion:CursorSR";
    let auto = "option:motion:PreferRTX:1";
    let general = "option:motion:PreferRTX:0";
    assert!(!has(&ui, auto));
    assert_eq!(hit(&ui, video).meta, true);
    assert_eq!(hit(&ui, cursor).meta, true);
    click_draw(&mut ui, &s, cursor);
    assert!(ui.screen.sr.is_some());
    assert_eq!(state(&ui)["CursorSR"], true);
    assert_eq!(state(&ui)["VideoSR"], false);
    assert!(!has(&ui, auto));
    click_draw(&mut ui, &s, video);
    assert!(hit(&ui, auto).checked);
    click_draw(&mut ui, &s, general);
    assert!(hit(&ui, general).checked);
    assert_eq!(state(&ui)["PreferRTX"], false);
    click_draw(&mut ui, &s, cursor);
    assert_eq!(state(&ui)["VideoSR"], true);
    click_draw(&mut ui, &s, video);
    assert!(ui.screen.sr.is_none());
    assert!(!has(&ui, auto));
    ui.shutdown();
}

#[test]
fn motion_legacy_opt_in_fast_spring_and_follow_gap_controls() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("tuning-ui");
    let s = Surface::new(1120, 960);
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        Arc::make_mut(&mut m.metadata)["Camera"] =
            json!({"Motion":1,"Connect":true,"Tuning":{"Enabled":false,"EnterScale":1.6}});
        e.commit(m);
    });
    let rev = ui.rev();
    ui.show_panel("motion", false);
    s.draw(&mut ui, 1.);
    assert_eq!(state(&ui)["motion"], 1);
    assert!(
        !ui.hits
            .iter()
            .any(|h| h.checked && h.id.starts_with("option:motion:motion:"))
    );
    assert!(has(&ui, "prop:motion:applySaved") && !has(&ui, "prop:motion:reset"));
    assert_eq!(ui.rev(), rev);
    click_draw(&mut ui, &s, "prop:motion:applySaved");
    near(num(&state(&ui)["enterScale"]), 1.6);
    click_draw(&mut ui, &s, "prop:motion:reset");
    for i in [0, 2, 3] {
        let id = format!("option:motion:motion:{i}");
        let tile = hit(&ui, &id).r;
        let pixels = s.pixels(R(tile.x() - 10., tile.1 + 4., 20., 22.), 1.);
        assert!(
            pixels
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len()
                > 3
        );
        click_draw(&mut ui, &s, &id);
        assert!(hit(&ui, &id).checked);
        assert_eq!(ui.prefs["motion"], i);
        assert_eq!(ui.prefs["overrideMotion"], true);
    }
    check(&ui, "slide:motion:blur", [0., 5., 0.05]);
    check(&ui, "slide:motion:mass", [0.25, 4., 0.05]);
    check(&ui, "slide:motion:stiffness", [25., 400., 1.]);
    check(&ui, "slide:motion:damping", [2., 80., 0.5]);
    assert_eq!(hit(&ui, "prop:motion:spring").meta, 1);
    click_draw(&mut ui, &s, "prop:motion:spring");
    assert_eq!(state(&ui)["spring"], true);
    assert_eq!(hit(&ui, "prop:motion:spring").meta, 0);
    click_draw(&mut ui, &s, "prop:motion:spring");
    assert_eq!(state(&ui)["spring"], false);
    click_draw(&mut ui, &s, "motion_page:1");
    assert!(!has(&ui, "slide:motion:connectionGap"));
    for id in ["enterScale", "exitScale"] {
        check(&ui, &format!("slide:motion:{id}"), [0.25, 2.5, 0.01])
    }
    check(&ui, "slide:motion:bias", [-0.9, 0.9, 0.01]);
    set(&mut ui, &s, "motion:enterScale", json!(1.63));
    click_draw(&mut ui, &s, "motion_page:2");
    assert!(!has(&ui, "response_curve"));
    check(&ui, "slide:motion:tracking", [0.25, 2.5, 0.01]);
    check(&ui, "slide:motion:safeArea", [0.1, 0.92, 0.01]);
    if state(&ui)["connect"] != true {
        click_draw(&mut ui, &s, "prop:motion:connect")
    }
    check(&ui, "slide:motion:connectionGap", [0., 3., 0.05]);
    near(num(&hit(&ui, "reset:motion:connectionGap").meta), 1.35);
    set(&mut ui, &s, "motion:connectionGap", json!(2.7));
    set(&mut ui, &s, "motion:tracking", json!(1.72));
    for value in [0.1, 0.92] {
        set(&mut ui, &s, "motion:safeArea", json!(value));
        near(num(&state(&ui)["area"]), value);
    }
    click_draw(&mut ui, &s, "prop:motion:connect");
    assert!(!has(&ui, "slide:motion:connectionGap"));
    ui.show_panel("cursor", false);
    ui.show_panel("motion", false);
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.motion_page, 2);
    click_draw(&mut ui, &s, "prop:motion:connect");
    near(num(&state(&ui)["connectionGap"]), 2.7);
    click_draw(&mut ui, &s, "motion_page:0");
    set(&mut ui, &s, "motion:damping", json!(5.));
    near(num(&state(&ui)["ratio"]), 0.25);
    click_draw(&mut ui, &s, "prop:motion:spring");
    assert_eq!(state(&ui)["spring"], false);
    near(num(&state(&ui)["enterScale"]), 1.63);
    near(num(&state(&ui)["tracking"]), 1.72);
    click_draw(&mut ui, &s, "prop:motion:reset");
    near(num(&state(&ui)["enterScale"]), 1.);
    near(num(&state(&ui)["tracking"]), 1.);
    assert!(!has(&ui, "prop:motion:reset"));
    ui.shutdown();
}
#[test]
fn curve_pixels_hover_and_live_spring_drag_follow_renderer_all_257_points() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("curve-samples");
    let s = Surface::new(1120, 960);
    ui.show_panel("motion", false);
    s.draw(&mut ui, 1.);
    click_draw(&mut ui, &s, "option:motion:motion:3");
    if has(&ui, "prop:motion:reset") {
        click_draw(&mut ui, &s, "prop:motion:reset")
    }
    let rev = ui.rev();
    let area = hit(&ui, "response_curve").r;
    let initial = s.pixels(area, 1.);
    let d = hit(&ui, "slide:motion:damping").r;
    ui.down(d.0 + 4., d.y(), false, false);
    ui.hover(d.0 + 17., d.y());
    s.draw(&mut ui, 1.);
    assert!(s.pixels(area, 1.) != initial);
    assert_eq!(ui.rev(), rev);
    ui.abort();
    s.draw(&mut ui, 1.);
    assert!(s.pixels(area, 1.) == initial);
    for damping in [2., 8.5, 21., 40., 80.] {
        set(&mut ui, &s, "motion:damping", json!(damping));
        let settings = state(&ui);
        let points = array(&settings["curve"]);
        assert_eq!(points.len(), 257);
        let response = Response::for_camera(
            Motion::Fast,
            Tuning {
                enabled: true,
                spring: Some(Spring {
                    damping,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        for (i, p) in points.iter().enumerate() {
            near(num(p), response.at(i as f64 / 256.) as f64)
        }
        let peak = points.iter().map(num).fold(1., f64::max);
        let limit = ((peak * 10.).ceil() / 10.) as f32;
        let graph = hit(&ui, "response_curve").r;
        let base = s.pixels(graph, 1.);
        let theme = Theme::new(ui.light());
        let ink = if ui.light() {
            theme.selected
        } else {
            theme.blue
        };
        assert!(base.iter().any(|c| *c == ink));
        if peak > 1.01 {
            let y = graph.1 + 52. - 47. / limit;
            // Horizontal 1 DIP strokes straddle rows at fractional heights.
            // Sample the on and off columns of each 3/2 dash instead.
            let dash = s.pixels(R(graph.0 + 12., y - 1., 250., 3.), 1.);
            let luminance = |x: usize| {
                dash.chunks(250)
                    .map(|row| (row[x] >> 8) & 255)
                    .max()
                    .unwrap()
            };
            let contrast = (0..50)
                .filter(|i| luminance(5 * i + 1).abs_diff(luminance(5 * i + 4)) > 30)
                .count();
            assert!(contrast > 20, "{damping} {limit} {contrast}");
        }
        for f in [0.1234, 0.4931, 0.8125] {
            let x = graph.0 + 12. + (graph.2 - 24.) * f;
            let y = graph.1 + 52. - 47. * response.at(f as f64) / limit;
            ui.hover(x, graph.y());
            s.draw(&mut ui, 1.);
            assert_eq!(ui.pt.hover, "response_curve");
            let marker = s.pixels(R(x - 4., y - 4., 8., 8.), 1.);
            assert!(marker.iter().any(|c| *c == ink) && marker.iter().any(|c| *c == theme.stage));
        }
        ui.hover(0., 0.);
        s.draw(&mut ui, 1.);
        assert!(s.pixels(graph, 1.) == base);
    }
    ui.shutdown();
}
fn source(ui: &mut Ui, name: &str, track: PointerTrack, seconds: f64, crop: f32) {
    let dir = ui.host.profile();
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.miopointer"));
    mio_pointer::save(&file, &track, 10.).unwrap();
    edit(ui, |e| {
        let m=mio_core::model::Model::parse(json!({"Source":e.history.current().metadata["Source"],
            "Width":1920,"Height":1080,"Fps":60,"SourceDuration":10,"Clips":[{"In":0,"Out":seconds}],
            "Scene":{"CropLeft":crop},"PointerPath":file,"Zooms":[]})).unwrap();
        e.automatic = crate::automatic::Automatic::read(&m).unwrap();
        e.commit(m)
    });
}
fn typing() -> PointerTrack {
    PointerTrack {
        typing: Some(
            (0..4)
                .map(|i| TypingPoint {
                    time: 1. + 0.16 * i as f64,
                    x: Some(0.26),
                    y: Some(0.45),
                })
                .collect(),
        ),
        ..Default::default()
    }
}
#[test]
fn manual_zoom_two_modes_eight_scales_custom_timing_and_segment_reentry() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("shot");
    let s = Surface::new(1120, 960);
    let mut input = typing();
    input.samples.push(PointerSample {
        x: 0.73,
        y: 0.31,
        shape: "arrow".into(),
        ..Default::default()
    });
    source(&mut ui, "pointer", input, 10., 0.2);
    ui.screen.clock = 0.5;
    ui.run_action("add_zoom", Value::Null);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.page, "zoom");
    assert_eq!(ui.item(), (1, 0));
    near(num(&state(&ui)["scale"]), 1.8);
    near(num(&state(&ui)["start"]), 0.5);
    near(num(&state(&ui)["end"]), 3.);
    near(ui.time(), 0.5);
    let pos = |ui: &Ui| {
        let m = ui.host.editor.lock().unwrap();
        let z = &m.as_ref().unwrap().history.current().visual[0][0].detail;
        [num(&z["X"]), num(&z["Y"])]
    };
    assert!(hit(&ui, "option:zoom:follow:1").checked);
    near(pos(&ui)[0], 0.73);
    near(pos(&ui)[1], 0.31);
    click_draw(&mut ui, &s, "option:zoom:follow:0");
    assert!(hit(&ui, "option:zoom:follow:0").checked);
    check(&ui, "slide:zoom:scale", [1., 10., 0.05]);
    assert_eq!(hit(&ui, "number:zoom:scale").meta[1], 10.);
    for key in ["enter", "exit"] {
        check(&ui, &format!("slide:zoom:{key}"), [0.04, 5., 0.01])
    }
    assert!(!has(&ui, "prop:zoom:presetTiming"));
    for step in ["1.25", "1.5", "2", "2.5", "3", "4", "6", "10"] {
        let id = format!("option:zoom:scale:{step}");
        click_draw(&mut ui, &s, &id);
        near(num(&state(&ui)["scale"]), step.parse().unwrap());
        assert!(hit(&ui, &id).checked);
    }
    set(&mut ui, &s, "zoom:enter", json!(0.04));
    set(&mut ui, &s, "zoom:exit", json!(4.2));
    near(num(&state(&ui)["enter"]), 0.04);
    near(num(&state(&ui)["exit"]), 4.2);
    click_draw(&mut ui, &s, "prop:zoom:presetTiming");
    assert_eq!(state(&ui)["custom"], false);
    ui.screen.clock = 6.;
    click_draw(&mut ui, &s, "option:zoom:follow:1");
    assert_eq!(state(&ui)["follow"], true);
    near(ui.time(), 0.5);
    near(pos(&ui)[0], 0.73);
    near(pos(&ui)[1], 0.31);
    click_draw(&mut ui, &s, "option:zoom:follow:0");
    near(pos(&ui)[0], 0.6);
    near(pos(&ui)[1], 0.5);
    source(&mut ui, "typing", typing(), 10., 0.2);
    ui.screen.timeline.selection.clear();
    ui.screen.clock = 0.5;
    ui.run_action("add_zoom", Value::Null);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    assert!(hit(&ui, "option:zoom:follow:1").checked);
    near(pos(&ui)[0], 0.26);
    near(pos(&ui)[1], 0.45);
    source(&mut ui, "empty", Default::default(), 10., 0.2);
    ui.screen.timeline.selection.clear();
    ui.screen.clock = 10.;
    ui.run_action("add_zoom", Value::Null);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    near(ui.time(), 9.7);
    assert!(!has(&ui, "option:zoom:follow:1"));
    assert!(hit(&ui, "option:zoom:follow:0").checked);
    near(pos(&ui)[0], 0.6);
    near(pos(&ui)[1], 0.5);
    ui.shutdown();
}
#[test]
fn suggestions_distinguish_short_cropped_empty_and_replace_confirm_undo() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("suggestion");
    for (name, seconds, crop) in [("short", 2., 0.), ("cropped", 10., 0.6)] {
        source(&mut ui, name, typing(), seconds, crop);
        let rev = ui.rev();
        ui.transport("play", false);
        ui.run_action("suggest", Value::Null);
        settle(&mut ui);
        assert!(!ui.playing());
        assert_eq!(ui.rev(), rev);
        assert!(ui.pop.until.is_some());
    }
    source(&mut ui, "active", typing(), 10., 0.);
    ui.screen.clock = 5.;
    ui.run_action("add_zoom", Value::Null);
    settle(&mut ui);
    let before = ui
        .host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    let rev = ui.rev();
    for commit in [false, true] {
        ui.run_action("suggest", Value::Null);
        settle(&mut ui);
        assert_eq!(ui.popup(), "confirm");
        assert_eq!(ui.pop.action, "regenerate");
        assert_eq!(ui.pop.form["value"], 1);
        if !commit {
            ui.key(27);
            assert_eq!(ui.rev(), rev);
            continue;
        }
        ui.run_action("ok", Value::Null);
        settle(&mut ui);
        assert_eq!(ui.rev(), rev + 1);
        assert_eq!(ui.item(), (1, 0));
        assert_eq!(ui.screen.right.page, "zoom");
        assert_eq!(state(&ui)["follow"], true);
        near(ui.time(), num(&state(&ui)["start"]));
    }
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert!(Arc::ptr_eq(
        &before,
        ui.host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
    ));
    ui.shutdown();
}

#[test]
fn motion_curve_grid_preset_gray_and_bilingual_directwrite_readouts() {
    // MotionCurveView.cs places its graph at (12,32) within 90 DIPs. Capture
    // the actual inspector first, then render the expected text at the same
    // subpixel phase with the host's DirectWrite font, bypassing Fields.
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("curve-labels");
    let s = Surface::new(790, 1920);
    ui.dpi = 2.;
    ui.show_panel("motion", false);
    s.draw(&mut ui, 1.);
    click_draw(&mut ui, &s, "option:motion:motion:3");
    let standard = Response::for_camera(Motion::Fast, Tuning::default());
    let tuned = Response::for_camera(
        Motion::Fast,
        Tuning {
            enabled: true,
            spring: Some(Spring {
                damping: 2.,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    for english in [false, true] {
        ui.prefs["language"] = if english { "en" } else { "zh" }.into();
        ui.prefs["theme"] = if english { "light" } else { "dark" }.into();
        ui.hover(0., 0.);
        s.draw(&mut ui, 1.);
        if has(&ui, "prop:motion:reset") {
            click_draw(&mut ui, &s, "prop:motion:reset")
        }
        let theme = Theme::new(english);
        let graph = hit(&ui, "response_curve").r;
        let plot = R(graph.0 + 12., graph.1 + 5., graph.2 - 24., 47.);
        let title = if english { 92. } else { 59. };
        let region = R(
            graph.0 + title + 11.,
            graph.1 - 22.,
            graph.2 - title - 19.,
            18.,
        );
        let check_label = |expected: &str| {
            let actual = s.pixels(region, 2.);
            assert_eq!(
                actual.iter().any(|c| *c != theme.stage),
                !expected.is_empty(),
                "{expected}"
            );
            unsafe { s.ink.rt.BeginDraw() };
            s.ink.rect(region.pad(-1.), theme.stage, 1., 0.);
            s.ink
                .text(expected, region, 11., false, 2, theme.muted, 1.)
                .unwrap();
            unsafe { s.ink.rt.EndDraw(None, None) }.unwrap();
            let target = s.pixels(region, 2.);
            assert!(
                actual == target,
                "{expected} differs at {} pixels",
                actual.iter().zip(&target).filter(|(a, b)| a != b).count()
            );
        };
        check_label("");
        assert_eq!(state(&ui)["curve"], state(&ui)["reference"]);
        assert!(!s.pixels(plot, 2.).contains(&theme.dim));
        for i in 0..=4 {
            let f = i as f32 / 4.;
            for line in [
                R(plot.0 + f * plot.2 - 1., plot.1, 2., plot.3),
                R(plot.0, plot.1 + f * plot.3 - 1., plot.2, 2.),
            ] {
                assert!(
                    s.pixels(line, 2.)
                        .iter()
                        .filter(|c| **c == theme.edge)
                        .count()
                        > 12,
                    "missing grid {line:?}"
                );
            }
        }
        set(&mut ui, &s, "motion:damping", json!(2.));
        assert!(
            s.pixels(plot, 2.)
                .iter()
                .filter(|c| **c == theme.dim)
                .count()
                > 40
        );
        for i in 0..=256 {
            let t = i as f64 / 256.;
            near(num(&state(&ui)["reference"][i]), standard.at(t) as f64);
            near(num(&state(&ui)["curve"][i]), tuned.at(t) as f64);
        }
        let hint = if english {
            "Preset in gray"
        } else {
            "灰线为预设"
        };
        check_label(hint);
        for t in [0., 0.25, 0.5, 0.75, 1.] {
            ui.hover(plot.0 + plot.2 * t as f32, plot.y());
            s.draw(&mut ui, 1.);
            let at = (100. * t) as u32;
            let pct = (100. * tuned.at(t)).round_ties_even() as i32;
            let label = if english {
                format!("{at}% time · {pct}% zoom")
            } else {
                format!("时间 {at}% · 进度 {pct}%")
            };
            check_label(&label);
        }
        ui.hover(plot.x(), plot.1 - 6.);
        s.draw(&mut ui, 1.);
        check_label(hint);
    }
    ui.shutdown();
}
