use super::*;
use serde_json::json;
use std::{env, sync::Barrier, time::Duration};

fn model(clips: Vec<Clip>) -> Arc<Model> {
    let file = PathBuf::from(env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.mp4");
    Arc::new(Model::parse(json!({"Source":file,"Width":160,"Height":90,"Fps":30,"SourceDuration":20,"Clips":clips})).unwrap())
}
fn clip(input: f64, out: f64, speed: f64) -> Clip {
    Clip { input, out, speed }
}
fn create(c: &Codecs, clips: Vec<Clip>, square: bool) -> Decoder {
    let project = model(clips);
    let grid = Grid::new(
        160,
        if square { 160 } else { 90 },
        160,
        30.,
        if square { 1. } else { 20. },
        false,
        square,
    )
    .unwrap();
    Decoder::new(project, c.clone(), grid, 0, Stop::default()).unwrap()
}
#[test]
fn scrub_cache_is_bounded_deduplicated_and_never_bypasses_cancellation() {
    let mut cache = Recent::default();
    let bytes = Arc::new(vec![10u8; 1024]);
    for i in 0..200 {
        cache.remember(i, &bytes);
    }
    assert_eq!(cache.len(), 32);
    assert!(cache.get(0).is_none());
    assert!(Arc::ptr_eq(&bytes, &cache.get(199).unwrap()));
    cache.remember(199, &bytes);
    assert_eq!(cache.len(), 32);
    assert!(cache.get(168).is_some());
    let dir = PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    let c = Codecs::open(&dir).unwrap();
    let mut dec = create(&c, vec![clip(0., 18., 1.)], false);
    dec.cache_seeks(false);
    let first = dec.frame(0.5, false).unwrap();
    let _other = dec.frame(2.0, false).unwrap();
    let seeks_before = dec.seeks();
    assert!(Arc::ptr_eq(&first, &dec.frame(0.5, false).unwrap()));
    assert_eq!(seeks_before, dec.seeks());
    let cancelled = Stop::default();
    cancelled.cancel();
    assert!(dec.frame_cancellable(0.5, false, &cancelled).is_err());
}

#[test]
fn scrub_reversal_release_and_playback_match_reference_pixels() {
    let c = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let m = model(vec![clip(0., 18., 1.)]);
    let g = Grid::new(2560, 1600, 1280, 60., 1303. / 60., true, false).unwrap();
    let make = || Decoder::new(m.clone(), c.clone(), g, 0, Stop::default()).unwrap();
    let (mut seek, mut reference) = (make(), make());
    seek.cache_seeks(false);
    seek.fast_recording(true);
    assert!(seek.source.scrub.regular);
    assert!(seek.source.scrub.direct_frames(g.rate));
    // Both directions, GOP boundaries, short jumps on an active pipe and
    // exact repeats. A completed request's cancellation cannot kill reuse.
    for id in [119, 120, 121, 59, 540, 312, 313, 312, 120, 540, 540] {
        let t = id as f64 / 60.;
        let request = Stop::default();
        let frame = seek.frame_cancellable(t, false, &request).unwrap();
        request.cancel();
        assert!(
            frame == reference.frame(t, false).unwrap(),
            "source frame {id}"
        );
    }
    let old = Stop::default();
    old.cancel();
    assert!(seek.frame_cancellable(9., false, &old).is_err());
    seek.fast_recording(false);
    for id in 540..=543 {
        let t = id as f64 / 60.;
        assert!(seek.frame(t, true).unwrap() == reference.frame(t, true).unwrap());
        assert!(seek.recent.is_none());
    }
    seek.release_cpu_seek();
    assert!(seek.current.pipe.is_none() && seek.current.last.is_none());
    assert!(seek.frame(5., false).unwrap() == reference.frame(5., false).unwrap());
}

#[test]
fn small_reverse_steps_use_exact_bounded_tail_and_release_without_read_ahead() {
    let c = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let m = model(vec![clip(0., 18., 1.)]);
    let g = Grid::new(2560, 1600, 1280, 60., 1303. / 60., true, false).unwrap();
    let make = || Decoder::new(m.clone(), c.clone(), g, 0, Stop::default()).unwrap();
    let (mut seek, mut reference) = (make(), make());
    seek.cache_seeks(false);
    seek.fast_recording(true);
    assert!(seek.prefer_software_seek());
    let expected = (112..=124)
        .map(|n| reference.frame(n as f64 / 60., false).unwrap())
        .collect::<Vec<_>>();
    for n in (116..=124).rev() {
        let request = Stop::default();
        let pixel = seek
            .frame_cancellable(n as f64 / 60., false, &request)
            .unwrap();
        request.cancel();
        assert!(pixel == expected[n - 112], "reverse mismatch at {n}");
    }
    assert_eq!(seek.seeks(), 3);
    seek.cache_seeks(true);
    let pixel = seek
        .frame_cancellable(115. / 60., false, &Stop::default())
        .unwrap();
    assert!(pixel == expected[3]);
    assert!(seek.recent.as_mut().unwrap().get(114).is_none());
    assert!(seek.frame(116. / 60., true).unwrap() == expected[4]);
    assert!(seek.recent.is_none());
}

#[test]
fn switching_to_surfaces_releases_finished_prefetch_and_spare() {
    let c = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let mut d = create(&c, vec![clip(0., 18., 1.)], false);
    d.source.pool = Arc::new(Pool::new(4 * 1024 * 1024));
    let pixels = Arc::new(d.source.pool.rent());
    let weak = Arc::downgrade(&pixels);
    let reader = Reader {
        pipe: None,
        last: Some(pixels),
        pool: Some(d.source.pool.clone()),
        seeks: 0,
    };
    let cancel = Stop::default();
    let handle = std::thread::spawn(move || Ok(reader));
    let start = std::time::Instant::now();
    while !handle.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    d.next = Some(Upcoming {
        key: (1, 0),
        cancel: cancel.clone(),
        handle,
    });
    d.release_cpu_seek();
    assert!(cancel.cancelled() && d.next.is_none() && d.retiring.is_none());
    assert!(weak.upgrade().is_none());
}

#[test]
fn shared_timeline_does_not_permit_cross_source_reuse() {
    let c = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let d = create(&c, vec![clip(0., 18., 1.)], false);
    let mut edited = d.model.as_ref().clone();
    assert!(d.compatible(&edited));
    Arc::make_mut(&mut edited.metadata)["Source"] = json!("other-source.mp4");
    assert!(!d.compatible(&edited));
    let mut recording = d.model.as_ref().clone();
    Arc::make_mut(&mut recording.metadata)["PointerPath"] = json!("events.json");
    assert!(!d.compatible(&recording));
}

#[test]
fn exact_window_alignment_and_pass() {
    let c = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let test = |clips| create(&c, clips, false).lookahead((0, 0), 0.);
    assert_eq!(
        test(vec![clip(0., 0.55, 1.), clip(1., 2., 1.)]),
        Some((1, 0))
    );
    assert_eq!(test(vec![clip(0., 0.5501, 1.), clip(1., 2., 1.)]), None);
    assert_eq!(
        test(vec![
            clip(0., 0.2, 1.),
            clip(0.2, 0.47, 1.),
            clip(1., 2., 1.)
        ]),
        Some((2, 0))
    );
    assert_eq!(test(vec![clip(0., 0.2, 1.), clip(0.2, 0.47, 1.)]), None);
    assert_eq!(
        test(vec![clip(0., 0.2, 1.), clip(0.2, 0.47, 8.)]),
        Some((1, 0))
    );
    assert_eq!(
        test(vec![clip(0., 0.2, 8.), clip(0.2, 0.47, 8.)]),
        Some((1, 0))
    );
    assert_eq!(test(vec![clip(0., 0.4, 8.), clip(0.4, 0.8, 8.)]), None);
    assert_eq!(
        test(vec![clip(0., 0.4, 1.), clip(0.1, 0.5, 1.)]),
        Some((1, 0))
    );
    let looping = create(&c, vec![clip(0., 3., 1.)], true);
    assert_eq!(looping.lookahead((0, 0), 0.8), Some((0, 1)));
    assert_eq!(looping.lookahead((0, 1), 1.7), Some((0, 2)));
}
#[test]
fn failed_or_retiring_reader_never_replaces_an_unrelated_frame() {
    let c = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let mut d = create(&c, vec![clip(0., 0.2, 1.), clip(1., 2., 1.)], false);
    let expected = d.frame(0., false).unwrap();
    assert!(d.next.is_none());
    d.next = Some(Upcoming {
        key: (0, 0),
        cancel: Stop::default(),
        handle: std::thread::spawn(|| Err("prefetch failed".into())),
    });
    let fallback = d.frame(0., true).unwrap();
    assert!(Arc::ptr_eq(&expected, &fallback));
    assert_eq!(d.next.as_ref().unwrap().key, (1, 0));
    d.frame(0., false).unwrap();
    assert!(d.next.is_none());
    if let Some(old) = d.retiring.take() {
        let _ = old.join();
    }
    let barrier = Arc::new(Barrier::new(2));
    let exit = barrier.clone();
    let cancelled = Stop::default();
    d.next = Some(Upcoming {
        key: (7, 1),
        cancel: cancelled.clone(),
        handle: std::thread::spawn(move || {
            exit.wait();
            Err("superseded".into())
        }),
    });
    let result = d.frame(0., true);
    barrier.wait();
    result.unwrap();
    assert!(cancelled.cancelled() && d.retiring.is_some() && d.next.is_none());
    for _ in 0..100 {
        d.frame(0., true).unwrap();
        if d.next.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(d.retiring.is_none() && d.next.is_some());
}

#[test]
fn forward_cut_order_and_bounds() {
    let clips = vec![
        clip(0., 0.7, 1.),
        clip(1.1, 1.6, 1.25),
        clip(2., 2.5, 1.),
        clip(3., 4., 1.),
    ];
    let g = Grid::new(3840, 2160, 3840, 60., 4., false, false).unwrap();
    let map = Spans::plan(g, &model(clips.clone()));
    assert_eq!(map.gaps(), &[(42, 66), (96, 120), (150, 180)]);
    assert!(map.depth(g) * g.bytes() / 8 * 3 <= 128 * 1024 * 1024);
    for index in 0..map.ordinal(g.total) {
        let raw = map.original(index);
        assert_eq!(map.ordinal(raw), index);
        assert!(map.gaps().iter().all(|&(a, b)| raw < a || raw >= b));
    }
    for list in [
        vec![clip(1., 1.4, 1.), clip(0., 0.5, 1.)],
        vec![clip(0., 0.5, 1.), clip(1.1, 1.5, 1.)],
        vec![clip(0., 0.5, 8.), clip(0.6, 1.5, 1.)],
    ] {
        assert!(!Spans::plan(g, &model(list)).continuous());
    }
    assert!(
        !Spans::plan(
            Grid {
                recording: true,
                ..g
            },
            &model(clips)
        )
        .continuous()
    );
}
#[test]
#[ignore = "Requires Bench-4k.ps1 -PrepareOnly"]
fn forward_cut_lossless_4k() {
    let file = PathBuf::from(env::var_os("MIO_ORACLE_DIR").unwrap()).join("bench/signal.mp4");
    let c = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let clips = vec![
        clip(0., 0.7, 1.),
        clip(1.1, 1.6, 1.25),
        clip(2., 2.5, 1.),
        clip(3., 4., 1.),
    ];
    let m=Arc::new(Model::parse(json!({"Source":file,"Width":3840,"Height":2160,"Fps":60,"SourceDuration":4,"Clips":clips})).unwrap());
    let fresh = || {
        let g = Grid::source(&m, 3840).unwrap();
        let mut d = Decoder::new(m.clone(), c.clone(), g, 0, Stop::default()).unwrap();
        assert!(d.prefer_planar());
        d
    };
    let mut a = fresh();
    let mut b = fresh();
    b.source.spans = Spans::default();
    assert!(a.source.spans.continuous());
    for i in (0..156).chain([96, 66, 45, 40, 43, 99, 100, 0]) {
        let t = i as f64 / 60.;
        let x = a.frame(t, i < 156).unwrap();
        let y = b.frame(t, true).unwrap();
        assert!(x.len() == 3840 * 2160 * 3 / 2 && x == y, "frame {i}");
        if i == 155 {
            assert_eq!(a.seeks(), 1)
        }
    }
    println!("164 frames, 2,040,422,400 YUV bytes, 0 different");
}
