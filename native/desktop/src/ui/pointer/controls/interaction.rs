use super::*;

fn isolated() -> Ui {
    let dir = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(dir.parent().unwrap()).unwrap();
    let (host, _) = crate::captions::test_files::generated_project();
    let doc = host.editor.lock().unwrap().as_ref().unwrap().session();
    let mut ui = Ui::new(host).unwrap();
    ui.screen.doc = doc;
    ui.screen.timeline.rail.1 = 500.;
    ui
}
#[test]
fn focused_slider_drag_and_keyboard_limits() {
    let mut ui = isolated();
    ui.dialog("pause_options", json!({"minimum":0.60,"keep":0.22}));
    ui.hits = vec![Hit {
        id: "slide:pause:keep".into(),
        r: R(100., 90., 238., 32.),
        meta: json!([0.12, 0.55, 0.01, 0.22]),
        ..Default::default()
    }];
    ui.down(319., 106., false, false);
    assert!(!ui.focused_numeric_repeat(39));
    assert_eq!(ui.pop.form["keep"], 0.55);
    ui.hover(60., 106.);
    ui.up(60., 106.);
    assert_eq!(ui.pop.form["keep"], 0.12);
    assert!(ui.focused_numeric_repeat(39));
    for (key, expected) in [(39, 0.13), (33, 0.23), (34, 0.13), (35, 0.55), (36, 0.12)] {
        assert!(ui.adjust_focused(key, false));
        assert!((num(&ui.pop.form["keep"]) - expected).abs() < 1e-8)
    }
    ui.busy = true;
    assert!(!ui.focused_numeric_repeat(39));
    ui.adjust_focused(39, false);
    assert_eq!(ui.pop.form["keep"], 0.12);
    ui.shutdown();
}
#[test]
fn frame_stepper_press_delay_repeat_exit_and_keyboard() {
    let mut ui = isolated();
    ui.hits = vec![Hit {
        id: "next".into(),
        r: R(100., 90., 26., 28.),
        ..Default::default()
    }];
    ui.down(112., 103., false, false);
    let due = ui.pt.repeat.unwrap();
    assert_eq!((ui.time() * 60.).round(), 1.);
    for (ms, frame) in [(399, 1.), (400, 2.), (464, 2.), (465, 3.), (530, 3.), (595, 4.)] {
        if ms == 530 {
            ui.hover(160., 103.)
        }
        if ms == 595 {
            ui.hover(112., 103.)
        }
        ui.repeat_stepper_at(due - HOLD + Duration::from_millis(ms));
        assert_eq!((ui.time() * 60.).round(), frame);
    }
    ui.up(112., 103.);
    assert!(ui.pt.repeat.is_none());
    assert!(ui.adjust_focused(33, false));
    assert_eq!((ui.time() * 60.).round(), 14.);
    assert!(ui.adjust_focused(40, false));
    assert_eq!((ui.time() * 60.).round(), 13.);
    ui.shutdown();
}
#[test]
fn cancellation_finishing_or_failure_stop_animation() {
    let mut ui = isolated();
    for state in ["done", "error"] {
        ui.dialog("progress", json!({"cancelling":true}));
        ui.update_export(json!({"state":state}));
        assert_eq!(ui.pop.form["cancelling"], false);
    }
    ui.shutdown();
}

#[test]
fn tab_skips_non_actions_and_enter_waits_for_crop_frame() {
    let mut ui = isolated();
    ui.dialog("crop", json!({}));
    let button = |id: &str| Hit {
        id: id.to_owned(),
        r: R(8., 2., 80., 32.),
        ..Default::default()
    };
    ui.hits = vec![
        button("dismiss"),
        button("scroll:menu"),
        button(""),
        button("cancel"),
    ];
    ui.key(9);
    assert_eq!(ui.pt.focus, "cancel");
    ui.key(9);
    assert_eq!(ui.pt.focus, "cancel");
    ui.pt.focus = "ok".into(); // focus retained from an earlier frame
    let revision = ui.rev();
    ui.key(13);
    assert_eq!(ui.pop.dialog, "crop");
    assert_eq!(ui.rev(), revision);
    assert!(!ui.busy);
    ui.shutdown();
}

#[test]
fn slider_grab_reverses_and_releases_on_capture_loss_at_three_scales() {
    let mut ui = isolated();
    for dpi in [1., 1.25, 2.] {
        ui.dpi=dpi;
        ui.dialog("pause_options",json!({"minimum":0.60,"keep":0.22}));
        ui.hits=vec![Hit{
            id:"slide:pause:keep".into(), r:R(100.,90.,238.,32.),
            meta:json!([0.12,0.55,0.01,0.22]), ..Default::default()
        }];
        ui.down(319.,106.,false,false);
        assert_eq!(ui.pop.form["keep"],0.55);
        for x in [50.,400.,50.] {
            ui.hover(x,106.);
            assert_eq!(ui.pop.form["keep"],if x<100.{0.12}else{0.55});
        }
        ui.abort();
        let after=ui.pop.form.clone();
        assert!(ui.drag().is_empty() && ui.screen.drag_value.is_none());
        ui.hover(400.,106.);
        ui.up(400.,106.);
        assert_eq!(ui.pop.form,after);
        ui.cancel();
    }
    ui.shutdown();
}