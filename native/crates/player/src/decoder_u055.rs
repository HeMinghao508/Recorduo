//! Opt-in, single-threaded profiling of the bundled recording only.
//! Timings below cover CPU submission, not scanout.
use super::*;
use crate::{Engine, Output, pointer};
use sha2::{Digest, Sha256};
use std::{env, time::Instant};

fn fixture() -> (Arc<Model>, PathBuf, Codecs) {
    let root = PathBuf::from(env::var_os("MIO_TOUR_DIR").unwrap());
    let dir = PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("示例工程.recorduo")).unwrap()).unwrap();
    for key in ["/Source", "/PointerPath", "/Webcam/Replacement/Path"] {
        let field = doc.pointer_mut(key).unwrap();
        *field = root
            .join(field.as_str().unwrap().strip_prefix("./").unwrap())
            .to_str()
            .unwrap()
            .into();
    }
    let model = Arc::new(Model::parse(doc).unwrap());
    (
        model,
        dir.parent().unwrap().to_owned(),
        Codecs::open(&dir).unwrap(),
    )
}

#[test]
#[ignore = "Tour + native assets + a D3D11 device, no window or user input"]
fn native_tour_seek_stages() {
    let (model, home, codecs) = fixture();
    let track = pointer(&model).unwrap();
    let start = Instant::now();
    let mut engine = Engine::new(
        &home,
        model,
        &track,
        codecs,
        Output::Preview(1280),
        Stop::default(),
    )
    .unwrap();
    println!("engine_init_us={}", start.elapsed().as_micros());
    for (i, t) in [0., 2.5, 4.1, 6., 8.3, 12.45, 4.3, 2.5]
        .into_iter()
        .enumerate()
    {
        let attempt = Instant::now();
        if i > 0 {
            engine.enable_scrub_cache(i == 7);
        }
        engine
            .prepare_cancellable(t, false, true, &Stop::default())
            .unwrap();
        let times = engine.stages();
        let ready = Instant::now();
        let _layer = engine.present_composed(None).unwrap();
        let submitted = ready.elapsed();
        let uploads = engine.native_scene().unwrap().gpu().transfers();
        println!(
            "t={t:.3} screen_us={} camera_us={} compose_including_upload_us={} present_us={} total_us={} uploads={} upload_bytes={} seeks={:?} hardware={}",
            times.screen.as_micros(),
            times.camera.as_micros(),
            times.commands.as_micros(),
            submitted.as_micros(),
            attempt.elapsed().as_micros(),
            uploads.frame_uploads,
            uploads.frame_upload_bytes,
            engine.seeks(),
            engine.surface_seeks()
        );
    }
}

#[test]
#[ignore = "Tour, isolated D3D11 CPU upload submission only"]
fn isolated_upload_submission() {
    let (model, _, codecs) = fixture();
    let grid = Grid::source(&model, 1280).unwrap();
    let mut decoder = Decoder::new(model, codecs, grid, 0, Stop::default()).unwrap();
    let size = mio_gpu::FrameSize::new(grid.width as usize, grid.height as usize).unwrap();
    let mut gpu = mio_gpu::GpuCanvas::new(size).unwrap();
    let mut samples = vec![];
    for i in 0..24 {
        let pixels = decoder.frame(i as f64 / 60., false).unwrap();
        let start = Instant::now();
        gpu.upload_bgra(mio_gpu::Bgra {
            width: size.width(),
            height: size.height(),
            pixels: &pixels,
            pitch: size.row_bytes(),
        })
        .unwrap();
        let us = start.elapsed().as_micros();
        gpu.gpu().submit();
        samples.push(us);
    }
    let stats = gpu.gpu().transfers();
    assert_eq!(stats.frame_uploads, 24);
    assert_eq!(stats.frame_upload_bytes, 24 * grid.bytes() as u64);
    println!("upload_us={samples:?} bytes={}", stats.frame_upload_bytes);
}

#[test]
#[ignore = "Tour only, exact frame digests and elapsed microseconds"]
fn software_tour_seek_stages() {
    let (model, _, codecs) = fixture();
    let g = Grid::source(&model, 1280).unwrap();
    let mut d = Decoder::new(model.clone(), codecs, g, 0, Stop::default()).unwrap();
    d.cache_seeks(false);
    let start = Instant::now();
    d.fast_recording(true);
    assert!(d.source.scrub.regular);
    assert!(d.source.scrub.direct_frames(g.rate));
    println!("grid_us={}", start.elapsed().as_micros());
    let length = model.timeline.duration();
    let positions: Vec<_> = (0..=30)
        .map(|i| (length * (0.15 + 0.7 * i as f64 / 30.) * 60.).round_ties_even() as u64)
        .collect();
    for (name, timestamps) in [
        ("cold", vec![positions[0]]),
        ("outward", positions[1..].to_vec()),
        ("return", positions[..30].iter().copied().rev().collect()),
        ("repeat", positions.clone()),
        ("reverse_step", (341..=357).rev().collect()),
        ("short_forward", (341..=357).collect()),
        (
            "random",
            vec![630, 98, 323, 327, 329, 912, 719, 240, 617, 200],
        ),
        ("release", vec![positions[0]]),
    ] {
        let mut elapsed = 0;
        let mut hash = Sha256::new();
        let before = d.seeks();
        d.cache_seeks(name == "release");
        for tick in &timestamps {
            let time = *tick as f64 / 60.;
            let (clip, source) = model.timeline.locate(time);
            let id = g.index(model.timeline.clips()[clip], source);
            let old = d.seeks();
            let start = Instant::now();
            let pixels = d.frame_cancellable(time, false, &Stop::default()).unwrap();
            let us = start.elapsed().as_micros();
            elapsed += us;
            hash.update(pixels.as_slice());
            println!(
                "step={name} tick={tick} id={id} seek={} us={us}",
                d.seeks() - old
            );
        }
        println!(
            "phase={name} requests={} seeks={} elapsed_us={elapsed} sha256={:x}",
            timestamps.len(),
            d.seeks() - before,
            hash.finalize()
        );
        let cache = d.recent.as_ref().unwrap();
        println!(
            "cache phase={name} keys={} bytes={}",
            cache.len(),
            cache.cached_bytes
        );
        println!(
            "shared phase={name} saved={} payload_upper={}",
            cache.shared_bytes(),
            cache.cached_bytes - cache.shared_bytes()
        );
        assert!(cache.len() <= 32 && cache.cached_bytes <= 16 * 1024 * 1024);
    }
}

#[test]
#[ignore = "Tour only, real software decode and D3D11 readback on an isolated adapter"]
fn superseded_tour_scrub_skips_composition_and_reuses_exact_decoded_frame() {
    let (model, home, codecs) = fixture();
    let track = pointer(&model).unwrap();
    let output = Output::Preview(640);
    let (spec, _) = output.spec(&model).unwrap();
    let make = || Engine::new(&home, model.clone(), &track, codecs.clone(), output, Stop::default()).unwrap();
    let image = |engine: &mut Engine| {
        let mut bytes = vec![0; spec.bytes()];
        engine.inspect(&mut bytes, spec.width as usize * 4).unwrap();
        bytes
    };
    let mut active = make();
    let stop = Stop::default();
    active.enable_scrub_cache(false);
    assert!(active.prepare_scrub_if(0.5, true, &stop, || true).unwrap());
    let before = image(&mut active);
    let uploads = |e: &Engine| e.native_scene().unwrap().gpu().transfers().frame_uploads;
    let original_uploads = uploads(&active);
    let mut seeks = active.seeks().unwrap();
    for t in [6.0, 2.75, 4.5] {
        active.enable_scrub_cache(false);
        assert!(!active.prepare_scrub_if(t, true, &stop, || false).unwrap());
        assert!(active.seeks().unwrap() > seeks);
        seeks = active.seeks().unwrap();
        let timing = active.stages();
        assert!(timing.camera.is_zero() && timing.commands.is_zero());
        assert_eq!(uploads(&active), original_uploads);
        assert!(image(&mut active) == before);
    }
    // Release on the first skipped point, after the decoder has gone elsewhere.
    active.enable_scrub_cache(true);
    active.prepare_cancellable(6., false, true, &stop).unwrap();
    assert_eq!(active.seeks().unwrap(), seeks);
    let actual = image(&mut active);
    assert!(actual != before);
    let mut direct = make();
    direct.prepare(6., false, true).unwrap();
    assert!(image(&mut direct) == actual, "release differs from direct full draw");
    #[cfg(feature = "desktop-native")]
    {
        let screen_bytes = |e: &Engine| {
            let stats = e.native_scene().unwrap().gpu().transfers();
            stats.frame_upload_bytes - stats.inset_upload_bytes
        };
        let sent = screen_bytes(&active);
        let grid = output.spec(&model).unwrap().1;
        assert_eq!(sent, 2 * grid.bytes() as u64);
        active.enable_scrub_cache(false);
        assert!(!active.prepare_scrub_if(6., false, &stop, || false).unwrap());
        assert!(image(&mut active) == actual);
        // The first skipped point was packed and the reader moved on. Redraw
        // that same source frame with different blur, scene time and camera.
        active.enable_scrub_cache(true);
        active.prepare_cancellable(6., false, false, &stop).unwrap();
        direct.prepare(6., false, false).unwrap();
        assert!(image(&mut active) == image(&mut direct));
        active.prepare(6.001, false, true).unwrap();
        direct.prepare(6.001, false, true).unwrap();
        assert!(image(&mut active) == image(&mut direct));
        let mut hidden = (*model).clone();
        Arc::make_mut(&mut hidden.metadata)["Webcam"]["Visible"] = false.into();
        let hidden = Arc::new(hidden);
        assert!(active.refresh(hidden.clone(), &track, output).unwrap());
        assert!(direct.refresh(hidden, &track, output).unwrap());
        active.prepare(6., false, true).unwrap();
        direct.prepare(6., false, true).unwrap();
        let without_camera = image(&mut active);
        assert!(without_camera != actual && without_camera == image(&mut direct));
        assert_eq!(screen_bytes(&active), sent);
        assert_eq!(active.seeks(), Some(seeks));
        let mut changed = (*model).clone();
        Arc::make_mut(&mut changed.metadata)["Source"] = "different-source.mp4".into();
        assert!(!active.refresh(Arc::new(changed), &track, output).unwrap());
        assert!(active.refresh(model.clone(), &track, output).unwrap());
        active.prepare(0.5, false, true).unwrap();
        assert!(image(&mut active) == before);
        assert_eq!(screen_bytes(&active), sent + grid.bytes() as u64);
        active.prepare(6., false, true).unwrap();
        assert!(image(&mut active) == actual);
        assert_eq!(screen_bytes(&active), sent + 2 * grid.bytes() as u64);
    }
    let stopped = Stop::default();
    stopped.cancel();
    active.enable_scrub_cache(false);
    assert!(active.prepare_scrub_if(6., true, &stopped, || true).is_err());
}

#[test]
#[ignore = "Tour, prior FFmpeg recording scan only"]
fn preview_source_slot_needs_prior_exact_grid_and_observes_release() {
    let (model, _, codecs) = fixture();
    let g = Grid::source(&model, 640).unwrap();
    let mut dec = Decoder::new(model.clone(), codecs, g, 0, Stop::default()).unwrap();
    dec.cache_seeks(false);
    let stop = Stop::default();
    let key = |dec: &mut Decoder| dec.preview_source_slot(6., None, Some(&stop)).unwrap();
    assert_eq!(key(&mut dec), None);
    assert!(dec.regular.is_none(), "ordinary redraw triggered a new scan");
    dec.fast_recording(true);
    let (i, src) = model.timeline.locate(6.);
    let slot = g.index(model.timeline.clips()[i], src);
    assert_eq!(key(&mut dec), Some(slot));
    assert_eq!(dec.preview_source_slot(6.001, None, None).unwrap(), Some(slot));
    assert_eq!(dec.preview_source_slot(6.02, None, None).unwrap(), Some(slot + 1));
    let recent = dec.recent.as_mut().unwrap();
    assert!(!recent.observe(slot + 2, true));
    assert!(!recent.observe(slot + 1, true));
    dec.cache_seeks(true);
    let cancelled = Stop::default();
    cancelled.cancel();
    assert!(dec.preview_source_slot(6., Some(slot), Some(&cancelled)).is_err());
    assert_eq!(dec.preview_source_slot(6., Some(slot), Some(&stop)).unwrap(), Some(slot));
    assert!(!dec.recent.as_mut().unwrap().observe(slot - 1, true));
    dec.fast_recording(false);
    assert_eq!(key(&mut dec), Some(slot));
    for grid in [
        Grid { recording: false, ..g },
        Grid { square: true, ..g },
        Grid { downscale: false, ..g },
        Grid { rate: 59.94, ..g },
    ] {
        dec.source.grid = grid;
        assert_eq!(key(&mut dec), None);
    }
    dec.source.grid = g;
    dec.source.planar = true;
    assert_eq!(key(&mut dec), None);
    dec.source.planar = false;
    dec.output = 60;
    assert_eq!(key(&mut dec), None);
    dec.output = 0;
    // A regular clock by itself is insufficient, as is a failed/VFR probe.
    for proof in [true, false] {
        dec.regular = Some(proof.into());
        assert_eq!(key(&mut dec), None);
    }
    assert_eq!(dec.seeks(), 0);
}
