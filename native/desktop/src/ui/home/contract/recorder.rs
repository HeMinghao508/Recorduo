use super::*;
#[test]
fn finish_closes_hud_before_error_and_all_four_warnings_survive_install() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    ui.lobby.started = true;
    ui.lobby.hud = true;
    ui.busy = true;
    ui.finish_capture_fixture(Ok(json!({"error":"synthetic timeout","session":null})));
    assert!(!ui.hud() && !ui.lobby.started && !ui.busy && !ui.editing());
    assert_eq!(ui.pop.dialog, "capture_notice");
    assert_eq!(ui.pop.form["value"], "synthetic timeout");
    ui.cancel();
    let session = ui
        .host
        .install(ui.host.home.join("工程.recorduo"))
        .unwrap();
    let messages = ["microphone", "system", "camera", "recovered"];
    ui.lobby.started = true;
    ui.lobby.hud = true;
    ui.busy = true;
    ui.finish_capture_fixture(Ok(json!({"warnings":messages,"session":session})));
    assert!(!ui.hud() && !ui.busy && ui.editing());
    assert_eq!(ui.pop.dialog, "capture_notice");
    assert_eq!(ui.pop.form["value"], messages.join("\n"));
    ui.shutdown();
}

fn target(title: &str, window: bool) -> Value {
    if window {
        json!({"name":title,"source":{"kind":"window","owner":1,"handle":2}})
    } else {
        json!({"name":title,"source":{"kind":"display","device":"test","monitor":4}})
    }
}
fn choose(ui: &mut Ui, key: &str, id: &str) {
    ui.device_done(&json!({"kind":key,"device":{"id":id,"name":"A really long device name with 音频信号".repeat(4)}}),true);
}
#[test]
fn fixed_home_edges_record_color_and_all_active_targets_survive_resize() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    let r = Raster::new(3440, 1450);
    ui.refresh_sources(&json!([target("Screen", false)]));
    choose(&mut ui, "speakers", "system");
    choose(&mut ui, "microphone", "mic");
    ui.lobby.levels["speakers"]["state"] = json!("unavailable");
    ui.lobby.levels["microphone"]["state"] = json!("muted");
    for (w, h, dpi, lang, theme) in [
        (840., 480., 1., "zh", "dark"),
        (912., 520., 1.25, "en", "light"),
        (1152., 722., 2., "zh", "light"),
        (1600., 940., 1.5, "en", "dark"),
        (3440., 1440., 1., "zh", "dark"),
        (840., 480., 1.5, "en", "light"),
    ] {
        ui.w = w;
        ui.h = h;
        ui.dpi = dpi;
        ui.prefs = json!({"language":lang,"theme":theme});
        let pixels = show(&mut ui, &r);
        let l = HomeLayout::new(w, h);
        let a = l.hit(l.recorder);
        let b = l.hit(l.shelf);
        near(a.0, 16.);
        near(a.1, 46.);
        near(w - b.right(), 16.);
        near(h - a.bottom(), 16.);
        near(b.0 - a.right(), l.scale * 14.);
        let theme = Theme::new(theme == "light");
        pixels.near(a.0 + 4., a.y(), theme.panel, 255);
        pixels.near((a.right() + b.0) * 0.5, a.y(), theme.base, 255);
        for target in [
            "source",
            "capture_fps",
            "speakers",
            "microphone",
            "camera",
            "countdown",
            "keys",
            "record",
            "search",
        ] {
            let h = hit(&ui, target);
            let r = h.r;
            assert_eq!(ui.hit(r.x(), r.y()).unwrap().id, target);
            let inside = if target == "search" { b } else { a };
            assert!(
                r.0 >= inside.0
                    && r.1 >= inside.1
                    && r.right() <= inside.right()
                    && r.bottom() <= inside.bottom()
            );
            if matches!(target, "microphone" | "speakers") {
                assert!(h.tip.contains("音频信号"));
                assert!((64.0..=190.0).contains(&(r.2 / l.scale - 37.)))
            }
        }
        let record = hit(&ui, "record").r;
        near(record.3, 44. * l.scale);
        pixels.near(record.0 + 25., record.y(), 0xda464a, 255);
        assert!(hit(&ui, "source").r.right() < hit(&ui, "capture_fps").r.0);
        assert!(hit(&ui, "keys").r.bottom() < record.1);
        assert!(hit(&ui, "keys").tip.contains(if lang == "en" {
            "Minimize to pause"
        } else {
            "最小化"
        }));
    }
    ui.shutdown();
}
#[test]
fn last_recording_returns_dormant_on_launch_and_reconnects_only_its_devices() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    ui.start_toolbar();
    let screen = target("Display", false);
    let window = target("Active", true);
    let mut choices = json!({"targets":[screen,window],
        "devices":{"microphone":"old-mic","camera":"old-cam","speakers":null}});
    ui.restore_choices(&json!({"preview":false}), &choices);
    assert_eq!(ui.lobby.source, 0);
    assert!(ui.lobby.prepare.is_none() && ui.lobby.chosen.is_null() && !ui.busy);
    assert_eq!(ui.lobby.configured("camera")["id"], "old-cam");
    assert!(ui.lobby.configured("speakers").is_null());
    assert!(ui.capture_options().is_err());
    ui.request_devices("camera", true);
    assert!(ui.lobby.configured("camera").is_null() && !ui.busy);
    choose(&mut ui, "microphone", "old-mic");
    ui.lobby.levels["microphone"]["state"] = json!("ready");
    let q = ui.capture_options().unwrap();
    assert_eq!(q["options"]["source"], screen["source"]);
    assert_eq!(q["options"]["microphone"], "old-mic");
    assert!(q["options"]["camera"].is_null() && q["options"]["speakers"].is_null());
    ui.lobby.chosen = Value::Null;
    choices["previous"] = window.clone();
    ui.restore_choices(&json!({"preview":true}), &choices);
    assert_eq!(ui.lobby.source, 1);
    assert!(matches!(ui.lobby.prepare, Some(Prepare::Preview)));
    ui.lobby.prepare = Some(Prepare::Record(Instant::now()));
    ui.devices_listed(&json!({"kind":"microphone","restore":true,"toggle":true}),
        json!({"default":"replacement","list":[{"id":"replacement","name":"Mic"}]}));
    assert!(ui.lobby.prepare.is_none() && !ui.lobby.started && !ui.busy);
    assert_eq!(ui.lobby.configured("microphone")["id"],"old-mic");
    ui.dismiss_menu();
    ui.restore_choices(&json!({"preview":true}), &json!({"targets":[screen],"previous":null}));
    assert_eq!(ui.lobby.source, usize::MAX);
    assert!(ui.capture_options().is_err());
    ui.shutdown();
}

#[test]
fn source_refresh_options_preserve_endpoint_identity_and_persist_across_editor() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    let r = Raster::new(912, 520);
    assert_eq!(ui.lobby.shelf["keys"], false);
    assert_eq!(ui.lobby.shelf["fps"], 60);
    assert_eq!(ui.lobby.shelf["countdown"], 3);
    assert!(
        ui.capture_options()
            .unwrap_err()
            .contains("Select a source")
    );
    assert!(!ui.lobby.chosen.is_object());
    let window = target("Synthetic | title", true);
    let screen = target("Screen", false);
    ui.refresh_sources(&json!([screen.clone(), window]));
    assert_eq!(ui.lobby.source, 0);
    show(&mut ui, &r);
    ui.device_menu("source");
    assert_eq!(ui.pop.checked, Some(0));
    assert!(ui.pop.menu[1].0.starts_with("窗口  ·  Synthetic"));
    ui.key(40);
    ui.key(13);
    assert_eq!(ui.lobby.source, 1);
    ui.refresh_sources(&json!([target("Renamed", true), screen.clone()]));
    assert_eq!(ui.lobby.source, 0);
    ui.refresh_sources(&json!([screen.clone()]));
    assert!(ui.capture_options().is_err());
    assert_eq!(ui.lobby.source, usize::MAX);
    ui.run_action("device:source", json!(0));
    choose(&mut ui, "speakers", "system");
    choose(&mut ui, "microphone", "mic");
    assert!(ui.capture_options().unwrap_err().contains("audio"));
    ui.lobby.levels["speakers"]["state"] = json!("ready");
    ui.lobby.levels["microphone"]["state"] = json!("unavailable");
    assert!(ui.capture_options().is_err());
    ui.lobby.levels["microphone"]["state"] = json!("muted");
    let chosen = ui.lobby.chosen.clone();
    for (id, values) in [
        ("capture_fps", &[30, 60][..]),
        ("countdown", &[0, 3, 5, 10][..]),
    ] {
        for (i, val) in values.iter().enumerate() {
            ui.run_action(id, Value::Null);
            assert_eq!(ui.pop.menu[i].2, *val);
            ui.pop.selected = i;
            ui.key(13);
            assert_eq!(ui.lobby.chosen, chosen);
            let args = ui.capture_options().unwrap();
            let opts = &args["options"];
            assert_eq!(opts["source"], screen["source"]);
            assert_eq!(opts["speakers"], "system");
            assert_eq!(opts["microphone"], "mic");
            assert_eq!(
                opts[if id == "capture_fps" {
                    "fps"
                } else {
                    "countdown"
                }],
                *val
            );
        }
    }
    click(&mut ui, "keys");
    ui.prefs["language"] = json!("en");
    ui.run_action("capture_pref:fps", json!(30));
    let options = ui.capture_options().unwrap();
    assert_eq!(options["options"]["displayKeys"], true);
    assert_eq!(options["options"]["language"], "en");
    for key in ["microphone", "speakers"] {
        ui.lobby.devices[key] = Value::Null;
        ui.device_menu(key);
        assert_eq!(tr(&ui.pop.menu[0].0, ui.en()), "Off");
        assert_eq!(ui.pop.menu[1].1, "dismiss");
        ui.key(27);
    }
    ui.device_done(&json!({"kind":"microphone"}), true);
    assert_eq!(
        ui.capture_options().unwrap()["options"]["speakers"],
        "system"
    );
    assert!(ui.capture_options().unwrap()["options"]["microphone"].is_null());
    choose(&mut ui, "camera", "cam");
    assert!(ui.capture_options().unwrap_err().contains("camera"));
    ui.device_done(&json!({"kind":"camera"}), false);
    let doc = ui
        .host
        .install(ui.host.home.join("工程.recorduo"))
        .unwrap();
    ui.install(doc, true);
    assert!(ui.lobby.chosen.is_null());
    assert_eq!(ui.lobby.meters, [[0.; 5]; 2]);
    let host = ui.host.clone();
    ui.shutdown();
    crate::shelf::return_home(&host).unwrap();
    let saved = crate::shelf::shelf_list(&host).unwrap();
    assert_eq!(saved["keys"], true);
    assert_eq!(saved["fps"], 30);
    assert_eq!(saved["countdown"], 10);
}
#[test]
fn sampled_meter_history_next_deadline_and_hidden_or_unavailable_low_power() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    ui.animation = false;
    let now = Instant::now();
    ui.poll = now;
    let at = |n| now + Duration::from_millis(n);
    choose(&mut ui, "speakers", "sys");
    choose(&mut ui, "microphone", "mic");
    let sample = |v: f64| json!({"speakers":{"state":"ready","peak":v},"microphone":{"state":"muted","peak":1.}});
    assert!(ui.lobby.sample_meters(now, true, || sample(0.01)));
    assert_eq!(ui.next_home_tick(now, true), 45);
    assert_eq!(ui.next_home_tick(at(44), true), 1);
    assert!(!ui.lobby.sample_meters(at(44), true, || panic!()));
    for i in 1..=5 {
        assert!(
            ui.lobby
                .sample_meters(at(i * 45), true, || sample((i as f64 * 0.2).powi(2)))
        );
    }
    for (i, x) in [0.2, 0.4, 0.6, 0.8, 1.].into_iter().enumerate() {
        near(ui.lobby.meters[0][i], x)
    }
    assert_eq!(ui.lobby.meters[1], [0.; 5]);
    assert!(!ui.lobby.sample_meters(at(325), false, || panic!()));
    ui.animation = true;
    assert_eq!(ui.next_home_tick(at(325), false), 120);
    assert_eq!(ui.next_home_tick(at(325), true), 1);
    ui.animation = false;
    assert!(ui.lobby.sample_meters(
        at(325),
        true,
        || json!({"speakers":{"state":"unavailable"},"microphone":{"state":"unavailable"}})
    ));
    assert!(!ui.lobby.sample_meters(at(550), true, || panic!()));
    assert_eq!(ui.next_home_tick(at(550), true), 120);
    ui.pt.entered = Some(at(180));
    assert_eq!(ui.next_home_tick(at(550), true), 30);
    ui.pop.until = Some(at(562));
    assert_eq!(ui.next_home_tick(at(550), true), 12);
    ui.pt.entered = None;
    ui.pop.until = None;
    ui.lobby.chosen["camera"] = json!({"id":"cam"});
    ui.poll = at(550);
    assert_eq!(ui.next_home_tick(at(550), true), 33);
    ui.lobby.hud = true;
    assert_eq!(ui.next_home_tick(at(675), true), 25);
    ui.shutdown()
}
#[test]
fn countdown_backdrop_stays_fixed_while_the_digits_roll() {
    let mut ui = fixture();
    ui.resize(352, 288, 2.);
    ui.proof_hud("countdown");
    let raster = Raster::new(352, 288);
    let pattern: Vec<u8> = (0..88*72).flat_map(|i| {
        let x = i % 88;
        let y = i / 88;
        let band = (x + 2*y) % 24;
        let v = if band < 2 { 110 } else { 0 };
        [125 + x as u8 + v/4, 50 + y as u8 + v, 42 + x as u8 + v/2, 255u8]
    }).collect();
    let desktop = Picture::new((88, 72, pattern));
    let render = |ui: &mut Ui| raster.ink_frame(2., |ink| {
        desktop.show(ink, R(0.,0.,176.,144.));
        ui.draw(ink, false);
    });
    let three = render(&mut ui);
    assert!(three.count(R(52.,28.,72.,88.), |rgb| rgb == 0xffffff) > 500);
    if let Some(folder) = std::env::var_os("MIO_COUNTDOWN_FRAMES") {
        ui.effects = true;
        for frame in 0..=150 {
            let ms = 20 * frame;
            let now = Instant::now();
            let start = now - Duration::from_millis(ms);
            ui.lobby.countdown_shown = Some(start);
            ui.lobby.countdown_end = (ms >= 2000).then_some(start + Duration::from_secs(3));
            let second = (ms / 1000).min(2);
            ui.lobby.capture["countdown"] = json!(3 - second);
            // Advance the shared rolling readout independently of PNG write time.
            ui.last = now - Duration::from_millis(20);
            let pixels = render(&mut ui);
            let raw = unsafe { std::slice::from_raw_parts(pixels.data.as_ptr().cast(), pixels.data.len()*4) };
            let path = PathBuf::from(&folder).join(format!("countdown-{frame:03}.png"));
            crate::verify::observe::save(&path, raw, 352, 288, 1408).unwrap();
        }
        ui.lobby.countdown_shown = None;
        ui.lobby.countdown_end = None;
        ui.effects = false;
    }
    ui.lobby.capture["countdown"] = json!(10);
    let ten = render(&mut ui);
    ui.effects = true;
    ui.lobby.capture["countdown"] = json!(9);
    for _ in 0..6 {
        ui.last = Instant::now() - Duration::from_millis(16);
        let rolling = render(&mut ui);
        assert!(ten.data != rolling.data && ui.motion_pending());
        for (x, y) in [(0., 72.), (18., 72.), (158., 72.), (175., 72.)] {
            assert_eq!(ten.rgb(x, y), rolling.rgb(x, y));
            assert!(ui.hit(x, y).is_none());
        }
    }
    ui.shutdown();
}

#[test]
fn countdown_fades_numeral_and_rounded_panel_together() {
    let mut ui = fixture();
    ui.resize(352, 288, 2.);
    ui.proof_hud("countdown");
    let raster = Raster::new(352, 288);
    let sharp = show(&mut ui, &raster);
    let mut entrance = None;
    ui.effects = true;
    for elapsed in [0, 100, 200, 300, 400, 1000, 2600, 2700, 2800, 2900, 3000] {
        let start = Instant::now() - Duration::from_millis(elapsed);
        ui.lobby.countdown_shown = Some(start);
        ui.lobby.countdown_end = (elapsed >= 2000).then_some(start + Duration::from_secs(3));
        let frame = show(&mut ui, &raster);
        let ms = ui.last.duration_since(start).as_secs_f32() * 1000.;
        let t = (ms.min(3000. - ms) / 400.).clamp(0., 1.);
        let alpha = t * t * (3. - 2. * t);
        frame.near(22., 72., 0x18181b, (255. * 0.70 * alpha).round() as u8);
        let peak = frame.data.iter().map(|v| v & 255).max().unwrap();
        let expected = (255. * alpha).round() as u32;
        assert!(peak <= expected + 3 && peak + 3 >= expected / 4);
        if alpha >= 0.999 { assert!(peak >= 250); }
        if matches!(elapsed, 200 | 2800) {
            // A simple opacity fade cannot spread the glyph onto previously clear pixels.
            let halo = frame.data.iter().zip(&sharp.data)
                .filter(|(soft, clear)| **clear & 255 <= 20 && **soft & 255 > 20)
                .count();
            assert!(halo > 500 && peak + 4 < expected, "{elapsed}ms halo={halo} peak={peak}");
            if let Some((first_peak, first_halo)) = entrance.replace((peak, halo)) {
                assert!(peak.abs_diff(first_peak) <= 8 && halo.abs_diff(first_halo) < first_halo / 8);
            }
        }
        assert_eq!(frame.at(10., 72.), 0);
    }
    ui.proof_hud("recording");
    show(&mut ui, &raster);
    assert!(ui.lobby.countdown_shown.is_none() && ui.lobby.countdown_end.is_none());
    ui.shutdown();
}

#[test]
fn hud_countdown_centered_roll_and_reduced_motion() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    ui.prefs["theme"] = json!("dark");
    ui.proof_hud("countdown");
    assert_eq!(ui.hud_centered(), Some(true));
    for dpi in [1., 1.25, 1.5, 2.] {
        let (w, h) = ((176. * dpi) as u32, (144. * dpi) as u32);
        ui.resize(w, h, dpi);
        let p = show(&mut ui, &Raster::new(w, h));
        let alpha = (255.0_f32 * 0.70).round() as u8;
        for (x, y) in [(16., 72.), (160., 72.), (88., 12.), (88., 132.), (24., 34.)] {
            p.near(x, y, 0x18181b, alpha);
        }
        for (x, y) in [(10., 72.), (166., 72.), (88., 6.), (88., 138.), (16., 12.), (160., 132.)] {
            assert_eq!(p.at(x, y), 0, "{dpi} @ {x},{y}");
        }
        let cancel = hit(&ui, "stop_capture").r;
        assert_eq!((cancel.x(), cancel.y(), cancel.3), (88., 72., 82.));
        assert!(ui.hit(16., 72.).is_none() && ui.hit(88., 12.).is_none());
    }
    let canvas = Raster::new(352, 288);
    let proof = |p: &Pixels, name: &str| {
        let Some(root) = std::env::var_os("MIO_HUD_PROOF") else { return };
        let path = PathBuf::from(root).join(format!("hud-{name}.png"));
        let mut enc = png::Encoder::new(fs::File::create(path).unwrap(), p.width as u32, (p.data.len() / p.width) as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut rgba = Vec::with_capacity(p.data.len() * 4);
        for pixel in &p.data {
            let [b, g, r, a] = pixel.to_le_bytes();
            let straight = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a.max(1) as u32).min(255) as u8;
            rgba.extend_from_slice(&[straight(r), straight(g), straight(b), a]);
        }
        enc.write_header().unwrap().write_image_data(&rgba).unwrap();
    };
    let three = show(&mut ui, &canvas);
    proof(&three, "countdown");
    assert_eq!(ui.hits.len(), 1);
    assert_eq!(ui.hit(88., 72.).unwrap().id, "stop_capture");
    assert!(hit(&ui, "stop_capture").tip.is_empty());
    assert!(ui.hit(14., 72.).is_none() && ui.hit(166., 72.).is_none());
    // White text over a uniform backdrop must not darken any surrounding pixels.
    let ink = R(32., 24., 112., 96.);
    assert_eq!(three.count(ink, |rgb| rgb & 255 < 17), 0);
    assert!(three.count(ink, |rgb| rgb == 0xffffff) > 500);
    ui.lobby.capture["displayKeys"] = json!(true);
    ui.prefs["theme"] = json!("light");
    ui.pt.hover = "stop_capture".into();
    ui.pt.focus = "stop_capture".into();
    ui.pt.entered = None;
    assert!(show(&mut ui, &canvas).data == three.data);
    let step = |ui: &mut Ui| {
        ui.last = Instant::now() - Duration::from_millis(16);
        show(ui, &canvas)
    };
    let midpoint = |ui: &mut Ui, from: u64, to: u64| {
        ui.effects = true;
        ui.lobby.capture["countdown"] = json!(to);
        // The ease-out reaches half travel after about 90 ms.
        for _ in 0..5 { step(ui); }
        let frame = step(ui);
        assert!(ui.motion_pending());
        let peak = frame.data.iter().map(|v| v & 255).max().unwrap();
        assert!((35..250).contains(&peak), "{from} -> {to} peak {peak}");
        // Both figures extend beyond the rest position, in opposite directions.
        let bright = |rgb: u32| rgb & 255 > (peak + 19) / 2;
        for y in [24., 108.] {
            let band = R(30., y, 116., 12.);
            assert!(frame.count(band, bright) > 100, "{from} -> {to} at y={y}");
        }
        if from == 10 {
            // Only the outgoing 1 occupies the left column. It must travel down.
            assert!(frame.count(R(26., 80., 30., 40.), bright) > 100);
            assert_eq!(frame.count(R(26., 24., 30., 40.), bright), 0);
        }
        frame
    };
    let halfway = midpoint(&mut ui, 3, 2);
    assert!(halfway.data != three.data);
    proof(&halfway, "countdown-3-2");
    ui.effects = false;
    ui.lobby.capture["countdown"] = json!(10);
    let ten = show(&mut ui, &canvas);
    let pair = hit(&ui, "stop_capture").r;
    let rolling = midpoint(&mut ui, 10, 9);
    proof(&rolling, "countdown-10-9");
    for _ in 0..14 { step(&mut ui); }
    let nine = step(&mut ui);
    assert!(!ui.motion_pending());
    assert!(nine.data != rolling.data && rolling.data != ten.data && nine.data != ten.data);
    let single = hit(&ui, "stop_capture").r;
    assert!(pair.2 > single.2);
    assert_eq!((pair.x(), single.x(), single.y()), (88., 88., 72.));
    let mut bounds = [352, 288, 0, 0];
    for (i, &pixel) in nine.data.iter().enumerate() {
        if pixel & 255 < 100 { continue; }
        let (x, y) = (i % nine.width, i / nine.width);
        bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x), bounds[3].max(y)];
    }
    let [l, t, r, b] = bounds;
    assert!(r > l + 55 && b > t + 100);
    assert!((l + r).abs_diff(351) <= 16 && (t + b).abs_diff(287) <= 6);
    ui.effects = false;
    ui.lobby.capture["countdown"] = json!(8);
    assert!(show(&mut ui, &canvas).data != nine.data);
    assert!(!ui.motion_pending());
    for (stage, expected) in [("startup", Some(false)), ("recording", Some(false)),
        ("paused", Some(false)), ("finalizing", None)] {
        ui.proof_hud(stage);
        assert_eq!(ui.hud_centered(), expected);
    }
    ui.shutdown();
}
#[test]
fn hud_real_ink_badge_pause_ack_lockout_default_cancel_and_saving() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    ui.prefs["theme"] = json!("dark");
    ui.resize(576,120,2.);
    let c=Raster::new(576,120);
    let badge=R(30.,1.,94.,14.);
    let proof=|p:&Pixels,name:&str| {
        if let Some(root)=std::env::var_os("MIO_HUD_PROOF") {
            let raw=unsafe {std::slice::from_raw_parts(p.data.as_ptr().cast::<u8>(),p.data.len()*4)};
            crate::verify::observe::save(&PathBuf::from(root).join(format!("hud-{name}.png")),
                raw,p.width,p.data.len()/p.width,p.width*4).unwrap();
        }
    };
    for stage in ["startup","recording","paused","finalizing"] {
        ui.pt.hover.clear();
        ui.pt.focus.clear();
        ui.lobby.shelf["keys"]=json!(false);
        ui.proof_hud(stage);
        ui.lobby.capture["elapsed"]=json!(4.1);
        let clean=show(&mut ui,&c);
        proof(&clean,stage);
        clean.near(100.,5.,0x18181b,242);
        clean.near(0.,0.,0,0);
        clean.near(287.,59.,0,0);
        clean.near(144.,7.,0x18181b,242);
        let grip=R(8.,22.,12.,16.);
        assert!(clean.count(grip,|rgb|rgb!=clean.rgb(100.,5.))>48);
        assert!(ui.hit(14.,30.).is_none());
        assert!(ui.hits.iter().all(|h|h.r.0>=26.));
        if stage!="finalizing" {
            assert_eq!(hit(&ui,"stop_capture").r.y(),30.);
            assert_eq!(hit(&ui,"min").r.y(),30.);
        }
        if stage=="finalizing" {
            assert!(ui.hits.is_empty());
            continue
        }
        ui.lobby.capture["displayKeys"]=true.into();
        let p=show(&mut ui,&c);
        let panel=p.rgb(100.,5.);
        assert!(p.count(badge,|rgb|rgb!=panel)>clean.count(badge,|rgb|rgb!=panel)+50);
        let min=hit(&ui,"min");
        assert!(min.tip.contains("普通键名"));
        assert_eq!(min.tip.contains("F11"),stage!="paused");
        if stage=="startup" {
            assert_eq!(hit(&ui,"stop_capture").tip,"取消录制");
            assert!(ui.hits.iter().all(|h|matches!(h.id.as_str(),"stop_capture"|"min")));
            continue
        }
        let mut last=26.;
        for id in ["stop_capture","pause_capture","restart_capture","discard_capture","min"] {
            let r=hit(&ui,id).r;
            assert!(r.0>=last && r.1>=14. && r.bottom()<=56. && r.right()<=282.);
            assert_eq!(ui.hit(r.x(),r.y()).unwrap().id,id);
            last=r.right();
        }
        assert_eq!(hit(&ui,"pause_capture").tip,if stage=="recording"{"暂停"}else{"继续"});
        if stage=="paused"{ui.prefs["language"]=json!("en")}
        for id in ["restart_capture","discard_capture"] {
            let opener=hit(&ui,id).r;
            click(&mut ui,id);
            assert_eq!(ui.pt.focus,"cancel");
            let dialog=show(&mut ui,&c);
            if stage=="recording"{proof(&dialog,id)}
            else{proof(&dialog,&format!("{id}-en"))}
            let (ok,cancel)=(hit(&ui,"ok").r,hit(&ui,"cancel").r);
            assert!(ok.0>=26. && ok.right()<opener.0 && cancel.right()<=282.);
            assert!(ui.hit(14.,30.).is_none());
            assert_eq!(ui.hit(ok.x(),ok.y()).unwrap().id,"ok");
            assert_eq!(ui.hit(cancel.x(),cancel.y()).unwrap().id,"cancel");
            assert!(c.ink.text_width(strv(&ui.pop.form["title"]),12.,true)<=cancel.0-ok.right()-6.);
            ui.key(13);
            assert!(ui.pop.dialog.is_empty());
            show(&mut ui,&c);
        }
        ui.prefs["language"]=json!("zh");
        ui.lobby.capture["changing"]=json!(true);
        show(&mut ui,&c);
        assert!(ui.hits.iter().all(|h|!matches!(h.id.as_str(),"pause_capture"|"restart_capture")));
        assert!(ui.hits.iter().any(|h|h.id=="discard_capture"));
        ui.lobby.capture["recovering"]=json!(true);
        show(&mut ui,&c);
        assert!(ui.hits.is_empty());
    }
    ui.shutdown()
}

#[test]
#[ignore = "Private HWND, generated recorder status and WARP. No input or audio devices."]
fn private_hud_audio_interruptions_fit_both_languages_without_hiding_shortcuts_or_keys() {
    use crate::shell::native_tests::{isolated_window, private_desktop};
    private_desktop(|| isolated_window(|_, ui| {
        ui.effects = false;
        ui.lobby.shelf["keys"] = true.into();
        for (dpi, light, en, stage) in [
            (1_f32, false, false, "recording"), (1.25, true, true, "recording"),
            (1.5, true, false, "paused"), (2., false, true, "paused"),
        ] {
            let w = (288. * dpi).round() as u32;
            let h = (60. * dpi).round() as u32;
            ui.resize(w, h, dpi);
            let canvas = Raster::new(w, h);
            ui.prefs["language"] = json!(if en { "en" } else { "zh" });
            ui.prefs["theme"] = json!(if light { "light" } else { "dark" });
            ui.proof_hud(stage);
            ui.lobby.capture["elapsed"] = json!(3723.25);
            ui.lobby.capture["hotkeys"] = json!(7);
            ui.pt.hover.clear();
            ui.pt.entered = None;
            let baseline = show(ui, &canvas);
            let controls = |ui: &Ui| ui.hits.iter().map(|h|
                (h.id.clone(), h.r, h.tip.clone())).collect::<Vec<_>>();
            let original = controls(ui);
            assert_eq!(original.len(), 5);
            ui.lobby.capture["error"] = json!("private simulated endpoint id");
            ui.lobby.capture["micInterrupted"] = json!("internal error");
            assert!(show(ui, &canvas).data == baseline.data);
            for (mic, speakers, zh, english) in [
                (true, false, "麦克风中断", "Mic interrupted"),
                (false, true, "系统音频中断", "System audio lost"),
                (true, true, "麦克风和系统音中断", "Mic + system lost"),
            ] {
                ui.lobby.capture["micInterrupted"] = mic.into();
                ui.lobby.capture["speakersInterrupted"] = speakers.into();
                let pixels = show(ui, &canvas);
                assert_eq!(controls(ui), original);
                // Compare with a wider centered text box. The text may
                // change the stop/timer cluster but never the other controls.
                let label=if en { english } else { zh };
                assert!(canvas.ink.text_width(label,10.5,false)<=101.);
                let full=canvas.frame(dpi,light,en,|b|{
                    let _bar=b.k.opacity_layer(R(0.,0.,288.,60.),crate::ui::RECORDING_BAR_OPACITY);
                    let ink=if light{0xa44802}else{0xffc17a};
                    b.k.rect(R(0.,0.,288.,60.),if light{b.t.base}else{0x18181b},1.,0.);
                    b.txt(R(18.,38.,119.,16.),label,10.5,false,1,ink);
                });
                for (i,&actual) in pixels.data.iter().enumerate(){
                    let x=(i%pixels.width) as f32/dpi;
                    let y=(i/pixels.width) as f32/dpi;
                    if (28.0..127.).contains(&x)&&(39.0..54.).contains(&y){
                        assert_eq!(actual,full.data[i],"{label} {dpi}x pixel {i}");
                    }else if !(26.0..129.).contains(&x)||y<15.{
                        assert_eq!(actual,baseline.data[i]);
                    }
                }
            }
            for button in ["pause_capture", "stop_capture", "min"] {
                ui.pt.hover = button.into();
                let alert = show(ui, &canvas);
                ui.lobby.capture["micInterrupted"] = false.into();
                ui.lobby.capture["speakersInterrupted"] = false.into();
                let normal = show(ui, &canvas);
                assert!(normal.count(R(164.,3.,108.,12.), |c| c!=normal.rgb(162.,10.))>20);
                let mut changed = false;
                for (i, &pixel) in alert.data.iter().enumerate() {
                    if normal.data[i] != pixel {
                        changed = true;
                        assert!((26.0..129.).contains(&((i % alert.width) as f32 / dpi)));
                    }
                }
                assert!(changed, "missing alert beside {button} shortcut");
                ui.lobby.capture["micInterrupted"] = true.into();
            }
        }
    }));
}

#[test]
#[ignore = "Private HWND and a generated endpoint. No audio device or session."]
fn private_minimize_stops_ui_meter_ticks_and_restore_resumes_latest_sample() {
    use crate::shell::native_tests::{isolated_window, private_desktop};
    use mio_capture::{Result, device::{Endpoint, Kind, Meter}};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering::SeqCst}};
    struct Source(Arc<AtomicUsize>);
    impl Endpoint for Source {
        fn active(&self) -> Result<bool> { Ok(true) }
        fn muted(&self) -> Result<bool> { Ok(false) }
        fn drain_packet(&mut self) -> Result<bool> { Ok(false) }
        fn peak(&self) -> Result<f32> {
            Ok(if self.0.load(SeqCst) == 0 { 0.25 } else { 1. })
        }
    }
    impl Drop for Source {
        fn drop(&mut self) { self.0.store(2, SeqCst); }
    }
    private_desktop(|| isolated_window(|hwnd, ui| {
        let phase = Arc::new(AtomicUsize::new(0));
        let input = phase.clone();
        let meter = Meter::launch(Kind::Speakers, move || Ok(Source(input))).unwrap();
        let await_peak = |expected| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while meter.sample().peak != expected {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(4));
            }
        };
        let poll = |ui: &mut Ui| {
            let visible = ui.home_visible();
            ui.lobby.sample_meters(Instant::now(), visible, || json!({"speakers":meter.sample()}))
        };
        choose(ui, "speakers", "generated");
        await_peak(0.25);
        assert!(poll(ui));
        assert_eq!(ui.lobby.meters[0], [0., 0., 0., 0., 0.5]);
        let stamp = ui.lobby.last_meter;
        unsafe { ShowWindow(hwnd, SW_SHOWMINNOACTIVE); }
        assert!(!ui.home_visible());
        phase.store(1, SeqCst);
        await_peak(1.);
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(50));
            assert!(!poll(ui));
            assert_eq!(ui.lobby.last_meter, stamp);
            assert_eq!(ui.home_wait(), 120);
        }
        unsafe { ShowWindow(hwnd, SW_RESTORE); }
        assert!(ui.home_visible());
        assert_eq!(ui.home_wait(), 1);
        assert!(poll(ui));
        assert_eq!(ui.lobby.meters[0], [0., 0., 0., 0.5, 1.]);
        meter.stop();
        assert_eq!(phase.load(SeqCst), 2);
        assert_eq!(meter.sample().state, mio_capture::device::MeterState::Unavailable);
        ui.lobby.chosen = Value::Null;
    }));
}
