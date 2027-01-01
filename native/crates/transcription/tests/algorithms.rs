use mio_core::{history::History, model::Model};
use mio_pointer::{PointerSample, PointerTrack};
use mio_transcription::{Cancel, Result, activity::*, recognition::*, review::Review};
use serde_json::json;
use std::sync::Arc;

fn model() -> Model {
    Model::parse(json!({
        "Source":"synth.mp4","Width":320,"Height":180,"Fps":30,"SourceDuration":4,
        "Clips":[{"In":0,"Out":4}],"Captions":[{"Start":0,"End":1,"Text":"old"}]
    }))
    .unwrap()
}
#[test]
fn half_open_actions_identity_joins_and_stale_plans() {
    let p = model();
    let pointer = Arc::new(PointerTrack {
        taps: vec![1.],
        samples: vec![
            PointerSample {
                time: 1.95,
                down: true,
                ..Default::default()
            },
            PointerSample {
                time: 2.5,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let cuts = vec![(0.5, 1.), (1., 1.25), (2., 2.2), (2.5, 3.)];
    let cancel = Cancel::default();
    let mut r = Review::new(&p, pointer.clone(), cuts.clone(), &cancel).unwrap();
    assert_eq!(r.actions(), [false, true, true, false]);
    assert_eq!(r.chosen(), [cuts[0], cuts[3]]);
    assert_eq!((r.count(), r.protected(), r.removed()), (2, 2, 1.));
    let before = r.listen(&p, &pointer, Some(1), false).unwrap();
    assert_eq!((before.start, before.end), (0., 2.5));
    assert_eq!(before.original_time(1.5), 1.5);
    let a = r.listen(&p, &pointer, Some(1), true).unwrap();
    assert_eq!(a.model.timeline.duration(), 2.75);
    assert_eq!(a.original_time(0.5), 1.25);
    assert!(a.original_time(0.5 - 1e-10) > 1.24);
    assert!(a.original_time(0.5 - 2e-9) < 0.5);
    assert_eq!(r.chosen(), [cuts[0], cuts[3]]);
    r.select(1, true).unwrap();
    r.select(1, true).unwrap();
    assert_eq!((r.count(), r.protected(), r.removed()), (3, 1, 1.25));
    assert!(!r.matches(&p, &Arc::new(Default::default())));
    let mut other = p.clone();
    Arc::make_mut(&mut other.metadata)["Source"] = "different".into();
    assert!(!r.matches(&other, &pointer));
    let mut other = p.clone();
    Arc::make_mut(&mut other.metadata)["Microphone"] = json!({"Path":"other.wav"});
    assert!(!r.matches(&other, &pointer));
    let duplicate = Model::parse(p.to_document()).unwrap();
    assert!(!r.matches(&duplicate, &pointer));
    let mut h = History::new(duplicate);
    assert!(r.apply(&mut h, &pointer, 0.).is_err() && !h.can_undo());
    cancel.cancel();
    assert!(Review::new(&p, pointer, cuts, &cancel).is_err());
}
#[test]
fn onset_confidence_tail_threshold_and_false_positive_rejection() {
    for (p, n) in [(f32::NAN, 1), (1.01, 1), (-0.1, 1), (0., 0), (0., 513)] {
        assert!(Activity::default().add(p, n).is_err());
    }
    for (minimum, keep) in [
        (0.29, 0.12),
        (0.3, 0.26),
        (0.4, 0.351),
        (3.01, 0.6),
        (3., 0.601),
        (3., 0.1199),
        (f64::NAN, 0.2),
    ] {
        assert!(Pauses::new(minimum, keep).is_err());
    }
    let mut a = Activity::default();
    for p in [0.19, 0.20, 0.48, 0.49, 0.50, 0.35] {
        assert_eq!(a.add(p, 512).unwrap(), None);
    }
    assert_eq!(a.add(0.35, 511).unwrap(), None);
    assert!(!a.has_speech());
    a.add(0.35, 1).unwrap();
    assert!(a.has_speech());
    assert_eq!(a.add(0.349, 512).unwrap(), Some((1024, 3584)));
    a.add(0.7, 40).unwrap();
    assert_eq!(a.end(), Some((4096, 4136)));
    let mut short = Regions::default();
    let mut pauses = Pauses::new(0.6, 0.22).unwrap();
    for _ in 0..100 {
        for p in [0., 1., 1., 0.] {
            short.add(p, 512).unwrap();
            pauses.add(p, 512).unwrap();
        }
    }
    assert!(short.finish().unwrap().is_empty());
    let result = pauses.finish();
    assert!(!result.has_speech && result.cuts.is_empty());
    let mut capped = Regions::default();
    for _ in 0..200000 {
        capped.add(1., 1).unwrap();
        capped.add(0., 1).unwrap();
    }
    capped.add(1., 1).unwrap();
    assert!(capped.finish().is_err());
}
struct Counter {
    frame: usize,
    total: usize,
}
impl Detector for Counter {
    fn evaluate(
        &mut self,
        wave: &[f32; 576],
        state: &[f32; 256],
        next: &mut [f32; 256],
    ) -> Result<f32> {
        assert_eq!(*state, [self.frame as f32; 256]);
        for (i, &x) in wave.iter().enumerate() {
            let n = (self.frame * 512 + i) as isize - 64;
            assert_eq!(
                x,
                if n >= 0 && n < self.total as isize {
                    n as f32 + 1.
                } else {
                    0.
                }
            );
        }
        self.frame += 1;
        next.fill(self.frame as f32);
        Ok(0.6)
    }
}
#[test]
fn vad_state_context_partial_and_cancellation() {
    let total = 8192 * 9 + 17;
    let signal = (1..=total).map(|n| n as f32).collect::<Vec<_>>();
    let token = Cancel::default();
    let mut progress = vec![];
    let mut frames = vec![];
    let mut analyzer = Analyzer::new(
        Counter { frame: 0, total },
        total as u64,
        token.clone(),
        |p, n| {
            assert_eq!(p, 0.6);
            frames.push(n);
            Ok(())
        },
        |p| progress.push(p),
    );
    for piece in signal.chunks(1003) {
        analyzer.feed(piece).unwrap();
    }
    analyzer.finish().unwrap();
    assert_eq!(frames.iter().sum::<usize>(), total);
    assert_eq!(frames.last(), Some(&17));
    assert_eq!(progress.last(), Some(&1.));
    assert!(progress.windows(2).all(|w| w[0] < w[1]) && progress.len() <= 101);
    let mut short = Analyzer::new(
        Counter { frame: 0, total },
        total as u64,
        token.clone(),
        |_, _| Ok(()),
        |_| {},
    );
    short.feed(&signal[..512]).unwrap();
    assert!(short.finish().is_err());
    let mut stop = Analyzer::new(
        Counter { frame: 0, total },
        total as u64,
        token.clone(),
        |_, _| Ok(()),
        |_| token.cancel(),
    );
    assert!(stop.feed(&signal).is_err());
}
#[test]
fn quiet_cut_and_segment_edges() {
    assert_eq!(quiet_boundary(&vec![0.; MAX_CHUNK]), MAX_CHUNK - 800);
    let mut x = vec![0.02; MAX_CHUNK];
    x[MAX_CHUNK - 80000..MAX_CHUNK - 78400].fill(0.);
    assert_eq!(quiet_boundary(&x), MAX_CHUNK - 79200);
    let mut signal = vec![0.001; 80000];
    signal[5000] = -0.001;
    assert!(audible_spans(&signal).is_empty());
    signal[16000] = -0.001001;
    signal[64000] = 0.001001;
    assert_eq!(audible_spans(&signal), [(11200, 11200), (59200, 11200)]);
    for lang in ["auto", "zh", "en"] {
        let o = Options::new(lang).unwrap();
        assert!(o.token_timestamps && o.split_on_word && (1..=6).contains(&o.threads));
        assert_eq!((o.max_length, o.beam_size), (48, 4));
    }
    assert!(Options::new("oops").is_err());
}
