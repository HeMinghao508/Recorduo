use super::*;

#[test]
fn preview_resolution_reopens_only_for_grid_changes_and_keeps_playing() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("preview-open");
    // Drive the actual preview loop with zero child HWND and no sound device.
    let mut frame = crate::preview::Preview::inspector_driver(ui.host.clone());
    let rev = ui.rev();
    let opens = |u: &Ui| u.host.preview.metrics()["opens"].as_u64().unwrap();
    ui.screen.clock = 0.5;
    ui.transport("seek", false);
    assert_eq!(frame(), (2560, 60, false, true));
    assert_eq!(opens(&ui), 1);
    ui.transport("play", false);
    for fps in [24, 30, 15, 60] {
        ui.run_action("quality_set:fps", json!(fps));
        settle(&mut ui);
        assert_eq!(frame(), (2560, fps, true, true));
        assert_eq!(opens(&ui), 1);
    }
    ui.run_action("still_blur", false.into());
    settle(&mut ui);
    assert_eq!(frame(), (2560, 60, true, false));
    ui.transport("pause", false);
    assert_eq!(frame(), (2560, 60, false, false));
    assert_eq!(opens(&ui), 1);
    ui.transport("play", false);
    let mut previous = 2560;
    let mut count = 1;
    for (divisor, edge) in [(2, 1280), (0, 1280), (4, 640), (8, 320), (1, 2560), (0, 1280)] {
        ui.run_action("quality_set:divisor", json!(divisor));
        settle(&mut ui);
        assert_eq!(frame(), (edge, 60, true, false));
        count += u64::from(edge != previous);
        assert_eq!(opens(&ui), count);
        previous = edge;
        assert_eq!(ui.rev(), rev);
    }
    ui.transport("pause", false);
    drop(frame);
    ui.shutdown();
}

#[test]
fn synthetic_meter_65ms_gradient_mute_resume_pause_and_project_identity() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("monitor");
    let surface = Surface::new(1380, 900);
    ui.resize(1360, 860, 1.);
    ui.show_panel("motion", false);
    surface.draw_surface(&mut ui, 1., true);
    ui.screen.right.y = ui.screen.right.max;
    let base = ui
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
    ui.transport("play", false);
    assert_eq!(ui.screen.volume, 1.);
    ui.host.preview.generated_peak(1.);
    ui.screen.last_meter = None;
    ui.tick();
    assert_eq!(ui.screen.peak_db, Some(0.));
    surface.draw_surface(&mut ui, 1., true);
    let slider = hit(&ui, "slide:monitor").r;
    // The meter is on the settings row above the slider, before the dBFS value.
    let meter = R((slider.right() - 92.).round(), (slider.1 - 17.).round(), 65., 4.);
    assert!(ui.screen.right.area.contains(meter.x(), meter.y()));
    let full = surface.pixels(meter, 1.);
    assert_eq!(full.len(), 260);
    let sample = |v: &[u32], i| v[130 + i];
    let green = sample(&full, 6usize);
    assert_eq!(green, 0x6ece9a);
    let yellow = sample(&full, 49);
    let red = sample(&full, 62);
    assert!((yellow >> 16) > 220 && ((yellow >> 8) & 255) > 170);
    assert!(red >> 16 > 220 && ((red >> 8) & 255) < 125);
    ui.host.preview.generated_peak(0.01);
    ui.screen.last_meter = Some(Instant::now());
    ui.tick();
    assert_eq!(ui.screen.peak_db, Some(0.));
    for db in [-25., -12., -6., 0.] {
        ui.host.preview.generated_peak(10f32.powf(db / 20.));
        ui.screen.last_meter = Some(Instant::now() - Duration::from_millis(66));
        ui.tick();
        near(ui.screen.peak_db.unwrap() as f64, db as f64);
        surface.draw_surface(&mut ui, 1., true);
        let bar = surface.pixels(meter, 1.);
        let edge = ((db + 25.) * 2.6).floor() as usize;
        for i in 3usize..63 {
            if i + 3 < edge {
                assert_eq!(sample(&bar, i), sample(&full, i))
            }
            if i > edge + 3 {
                assert_eq!(sample(&bar, i), Theme::new(ui.light()).track)
            }
        }
    }
    ui.run_action("gain", json!(43));
    click(&mut ui, "mute_monitor");
    assert_eq!(ui.screen.peak_db, None);
    assert_eq!(ui.screen.volume, 0.);
    click(&mut ui, "mute_monitor");
    near(ui.screen.volume as f64, 0.43);
    ui.host.preview.generated_peak(0.7);
    ui.screen.last_meter = None;
    ui.tick();
    assert!(ui.screen.peak_db.is_some());
    ui.transport("pause", false);
    assert!(ui.screen.peak_db.is_none());
    assert_eq!(ui.rev(), rev);
    assert!(Arc::ptr_eq(
        &base,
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
fn frame_step_keeps_subframe_origin_tail_restarts_and_appearance_undo_pauses() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("step-play");
    let s = Surface::new(1200, 980);
    s.draw_surface(&mut ui, 1., true);
    let at = 0.222525;
    ui.seek_event(at);
    ui.key(39);
    near(ui.time(), at + 1. / 60.);
    ui.key(37);
    near(ui.time(), at);
    ui.key(35);
    near(ui.time(), ui.duration());
    ui.key(32);
    assert!(ui.playing());
    near(ui.time(), 0.);
    ui.key(32);
    assert!(!ui.playing());
    ui.seek_event(ui.duration() - 0.004);
    ui.key(32);
    near(ui.time(), 0.);
    ui.transport("pause", false);
    ui.seek_event(ui.duration() - 0.006);
    ui.key(32);
    assert!(ui.time() > 0.);
    ui.key(36);
    assert!(!ui.playing());
    near(ui.time(), 0.);
    assert_eq!(clock(3599.994), "59:59.99");
    assert_eq!(clock(3600.), "01:00:00.00");
    let before = ui.rev();
    ui.show_panel("scene", false);
    ui.transport("play", false);
    for n in [0.21, 0.22, 0.23] {
        ui.change("scene", "Padding", json!(n));
        spin(&mut ui, |u| !u.busy);
        assert!(ui.playing() && ui.screen.autosave.is_some());
        assert!(ui.host.preview.inspector_snapshot().2);
    }
    assert_eq!(ui.rev(), before + 3);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert!(!ui.playing() && ui.screen.timeline.selection.is_empty());
    assert!((num(&ui.screen.right.values["Padding"]) - 0.22).abs() > 0.001);
    ui.run_action("redo", Value::Null);
    settle(&mut ui);
    near(num(&ui.screen.right.values["Padding"]), 0.23);
    ui.screen.clock = 1.;
    ui.transport("play", false);
    ui.run_action("split", Value::Null);
    assert!(!ui.playing());
    settle(&mut ui);
    assert_eq!(array(&ui.screen.doc["clips"]).len(), 5);
    ui.shutdown();
}

#[test]
fn pause_only_blur_override_isolated_by_lens_cursor_camera_and_island() {
    use mio_pointer::{KeyEvent, PointerSample, PointerTrack};
    let mut ui = fixture("paused-blur");
    mio_scene::configure_native_assets(&ui.host.home).unwrap();
    let file = ui
        .host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .metadata["Source"]
        .clone();
    const W: usize = 640;
    const H: usize = 360;
    let pattern = |w, h| {
        (0..w * h)
            .flat_map(|k: usize| {
                if (k % w / 6 + k / w / 6) % 2 == 0 {
                    [16u8, 24, 30, 255]
                } else {
                    [230u8, 224, 220, 255]
                }
            })
            .collect::<Vec<_>>()
    };
    let src = pattern(W, H);
    let bgra = mio_gpu::Bgra {
        width: W,
        height: H,
        pixels: &src,
        pitch: W * 4,
    };
    for mode in ["lens", "cursor", "webcam", "island"] {
        let mut raw = PointerTrack::default();
        let mut doc = json!({"Source":file,"Width":W,"Height":H,"Fps":60,"SourceDuration":4,"Clips":[{"In":0.,"Out":4.}],
            "Camera":{"Blur":if mode=="lens"{3.}else{0.}},
            "Scene":{"Background":"solid","Padding":0.},
            "Cursor":{"Visible":mode=="cursor","ShowKeys":mode=="island","Size":2.,"Smooth":0.,"Blur":2.}});
        match mode {
            "lens" => {
                doc["Zooms"] =
                    json!([{"Start":0.4,"End":2.5,"Scale":2.3,"Follow":false,"Transition":0.6}])
            }
            "cursor" => {
                for (time, x) in [(0.4, 0.15), (0.6, 0.85)] {
                    raw.samples.push(PointerSample {
                        time,
                        x,
                        y: 0.4,
                        shape: "arrow".into(),
                        asset: -1,
                        ..Default::default()
                    });
                }
            }
            "webcam" => {
                doc["Webcam"] = json!({"Path":file,"Duration":4.,"Keys":[{"Time":0,"Placement":{"X":0.,"Y":0.,"Size":0.35}},{"Time":1.,"Placement":{"X":1.,"Y":1.,"Size":0.35}}],"Blur":2.,"Visible":true})
            }
            "island" => {
                doc["Shortcuts"] = json!({"Animation":"island","Position":"auto","Size":1.5});
                raw.keys.push(KeyEvent {
                    time: 0.4,
                    text: "Ctrl+K".into(),
                });
            }
            _ => unreachable!(),
        }
        let m = Arc::new(mio_core::model::Model::parse(doc).unwrap());
        let mut renderer = mio_scene::NativeRenderer::new_with_pointer(
            m,
            &mio_player::camera_input(&raw),
            Arc::new(raw),
            W as u32,
            H as u32,
        )
        .unwrap();
        if mode == "webcam" {
            renderer
                .set_webcam(Some(Arc::new(pattern(128, 128))), 128)
                .unwrap()
        }
        let mut normal = vec![0; src.len()];
        let mut paused = normal.clone();
        let mut resumed = normal.clone();
        let mut diff = 0;
        for t in [0.43, 0.5, 0.56, 0.68, 0.86] {
            renderer
                .render_bgra(t, &src, W as u32, H as u32, W * 4, &mut normal, W * 4)
                .unwrap();
            renderer.compose_preview(t, bgra, 0.).unwrap();
            renderer.read_bgra(&mut paused, W * 4).unwrap();
            renderer
                .render_bgra(t, &src, W as u32, H as u32, W * 4, &mut resumed, W * 4)
                .unwrap();
            assert!(resumed == normal, "{mode} override leaked at {t}");
            diff += normal
                .iter()
                .zip(&paused)
                .filter(|(a, b)| a.abs_diff(**b) > 2)
                .count();
        }
        assert!(diff > 100, "no motion exposure in {mode} ({diff})");
    }
    ui.shutdown();
}

#[test]
fn muted_paused_edit_and_clean_export_have_identical_frames_and_nonzero_pcm() {
    use crate::movie::{TEST_PICKER, export_start, export_status};
    use std::{os::windows::process::CommandExt, process::Command};
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("monitor-export");
    let root = ui.host.profile();
    std::fs::create_dir_all(&root).unwrap();
    let ffmpeg = ui.host.home.join("ffmpeg/ffmpeg.exe");
    let run = |cmd: &mut Command| {
        let output = cmd.creation_flags(0x08000000).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let source = root.join("still-tone.mp4");
    // No input device. On a constant source the authored mark alone should animate.
    run(Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x111111:size=640x360:duration=0.33:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=800:sample_rate=48000:duration=0.33",
            "-threads",
            "1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
        ])
        .arg(&source));
    let doc = ui.host.install(source).unwrap();
    ui.install(doc, true);
    ui.screen.scene = R(400., 120., 640., 360.);
    ui.hits.push(Hit {
        id: "stage".into(),
        r: ui.screen.scene,
        ..Default::default()
    });
    ui.run_action("tool:rect", Value::Null);
    ui.down(550., 190., false, false);
    ui.up(870., 390.);
    settle(&mut ui);
    let rev = ui.rev();
    let export = |ui: &Ui, file: &str| {
        let path = root.join(file);
        let picked = path.clone();
        assert!(TEST_PICKER.take().is_none());
        TEST_PICKER.set(Some(Box::new(move |_, _| Some(picked))));
        let started = export_start(
            &ui.host,
            rev,
            "mp4".into(),
            720,
            24,
            "standard".into(),
            false,
            true,
            None,
        )
        .unwrap();
        assert_eq!(started, Some(true));
        ui.host.movie.join();
        let report = export_status(&ui.host);
        assert_eq!(report["state"], "done", "{report}");
        let decode = |options: &[&str]| {
            run(Command::new(&ffmpeg)
                .args(["-nostdin", "-v", "error", "-threads", "1", "-i"])
                .arg(&path)
                .args(options)
                .arg("pipe:1"))
        };
        let pcm = decode(&["-map", "0:a:0", "-ar", "48000", "-ac", "1", "-f", "s16le"]);
        assert!(
            pcm.len() > 28000
                && pcm
                    .chunks_exact(2)
                    .any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 1000)
        );
        let frames = decode(&["-map", "0:v:0", "-pix_fmt", "bgra", "-f", "rawvideo"]);
        let stride = 1280 * 720 * 4;
        assert_eq!(frames.len(), 8 * stride);
        // Entry and exit are both faint on a short layer. Contrast the
        // unexposed start against the middle of the animation.
        let difference = frames[..stride]
            .iter()
            .zip(&frames[4 * stride..5 * stride])
            .filter(|(a, b)| a.abs_diff(**b) > 30)
            .count();
        assert!(difference > 500, "missing animation: {difference}");
        (frames, pcm)
    };
    ui.screen.clock = 0.04;
    ui.transport("seek", false);
    ui.refresh_stage();
    ui.run_action("mute_monitor", Value::Null);
    assert_eq!(ui.screen.volume, 0.);
    let (draft, outline, playing) = ui.host.preview.inspector_snapshot();
    assert!(outline && !playing);
    assert_eq!(draft.visual[2][0].detail["Animate"], false);
    let (a, pcm_a) = export(&ui, "muted.mp4");
    ui.run_action("mute_monitor", Value::Null);
    assert_eq!(ui.screen.volume, 1.);
    ui.show_panel("scene", false);
    ui.transport("seek", false);
    ui.refresh_stage();
    let (original, outline, playing) = ui.host.preview.inspector_snapshot();
    assert!(!outline && !playing);
    assert_eq!(original.visual[2][0].detail["Animate"], true);
    let (b, pcm_b) = export(&ui, "clean.mp4");
    assert!(a == b, "editing guide leaked into video");
    assert!(pcm_a == pcm_b, "monitor gain affected authored audio");
    assert_eq!(ui.rev(), rev);
    ui.shutdown();
}
