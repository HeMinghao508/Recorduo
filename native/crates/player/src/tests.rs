use super::*;
use mio_core::clock::Clip;
use mio_media::Codecs;
use std::{fs, path::PathBuf};
fn path(name: &str) -> PathBuf {
    std::env::var_os(name).unwrap().into()
}
fn tour() -> Arc<Model> {
    let folder = path("MIO_TOUR_DIR");
    let mut doc: serde_json::Value =
        serde_json::from_slice(&fs::read(folder.join("示例工程.recorduo")).unwrap()).unwrap();
    for f in ["/Source", "/PointerPath", "/Webcam/Replacement/Path"] {
        let v = doc.pointer_mut(f).unwrap();
        *v = folder
            .join(v.as_str().unwrap().strip_prefix("./").unwrap())
            .to_str()
            .unwrap()
            .into();
    }
    Arc::new(Model::parse(doc).unwrap())
}
#[test]
fn grids_and_boundaries() {
    let g = Grid::new(1080, 1920, 720, 15., 1.05, true, false).unwrap();
    assert_eq!((g.width, g.height, g.total, g.rate), (720, 1280, 32, 30.));
    assert_eq!(
        Grid::new(1536, 900, 768, 0., 1., false, false)
            .unwrap()
            .rate,
        30.
    );
    assert_eq!(
        Grid::new(1536, 900, 768, 5., 1., false, false)
            .unwrap()
            .rate,
        5.
    );
    assert!(Grid::new(16384, 4097, 16384, 60., 1., false, false).is_err());
    let mut c = Clip {
        input: 0.,
        out: 3.,
        speed: 4.,
    };
    assert_eq!(g.index(c, 3.), 31);
    assert_eq!(g.stride(c, 60), 1);
    let looped = Grid::new(720, 720, 160, 30., 1.05, false, true).unwrap();
    assert_eq!(looped.index(c, 3.) % looped.total, 25);
    c.out = 0.25;
    assert_eq!(g.index(c, c.out), 7);
    c.out = 0.2;
    assert_eq!(g.index(c, c.out), 5);
    c.speed = 20.;
    assert_eq!(g.stride(c, 60), 10);
    assert_eq!(g.stride(c, 0), 1);
    assert_eq!(g.stride(c, 24), 25);
    assert_eq!(g.stride(c, 59), 1);
    let m = tour().speed(1, 20.).unwrap();
    let start = m.timeline.start_of(1);
    assert_eq!(preview_time(&m, start), start);
    for i in (0..500).rev() {
        let t = start + i as f64 * 0.001;
        let actual = preview_time(&m, t);
        assert!(actual <= t && t - actual < 1. / 60. + 1e-8);
        assert!((actual - (start + (i as f64 * 0.06).floor() / 60.)).abs() <= 1.1e-9)
    }
}
#[test]
fn scene_decoder_equivalence() {
    let dir = path("MIO_FFMPEG_DIR");
    let home = dir.parent().unwrap();
    let codecs = Codecs::open(&dir).unwrap();
    let original = tour();
    let mut bytes = 0;
    let mut count = 0;
    for (mode, limit, edge, fps) in [(0, 640, 360, 0), (1, 640, 360, 0), (2, 2560, 720, 30)] {
        let model = if mode == 1 {
            Arc::new(original.speed(0, 20.).unwrap())
        } else {
            original.clone()
        };
        let duration = model.timeline.duration();
        let grid = Grid::source(&model, limit).unwrap();
        let (w, h) = mio_core::clock::output_size(aspect(&model), edge);
        let spec = Spec {
            width: w,
            height: h,
            source_width: grid.width,
            source_height: grid.height,
            camera_edge: edge,
            fps,
        };
        let stop = Stop::default();
        let mut decoder =
            Decoder::new(model.clone(), codecs.clone(), grid, fps, stop.clone()).unwrap();
        let mut reference = Bridge::reference(home, &model, spec, stop.clone()).unwrap();
        let mut output = Bridge::open(home, &model, spec, stop.clone()).unwrap();
        let mut a = vec![0; spec.bytes()];
        let mut b = a.clone();
        let times = if mode == 0 {
            vec![
                0., 0.033, 0.1, 0.5, 1.2, 3.24, 3.28, 5.5, 8.8, 10.2, 12.5, 15.2, 16.806, duration,
                4.91, 1.2,
            ]
        } else if mode == 1 {
            vec![
                0., 0.014, 0.0168, 0.072, 0.125, 0.158, 0.167, 0.224, 0.256, 0.106, 1.051,
            ]
        } else {
            vec![0., 2.5, 6.0, 9.5, 14., 16.12, duration]
        };
        for (i, time) in times.into_iter().enumerate() {
            let playing = fps == 0 && (mode == 1 || i % 3 != 0);
            let t = if playing {
                preview_time(&model, time)
            } else {
                time
            };
            let src = decoder.frame(t, playing).unwrap();
            reference
                .draw(&[], time, playing, i % 2 == 1, &mut a)
                .unwrap();
            output.draw(&src, t, playing, i % 2 == 1, &mut b).unwrap();
            let diff = a.iter().zip(&b).filter(|(x, y)| x != y).count();
            assert_eq!(diff, 0, "scene #{mode} at {t}");
            count += 1;
            bytes += a.len();
        }
        stop.cancel();
        assert!(decoder.frame(0., false).is_err());
        assert!(output.draw(&[], 0., false, true, &mut b).is_err());
    }
    println!("{count} composed frames {bytes} bytes exact");
}
#[test]
fn reader_view_and_cancel() {
    let m = tour();
    let dir = path("MIO_FFMPEG_DIR");
    let c = Codecs::open(&dir).unwrap();
    let g = Grid::source(&m, 640).unwrap();
    let stop = Stop::default();
    let mut d = Decoder::new(m.clone(), c.clone(), g, 0, stop.clone()).unwrap();
    let first = d.frame(0., false).unwrap();
    let data = first.to_vec();
    let again = d.frame(0., false).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    for n in 1..14 {
        d.frame(n as f64 / 60., true).unwrap();
    }
    assert_eq!(d.seeks(), 1);
    d.frame(0., false).unwrap();
    assert_eq!(d.seeks(), 2);
    assert!(d.compatible(&m.with_layout(1., 0.).unwrap()));
    assert!(!d.compatible(&m.split(0.5).unwrap()));
    stop.cancel();
    drop(d);
    assert!(first.as_slice() == data);
    let mut next = Decoder::new(m, c, g, 0, Stop::default()).unwrap();
    assert!(next.frame(0., true).unwrap().as_slice() == data);
}
#[test]
fn composed_views_and_ordered_queue() {
    let dir = path("MIO_FFMPEG_DIR");
    let home = dir.parent().unwrap();
    let codecs = Codecs::open(&dir).unwrap();
    let model = tour();
    let pointer = pointer(&model).unwrap();
    let preview = Output::Preview(2560);
    let (spec, _) = preview.spec(&model).unwrap();
    let create = |target, stop| {
        Engine::new(home, model.clone(), &pointer, codecs.clone(), target, stop).unwrap()
    };
    let mut screen = create(preview, Stop::default());
    let movie = Output::Movie {
        width: spec.width,
        height: spec.height,
        fps: 60,
        read_ahead: None,
    };
    let mut offline = create(movie, Stop::default());
    let n = spec.width as usize * 4;
    let mut a = vec![0; spec.bytes()];
    let mut b = vec![0; (n + 32) * spec.height as usize];
    for (i, t) in [0., 0.14, 2.5, 4.0, 5.82, 8.5, 11.83, 13.2, 16.806, 0.14]
        .into_iter()
        .enumerate()
    {
        screen.prepare(t, false, true).unwrap();
        let gpu = screen.native_scene().unwrap();
        assert_eq!(gpu.gpu().transfers().readbacks, i as u64);
        assert!(screen.inspect(&mut [], n).is_err());
        assert!(screen.inspect(&mut b, n - 1).is_err());
        b.fill(121);
        screen.inspect(&mut b, n + 32).unwrap();
        offline.export(i as u64, t, &mut a).unwrap();
        assert!(offline.native_scene().is_some());
        let mut changed = 0;
        for (live, saved) in b.chunks_exact(n + 32).zip(a.chunks_exact(n)) {
            assert!(live[n..].iter().all(|v| *v == 121));
            changed += live[..n].iter().zip(saved).filter(|(x, y)| x != y).count();
            assert!(saved.chunks_exact(4).all(|p| p[3] == 255));
        }
        println!("scene at {t}: {changed} differing bytes");
        assert_eq!(changed, 0);
    }
    drop(offline);
    drop(screen);
    let (width, height) = (1280, 960);
    let count = 22;
    let options = |ahead| Output::Movie {
        width,
        height,
        fps: 60,
        read_ahead: ahead,
    };
    let mut single = create(options(None), Stop::default());
    let cancel = Stop::default();
    let mut pipeline = create(options(Some(count)), cancel.clone());
    let mut a = vec![0; (width * height * 4) as usize];
    let mut b = a.clone();
    for i in 0..count {
        let time = i as f64 / 60.;
        single.export(i, time, &mut a).unwrap();
        pipeline.export_pipelined(i, time, count, &mut b).unwrap();
        assert_eq!(
            pipeline.native_scene().unwrap().gpu().transfers().readbacks,
            (i + 2).min(count)
        );
        assert!(a == b, "Changed output #{i}");
    }
    cancel.cancel();
    drop(pipeline);
    let stop = Stop::default();
    let mut pipeline = create(options(Some(count)), stop.clone());
    pipeline.export_pipelined(0, 0., count, &mut b).unwrap();
    stop.cancel();
    stop.cancel();
    assert!(
        pipeline
            .export_pipelined(1, 1. / 60., count, &mut b)
            .is_err()
    );
}

#[cfg(feature = "desktop-native")]
#[test]
fn concurrent_preview_and_movie_readback_replay_with_two_workers() {
    let dir = path("MIO_FFMPEG_DIR");
    let codecs = Codecs::open(&dir).unwrap();
    let mut doc = tour().to_document();
    // Distinguish the outstanding frame from the lookahead even on a still.
    doc["Annotations"] = serde_json::json!([{
        "Kind":"rect","Start":0.05,"End":0.09,"Animate":false,
        "X":0.5,"Y":0.5,"Width":0.4,"Height":0.4,"Color":"#FF0080","Size":8
    }]);
    let model = Arc::new(Model::parse(doc).unwrap());
    let pointer = pointer(&model).unwrap();
    let create = |target, stop| {
        Engine::new(dir.parent().unwrap(), model.clone(), &pointer, codecs.clone(), target, stop).unwrap()
    };
    let movie = |read_ahead| Output::Movie { width: 640, height: 480, fps: 30, read_ahead };
    let count = 7;
    let target = movie(Some(count));
    let bytes = target.spec(&model).unwrap().0.bytes();
    let mut preview = create(Output::Preview(480), Stop::default());
    preview.prepare(0.2, false, true).unwrap();
    let reference = {
        let mut single = create(movie(None), Stop::default());
        (0..count).map(|i| {
            let mut frame = vec![0; bytes];
            single.export(i, i as f64 / 30., &mut frame).unwrap();
            frame
        }).collect::<Vec<_>>()
    };
    assert!(reference[1] != reference[2]);
    let mut out = vec![0; bytes];
    for lookahead in [false, true] {
        let stop = Stop::default();
        let mut engine = create(target, stop.clone());
        let expected = if lookahead { "simulated GPU composition failure" } else { "simulated GPU readback failure" };
        for i in 0..count {
            if i == 1 {
                assert!(mio_gpu::GpuShutter::new().is_err(), "both rendering slots must be occupied");
                if lookahead { engine.simulate_draw_loss(i + 1); }
                else { engine.simulate_device_loss(); }
            }
            engine.export_pipelined(i, i as f64 / 30., count, &mut out).unwrap();
            assert!(out == reference[i as usize], "wrong movie frame {i}, lookahead={lookahead}");
            if i >= 1 {
                assert_eq!(engine.transfer_reason(), Some(expected));
                assert!(engine.native_scene().is_some());
            }
        }
        preview.prepare(0.3, false, true).unwrap();
        out.fill(123);
        if lookahead {
            stop.cancel();
            assert!(engine.export(count, count as f64 / 30., &mut out).is_err());
        } else {
            // A second failure is terminal. No stale output or worker lease.
            engine.simulate_draw_loss(count);
            for _ in 0..2 {
                assert_eq!(engine.export(count, count as f64 / 30., &mut out).unwrap_err(),
                           "simulated GPU composition failure");
            }
            assert!(engine.native_scene().is_none());
            let mut direct = create(target, Stop::default());
            direct.export_surface(0).unwrap();
            direct.simulate_draw_loss(1);
            assert!(direct.export_surface(1).is_err());
            assert!(direct.native_scene().is_none());
        }
        assert!(out.iter().all(|&v| v == 123));
    }
}

// Only the compatibility build has a runnable external scene oracle.
#[cfg(not(feature = "desktop-native"))]
#[test]
fn device_loss_replays_current_and_prefetched_movie_positions() {
    let dir = path("MIO_FFMPEG_DIR");
    let home = dir.parent().unwrap();
    let codecs = Codecs::open(&dir).unwrap();
    let m = tour();
    let pointer = pointer(&m).unwrap();
    let output = Output::Movie {
        width: 640,
        height: 480,
        fps: 30,
        read_ahead: Some(7),
    };
    let spec = output.spec(&m).unwrap().0;
    let mut engine =
        Engine::new(home, m.clone(), &pointer, codecs, output, Stop::default()).unwrap();
    let mut oracle = Bridge::open(home, &m, spec, Stop::default()).unwrap();
    let mut dec = Decoder::new(
        m,
        Codecs::open(&dir).unwrap(),
        output.spec(&tour()).unwrap().1,
        30,
        Stop::default(),
    )
    .unwrap();
    let mut expected = vec![0; spec.bytes()];
    let mut actual = expected.clone();
    for i in 0..7 {
        let t = i as f64 / 30.;
        if i == 1 {
            assert!(engine.native_scene().is_some());
            engine.simulate_device_loss();
        }
        engine.export_pipelined(i, t, 7, &mut actual).unwrap();
        if i >= 1 {
            assert!(engine.native_scene().is_none());
            assert_eq!(
                engine.transfer_reason(),
                Some("simulated GPU readback failure")
            );
            oracle
                .draw(&dec.frame(t, false).unwrap(), t, false, true, &mut expected)
                .unwrap();
            assert_eq!(
                actual.iter().zip(&expected).filter(|(x, y)| x != y).count(),
                0,
                "frame {i}"
            );
        }
    }
}

/// Controlled all-GPU render against original FFmpeg BGRA including repeated
/// indices, a short rewind, a long seek, return to zero, and cancellation.
#[test]
#[ignore = "Requires tools/Bench-Preview.ps1 synthetic CFR source and hardware decoder"]
fn dxgi_against_ffmpeg() {
    let dir = path("MIO_FFMPEG_DIR");
    let home = dir.parent().unwrap();
    let codecs = Codecs::open(&dir).unwrap();
    let scenes: Vec<serde_json::Value> = serde_json::from_slice(
        &fs::read(path("MIO_ORACLE_DIR").join("bench/preview.json")).unwrap(),
    )
    .unwrap();
    let row = &scenes[0];
    let m = Arc::new(Model::parse(row["model"].clone()).unwrap());
    let pointer = Arc::new(serde_json::from_value(row["pointer"].clone()).unwrap());
    let output = Output::Preview(3840);
    let (spec, grid) = output.spec(&m).unwrap();
    let stop = Stop::default();
    let mut reader = Decoder::new(m.clone(), codecs.clone(), grid, 0, Stop::default()).unwrap();
    let mut gpu = Engine::new(home, m.clone(), &pointer, codecs, output, stop.clone()).unwrap();
    let mut reference = mio_scene::NativeRenderer::new_with_pointer(
        m.clone(),
        &camera_input(&pointer),
        pointer,
        3840,
        2160,
    )
    .unwrap();
    reference.set_wallpaper_dir(&home.join("Wallpapers"));
    let mut expected = vec![0; spec.bytes()];
    let mut actual = expected.clone();
    assert_eq!(
        gpu.decode_path(),
        "DXGI NV12",
        "{:?}",
        gpu.transfer_reason()
    );
    for i in (0..32).chain([
        31, 32, 51, 73, 99, 120, 131, 148, 167, 175, 0, 1, 27, 58, 90, 127, 166, 222, 223, 105,
        127, 0, 210, 31,
    ]) {
        let t = i as f64 / 60.;
        let bgra = reader.frame(t, false).unwrap();
        gpu.prepare(t, false, true).unwrap();
        let scene = gpu.native_scene().unwrap();
        if gpu.decode_path() == "DXGI NV12" {
            assert_eq!(scene.gpu().transfers().frame_uploads, 0);
        }
        gpu.inspect(&mut actual, 3840 * 4).unwrap();
        reference
            .render_bgra(t, &bgra, 3840, 2160, 3840 * 4, &mut expected, 3840 * 4)
            .unwrap();
        let changed = actual.iter().zip(&expected).filter(|(x, y)| x != y).count();
        println!(
            "{i} {} diff {changed} reason {:?}",
            gpu.decode_path(),
            gpu.transfer_reason()
        );
        assert_eq!(changed, 0, "frame {i}");
    }
    // 32 consecutive positions, a repeated frame, then 18 new positions.
    assert_eq!(gpu.decoded_surfaces(), 50);
    assert_eq!(gpu.decode_path(), "FFmpeg I420");
    stop.cancel();
    assert!(gpu.prepare(0., true, true).is_err());
}
#[cfg(feature = "desktop-native")]
#[test]
#[ignore = "Generated 1080p60 frame-counter MP4 in MIO_SEEK_SOURCE, GOP 120 and MF/DXGI"]
fn interactive_gop_seek_reuses_forward_decode_and_exact_release() {
    let dir = path("MIO_FFMPEG_DIR");
    let codecs = Codecs::open(&dir).unwrap();
    let m = Arc::new(Model::parse(serde_json::json!({
        "Source":path("MIO_SEEK_SOURCE"),"Width":1920,"Height":1080,"Fps":60,
        "SourceDuration":12,"Clips":[{"In":0,"Out":12,"Speed":1}],
        "Scene":{"Background":"solid","Padding":0,"Radius":0,"Shadow":0,"Border":false}
    })).unwrap());
    let output = Output::Preview(1682);
    let (spec, grid) = output.spec(&m).unwrap();
    assert!(grid.downscale && !grid.recording);
    let pointer = pointer(&m).unwrap();
    let mut engine = Engine::new(
        dir.parent().unwrap(), m.clone(), &pointer, codecs, output, Stop::default(),
    ).unwrap();
    let read = |engine: &mut Engine| {
        let mut pixels = vec![0; spec.bytes()];
        engine.inspect(&mut pixels, spec.width as usize * 4).unwrap();
        pixels
    };
    let counter = |frame: &[u8]| {
        let w = spec.width as usize;
        let row = spec.height as usize / 2 * w;
        let white = |x: usize| frame[(row + x * w / 1920) * 4 + 1] > 128;
        assert!(white(432) && !white(1488), "frame counter not visible");
        (0..10).fold(0u64, |n, bit| n | ((white(528 + bit * 96) as u64) << bit))
    };
    let request = Stop::default();
    let drag = |e: &mut Engine, t: f64| {
        e.enable_scrub_cache(false);
        assert!(e.prepare_scrub_if(t, true, &request, || true).unwrap());
    };
    // The first release establishes the packet grid for all later jumps.
    for to in [8u64, 3, 10, 4, 9, 2] {
        drag(&mut engine, 2.);
        assert_eq!(counter(&read(&mut engine)), 120);
        assert!(engine.surface_seeks() > 0, "interactive hardware decoder required");
        let before = engine.surface_seeks();
        drag(&mut engine, to as f64);
        let moved = read(&mut engine);
        assert_eq!(counter(&moved), to * 60);
        // 2→3 stays in the same GOP. 2→9 must still seek across keyframes.
        let seeks = before + u64::from(to != 2 && to != 3);
        assert_eq!(engine.surface_seeks(), seeks, "jump to {to}");
        engine.enable_scrub_cache(true);
        engine.prepare_cancellable(to as f64, false, true, &request).unwrap();
        assert_eq!(engine.surface_seeks(), seeks, "duplicate seek at release {to}");
        assert!(read(&mut engine) == moved);
        assert_eq!(engine.seeks(), Some(0), "unexpected FFmpeg fallback at {to}");
    }
    let seeks = engine.surface_seeks();
    let cancelled = Stop::default();
    cancelled.cancel();
    engine.enable_scrub_cache(false);
    assert!(engine.prepare_scrub_if(2., true, &cancelled, || true).is_err());
    // A dropped composition still advanced the reader and uploaded its frame.
    engine.enable_scrub_cache(false);
    assert!(!engine.prepare_scrub_if(3., true, &request, || false).unwrap());
    assert_eq!(counter(&read(&mut engine)), 120);
    engine.enable_scrub_cache(true);
    engine.prepare_cancellable(3., false, false, &request).unwrap();
    assert_eq!(counter(&read(&mut engine)), 180);
    assert_eq!(engine.surface_seeks(), seeks);
    // A normal software upload invalidates the MF texture identity.
    engine.prepare(4., false, false).unwrap();
    assert_eq!(counter(&read(&mut engine)), 240);
    drag(&mut engine, 3.);
    assert_eq!(counter(&read(&mut engine)), 180);
    assert_eq!(engine.surface_seeks(), seeks + 1);

    // Reverse across the keyframe and consume both exact samples without
    // repositioning. A hit must not move the MF cursor or change any pixel.
    drag(&mut engine, 9.);
    drag(&mut engine, 584. / 60.);
    let first = read(&mut engine);
    drag(&mut engine, 592. / 60.);
    let second = read(&mut engine);
    drag(&mut engine, 10.);
    let boundary = engine.surface_seeks();
    for (n, expected) in [(592, &second), (584, &first)] {
        drag(&mut engine, n as f64 / 60.);
        assert!(read(&mut engine) == *expected);
        assert_eq!(engine.surface_seeks(), boundary);
    }
    // An obsolete request may follow the newest position within this
    // preroll, but must never cross the GOP or change the exact release.
    let follow = |e: &mut Engine, latest: u64| {
        e.enable_scrub_cache(false);
        e.prepare_scrub_tracking(576. / 60., true, &request, || true,
            |_| Some(latest as f64 / 60.)).unwrap().unwrap()
    };
    assert_eq!(follow(&mut engine, 544), 544. / 60.);
    assert_eq!(counter(&read(&mut engine)), 544);
    engine.enable_scrub_cache(true);
    engine.prepare_cancellable(592. / 60., false, true, &request).unwrap();
    assert!(read(&mut engine) == second);
    drag(&mut engine, 10.);
    assert_eq!(follow(&mut engine, 472), 576. / 60.);
    assert_eq!(counter(&read(&mut engine)), 576);
    let mut retimed = (*m).clone();
    retimed.fps = 30.;
    assert!(!engine.refresh(Arc::new(retimed), &pointer, output).unwrap());
}

mod paused;
