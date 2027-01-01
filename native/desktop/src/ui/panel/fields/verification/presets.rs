use super::*;
use std::{fs, os::windows::fs::OpenOptionsExt};

fn open(ui: &mut Ui, s: &Surface) {
    ui.show_panel("presets", false);
    s.draw(ui, 1.);
    assert_eq!(ui.screen.right.page, "presets");
    assert!(ui.screen.right.area.2 <= 419. && ui.screen.right.area.3 <= 446.);
    assert_eq!(ui.pt.focus, "preset_save");
}
fn save(ui: &mut Ui, name: &str) {
    click(ui, "preset_save");
    assert!(ui.creating_preset());
    ui.input(name.to_owned());
    ui.key(13);
    settle(ui);
    assert_ne!(ui.screen.right.page, "presets");
    assert_eq!(ui.pt.focus, "panel:presets");
}
fn expected_failure(ui: &mut Ui, input: &str) {
    ui.input(input.to_owned());
    ui.key(13);
    spin(ui, |u| !u.busy);
    assert!(!ui.status_error.is_empty());
    assert_eq!(ui.pop.action, "preset_name");
    assert_eq!(ui.pop.input, input);
    ui.status_error.clear();
}
#[test]
fn starter_deletion_empty_list_name_limits_and_profile_restart() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("presets-keys");
    let s = Surface::new(1120, 960);
    ui.show_panel("cursor", false);
    let rev = ui.rev();
    open(&mut ui, &s);
    assert_eq!(ui.screen.right.values["rows"][0]["key"], "Starter");
    assert_eq!(ui.screen.right.values["rows"][0]["name"], "默认01");
    for op in ["apply", "default", "update", "rename", "delete"] {
        assert!(has(&ui, &format!("preset:{op}:0")));
    }
    ui.key(36);
    ui.key(46);
    s.draw(&mut ui, 1.);
    click(&mut ui, "preset:confirm:0");
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.values["rows"], json!([]));
    assert_eq!(ui.pt.focus, "preset_save");
    assert!(!has(&ui, "preset:apply:0"));
    ui.key(9);
    assert_eq!(ui.pt.focus, "preset:add:0");
    ui.key(9);
    assert_eq!(ui.pt.focus, "preset_save");
    ui.key(36);
    ui.key(113);
    ui.key(46);
    assert!(ui.popup().is_empty() && ui.screen.right.values["pending"].is_null());
    save(&mut ui, "No padding");
    assert_eq!(ui.screen.right.page, "cursor");
    open(&mut ui, &s);
    assert_eq!(array(&ui.screen.right.values["rows"]).len(), 1);
    assert!(has(&ui, "preset:delete:0"));
    save(&mut ui, "无留白");
    open(&mut ui, &s);
    click(&mut ui, "preset_save");
    for bad in ["无留白", "NO PADDING", "abc\tdef", ""] {
        expected_failure(&mut ui, bad)
    }
    let max = "🔍".repeat(14);
    expected_failure(&mut ui, &format!("{max}a"));
    ui.input(max.clone());
    ui.key(13);
    settle(&mut ui);
    let next = crate::Host {
        home: ui.host.home.clone(),
        data: Some(ui.host.profile()),
        smoke: true,
        ..Default::default()
    };
    let prefs = next.prefs().unwrap();
    let saved = prefs.styles.saved();
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[0].1["Name"], max);
    assert_eq!(saved[1].1["Name"], "无留白");
    assert_eq!(saved[2].1["Name"], "No padding");
    assert_eq!(ui.rev(), rev);
    ui.shutdown();
}
#[test]
fn default_star_switches_and_clears_without_applying_or_closing() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("presets-default-star");
    let s = Surface::new(1120, 960);
    let snapshot = |ui: &Ui| {
        ui.host.editor.lock().unwrap().as_ref().unwrap().history.current().clone()
    };
    let before = snapshot(&ui);
    let revision = ui.rev();
    let mut custom = before.take_style("Presentation");
    custom["SavedOrder"] = json!(20);
    custom["Scene"]["Color"] = json!("#125984");
    ui.host.update_prefs(|p| p.styles.set("All1".into(), custom)).unwrap();
    ui.prefs["language"] = json!("zh");
    ui.prefs["overrideMotion"] = json!(true);
    ui.show_panel("scene", false);
    open(&mut ui, &s);
    let star = "preset:default:0";
    let starter = "preset:default:1";
    let first = hit(&ui, star);
    assert_eq!(first.meta, "All1");
    assert_eq!(first.tip, "设为默认");
    assert!(!first.checked && hit(&ui, starter).checked);
    assert!(hit(&ui, "preset:apply:0").r.right() <= first.r.0);
    assert!(first.r.right() <= hit(&ui, "preset:update:0").r.0);
    ui.screen.right.values["draft"] = json!("Next");
    click(&mut ui, star);
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.page, "presets");
    assert_eq!(ui.pt.focus, star);
    assert_eq!(ui.screen.right.values["draft"], "Next");
    assert_eq!(ui.prefs["overrideMotion"], false);
    assert!(hit(&ui, star).checked && !hit(&ui, starter).checked);
    assert_eq!(hit(&ui, star).tip, "取消默认");
    if let Some(dir) = std::env::var_os("MIO_HUD_PROOF") {
        let area = ui.screen.right.area.pad(-6.);
        let w = area.2 as usize;
        let h = area.3 as usize;
        let bytes: Vec<_> = s.pixels(area, 1.).iter().flat_map(|c| c.to_le_bytes()).collect();
        crate::verify::observe::save(&PathBuf::from(dir).join("default-star.png"), &bytes, w, h, w * 4).unwrap();
    }
    assert_eq!(ui.rev(), revision);
    assert!(Arc::ptr_eq(&before, &snapshot(&ui)));
    ui.key(32);
    settle(&mut ui);
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.page, "presets");
    assert_eq!(ui.pt.focus, star);
    assert!(!hit(&ui, star).checked && !hit(&ui, starter).checked);
    ui.key(27);
    open(&mut ui, &s);
    assert!(!hit(&ui, star).checked && !hit(&ui, starter).checked);
    assert_eq!(ui.rev(), revision);
    assert!(Arc::ptr_eq(&before, &snapshot(&ui)));
    ui.shutdown();
}
#[test]
fn f2_tab_cycle_rename_locked_profile_retry_scroll_and_outside_cancel() {
    let mut keys = Keyboard::isolated();
    let mut ui = fixture("presets-nav");
    let s = Surface::new(1120, 960);
    ui.host
        .update_prefs(|p| {
            p.styles = Default::default();
            for i in 1..=10 {
                p.styles.set(
                    format!("All{i}"),
                    json!({"Name":format!("Stored {i}"),"SavedOrder":i}),
                )?;
            }
            Ok(())
        })
        .unwrap();
    ui.show_panel("cursor", false);
    open(&mut ui, &s);
    let file = ui.host.profile().join("preferences.json");
    let bytes = fs::read(&file).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    let top = hit(&ui, "preset_save").r;
    keys.shift(true);
    ui.key(9);
    keys.shift(false);
    assert_eq!(ui.pt.focus, "preset:delete:9");
    s.draw(&mut ui, 1.);
    assert!(has(&ui, "preset:delete:9"));
    assert!(ui.screen.right.y > 0.);
    assert_eq!(hit(&ui, "preset_save").r.1, top.1);
    for id in [
        "preset_save",
        "preset:add:0",
        "preset:apply:0",
        "preset:default:0",
        "preset:update:0",
        "preset:rename:0",
    ] {
        ui.key(9);
        assert_eq!(ui.pt.focus, id);
    }
    ui.key(113);
    assert_eq!(ui.pop.input, "Stored 10");
    ui.key(9);
    assert_eq!(ui.pt.focus, "cancel");
    ui.key(9);
    assert_eq!(ui.pt.focus, "ok");
    ui.key(9);
    assert_eq!(ui.pt.focus, "");
    expected_failure(&mut ui, "Renamed");
    assert_eq!(fs::read(&file).unwrap(), bytes);
    drop(lock);
    ui.key(13);
    settle(&mut ui);
    assert_eq!(ui.screen.right.values["rows"][0]["name"], "Renamed");
    assert_eq!(ui.pt.focus, "preset:apply:0");
    ui.key(46);
    assert_eq!(ui.pt.focus, "preset:confirm:0");
    ui.key(9);
    assert_eq!(ui.pt.focus, "preset:cancel:0");
    ui.key(13);
    assert_eq!(ui.pt.focus, "preset:apply:0");
    ui.key(46);
    s.draw(&mut ui, 1.);
    assert!(has(&ui, "preset:confirm:0"));
    ui.down(10., 300., false, false);
    ui.up(10., 300.);
    assert_eq!(ui.screen.right.page, "cursor");
    assert_eq!(ui.pt.focus, "panel:presets");
    open(&mut ui, &s);
    assert_eq!(ui.screen.right.values["rows"][0]["name"], "Renamed");
    ui.key(27);
    ui.shutdown();
}
#[test]
fn wallpaper_blend_camera_sound_and_border_preview_roundtrip_undo() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("presets-preview");
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        let metadata = Arc::make_mut(&mut m.metadata);
        metadata["Microphone"] = json!({"Path":metadata["Source"],"Muted":true,"Volume":0.7,"Voice":{"Enabled":false,"Strength":0.3}});
        e.commit(m);
    });
    let s = Surface::new(1120, 960);
    ui.prefs["language"] = "en".into();
    let source = ui
        .host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    let mut style = source.take_style("Sample");
    let wall = mio_scene::native::WALLPAPERS[0].0;
    style["Scene"]["Background"] = "solid".into();
    style["Scene"]["Color"] = "#33AA4E".into();
    style["Scene"]["Border"] = true.into();
    style["Scene"]["BorderWidth"] = json!(3.5);
    style["Scene"]["BorderColor"] = "#8A266A".into();
    style["Webcam"]["Size"] = json!(0.5);
    let outline = json!({"Enabled":true,"Color":"#FF655F","Width":6.5,"Opacity":0.64});
    style["Webcam"]["Outline"] = outline.clone();
    style["WebcamBorder"] = outline;
    style["Sounds"] = json!({"Mouse":true,"Preset":"mechanical","MouseVolume":0.42,"Keyboard":true,"KeyboardVolume":0.81});
    style["Voice"] = json!({"Enabled":true,"Strength":0.75});
    style["Camera"] = json!({"Motion":2,"Blur":1.5,"Connect":false,"SafeArea":0.5});
    style["Shortcuts"] = json!({"Animation":"island","Position":"auto","IslandColor":"#131931","Size":1.5,"Hold":2.,"IslandTopMargin":35});
    style["SavedOrder"] = 3.into();
    ui.host
        .update_prefs(|p| {
            p.styles = Default::default();
            p.styles.set("All1".into(), style.clone())?;
            let mut blend = style.clone();
            blend["Webcam"] = Value::Null;
            blend["Name"] = "Blend".into();
            blend["Scene"]["Background"] = "gradient".into();
            blend["Scene"]["Color"] = "#FF0000".into();
            blend["Scene"]["Color2"] = "#0000FF".into();
            blend["Scene"]["Aspect"] = json!(1.);
            blend["SavedOrder"] = 2.into();
            p.styles.set("All2".into(), blend.clone())?;
            blend["Name"] = "Paper".into();
            blend["Scene"]["Background"] = "wallpaper".into();
            blend["Scene"]["Wallpaper"] = wall.into();
            blend["SavedOrder"] = 1.into();
            p.styles.set("All3".into(), blend)
        })
        .unwrap();
    ui.show_panel("scene", false);
    open(&mut ui, &s);
    spin(&mut ui, |u| u.images.contains_key(wall));
    s.draw(&mut ui, 1.);
    let tile = |i| {
        let h = hit(&ui, &format!("preset:apply:{i}"));
        assert!(h.tip.ends_with("Mechanical clicks 42% · Typing 81%"));
        R(h.r.0 + 6., h.r.1 + 8., 60., 38.)
    };
    let row = tile(0);
    let solid = s.pixels(row, 1.);
    assert_eq!(solid.len(), 60 * 38);
    assert!(solid.iter().filter(|c| **c == 0x33AA4E).count() > 220);
    assert!(
        solid
            .iter()
            .filter(|c| **c >> 16 > 210 && (**c & 255) > 210)
            .count()
            > 80
    );
    let blend = tile(1);
    let sample = |x: f32| s.pixels(R(blend.0 + x, blend.y(), 2., 1.), 1.)[0];
    assert!(sample(3.) >> 16 > sample(55.) >> 16);
    assert!((sample(3.) & 255) < (sample(55.) & 255));
    let picture = s.pixels(tile(2).pad(2.), 1.);
    assert!(
        picture
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            > 50
    );
    let rev = ui.rev();
    click(&mut ui, "preset:apply:0");
    assert_eq!(ui.screen.right.page, "scene");
    assert_eq!(ui.rev(), rev + 1);
    let applied = ui
        .host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    near(num(&applied.metadata["Scene"]["BorderWidth"]), 3.5);
    near(num(&applied.metadata["Webcam"]["Outline"]["Width"]), 6.5);
    assert_eq!(applied.metadata["Scene"]["Color"], "#33AA4E");
    let d = &applied.metadata;
    assert_eq!(d["Camera"]["Motion"], 2);
    assert_eq!(d["Camera"]["Connect"], false);
    near(num(&d["Camera"]["Blur"]), 1.5);
    assert_eq!(d["Shortcuts"]["Animation"], "island");
    assert_eq!(d["Shortcuts"]["IslandColor"], "#131931");
    near(num(&d["Shortcuts"]["IslandTopMargin"]), 35.);
    assert_eq!(d["Microphone"]["Voice"], style["Voice"]);
    for key in ["Path", "Muted", "Volume"] {
        assert_eq!(d["Microphone"][key], source.metadata["Microphone"][key]);
    }
    for key in [
        "ShowKeys",
        "Visible",
        "UseReal",
        "OriginalPrimary",
        "Library",
    ] {
        assert_eq!(d["Cursor"][key], source.metadata["Cursor"][key]);
    }
    assert_eq!(
        applied.metadata["Webcam"]["Path"],
        source.metadata["Webcam"]["Path"]
    );
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    let undone = ui
        .host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    assert!(Arc::ptr_eq(&source, &undone));
    ui.shutdown();
}
