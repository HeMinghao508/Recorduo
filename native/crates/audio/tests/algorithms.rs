use mio_audio::{
    microphone::MicrophoneTimeline,
    playback::{Monitor, PlaybackClock},
    *,
};
use mio_core::clock::{Clip, Timeline};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn stamp(t: f64) -> i64 {
    (t * 1e7).round_ties_even() as i64
}

#[test]
fn event_budget_rejects_combined_press_release_only_when_enabled() {
    let clip = Clip {
        input: 0.,
        out: 100.,
        speed: 1.,
    };
    let timeline = Timeline::new(vec![clip; 5000], 100.).unwrap();
    let track = mio_pointer::PointerTrack {
        clicks: (0..500)
            .map(|i| mio_pointer::ClickEvent {
                time: i as f64 / 5.,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut sounds = Sounds::default();
    assert!(ActionTrack::new(&timeline, &track, &sounds, 0).is_ok());
    sounds.mouse = true;
    assert!(ActionTrack::new(&timeline, &track, &sounds, 0).is_err());
}

#[test]
fn long_device_clock() {
    let mut cold = PlaybackClock::new(2., 10., 0);
    assert_eq!(cold.time(stamp(2.)), Some(2.));
    assert!(cold.time(stamp(2.) + 1).is_none());
    cold.observe(0, stamp(0.9));
    assert_eq!(cold.time(stamp(0.94)), Some(2.04));
    cold.observe(u32::MAX, stamp(0.94));
    assert!(cold.time(stamp(1.250001)).is_none());
    cold.unavailable();
    assert!(cold.time(stamp(0.95)).is_none());
    let mut c = PlaybackClock::new(2., 15000., 0);
    let mut worst = 0f64;
    for i in 0..=300_000 {
        let wall = 0.1 + i as f64 * 0.04;
        let at = stamp(
            wall + if i == 0 {
                0.
            } else if i % 2 == 0 {
                0.008
            } else {
                -0.008
            },
        );
        let bytes =
            (((i - i32::from(i % 23 == 13)) * 1920) as f64 * 1.0001).round_ties_even() as u64 * 8;
        let before = c.time(at).unwrap();
        c.observe(bytes as u32, at);
        let after = c.time(at).unwrap();
        assert!((after - before).abs() < 1e-8);
        assert!((0.015..=0.017).contains(&(c.time(at + stamp(0.016)).unwrap() - after)));
        worst = worst.max(
            (c.time(stamp(wall + 0.01)).unwrap() - (2. + (i as f64 * 0.04 + 0.01) * 1.0001)).abs(),
        );
    }
    println!("clock error {} ms", worst * 1000.);
    assert!(worst <= 0.01);
    assert!(c.time(stamp(12000.6)).is_none());
}

#[test]
fn microphone_drift_thresholds() {
    for (gap, correction) in [
        (-241, -241),
        (-240, -1),
        (-49, -1),
        (-48, 0),
        (0, 0),
        (48, 0),
        (49, 1),
        (240, 1),
        (241, 241),
    ] {
        let mut worker = MicrophoneTimeline::default();
        let mut pcm = vec![];
        worker.transition(0, true).unwrap();
        worker.write(&mut pcm, 0, &[5; 500]).unwrap();
        // Ensure even the largest overlap advances the device clock. A
        // completely replayed four-sample packet must never reach the sink.
        let mut packet = [5; 256];
        packet[..4].copy_from_slice(&[i16::MIN, 2, 3, 4]);
        worker.write(&mut pcm, 500 + gap, &packet).unwrap();
        let logical: i64 = 500 + 256 + correction;
        assert_eq!(worker.written(), logical.min(500 + gap + 256));
        worker.transition(1200, false).unwrap();
        worker.write(&mut pcm, 1200, &[]).unwrap();
        assert_eq!(worker.written(), 1200);
        let last = pcm.chunks_exact(2).rposition(|s| s != [0, 0]).unwrap();
        assert_eq!(last + 1, logical as usize);
        if correction == 1 {
            assert_eq!(pcm[1002..1006], [2, 0, 2, 0]);
        }
        if correction == -1 {
            assert_eq!(pcm[1002..1006], [3, 0, 4, 0]);
        }
    }
}

#[test]
fn microphone_jitter_keeps_speech_and_stops_exactly_on_late_pause() {
    let mut timeline = MicrophoneTimeline::default();
    let mut pcm = vec![];
    let base = 170 * 86_400 * RATE;
    let samples: Vec<_> = (1i16..=2400).collect();
    let expected: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    for n in 0..80 {
        let t = base + n * 3600 * RATE;
        timeline.transition(t, true).unwrap();
        // The last 24 samples of packet two must remain reversible until
        // packet three advances the clock. No sample is lost in steady use.
        for (at, block) in [0, 456, 960, 1460, 1920].into_iter().zip(samples.chunks(480)) {
            timeline.write(&mut pcm, t + at, block).unwrap();
        }
        assert_eq!(pcm, expected);
        pcm.clear();
        timeline.write(&mut pcm, t + 2400, &[1; 480]).unwrap();
        timeline.write(&mut pcm, t + 2784, &[2; 480]).unwrap();
        // A pause can arrive after the callback has returned. The FLAC
        // input must never have received the 95-sample soft correction tail.
        timeline.transition(t + 3264, false).unwrap();
        timeline.write(&mut pcm, t + 3264, &[]).unwrap();
        assert_eq!(pcm, [1i16.to_le_bytes().repeat(480), 2i16.to_le_bytes().repeat(384)].concat());
        assert_eq!(timeline.written(), (n + 1) * 3264);
        pcm.clear();
    }
}

#[test]
fn microphone_slow_drift_and_disconnect_finish_at_last_packet() {
    for sign in [-1, 1] {
        let mut worker = MicrophoneTimeline::default();
        let mut sink = std::io::sink();
        let base = 170 * 86_400 * RATE;
        worker.transition(base, true).unwrap();
        for i in 0..1000 {
            let first = i * 480 + sign * (i / 4);
            worker.write(&mut sink, base + first, &[42; 480]).unwrap();
            assert!((0..=49).contains(&(first + 480 - worker.written())));
        }
        worker.finish_packet(&mut sink).unwrap();
        assert_eq!(worker.written(), 480_000 + sign * 249);
    }
}

#[test]
fn monitor_and_peak() {
    let mut m = Monitor::default();
    let mut block = [[1., -1.]; 32];
    m.apply(&mut block);
    assert_eq!(block, [[1., -1.]; 32]);
    m.set_gain(-1.);
    m.apply(&mut block);
    assert_eq!(block[31], [0.; 2]);
    assert_eq!(block[0][0], 31. / 32.);
    m.apply(&mut block);
    assert_eq!(block, [[0.; 2]; 32]);
    block.fill([1.; 2]);
    m.set_gain(0.75);
    m.apply(&mut block);
    assert_eq!(block[31], [0.75; 2]);
    assert_eq!(m.peak(0.5), 0.375);
    m.set_gain(2.);
    m.apply(&mut block);
    assert_eq!(m.peak(0.5), 0.5);
}
#[test]
fn fractional_clock_and_filter_limits() {
    assert_eq!(frame(0.5 / 48000.), 0);
    assert_eq!(frame(1.5 / 48000.), 2);
    let clip = Clip {
        input: 0.,
        out: 2.123456,
        speed: 1.7,
    };
    let t = Timeline::new(vec![clip; 100000], 3.).unwrap();
    let frames: i64 = (0..100000)
        .map(|i| frame(t.start_of(i + 1)) - frame(t.start_of(i)))
        .sum();
    assert_eq!(frames, frame(t.duration()));
    assert_ne!(frames, 100000 * frame(clip.duration()));
    for speed in [0.0624, 20.1, f64::NAN, f64::INFINITY] {
        assert!(timing_filters(speed).is_err());
    }
    assert_eq!(
        timing_filters(0.0625)
            .unwrap()
            .matches("atempo=0.5")
            .count(),
        4
    );
    assert_eq!(timing_filters(1.).unwrap(), "aresample=async=1:first_pts=0");
    assert!(
        timing_filters(20.)
            .unwrap()
            .ends_with("atempo=2,atempo=2,atempo=2,atempo=2,atempo=1.25")
    );
}
#[test]
fn ducking_validation_and_seek() {
    let t = Timeline::new(
        vec![Clip {
            input: 0.,
            out: 4.,
            speed: 1.,
        }],
        4.,
    )
    .unwrap();
    let mut d = Ducking {
        enabled: true,
        microphone: false,
        regions: vec![
            VoiceRegion { start: 1., end: 2. },
            VoiceRegion {
                start: 2.62,
                end: 3.,
            },
        ],
        reduction_db: 12,
    };
    for (source, mic, music) in [(0., None, true), (1., Some(1.), true), (1., None, false)] {
        assert!(d.envelope(&t, 4., source, mic, music).unwrap().is_none());
    }
    let e = d.envelope(&t, 4., 1., None, true).unwrap().unwrap();
    let mut all = vec![[1.; 2]; 192000];
    e.apply(&mut all, 0);
    let low = e.gain_at(frame(1.));
    assert_eq!(e.gain_at(frame(2.5)), low);
    assert_eq!(e.gain_at(frame(3.15)), low);
    assert_eq!(e.gain_at(frame(3.5)), 1.);
    for i in (0..192000).step_by(7879) {
        let at = i * 7919 % 191900;
        let mut part = [[1.; 2]; 100];
        e.apply(&mut part, at as i64);
        assert_eq!(part, all[at..at + 100]);
        assert_eq!(part[0][0], e.gain_at(at as i64));
    }
    d.microphone = true;
    assert!(d.envelope(&t, 4., 1., Some(0.), true).unwrap().is_none());
    d.regions[1].end = 4.001;
    assert!(d.validate(4.).is_ok());
    d.regions[1].end = 4.002;
    assert!(d.validate(4.).is_err());
    d.regions[1] = VoiceRegion {
        start: 1.8,
        end: 2.1,
    };
    assert!(d.validate(4.).is_err());
    d.regions.clear();
    assert!(d.validate(4.).is_err());
    d.regions = (0..200001)
        .map(|i| VoiceRegion {
            start: i as f64,
            end: i as f64 + 0.5,
        })
        .collect();
    assert!(d.validate(300000.).is_err());
    d.regions.pop();
    assert!(d.validate(300000.).is_ok());
    for db in [0, 31] {
        d.reduction_db = db;
        assert!(d.validate(300000.).is_err());
    }
}
#[test]
fn voice_history_limiter_and_rest() {
    let mut input = vec![[0.; 2]; 600001];
    for (i, s) in input.iter_mut().take(120000).enumerate() {
        let a = (i as f32 * 0.13).sin() * (if i < 30000 { 0.0001 } else { 2. });
        *s = [a, a * 0.5];
    }
    input[600000] = [0.45, 0.];
    let mut part = input.clone();
    VoiceProcessor::new(0.).unwrap().process(&mut part);
    assert_eq!(part, input);
    let mut dsp = VoiceProcessor::new(1.).unwrap();
    for chunk in part.chunks_mut(389) {
        dsp.process(chunk);
    }
    VoiceProcessor::new(1.).unwrap().process(&mut input);
    assert!(input == part);
    assert!(input[..30000].iter().any(|s| s[0].abs() > 1e-6));
    assert!(
        input[..120000]
            .iter()
            .all(|s| s[0].abs() < 1. && (s[0] * 0.5 - s[1]).abs() < 1e-6)
    );
    assert!(input[240000..600000].iter().all(|s| s == &[0.; 2]));
    let mut first = [[0.45, 0.]];
    VoiceProcessor::new(1.).unwrap().process(&mut first);
    assert_eq!(input[600000], first[0]);
}
#[test]
fn samples_match_baseline() {
    let mut count = 0;
    for entry in fs::read_dir("assets").unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let original = Path::new("../../fixtures/original/assets/Sounds").join(entry.file_name());
        let data = fs::read(path).unwrap();
        assert_eq!(
            Sha256::digest(&data),
            Sha256::digest(fs::read(original).unwrap())
        );
        if entry.file_name().to_string_lossy().starts_with("classic") {
            let first = data
                .chunks_exact(2)
                .position(|b| i16::from_le_bytes(b.try_into().unwrap()).unsigned_abs() >= 256)
                .unwrap();
            assert!(first >= 144);
        }
        count += 1;
    }
    assert_eq!(count, 8);
}
