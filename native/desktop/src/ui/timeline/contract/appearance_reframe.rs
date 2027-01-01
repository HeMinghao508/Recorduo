//! Feed the real scalar preview requests into the same native compositor
//! used at export. Synthetic plates isolate the effect of each mark.
use super::*;
use mio_core::{model::Model, preferences::Scene};
use mio_scene::NativeRenderer;
use std::sync::Arc;

#[test]
fn prior_frame_missing_defaults_precise_decimals_and_manual_replacement() {
    let m=Model::parse(json!({"Source":"generated.mp4","SourceDuration":5.,"Width":320,"Height":180,
        "Fps":60.,"Clips":[{"In":0.,"Out":5.}],"Scene":{"Padding":0.},
        "Annotations":[{"Kind":"arrow","Start":0.,"End":1.,"X":0.300000123456789},
                       {"Kind":"blur","Start":0.,"End":1.,"Width":0.23,"Y":0.401,"Height":0.161}] })).unwrap();
    let mut tilted = m.with_layout(9. / 16., 0.25).unwrap();
    let restored = tilted
        .with_layout(1., 0.28)
        .unwrap()
        .with_layout(0., 0.)
        .unwrap();
    assert_eq!(restored.visual[2], m.visual[2]);
    let marks = Arc::make_mut(&mut tilted.visual[2]);
    Arc::make_mut(&mut marks[0].detail)["X"] = json!(0.55);
    let latest = tilted.with_layout(0., 0.).unwrap();
    assert_ne!(latest.visual[2][0].detail["X"], m.visual[2][0].detail["X"]);
    assert_eq!(latest.visual[2][0].detail["OriginalFrame"]["X"], 0.55);
    assert_eq!(latest.visual[2][1], m.visual[2][1]);
    let mut legacy = m.clone();
    let marks = Arc::make_mut(&mut legacy.visual[2]);
    let detail = Arc::make_mut(&mut marks[0].detail);
    *detail = json!({"Kind":"arrow","X":0.5,"Y":0.5,"Width":0.25,"Height":0.25,
        "OriginalFrame":{"Aspect":16./9.,"Padding":0.25,"X":0.5,"Y":0.5,"Width":0.125,"Height":0.125}});
    let next = legacy.with_layout(0., 0.25).unwrap();
    assert_eq!(next.visual[2][0].detail["Width"], 0.125);
    assert!(next.visual[2][0].detail.get("OriginalFrame").is_none());
}
fn current(ui: &Ui) -> Arc<Model> {
    ui.host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone()
}
fn panel(ui: &mut Ui, c: &Canvas) {
    let d = &mut ui.screen.right;
    d.area = R(0., 0., 320., 570.);
    d.amount = 1.;
    d.opacity = 1.;
    d.y = 0.;
    c.draw(ui, |ui, b| ui.panel(b, false));
}
fn plate(ui: &mut Ui, c: &Canvas) -> Arc<Model> {
    let session = {
        let mut editor = ui.host.editor.lock().unwrap();
        let e = editor.as_mut().unwrap();
        let mut d = e.history.current().to_document();
        d["Zooms"] = json!([]);
        d["Captions"] = json!([]);
        d["Scene"] =
            json!({"Padding":0.,"Radius":0.,"Background":"solid","Color":"#000000","Shadow":0.});
        d["Annotations"] = json!([
         {"Kind":"arrow","Start":0.,"End":2.,"X":0.31,"Y":0.36,"Width":0.22,"Height":0.18,
          "Animate":false,"Color":"#FF0000","Size":14.,"ReverseX":true},
         {"Kind":"blur","Start":2.,"End":4.,"X":0.67,"Y":0.58,"Width":0.23,"Height":0.28,"Animate":false},
         {"Kind":"spotlight","Start":4.,"End":6.,"X":0.36,"Y":0.64,"Width":0.25,"Height":0.24,"Animate":false,
          "Spot":{"Shape":"rect","Darkness":0.75,"Feather":0.,"Follow":false}}
        ]);
        e.commit(Model::parse(d).unwrap());
        e.session()
    };
    ui.install(session, false);
    ui.show_panel("scene", false);
    ui.transport("seek", false);
    panel(ui, c);
    current(ui)
}
fn bounds(m: &Model, id: usize, size: (usize, usize)) -> [f32; 4] {
    let d = &m.visual[2][id].detail;
    let [x, y, w, h] = ["X", "Y", "Width", "Height"].map(|k| num(&d[k]) as f32);
    let (a, b) = (size.0 as f32, size.1 as f32);
    [
        (x - w / 2.) * a,
        (y - h / 2.) * b,
        (x + w / 2.) * a,
        (y + h / 2.) * b,
    ]
}
fn frame(r: &mut NativeRenderer, size: (usize, usize), time: f64, source: &[u8]) -> Vec<u8> {
    let mut out = vec![0; size.0 * size.1 * 4];
    r.render_bgra(time, source, 320, 180, 320 * 4, &mut out, size.0 * 4)
        .unwrap();
    out
}
fn check_marks(r: &mut NativeRenderer, m: Arc<Model>, size: (usize, usize)) {
    r.replace_project(m.clone(), &Default::default()).unwrap();
    let black = [0u8, 0, 0, 255].repeat(320 * 180);
    let white = [255u8; 4].repeat(320 * 180);
    let mut checker = black.clone();
    for (i, p) in checker.chunks_exact_mut(4).enumerate() {
        if ((i / 320 / 4) ^ (i % 320 / 4)) & 1 == 0 {
            p.fill(255)
        }
    }
    let arrow = frame(r, size, 1., &black);
    let [l, t, x, y] = bounds(&m, 0, size);
    // ReverseX puts the tail at lower right, tip at upper left.
    for (a, b) in [(x, y), (l, t), ((l + x) * 0.5, (t + y) * 0.5)] {
        let mut red = 0;
        for v in b as usize - 3..=b as usize + 3 {
            for u in a as usize - 3..=a as usize + 3 {
                let p = &arrow[(v * size.0 + u) * 4..];
                red += usize::from(p[2] > 140 && p[1] < 70 && p[0] < 70)
            }
        }
        assert!(red > 4, "arrow ({a}, {b}) {red}");
    }
    let clear = frame(r, size, 7., &checker);
    let blurred = frame(r, size, 3., &checker);
    let light = frame(r, size, 5., &white);
    for (i, desc) in [(1, "blur"), (2, "spotlight")] {
        let [l, t, x, y] = bounds(&m, i, size);
        let (mut count, mut cx, mut cy) = (0., 0., 0.);
        let (mut xmin, mut ymin, mut xmax, mut ymax) = (f32::MAX, f32::MAX, 0f32, 0f32);
        for v in 0..size.1 {
            for u in 0..size.0 {
                let offset = (v * size.0 + u) * 4;
                let present = if i == 1 {
                    clear[offset].abs_diff(blurred[offset]) > 40
                } else {
                    light[offset] > 190
                };
                if !present {
                    continue;
                }
                let (u, v) = (u as f32 + 0.5, v as f32 + 0.5);
                count += 1.;
                cx += u;
                cy += v;
                xmin = xmin.min(u);
                xmax = xmax.max(u);
                ymin = ymin.min(v);
                ymax = ymax.max(v);
            }
        }
        assert!(count > 80., "{desc} count {count}");
        let actual = [xmin, ymin, xmax, ymax, cx / count, cy / count];
        let expected = [l, t, x, y, (l + x) * 0.5, (t + y) * 0.5];
        for (a, b) in actual.into_iter().zip(expected) {
            assert!(
                (a - b).abs() < 3.,
                "{desc} expected {expected:?}, found {actual:?}"
            );
        }
    }
}
#[test]
fn continuous_padding_drafts_reframe_restoration_and_native_arrow_blur_spot_pixels() {
    let (mut ui, c) = make();
    let original = plate(&mut ui, &c);
    let rev = ui.rev();
    let mut renderer =
        NativeRenderer::new(original.clone(), &Default::default(), 640, 360).unwrap();
    check_marks(&mut renderer, original.clone(), (640, 360));
    let slider = point(&ui, "slide:scene:Padding");
    let press = slider.0 + 19.;
    let x_at = |i| press + (slider.2 - 38.) * i as f32 / 56.;
    ui.down(press, slider.y(), false, false);
    for i in 1..=56 {
        ui.hover(x_at(i), slider.y());
        ui.preview_scalar();
        if i == 17 {
            // An unrelated failed preview decode must not end this draft.
            let pending = ui.screen.shown_value.clone();
            assert!(pending.is_some());
            ui.submit("wallpaper", json!({"key":"missing"}), false);
            let first = ui.jobs.rx.recv_timeout(Duration::from_secs(2)).unwrap();
            ui.finish(first);
            while let Ok(answer) = ui.jobs.rx.recv_timeout(Duration::from_millis(50)) {
                ui.finish(answer)
            }
            assert_eq!(ui.screen.shown_value, pending);
        }
        let (draft, _, playing) = ui.host.preview.inspector_snapshot();
        assert!(!playing);
        assert_eq!(ui.rev(), rev);
        assert!(Arc::ptr_eq(&original, &current(&ui)));
        let padding = i as f64 * 0.005;
        near(Scene::from_model(&draft).unwrap().padding as f64, padding);
        for id in 0..3 {
            let before = &original.visual[2][id].detail;
            let next = &draft.visual[2][id].detail;
            for field in ["Kind", "Animate", "Color", "Size", "ReverseX", "Spot"] {
                assert_eq!(before[field], next[field])
            }
            for field in ["X", "Y", "Width", "Height"] {
                let mid = if matches!(field, "X" | "Y") { 0.5 } else { 0. };
                near(
                    num(&next[field]),
                    mid + (num(&before[field]) - mid) * (1. - 2. * padding),
                );
            }
        }
        if matches!(i, 7 | 28 | 56) {
            check_marks(&mut renderer, draft, (640, 360))
        }
    }
    ui.up(x_at(56), slider.y());
    finish(&mut ui);
    assert_eq!(ui.rev(), rev + 1);
    near(
        Scene::from_model(&current(&ui)).unwrap().padding as f64,
        0.28,
    );
    ui.change("scene", "Aspect", json!(9. / 16.));
    finish(&mut ui);
    let portrait = current(&ui);
    let mut rotated = NativeRenderer::new(portrait.clone(), &Default::default(), 360, 640).unwrap();
    check_marks(&mut rotated, portrait, (360, 640));
    ui.change("scene", "Reset", Value::Null);
    finish(&mut ui);
    ui.change("scene", "Aspect", json!(0.));
    finish(&mut ui);
    ui.change("scene", "Padding", json!(0.));
    finish(&mut ui);
    assert_eq!(current(&ui).visual[2], original.visual[2]);
    panel(&mut ui, &c);
    let radius = point(&ui, "slide:scene:Radius");
    let meta = &ui.hit(radius.x(), radius.y()).unwrap().meta;
    assert_eq!(
        [num(&meta[0]), num(&meta[1]), num(&meta[2])],
        [0., 108., 1.]
    );
    ui.down(radius.x(), radius.y(), false, false);
    ui.hover(radius.right(), radius.y());
    ui.preview_scalar();
    let (temp, _, _) = ui.host.preview.inspector_snapshot();
    assert_eq!(Scene::from_model(&temp).unwrap().radius, 108.);
    ui.abort();
    assert_eq!(current(&ui).visual[2], original.visual[2]);
    ui.shutdown();
}
