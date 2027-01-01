use super::*;
fn pose() -> Pose {
    Pose {
        offset: [-0.5, -0.5],
        scale: 2.,
        webcam_progress: 0.,
        crop: Rect {
            left: 0.2,
            top: 0.1,
            right: 0.8,
            bottom: 0.9,
        },
        frame: Rect {
            left: 0.1,
            top: 0.2,
            right: 0.9,
            bottom: 0.8,
        },
    }
}
fn view() -> View {
    View {
        revision: 2,
        time: 1.,
        screen: [1600., 1000.],
        long_edge: 1280,
        dark: true,
        safe: false,
        lane: 3,
        index: 0,
    }
}
fn close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 2e-6,
        "{actual} expected {expected}"
    )
}
fn shape(kind: &str) -> Mark {
    Mark::read(&json!({"Kind":kind,"Width":0.25,"Height":0.2}), 1.6)
}
#[test]
fn corners_use_canvas_units_side_drags_lock_the_opposite_midpoint() {
    let mut a = shape("rect");
    a.apply(Handle::BottomRight, [0.125, 0.], 1.6, true)
        .unwrap();
    close(a.size[1], (0.6 * 2. + 0.2) / 5.);
    close(a.size[0], a.size[1] * 2. / 1.6);
    close(a.center[0] - a.size[0] / 2., 0.375);
    close(a.center[1] - a.size[1] / 2., 0.4);
    let mut a = shape("rect");
    a.apply(Handle::Left, [-0.125, 0.3], 1.6, true).unwrap();
    close(a.center[0] + a.size[0] / 2., 0.625);
    close(a.center[1], 0.5);
    close(a.size[1], 0.3);
    for (handle, dx, dy) in [
        (Handle::Right, 1., 0.),
        (Handle::TopRight, 1., -1.),
        (Handle::Top, 0., -1.),
        (Handle::TopLeft, -1., -1.),
        (Handle::Left, -1., 0.),
        (Handle::BottomLeft, -1., 1.),
        (Handle::Bottom, 0., 1.),
        (Handle::BottomRight, 1., 1.),
    ] {
        let mut a = shape("loupe");
        a.apply(handle, [dx * 0.15, dy * 0.1], 1.6, false).unwrap();
        close(a.size[0] * 1.6, a.size[1]);
        close(
            a.center[0] - a.size[0] * dx as f32 / 2.,
            0.5 - 0.125 * dx as f32,
        );
        close(
            a.center[1] - a.size[1] * dy as f32 / 2.,
            0.5 - 0.2 * dy as f32,
        );
    }
    let mut a = shape("rect");
    a.center[0] = 0.;
    a.apply(Handle::Right, [-0.4, 0.], 1.6, false).unwrap();
    close(a.center[0], 0.);
    close(a.size[0], 0.25);
}
#[test]
fn line_endpoints_keep_the_other_end_and_can_reverse() {
    for kind in ["line", "arrow"] {
        let mut a = shape(kind);
        let r = a.screen(pose(), [1600., 1000.]);
        assert_eq!([r[0], r[2]], [400., 1200.]);
        close(r[1] / 1000., 0.7);
        a.apply(Handle::Start, [0.5, -0.4], 1.6, true).unwrap();
        assert_eq!(a.reverse, [true, true]);
        let q = a.screen(pose(), [1600., 1000.]);
        close(q[2], r[2]);
        close(q[3] / 1000., r[3] / 1000.);
        a.apply(Handle::End, [0.375, -0.4], 1.6, false).unwrap();
        let u = a.screen(pose(), [1600., 1000.]);
        close(q[0], u[0]);
        close(q[1] / 1000., u[1] / 1000.);
        assert_eq!(a.reverse, [false, false]);
    }
}
#[test]
fn manual_camera_maps_crop_padding_offset_and_safe_area() {
    let p = pose();
    let mut v = view();
    v.lane = 1;
    v.safe = true;
    let z = ZoomClip {
        scale: 2.,
        follow: false,
        ..Default::default()
    };
    let r = lens_rect(z, p);
    assert!((r[0] - 0.25).abs() < 1e-6);
    let xy = lens_center(z, p, [0.6, 0.55], [0.7, 0.6]);
    close(xy[0], 0.575);
    close(xy[1], 0.5666667);
    let xy = lens_center(z, p, [0.9, 0.1], [0.9, 0.1]);
    close(xy[0], 0.65);
    close(xy[1], 0.3);
    for (scale, expected) in [(0.2, 1.), (18., 0.1)] {
        let b = lens_rect(ZoomClip { scale, ..z }, p);
        assert!((b[2] - b[0] - expected).abs() < 1e-6)
    }
    let h = super::super::tests::fixture();
    let m = h
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    let g = v.guides(&m, p, Some(z), None).unwrap().unwrap();
    let [a, _, b, _] = g.safe.unwrap();
    close(
        (b - a) / 800.,
        p.frame.width() * Settings::from_model(&m).unwrap().area(),
    );
    let pointer = h.editor.lock().unwrap().as_ref().unwrap().automatic.full.clone();
    let preview = project(&m, &pointer, v).unwrap().temporary(&m, Some(z), None, v);
    assert!(preview.visual[0].is_empty());
    assert!(!m.visual[0].is_empty());
}
#[test]
fn manual_lens_reuses_one_preview_per_projection_and_commits_only_on_release() {
    let host = Arc::new(super::super::tests::fixture());
    let zoom = ZoomClip { end: 3., scale: 2., follow: false, ..Default::default() };
    let (mut v, original) = {
        let mut lock = host.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let mut m = e.history.current().as_ref().clone();
        let automatic = ZoomClip { start: 3., end: 4., follow: true, ..zoom };
        m.visual[0] = [zoom, automatic].map(|z| Cue {
            start: z.start,
            end: z.end,
            detail: Arc::new(json!(z)),
        }).into();
        e.commit(m);
        (View { revision: e.revision, lane: 1, ..view() }, e.history.current().clone())
    };
    let seek = |v: View| {
        crate::preview::preview_control(&host, v.revision, "seek".into(), v.time,
            v.long_edge, 60, 1., true, None, None, None).unwrap();
        assert_eq!(host.stage_edit(v, None, false, false).unwrap()["lens"], true);
        let (model, guides, playing) = host.preview.inspector_snapshot();
        assert!(guides && !playing && model.visual[0].is_empty());
        model
    };
    let first = seek(v);
    assert!(Arc::ptr_eq(&first.metadata, &original.metadata));
    for lane in 1..=2 {
        assert!(Arc::ptr_eq(&first.visual[lane], &original.visual[lane]));
    }
    let mut drag = Drag { from: [0.5, 0.5], to: [0.5, 0.5], handle: Handle::Move, shift: false };
    for x in [0.5, 0.55, 0.43, 0.61] {
        drag.to = [x, 0.56];
        host.stage_edit(v, Some(drag), false, false).unwrap();
        let (draft, guides, playing) = host.preview.inspector_snapshot();
        assert!(guides && !playing && Arc::ptr_eq(&first, &draft));
    }
    host.stage_edit(v, None, false, true).unwrap();
    let (cancelled, guides, _) = host.preview.inspector_snapshot();
    assert!(!guides && Arc::ptr_eq(&original, &cancelled));

    v.time += 0.25;
    let later = seek(v);
    assert!(!Arc::ptr_eq(&first, &later));
    v.long_edge = 640;
    let resized = seek(v);
    assert!(!Arc::ptr_eq(&later, &resized));
    let pose = {
        let lock = host.editor.lock().unwrap();
        let e = lock.as_ref().unwrap();
        assert!(Arc::ptr_eq(e.history.current(), &original));
        e.stage.0.as_ref().unwrap().pose
    };
    let expected = lens_center(zoom, pose, drag.from, drag.to);
    let mut lens = Some(zoom);
    assert!(change(&original, pose, v, &mut lens, &mut None, drag, false).unwrap().is_none());
    let moved = lens.unwrap();
    assert_eq!([moved.x, moved.y], expected);
    assert_ne!(expected, [zoom.x, zoom.y]);
    host.stage_edit(v, Some(drag), false, false).unwrap();
    assert!(Arc::ptr_eq(&resized, &host.preview.inspector_snapshot().0));
    host.stage_edit(v, Some(drag), true, false).unwrap();
    assert!(host.stage_edit(v, Some(drag), true, false).is_err());
    {
        let lock = host.editor.lock().unwrap();
        let e = lock.as_ref().unwrap();
        assert_eq!(e.revision, v.revision + 1);
        assert!(e.stage.0.is_none());
        let authored = &e.history.current().visual[0];
        let saved = ZoomClip::deserialize(authored[0].detail.as_ref()).unwrap();
        assert_eq!([saved.x, saved.y], expected);
        assert!(Arc::ptr_eq(&authored[1].detail, &original.visual[0][1].detail));
        v.revision = e.revision;
    }
    let committed = seek(v);
    assert!(!Arc::ptr_eq(&resized, &committed));
    {
        let mut lock = host.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        e.edit("undo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(e.history.current(), &original));
        v.revision = e.revision;
    }
    let undone = seek(v);
    assert!(!Arc::ptr_eq(&committed, &undone));
}
#[test]
fn edit_preview_uses_half_open_span_and_freezes_only_when_committed() {
    let h = super::super::tests::fixture();
    let (m, pointer) = {
        let mut lock = h.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let mut doc = e.history.current().as_ref().clone();
        let mut raw = mio_core::preferences::drawing::fresh("spotlight");
        raw["Animate"] = true.into();
        raw["Spot"]["Follow"] = true.into();
        let end = doc.timeline.duration();
        doc.visual[2] = Arc::from([
            Cue {
                start: 1.,
                end: 2.,
                detail: Arc::new(raw.clone()),
            },
            Cue {
                start: 2.,
                end,
                detail: Arc::new(raw),
            },
        ]);
        e.commit(doc);
        (e.history.current().clone(), e.automatic.full.clone())
    };
    let mut v = view();
    for (at, index) in [(1., 0), (2., 1), (m.timeline.duration(), 1)] {
        v.time = at;
        let p = project(&m, &pointer, v).unwrap();
        assert_eq!(p.marks.len(), 1);
        assert_eq!(p.marks[0].0, index);
    }
    v.time = 1.;
    let p = project(&m, &pointer, v).unwrap();
    let mut a = Some(p.marks[0].1);
    let temp = p.temporary(&m, None, a, v);
    assert_eq!(temp.visual[2][0].detail["Animate"], false);
    assert_eq!(temp.visual[2][1].detail["Animate"], true);
    let mut drag = Drag {
        from: [0.5, 0.5],
        to: [0.501, 0.501],
        handle: Handle::Move,
        shift: false,
    };
    assert!(
        change(&m, p.pose, v, &mut None, &mut a, drag, false)
            .unwrap()
            .is_none()
    );
    drag.to = [0.55, 0.55];
    let response = h.stage_edit(v, Some(drag), true, false).unwrap();
    assert_eq!(response["session"]["revision"], 3);
    assert!(h.stage_edit(v, Some(drag), true, false).is_err());
    let mut lock = h.editor.lock().unwrap();
    let e = lock.as_mut().unwrap();
    let current = e.history.current();
    let moved = &current.visual[2][0].detail;
    assert_eq!(moved["Animate"], true);
    assert_eq!(moved["Spot"]["Follow"], false);
    assert_eq!(m.visual[2][0].detail["Spot"]["Follow"], true);
    let a = a.unwrap();
    close(
        moved["X"].as_f64().unwrap() as f32,
        (a.center[0] + 0.05 / p.pose.scale).min(1.),
    );
    Model::parse(current.to_document()).unwrap();
    e.edit("undo", 0, 0., 0.).unwrap();
    assert!(Arc::ptr_eq(e.history.current(), &m));
}
