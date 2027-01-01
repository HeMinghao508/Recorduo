use super::*;
use crate::inspector::picker;
use mio_core::{
    camera::{Camera, Rect},
    model::webcam::Track,
};
use mio_player::webcam::WebcamSource;
use std::{os::windows::process::CommandExt, process::Command};
fn camera(ui: &Ui) -> Value {
    ui.host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .metadata["Webcam"]
        .clone()
}
fn replace(ui: &mut Ui, s: &Surface, key: &str, file: Option<&std::path::Path>) {
    ui.show_panel("inset", false);
    s.draw(ui, 1.);
    picker::expect(&ui.host.profile(), file);
    click(ui, &format!("prop:inset:{key}"));
}

#[test]
fn private_short_video_loops_across_speed_cut_image_restore_and_remove() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("webcam-video");
    let s = Surface::new(1120, 960);
    let root = ui.host.profile();
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("short.mp4");
    let mut cmd = Command::new(ui.host.home.join("ffmpeg/ffmpeg.exe"));
    // Isolated 1 s pattern and no audio, window capture, or recording device.
    let out = cmd
        .creation_flags(0x08000000)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=256x192:duration=1:rate=24",
            "-an",
            "-threads",
            "1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "12",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        let original = m.metadata["Source"].clone();
        let duration = m.source_duration;
        let data = Arc::make_mut(&mut m.metadata);
        data["Webcam"]["Path"] = original;
        data["Webcam"]["Duration"] = json!(duration);
        data["Webcam"]["Replacement"] = Value::Null;
        e.commit(m);
        e.edit("split", 0, 2., 0.).unwrap();
        e.edit("speed", 0, 0., 2.).unwrap();
    });
    let old = camera(&ui);
    let codecs = ui.host.codecs().unwrap();
    let paper = ui
        .host
        .home
        .join("Wallpapers")
        .join(format!("{}.jpg", mio_scene::native::WALLPAPERS[0].0));
    let still = root.join("still.jpg");
    std::fs::copy(paper, &still).unwrap();
    let rev = ui.rev();
    replace(&mut ui, &s, "Video", None);
    assert_eq!(ui.rev(), rev);
    replace(&mut ui, &s, "Video", Some(&file));
    near(num(&camera(&ui)["Replacement"]["Duration"]), 1.);
    assert_eq!(ui.rev(), rev + 1);
    let project = ui
        .host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    let mut decoder = WebcamSource::new(project, codecs, 160, 60, Default::default()).unwrap();
    let start = decoder.frame(0.12, false).unwrap().unwrap();
    // Tour begins at 1.5x. The split at 2s maps to source 3s.
    // After changing the left part to 2x, the cut lands at 1.5s.
    for (t, source) in [(0.62, 1.24), (1.66, 3.24), (0.12, 0.24)] {
        near(
            ui.host
                .editor
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .history
                .current()
                .timeline
                .locate(t)
                .1,
            source,
        );
        let next = decoder.frame(t, false).unwrap().unwrap();
        assert!(next == start, "loop mismatch at {t}");
    }
    assert!(decoder.frame(0.36, false).unwrap().unwrap() != start);
    replace(&mut ui, &s, "Image", Some(&still));
    near(num(&camera(&ui)["Replacement"]["Duration"]), 0.);
    decoder
        .update(
            ui.host
                .editor
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .history
                .current()
                .clone(),
        )
        .unwrap();
    let image = decoder.frame(0., false).unwrap().unwrap();
    assert!(image != start);
    assert!(Arc::ptr_eq(
        &image,
        &decoder.frame(1., false).unwrap().unwrap()
    ));
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.values["original"], true);
    click(&mut ui, "prop:inset:Visible");
    s.draw(&mut ui, 1.);
    assert!(!has(&ui, "slide:inset:Size"));
    click(&mut ui, "prop:inset:Restore");
    assert_eq!(camera(&ui)["Path"], old["Path"]);
    assert!(camera(&ui)["Replacement"].is_null());
    edit(&mut ui, |e| {
        let mut m = e.history.current().as_ref().clone();
        Arc::make_mut(&mut m.metadata)["Webcam"] = Value::Null;
        e.commit(m);
    });
    replace(&mut ui, &s, "Video", Some(&file));
    s.draw(&mut ui, 1.);
    assert_eq!(ui.screen.right.values["original"], false);
    click(&mut ui, "prop:inset:Restore");
    s.draw(&mut ui, 1.);
    assert!(camera(&ui).is_null());
    assert!(has(&ui, "prop:inset:Image") && has(&ui, "prop:inset:Video"));
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert!(camera(&ui)["Replacement"].is_object());
    ui.shutdown();
}
#[test]
fn inset_four_corners_zoom_grab_cancel_drag_and_avoidance_restore() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("webcam-grab");
    let s = Surface::new(1120, 960);
    ui.show_panel("inset", false);
    s.draw(&mut ui, 1.);
    if ui.screen.right.values["avoid"] != true {
        click(&mut ui, "prop:inset:AvoidCursor");
        s.draw(&mut ui, 1.);
    }
    for i in 0..4 {
        let id = format!("option:inset:Corner:{i}");
        click(&mut ui, &id);
        s.draw(&mut ui, 1.);
        assert!(hit(&ui, &id).checked);
        let cam = camera(&ui);
        near(num(&cam["Fixed"]["X"]), (i % 2) as f64);
        near(num(&cam["Fixed"]["Y"]), (i / 2) as f64);
    }
    let (x, y) = transition_grab(&mut ui);
    let before = camera(&ui);
    let rev = ui.rev();
    for cancel in [true, false] {
        ui.down(x, y, false, false);
        assert_eq!(ui.pt.st["camera"]["avoid"], true);
        assert_eq!(ui.canvas_cursor("stage", x, y), 5);
        for i in 2..=40 {
            let u = i as f32 / 40.;
            let (a, b) = (x - u * 91., y - u * 53.);
            ui.hover(a, b);
            let (h, a, b) = ui.screen.draw_pending.take().unwrap();
            ui.stage_update(&h, a, b, false);
            let (temporary, _, _) = ui.host.preview.inspector_snapshot();
            assert_eq!(temporary.metadata["Webcam"]["AvoidCursor"], false);
            assert_eq!(ui.rev(), rev);
        }
        assert_eq!(camera(&ui), before);
        if cancel {
            ui.abort();
            assert_eq!(ui.rev(), rev)
        } else {
            ui.up(x - 91., y - 53.);
            settle(&mut ui)
        }
    }
    assert_eq!(ui.rev(), rev + 1);
    let after = camera(&ui);
    assert_ne!(after["Fixed"], before["Fixed"]);
    assert_eq!(after["AvoidCursor"], true);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert_eq!(camera(&ui), before);
    ui.shutdown();
}

fn transition_grab(ui: &mut Ui) -> (f32, f32) {
    let (time, bounds, aspect) = {
        let lock = ui.host.editor.lock().unwrap();
        let e = lock.as_ref().unwrap();
        let m = e.history.current();
        let t = Track::read(m).unwrap().unwrap();
        let input = mio_player::camera_input(&e.automatic.full);
        let camera = Camera::from_model(m, &input).unwrap();
        let aspect = mio_player::aspect(m) as f32;
        let (time, progress) = (0..(m.timeline.duration() * 60.) as u32)
            .find_map(|i| {
                let at = i as f64 / 60.;
                let u = camera.at(at, Rect::default()).webcam_progress;
                (u > 0.15 && u < 0.85).then_some((at, u))
            })
            .expect("Tour zoom transition");
        let place = t.at(m.timeline.locate(time).1);
        let layout = t.layout(aspect, 1., place, progress);
        assert!(layout.side < place.size);
        (time, layout.bounds(place), aspect)
    };
    ui.screen.clock = time;
    ui.transport("seek", false);
    let [l, t, r, b] = bounds;
    let area = ui.screen.scene;
    ui.hits.push(Hit {
        id: "stage".into(),
        r: area,
        ..Default::default()
    });
    let x = area.0 + area.2 * (l + r) * 0.5 / aspect;
    let y = area.1 + area.3 * (t + b) * 0.5;
    (x, y)
}

#[test]
#[ignore = "60 second held pointer on the isolated Tour preview"]
fn one_minute_camera_drag_preserves_grab_frame_reuse_and_single_undo() {
    let _keyboard = Keyboard::isolated();
    let mut ui = fixture("webcam-hold");
    ui.show_panel("inset", false);
    if ui.screen.right.values["avoid"] != true {
        ui.change("inset", "AvoidCursor", true.into());
        settle(&mut ui);
    }
    ui.change("inset", "Corner", json!(3));
    settle(&mut ui);
    let (x, y) = transition_grab(&mut ui);
    let before = camera(&ui);
    let rev = ui.rev();
    let at = ui.time();
    let mut tick = crate::preview::Preview::inspector_driver(ui.host.clone());
    assert!(!tick().2);
    ui.down(x, y, false, false);
    let grip = &ui.pt.st["camera"];
    assert_eq!(grip["avoid"], true);
    let origin = [num(&grip["origin"][0]), num(&grip["origin"][1])];
    let area = ui.screen.scene;
    let distance = [
        num(&grip["travel"][0]) * area.2 as f64,
        num(&grip["travel"][1]) * area.3 as f64,
    ];
    assert!(distance.iter().all(|d| *d > 1.));
    let point = |u: f64, v: f64| {
        (
            x + ((u - origin[0]) * distance[0]) as f32,
            y + ((v - origin[1]) * distance[1]) as f32,
        )
    };
    let mut stale = std::collections::VecDeque::with_capacity(64);
    let start = Instant::now();
    let mut draft_count = 0usize;
    let mut edges = [false; 4];
    while start.elapsed() < Duration::from_secs(60) {
        let slot = Instant::now();
        let elapsed = start.elapsed().as_secs_f64();
        let (mut u, mut v) = (0., 0.);
        // Coalesce multiple pointer messages, including brief overshoots on
        // all edges. Process real preview frames throughout the same gesture.
        for k in 0..4 {
            let t = elapsed + k as f64 / 240.;
            u = 0.5 + 0.62 * (2.1 * t).sin();
            v = 0.5 + 0.64 * (1.7 * t).cos();
            let (a, b) = point(u, v);
            ui.hover(a, b);
        }
        for (seen, edge) in edges.iter_mut().zip([u <= 0., u >= 1., v <= 0., v >= 1.]) {
            *seen |= edge;
        }
        let (h, a, b) = ui.screen.draw_pending.take().unwrap();
        ui.stage_update(&h, a, b, false);
        let (temporary, _, playing) = ui.host.preview.inspector_snapshot();
        let cam = &temporary.metadata["Webcam"];
        assert!(!playing);
        assert_eq!(cam["AvoidCursor"], false);
        near(num(&cam["Fixed"]["X"]), u.clamp(0., 1.));
        near(num(&cam["Fixed"]["Y"]), v.clamp(0., 1.));
        near(num(&cam["Fixed"]["Size"]), num(&before["Fixed"]["Size"]));
        near(ui.time(), at);
        assert_eq!(ui.rev(), rev);
        if draft_count % 4 == 0 {
            assert!(!tick().2);
            if stale.len() == 64 {
                let old: std::sync::Weak<mio_core::model::Model> = stale.pop_front().unwrap();
                assert!(old.upgrade().is_none(), "old camera frame retained");
            }
            stale.push_back(Arc::downgrade(&temporary));
        }
        draft_count += 1;
        std::thread::sleep(Duration::from_millis(16).saturating_sub(slot.elapsed()));
    }
    assert!(edges.into_iter().all(|v| v));
    assert_eq!(camera(&ui), before);
    let stats = ui.host.preview.metrics();
    assert_eq!(stats["opens"], 1);
    assert!(num(&stats["drafts"]) > 1.);
    println!(
        "held {:.3}s, {} generated moves, {} staged updates, {} composed drafts, {} decoder opens",
        start.elapsed().as_secs_f64(),
        4 * draft_count,
        draft_count,
        stats["drafts"],
        stats["opens"]
    );
    let (end_x, end_y) = point(0.37, 0.62);
    ui.up(end_x, end_y);
    settle(&mut ui);
    assert_eq!(ui.rev(), rev + 1);
    let committed = camera(&ui);
    near(num(&committed["Fixed"]["X"]), 0.37);
    near(num(&committed["Fixed"]["Y"]), 0.62);
    assert_eq!(committed["AvoidCursor"], true);
    ui.run_action("undo", Value::Null);
    settle(&mut ui);
    assert_eq!(camera(&ui), before);
    drop(tick);
    assert!(stale.into_iter().all(|old| old.upgrade().is_none()));
    ui.shutdown();
}
