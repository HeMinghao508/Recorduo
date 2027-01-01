use super::*;
fn reset(ui: &mut Ui, id: &str) {
    press(ui, id, true, false);
    settle(ui)
}
fn edge(ui: &mut Ui, id: &str, right: bool) {
    let r = hit(ui, id).r;
    let x = if right { r.right() - 1. } else { r.0 + 1. };
    ui.down(x, r.y(), false, false);
    ui.up(x, r.y());
    settle(ui)
}

#[test]
fn released_slider_keeps_its_readout_until_commit_or_rejection() {
    let mut ui = fixture("slider-reply");
    let panel = Surface::new(450, 960);
    ui.show_panel("scene", false);
    panel.draw(&mut ui, 1.);
    for stale in [false, true] {
        let r = hit(&ui, "slide:scene:Radius").r;
        let old = num(&ui.screen.right.values["Radius"]);
        let (x, target) = if old < 54. { (r.right() + 5., 108.) } else { (r.0 - 5., 0.) };
        ui.down(r.x(), r.y(), false, false);
        ui.hover(x, r.y());
        let rev = ui.rev();
        if stale { ui.screen.doc["revision"] = json!(rev + 1); }
        ui.up(x, r.y());
        assert!(ui.busy && ui.screen.drag_value.is_none());
        // Paint before tick consumes the worker reply, even on a fast machine.
        panel.draw(&mut ui, 0.016);
        near(num(&hit(&ui, "number:scene:Radius").meta[3]), target);
        near(num(&hit(&ui, "slide:scene:Radius").meta[3]), target);
        spin(&mut ui, |u| !u.busy);
        assert!(ui.screen.displayed_edit().is_none());
        assert_eq!(!ui.status_error.is_empty(), stale);
        panel.draw(&mut ui, 0.016);
        near(num(&hit(&ui, "number:scene:Radius").meta[3]), if stale { old } else { target });
    }
    ui.shutdown();
}

#[test]
fn dual_border_controls_independent_toggle_ranges_color_and_double_reset() {
    let mut ui = fixture("border");
    let panel = Surface::new(450, 960);
    let mut previous = None;
    for page in ["scene", "inset"] {
        ui.show_panel(page, false);
        let name = |id: &str| id.replace('@', page);
        panel.draw(&mut ui, 1.);
        if ui.screen.right.values["Border"] != true {
            click(&mut ui, &name("prop:@:Border"));
            panel.draw(&mut ui, 1.);
        }
        check(&ui, &name("slide:@:BorderWidth"), [0.5, 12., 0.1]);
        check(&ui, &name("slide:@:BorderOpacity"), [0., 1., 0.01]);
        let a = hit(&ui, &name("slide:@:BorderWidth")).r;
        let b = hit(&ui, &name("slide:@:BorderOpacity")).r;
        assert_eq!((a.1, a.2, a.3), (b.1, b.2, b.3));
        assert_eq!(b.0 - a.right(), 14.);
        let high = page == "scene";
        edge(&mut ui, &name("slide:@:BorderWidth"), high);
        panel.draw(&mut ui, 1.);
        edge(&mut ui, &name("slide:@:BorderOpacity"), !high);
        panel.draw(&mut ui, 1.);
        click(&mut ui, &name("hexfield:@:BorderColor"));
        ui.input(if high { "ab20fe" } else { "#00adcc" }.to_owned());
        ui.blur_inline();
        settle(&mut ui);
        let s = ui.screen.right.values.clone();
        near(num(&s["BorderWidth"]), if high { 12. } else { 0.5 });
        near(num(&s["BorderOpacity"]), if high { 0. } else { 1. });
        assert_eq!(s["BorderColor"], if high { "#AB20FE" } else { "#00ADCC" });
        panel.draw(&mut ui, 1.);
        let tile = hit(&ui, &name("color:@:BorderColor")).r;
        let code = colors::hex(strv(&s["BorderColor"])).unwrap();
        assert!(
            panel
                .pixels(tile.center(5., 5.), 1.)
                .iter()
                .all(|&v| v == code)
        );
        click(&mut ui, &name("prop:@:Border"));
        panel.draw(&mut ui, 1.);
        assert!(!has(&ui, &name("slide:@:BorderOpacity")));
        click(&mut ui, &name("prop:@:Border"));
        panel.draw(&mut ui, 1.);
        for key in ["BorderWidth", "BorderColor", "BorderOpacity"] {
            assert_eq!(s[key], ui.screen.right.values[key])
        }
        if let Some(old) = previous {
            let (op, args) = ui.inspect("scene", "read", Value::Null);
            assert_eq!(
                commands::invoke(&ui.host, op, args).unwrap()["settings"],
                old
            );
        }
        previous = Some(s);
    }
    for page in ["inset", "scene"] {
        ui.show_panel(page, false);
        panel.draw(&mut ui, 1.);
        for key in ["BorderWidth", "BorderOpacity", "BorderColor"] {
            reset(&mut ui, &format!("reset:{page}:{key}"));
            panel.draw(&mut ui, 1.);
        }
        let s = &ui.screen.right.values;
        near(num(&s["BorderWidth"]), 1.5);
        near(num(&s["BorderOpacity"]), 1.);
        assert_eq!(s["BorderColor"], "#67676B");
        assert_eq!(s["Border"], true);
    }
    ui.shutdown();
}

#[test]
fn hsv_endpoints_drag_reflow_gray_escape_and_last_valid_hex_survive_blur() {
    let mut ui = fixture("hsv");
    let target = Surface::new(1152, 1920);
    ui.show_panel("scene", false);
    let original = ui.screen.right.values["BorderColor"].clone();
    let rev = ui.rev();
    target.draw(&mut ui, 1.);
    click(&mut ui, "color:scene:BorderColor");
    assert_eq!(ui.pop.form["inline"], true);
    for (width, dpi) in [(328., 1.), (224., 2.), (361., 1.25)] {
        ui.dpi = dpi;
        ui.screen.right.area = R(18., 16., width, 920.);
        target.draw(&mut ui, 1.);
        let sv = hit(&ui, "sat");
        let hue = hit(&ui, "hue");
        near(num(&sv.meta[1]), 112.);
        near(num(&hue.meta[1]), 14.);
        let h = hue.r;
        ui.down(h.x(), h.y(), false, false);
        assert_eq!(ui.drag(), "hue");
        for (x, expected) in [(h.0 - 33., 0.), (h.right() + 33., 1.), (h.x(), 0.5)] {
            ui.hover(x, h.y());
            near(ui.pop.hsv[0] as f64, expected)
        }
        ui.up(h.x(), h.y());
        let r = sv.r;
        ui.down(r.x(), r.y(), false, false);
        ui.hover(r.0 - 250., r.1 - 55.);
        assert_eq!(ui.pop.form["value"], "#FFFFFF");
        ui.hover(r.right() + 2., r.bottom() + 8.);
        assert_eq!(ui.pop.form["value"], "#000000");
        ui.up(r.right() + 180., r.1 - 160.);
        assert_eq!(ui.pop.form["value"], "#00FFFF");
        ui.set_color("888888");
        near(ui.pop.hsv[0] as f64, 0.5);
        ui.down(h.x(), h.y(), false, false);
        ui.hover(h.0 - 120., h.y());
        ui.abort();
        near(ui.pop.hsv[0] as f64, 0.5);
        assert_eq!(ui.pop.form["value"], "#888888");
        target.draw(&mut ui, 1.);
        let center = target.pixels(h.center(4., 3.), dpi);
        assert!(
            center
                .iter()
                .any(|v| v >> 16 <= 2 && ((v >> 8) & 255) > 252 && (v & 255) > 252),
            "{h:?} @ {dpi} {center:x?}"
        );
    }
    ui.key(27);
    assert_eq!(ui.rev(), rev);
    assert_eq!(ui.screen.right.values["BorderColor"], original);
    for (key, expected) in [
        (27, original.clone()),
        (13, json!("#AA77FF")),
        (0, json!("#3451BF")),
    ] {
        target.draw(&mut ui, 1.);
        click(&mut ui, "hexfield:scene:BorderColor");
        assert_eq!(ui.input_limit(), 7);
        ui.input(if key == 0 { "3451bf" } else { "#aa77ff" }.into());
        ui.input("#321".into());
        if key == 0 {
            ui.blur_inline()
        } else {
            ui.key(key)
        }
        settle(&mut ui);
        assert_eq!(ui.screen.right.values["BorderColor"], expected);
    }
    ui.shutdown()
}

#[test]
fn shadow_dial_crosses_zero_honors_shift_dead_zone_direct_entry_and_reveal() {
    let mut ui = fixture("shadow");
    let target = Surface::new(460, 810);
    ui.show_panel("scene", false);
    ui.screen.right.area = R(18., 16., 328., 518.);
    target.draw(&mut ui, 1.);
    ui.screen.right.y = ui.screen.right.max;
    target.draw(&mut ui, 1.);
    click(&mut ui, "option:scene:PhysicalShadow:0");
    target.draw(&mut ui, 1.);
    assert!(!has(&ui, "dial:scene:LightAngle"));
    ui.screen.right.y = ui.screen.right.max;
    target.draw(&mut ui, 1.);
    click(&mut ui, "option:scene:PhysicalShadow:1");
    target.draw(&mut ui, 1.);
    target.draw(&mut ui, 1.);
    check(&ui, "slide:scene:Shadow", [0., 1., 0.01]);
    check(&ui, "slide:scene:ShadowLength", [0., 240., 1.]);
    check(&ui, "slide:scene:Softness", [0.1, 2., 0.01]);
    let dial = "dial:scene:LightAngle";
    let d = hit(&ui, dial).r;
    assert_eq!((d.2, d.3), (80., 80.));
    let point = |degrees: f32| {
        let (x, y) = light_direction(degrees);
        (d.x() + 33. * x, d.y() + 33. * y)
    };
    let (x, y) = point(359.);
    ui.down(x, y, false, false);
    assert_eq!(ui.drag(), dial);
    let angle = |ui: &Ui| ui.screen.drag_value.as_ref().unwrap().1;
    near(angle(&ui), 359.);
    ui.hover(d.x() + 3., d.y() + 3.);
    near(angle(&ui), 359.);
    let (x, y) = point(1.);
    ui.hover(x, y);
    near(angle(&ui), 1.);
    ui.mouse_modifiers(4);
    for (angle_in, want) in [(6., 0.), (9., 15.), (173., 180.), (354., 0.)] {
        let (x, y) = point(angle_in);
        ui.hover(x, y);
        near(angle(&ui), want);
    }
    ui.mouse_modifiers(0);
    ui.up(x, y);
    settle(&mut ui);
    target.draw(&mut ui, 1.);
    near(num(&ui.screen.right.values["LightAngle"]), 1.);
    let mut keyboard = Keyboard::isolated();
    for (key, expected) in [
        (37, 0.),
        (40, 359.),
        (38, 0.),
        (39, 1.),
        (37, 346.),
        (39, 1.),
    ] {
        keyboard.shift(expected == 346. || num(&ui.screen.right.values["LightAngle"]) == 346.);
        ui.key(key);
        settle(&mut ui);
        target.draw(&mut ui, 1.);
        near(num(&ui.screen.right.values["LightAngle"]), expected);
    }
    click(&mut ui, "number:scene:LightAngle");
    ui.input("298°".into());
    ui.key(13);
    settle(&mut ui);
    near(num(&ui.screen.right.values["LightAngle"]), 298.);
    target.draw(&mut ui, 1.);
    reset(&mut ui, "reset:scene:LightAngle");
    near(num(&ui.screen.right.values["LightAngle"]), 333.);
    reset(&mut ui, "reset:scene:ShadowLength");
    near(num(&ui.screen.right.values["ShadowLength"]), 96.);
    ui.shutdown()
}
