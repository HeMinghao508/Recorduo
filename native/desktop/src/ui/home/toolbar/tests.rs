use super::*;
use crate::ui::tests::raster::{Pixels, Raster, isolated};

impl Ui {
    pub(crate) fn proof_toolbar_menu(&mut self, animated: bool) {
        assert!(self.host.smoke);
        self.effects=animated;
        self.prefs["theme"]=json!("dark");
        self.lobby.sources=(1..=10).map(|i|json!({
            "name":format!("Display {i}  ·  2560 × 1600"),"source":{"kind":"display"}
        })).collect();
        self.hits.push(Hit{id:"source".into(),r:R(26.,self.lobby.bar_y+9.,132.,36.),..Default::default()});
        self.toolbar_sources("all");
    }
}

#[test]
fn window_pick_drag_preserves_source_on_cancel_and_commits_by_identity() {
    use mio_capture::source::{Source, Target};
    let mut ui=isolated("window-picker");
    ui.start_toolbar();
    ui.effects=false;
    let (w,h)=(Ui::TOOLBAR_WIDTH as u32,Ui::TOOLBAR_HEIGHT as u32);
    ui.resize(w,h,1.);
    let screen=json!({"name":"Display","source":{"kind":"display","monitor":1}});
    let target=|handle|Target{name:"Demo".into(),source:Source::Window{handle,owner:17}};
    ui.refresh_sources(&json!([screen.clone(),target(111)]));
    let raster=Raster::new(w,h);
    let press=|ui:&mut Ui|{
        raster.ink_frame(1.,|ink|{ui.draw(ink,false);});
        ui.down(178.,27.,false,false);
        assert!(ui.window_pressed()&&!ui.picking_window()&&!ui.busy&&ui.pop.menu.is_empty());
        ui.hover(184.,26.);
        assert!(!ui.picking_window());
        ui.hover(-15.,-60.);
        assert!(ui.picking_window());
    };
    press(&mut ui);
    ui.key(27);
    ui.up(178.,27.);
    assert!(!ui.busy&&ui.drag().is_empty()&&ui.lobby.source==0);
    press(&mut ui);
    ui.finish_window_pick(None);
    assert_eq!(ui.lobby.source,0);
    press(&mut ui);
    ui.finish_window_pick(Some(target(222)));
    assert_eq!(ui.capture_options().unwrap()["options"]["source"]["handle"],222);
    assert!(ui.pop.menu.is_empty()&&!ui.lobby.started);
    // The same picker remains draggable after switching from a display to a window.
    press(&mut ui);
    ui.finish_window_pick(Some(target(111)));
    assert_eq!(ui.lobby.source,1);
    assert_eq!(ui.lobby.sources.len(),3);
    assert_eq!(ui.capture_options().unwrap()["options"]["source"]["handle"],111);
    // A click keeps the picker active after release. Escape preserves the selected window.
    ui.down(178.,27.,false,false);
    ui.up(178.,27.);
    assert!(ui.picking_window()&&!ui.busy&&ui.pop.menu.is_empty());
    ui.key(27);
    assert!(!ui.picking_window()&&ui.drag().is_empty()&&ui.lobby.source==1);
    ui.down(92.,27.,false,false);
    assert!(ui.busy&&!ui.window_pressed(), "the source button requests a list on press");
    ui.up(92.,27.);
    ui.shutdown();
}

#[test]
fn recording_area_menu_selection_reset_and_reenumeration() {
    use mio_capture::source::{Bounds, Source, Target};
    let mut ui = isolated("area-source");
    ui.start_toolbar();
    ui.effects = false;
    ui.prefs["language"] = json!("en");
    let (w, h) = (Ui::TOOLBAR_WIDTH as u32, (Ui::TOOLBAR_HEIGHT + Ui::TOOLBAR_SPACE) as u32);
    ui.resize(w, h, 1.);
    let screen = Bounds { left:-1920, top:0, right:0, bottom:1080 };
    let mut display = json!({"name":"Screen","source":{"kind":"display","monitor":11,
        "device":"test","screen":screen}});
    let window = json!({"name":"Window","source":{"kind":"window","handle":45,"owner":32}});
    ui.refresh_sources(&json!([display, window]));
    let raster = Raster::new(w, h);
    let draw = |ui: &mut Ui| raster.ink_frame(1., |ink| { ui.draw(ink, false); });
    let check_divider = |ui: &mut Ui, next: usize| {
        let x = ui.pop.rect.x();
        let y = ui.pop.rect.1 + 5. + next as f32 * 28.;
        assert_eq!(ui.menu_hit(x, y).id, "menu_gap");
        let pixels = draw(ui);
        assert_ne!(pixels.rgb(x, y), pixels.rgb(x, y - 2.));
        let row = |i: usize| ui.hits.iter().find(|h| h.id == format!("menu:{i}")).unwrap().r;
        for i in 0..ui.pop.menu.len() {
            let r = row(i);
            assert_eq!(ui.menu_hit(r.x(), r.y()).r, r);
            if i > 0 { assert_eq!(r.1 > row(i-1).bottom(), i == next); }
        }
        for dy in [-2., 0., 2.] { assert_eq!(ui.menu_hit(x, y + dy).id, "menu_gap"); }
    };
    let selected = |ui: &Ui| ui.capture_options().unwrap()["options"]["source"].clone();
    draw(&mut ui);
    ui.toolbar_sources("all");
    assert_eq!(ui.pop.checked, Some(1));
    assert_eq!(ui.text(&ui.pop.menu[0].0), "Custom area");
    assert_eq!(ui.pop.menu[0].1, "pick_area");
    assert!(ui.pop.menu[0].2.is_null());
    check_divider(&mut ui, 1);
    let first = ui.hits.iter().find(|h| h.id == "menu:0").unwrap().clone();
    ui.click(first);
    draw(&mut ui);
    // The smoke host skips the desktop picker. No intermediate ratio menu remains.
    assert!(ui.pop.menu.is_empty());
    assert!(!ui.hits.iter().any(|h| h.id.starts_with("menu:")));
    ui.finish_area_pick(None);
    assert_eq!(selected(&ui), display["source"]);
    let area = |left| Target {
        name:"1280 × 720".into(),
        source:Source::Region { device:"test".into(), monitor:11, screen,
            rect:Bounds {left, top:90, right:left+1280, bottom:810} },
    };
    let epoch = ui.lobby.source_epoch;
    ui.finish_area_pick(Some(area(-1800)));
    assert_ne!(ui.lobby.source_epoch, epoch);
    assert_eq!(selected(&ui), json!(area(-1800).source));
    ui.finish_area_pick(Some(area(-1600)));
    ui.finish_area_pick(None);
    assert_eq!(ui.lobby.sources.len(), 3);
    ui.refresh_sources(&json!([window,display]));
    assert_eq!(selected(&ui), json!(area(-1600).source));
    draw(&mut ui);
    assert!(ui.hits.iter().any(|h| h.id=="source" && h.tip.contains("Region  ·  1280 × 720")));
    ui.toolbar_sources("all");
    assert_eq!(ui.pop.checked, Some(1));
    assert_eq!(ui.pop.menu[1].2, ui.lobby.source);
    check_divider(&mut ui, 2);
    ui.key(40);
    assert_eq!((ui.pop.checked, ui.pop.selected), (Some(1), 2));
    ui.key(13);
    assert!(ui.pop.menu.is_empty());
    assert_eq!(selected(&ui), window["source"]);
    ui.run_action("device:source", json!(1));
    assert_eq!(selected(&ui), display["source"]);
    ui.run_action("device:source", json!(2));
    display["source"]["screen"]["left"] = json!(-1440);
    ui.refresh_sources(&json!([display,window]));
    assert!(ui.capture_options().is_err(), "changed geometry must not retarget the display");
    ui.shutdown();
}

#[test]
#[ignore = "Creates noninteractive overlay windows on a private desktop"]
fn private_area_guide_keeps_the_crop_clear_and_follows_the_take() {
    use crate::shell::native_tests::{isolated_window, private_desktop};
    use mio_capture::source::{Bounds, Desktop, Source, SystemDesktop, Target};
    use std::ptr::null_mut;
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::{
        Input::KeyboardAndMouse::GetFocus, WindowsAndMessaging::*,
    }};
    private_desktop(|| isolated_window(|bar, ui| unsafe {
        let display = SystemDesktop.displays().unwrap().into_iter().find(|d| d.primary).unwrap();
        let screen = display.screen;
        let rect = Bounds { left: screen.left + 42, top: screen.top + 64,
            right: screen.left + 362, bottom: screen.top + 244 };
        let source = Source::Region { device: display.name, monitor: display.handle, screen, rect };
        ui.start_toolbar();
        ui.finish_area_pick(Some(Target { source:source.clone(), name:"320 × 180".into() }));
        let next = |prev| FindWindowExW(null_mut(), prev, windows_sys::w!("Mio.Native.WindowPicker"), null_mut());
        SetWindowPos(bar, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
        let focus = GetFocus();
        ui.sync_area_guide(None);
        let edge = next(null_mut());
        assert!(!edge.is_null(), "{}", ui.status_error);
        let shade = next(edge);
        assert!(!shade.is_null() && next(shade).is_null());
        assert_eq!(GetFocus(), focus);
        for (hwnd, alpha) in [(edge, 238), (shade, 72)] {
            assert_ne!(IsWindowVisible(hwnd), 0);
            let mut affinity = 0;
            assert_ne!(GetWindowDisplayAffinity(hwnd, &mut affinity), 0);
            assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE);
            assert_eq!(SendMessageW(hwnd, WM_NCHITTEST, 0, 0), HTTRANSPARENT as isize);
            let mut a = 0;
            assert_ne!(GetLayeredWindowAttributes(hwnd, null_mut(), &mut a, null_mut()), 0);
            assert_eq!(a, alpha);
            let mut bounds = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut bounds), 0);
            let crop = RECT { left: rect.left - bounds.left, top: rect.top - bounds.top,
                right: rect.right - bounds.left, bottom: rect.bottom - bounds.top };
            let mask = CreateRectRgn(0, 0, 0, 0);
            assert_ne!(GetWindowRgn(hwnd, mask), 0);
            assert_eq!(RectInRegion(mask, &crop), 0);
            for (x,y) in [(crop.left-1,crop.top), (crop.right,crop.top),
                          (crop.left,crop.top-1), (crop.left,crop.bottom)] {
                assert_ne!(PtInRegion(mask,x,y), 0);
            }
            assert_eq!(PtInRegion(mask,crop.left-30,crop.top) != 0, hwnd==shade);
            DeleteObject(mask);
        }
        for phase in ["countdown", "recording", "paused"] {
            ui.proof_hud(phase);
            if phase == "paused" { ShowWindow(bar, SW_MINIMIZE); }
            ui.sync_area_guide(Some(&source));
            assert_ne!(IsWindowVisible(edge), 0);
            assert_ne!(IsWindowVisible(shade), 0);
        }
        ui.proof_hud("finalizing");
        ui.sync_area_guide(Some(&source));
        assert!(next(null_mut()).is_null());
    }));
}

#[test]
fn both_grips_hover_press_reverse_and_release_without_stealing_clicks() {
    let mut ui = isolated("grip");
    ui.prefs["theme"] = json!("dark");
    ui.start_toolbar();
    for (width, height, stage) in [(444, 54, ""), (288, 60, "recording")] {
        ui.proof_hud(stage);
        ui.resize(width, height, 1.);
        let raster = Raster::new(width, height);
        let draw = |ui: &mut Ui, elapsed| {
            ui.last = Instant::now() - Duration::from_millis(elapsed);
            raster.ink_frame(1., |ink| { ui.draw(ink, false); })
        };
        let center = height as f32 / 2.;
        let region = R(8., center - 15., 12., 30.);
        ui.effects = false;
        let idle = draw(&mut ui, 16);
        ui.effects = true;
        ui.grip_feedback(true, false);
        let middle = draw(&mut ui, 16);
        let brightness = |p: &crate::ui::tests::raster::Pixels| p.rgb(14., center) & 255;
        for _ in 0..4 { draw(&mut ui, 40); }
        let hover = draw(&mut ui, 16);
        assert!(brightness(&idle) < brightness(&middle) && brightness(&middle) < brightness(&hover));
        assert!(hover.rgb(14., center - 11.) != idle.rgb(14., center - 11.));
        ui.grip_feedback(true, true);
        draw(&mut ui, 16);
        assert!(!ui.grip_settled());
        draw(&mut ui, 40);
        let held = draw(&mut ui, 40);
        assert!(ui.grip_settled() && brightness(&held) > brightness(&hover));
        assert_eq!(held.rgb(14., center - 9.), idle.rgb(8., center));
        ui.grip_feedback(true, false);
        draw(&mut ui, 16);
        ui.grip_feedback(false, false);
        for _ in 0..5 { draw(&mut ui, 40); }
        let released = draw(&mut ui, 40);
        let coverage = |p: &crate::ui::tests::raster::Pixels| p.count(region, |v| v != idle.rgb(8., center));
        assert_eq!(coverage(&released), coverage(&idle));
        assert_eq!(brightness(&released), brightness(&idle));
        assert!(ui.hit(14., center).is_none() && ui.drag().is_empty());
    }
    ui.shutdown();
}

#[test]
fn toolbar_sources_switches_and_meter_feedback() {
    let mut ui = isolated("toolbar");
    ui.start_toolbar();
    ui.effects = false;
    let (width, height) = (Ui::TOOLBAR_WIDTH as u32, Ui::TOOLBAR_HEIGHT as u32);
    ui.resize(width * 2, height * 2, 2.);
    ui.lobby.sources = vec![
        json!({"name":"Display 1  ·  2560 × 1600","source":{"kind":"display"}}),
        json!({"name":"Window 1","source":{"kind":"window"}}),
    ];
    ui.lobby.shelf = json!({"keys":false,"fps":60,"countdown":3});
    let draw = |ui: &mut Ui, name: &str| {
        let (w, h) = ((ui.w * ui.dpi).round() as usize, (ui.h * ui.dpi).round() as usize);
        let raster = Raster::new(w as u32, h as u32);
        let pixels = raster.ink_frame(ui.dpi, |ink| {
            ui.draw(ink, false);
        });
        for hit in &ui.hits {
            assert!(
                hit.r.0 >= 0. && hit.r.1 >= 0. && hit.r.bottom() <= ui.h + 0.1 && hit.r.right() <= ui.w + 0.1,
                "{}",
                hit.id
            );
        }
        if let Some(dir) = std::env::var_os("MIO_TOOLBAR_PROOF") {
            let path = std::path::PathBuf::from(dir).join(format!("toolbar-{name}.png"));
            let raw = unsafe {
                std::slice::from_raw_parts(pixels.data.as_ptr().cast::<u8>(), pixels.data.len() * 4)
            };
            crate::verify::observe::save(&path, raw, w, h, w * 4).unwrap();
        }
        pixels
    };
    ui.prefs["theme"] = json!("dark");
    let idle_bar = draw(&mut ui, "off");
    idle_bar.near(100., 4., 0x18181b, 242);
    idle_bar.near(340., 27., 0xff564e, 242);
    idle_bar.near(0., 0., 0, 0);
    assert!(ui.hit(13., 27.).is_none(), "leave the grip free for dragging");
    for (x, w, id) in [
        (92., 132., "source"),
        (178., 36., "pick_window"),
        (220., 36., "toggle_device:microphone"),
        (260., 36., "toggle_device:speakers"),
        (300., 36., "toggle_device:camera"),
        (340., 36., "record"),
        (382., 36., "library"),
        (420., 36., "toolbar_more"),
    ] {
        let hit = ui.hit(x, 27.).unwrap();
        assert_eq!(hit.id, id);
        assert_eq!(hit.tip.is_empty(), matches!(x as u32, 220 | 260 | 300 | 340), "{id}");
        assert_eq!(hit.r, R(x - w * 0.5, 9., w, 36.), "{id}");
    }
    assert!(!ui.hits.iter().any(|h| h.id == "countdown"));
    ui.hover(260., 27.);
    assert_eq!(ui.pt.hover, "toggle_device:speakers");
    assert!(draw(&mut ui, "hover").data != idle_bar.data);
    ui.toolbar_leave_pointer();
    // Use local choices only. Closing by clicking the same anchor must
    // restore the logical Tab stop without leaving a painted focus ring.
    ui.key(9);
    assert!(draw(&mut ui, "keyboard").data != idle_bar.data);
    for (key, anchor) in [
        ("camera", "toggle_device:camera"),
        ("microphone", "toggle_device:microphone"),
        ("speakers", "toggle_device:speakers"),
    ] {
        let r = ui.hits.iter().find(|h| h.id == anchor).unwrap().r;
        // Supply the result of a right-click lookup without enumerating hardware.
        ui.devices_listed(
            &json!({"kind":key,"toggle":false}),
            json!({"list":[{"name":"Test device","id":"test"}]}),
        );
        assert_eq!(ui.pop.menu[1].1, format!("device:{key}"));
        assert_eq!(ui.pop.source_id, anchor);
        assert_eq!(ui.pop.anchor, r);
        ui.down(r.x(), r.y(), false, false);
        ui.up(r.x(), r.y());
        assert!(ui.pop.menu.is_empty());
        assert_eq!(ui.pt.focus, anchor);
        assert!(draw(&mut ui, key).data == idle_bar.data, "residual focus on {key}");
    }
    for (kind, indices) in [("all", &[0, 1][..]), ("display", &[0][..]), ("window", &[1][..])] {
        ui.toolbar_sources(kind);
        assert_eq!(ui.pop.source_id, if kind == "window" { "pick_window" } else { "source" });
        let offset = usize::from(kind == "all");
        assert_eq!(ui.pop.menu.len(), indices.len() + offset);
        for (row, &index) in ui.pop.menu[offset..].iter().zip(indices) {
            assert_eq!(row.2, index);
        }
        ui.dismiss_menu();
    }
    ui.pt.focus.clear();
    ui.lobby.chosen =
        json!({"speakers":{"name":"Studio Audio","id":"out"},"microphone":{"name":"USB Audio","id":"mic"}});
    ui.lobby.levels = json!({"speakers":{"state":"ready"},"microphone":{"state":"ready"}});
    ui.lobby.meters = [[0.45, 0.56, 0.95, 0.7, 0.32], [0.6, 0.93, 0.60, 0.32, 0.18]];
    let on = draw(&mut ui, "levels");
    ui.lobby.meters[0] = [0.; 5];
    let mic = draw(&mut ui, "mic-only");
    ui.lobby.meters[1] = [0.; 5];
    let idle = draw(&mut ui, "idle");
    // Each simulated signal may only affect its own button, never the source badge.
    let meter = |a: &Pixels, b: &Pixels, center: f32| {
        assert!(a.data != b.data);
        for (i, (first, second)) in a.data.iter().zip(&b.data).enumerate() {
            if first == second { continue }
            let x = (i % a.width) as f32 / a.dpi;
            assert!((x - center).abs() <= 18., "unexpected meter at {x}");
        }
    };
    meter(&on, &mic, 260.);
    meter(&mic, &idle, 220.);
    ui.prefs["theme"] = json!("light");
    ui.prefs["language"] = json!("en");
    ui.lobby.levels["microphone"]["state"] = json!("muted");
    ui.lobby.sources[1]["name"] = json!("A long window title");
    ui.lobby.source = 1;
    ui.resize(width, height, 1.);
    draw(&mut ui, "light").near(100., 4., 0xffffff, 242);
    ui.down(420., 27., false, false);
    ui.up(420., 27.);
    let h = Ui::TOOLBAR_HEIGHT + Ui::TOOLBAR_SPACE;
    ui.position_toolbar(Ui::TOOLBAR_WIDTH, h, Ui::TOOLBAR_SPACE).unwrap();
    ui.resize(width, h as u32, 1.);
    draw(&mut ui, "more");
    assert_eq!(ui.pop.menu[0].1, "toolbar_options");
    assert_eq!(ui.pop.menu[1].1, "countdown");
    assert!(ui.pop.menu.iter().any(|item| item.1 == "new_window"));
    assert!(!ui.pop.menu.iter().any(|item| matches!(item.1.as_str(), "toggle_device:speakers" | "demo")));
    let anchor = ui.pop.anchor;
    let option = ui.hits.iter().find(|h| h.id == "menu:1").unwrap().clone();
    ui.click(option);
    draw(&mut ui, "countdown");
    assert_eq!(ui.pop.source_id, "toolbar_more");
    assert_eq!(ui.pop.anchor, anchor);
    assert_eq!(ui.pop.checked, Some(1));
    assert_eq!(ui.pop.menu.len(), 4);
    for (row, seconds) in ui.pop.menu.iter().zip([0, 3, 5, 10]) {
        assert_eq!(row.1, "capture_pref:countdown");
        assert_eq!(row.2, seconds);
    }
    ui.dismiss_menu();
    ui.toolbar_action("toolbar_more");
    for (name, action) in [("more", "toolbar_options"), ("options", "capture_fps")] {
        draw(&mut ui, name);
        assert_eq!(ui.pop.source_id, "toolbar_more");
        assert!(ui.pop.rect.bottom() < ui.lobby.bar_y);
        assert_eq!(ui.pop.menu[0].1, action);
        let option = ui.hits.iter().find(|h| h.id == "menu:0").unwrap().clone();
        ui.click(option);
    }
    assert_eq!(ui.pop.source_id, "toolbar_more");
    assert_eq!(ui.pop.menu.len(), 2);
    assert_eq!(ui.pop.checked, Some(1));
    ui.dismiss_menu();
    ui.toolbar_action("library");
    assert!(!ui.compact_home());
    ui.toolbar_action("collapse_toolbar");
    assert!(ui.compact_home());
    ui.lobby.chosen = Value::Null;
    ui.shutdown();
}
