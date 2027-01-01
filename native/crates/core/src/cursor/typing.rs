//! Opacity for the rendered mouse only. Camera tracking and pointer samples stay intact.
use super::{PointerTrack, Timeline};

const HIDE: f64 = 0.140;
const HOLD: f64 = 0.750;
const SHOW: f64 = 0.160;

struct Burst {
    start: f64,
    release: f64,
    cut: f64,
    from: f64,
}

impl Burst {
    fn alpha(&self, t: f64) -> f64 {
        if t >= self.cut {
            return 1.;
        }
        // A mouse action can interrupt the fade before the cursor is fully hidden.
        let down = (t.min(self.release) - self.start) / HIDE;
        let up = (t - self.release).max(0.) / SHOW;
        ((self.from - down).max(0.) + up).min(1.)
    }
}

/// One interval per typing burst, indexed in movie time for random access.
#[derive(Default)]
pub struct TypingFade(Vec<Burst>);

impl TypingFade {
    pub fn new(
        timeline: &Timeline,
        track: &PointerTrack,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        // Taps on old recordings can be shortcuts or navigation. Never guess from those.
        let Some(keys) = track.typing.as_deref().filter(|keys| !keys.is_empty()) else {
            return Ok(Self::default());
        };
        crate::clock::EventBudget::for_items::<Burst>().check(timeline, keys, |p| p.time)?;
        let mut bursts = Vec::<Burst>::new();
        let clips = timeline.clips();
        let mut run_end = 0;
        let mut wake = 0.;
        for (at, k, i) in timeline.events(keys, |p| p.time) {
            // Carry through a split or speed change, but never through removed footage.
            if i >= run_end {
                run_end = i + 1;
                while run_end < clips.len()
                    && (clips[run_end - 1].out - clips[run_end].input).abs() < 1e-6
                {
                    run_end += 1;
                }
                wake = at;
            }
            let cut = timeline.start_of(run_end as isize);
            if at >= wake {
                let source = keys[k].time;
                let next = next_mouse(track, source, clips[run_end - 1].out, width, height);
                if next <= source {
                    continue;
                }
                let j = i + clips[i..run_end].partition_point(|clip| clip.out <= next);
                wake = if j == run_end {
                    cut
                } else {
                    timeline.start_of(j as isize) + (next - clips[j].input) / clips[j].speed
                };
            }
            let release = (at + HOLD).min(wake);
            if let Some(last) = bursts.last_mut()
                && at <= last.release
                && at < last.cut
            {
                last.release = release;
                continue;
            }
            let from = bursts.last().map_or(1., |last| last.alpha(at));
            bursts.push(Burst {
                start: at,
                release,
                cut,
                from,
            });
        }
        Ok(Self(bursts))
    }

    pub fn opacity(&self, time: f64) -> f32 {
        let n = self.0.partition_point(|b| b.start <= time);
        self.0[..n].last().map_or(1., |b| b.alpha(time) as f32)
    }
}

// Search only on first input after mouse activity. A stationary run, even
// with many key presses, visits each following mouse sample at most once.
fn next_mouse(track: &PointerTrack, t: f64, end: f64, width: u32, height: u32) -> f64 {
    let i = track.samples.partition_point(|s| s.time <= t);
    let Some(origin) = track.samples[..i].last() else {
        return t;
    };
    if origin.down {
        return t;
    }
    let click = track.clicks.partition_point(|c| c.time < t);
    let until = track.clicks.get(click).map_or(end, |c| end.min(c.time));
    for p in &track.samples[i..] {
        if p.time >= until {
            break;
        }
        let dx = (p.x - origin.x) * width as f32;
        let dy = (p.y - origin.y) * height as f32;
        if p.down || dx * dx + dy * dy >= 4. {
            return p.time;
        }
    }
    until
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn fade(track: Value, clips: Value) -> TypingFade {
        let track = serde_json::from_value(track).unwrap();
        let timeline = Timeline::new(serde_json::from_value(clips).unwrap(), 6.).unwrap();
        TypingFade::new(&timeline, &track, 1000, 500).unwrap()
    }

    #[test]
    fn interruption_reverses_from_current_opacity_and_ignores_jitter() {
        let f = fade(
            json!({
                "Samples":[{"Time":0,"X":0.5,"Y":0.5},
                           {"Time":0.23,"X":0.501,"Y":0.5},
                           {"Time":0.27,"X":0.55,"Y":0.5}],
                "Typing":[{"Time":0.2},{"Time":0.31},{"Time":0.35},{"Time":0.51}]
            }),
            json!([{"In":0,"Out":3}]),
        );
        assert_eq!(f.0.len(), 2);
        for (time, alpha) in [
            (0.27, 0.5),
            (0.31, 0.75),
            (0.38, 0.25),
            (1.26, 0.),
            (1.34, 0.5),
        ] {
            assert!((f.opacity(time) - alpha).abs() < 1e-5);
        }
    }

    #[test]
    fn retiming_uses_movie_seconds_and_actual_cuts_clear_typing() {
        let f = fade(
            json!({
                "Samples":[{"Time":0,"X":0.4,"Y":0.4},{"Time":0.6,"X":0.5,"Y":0.5}],
                "Typing":[{"Time":0.3},{"Time":0.8},{"Time":1.0}]
            }),
            json!([{"In":0,"Out":0.5,"Speed":2},{"In":0.5,"Out":1,"Speed":0.5},
                  {"In":3,"Out":4},{"In":0,"Out":0.5,"Speed":2}]),
        );
        for (time, alpha) in [
            (0.22, 0.5),
            (0.4, 0.),
            (0.53, 0.5),
            (1.24, 0.),
            (1.25, 1.),
            (2.47, 0.5),
            (0.22, 0.5),
        ] {
            assert!((f.opacity(time) - alpha).abs() < 1e-5, "{time}");
        }
    }

    #[test]
    fn shortcuts_unclassified_taps_and_held_buttons_do_not_hide() {
        let clips = json!([{"In":0,"Out":3}]);
        let mut trace = json!({
            "Samples":[{"Time":0,"X":0.5,"Y":0.5},{"Time":1,"X":0.5,"Y":0.5,"Down":true}],
            "Keys":[{"Time":0.1}], "Taps":[0.1,0.2]
        });
        assert!(fade(trace.clone(), clips.clone()).0.is_empty());
        trace["Typing"] = json!([{"Time":1.1}]);
        assert!(fade(trace, clips).0.is_empty());
    }
}
