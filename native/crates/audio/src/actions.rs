use super::{Stereo, frame};
use mio_core::clock::{EventBudget, Timeline};
use mio_pointer::PointerTrack;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Sounds {
    pub mouse: bool,
    pub keyboard: bool,
    pub preset: String,
    pub mouse_volume: f32,
    pub keyboard_volume: f32,
}
impl Default for Sounds {
    fn default() -> Self {
        Self {
            mouse: false,
            keyboard: false,
            preset: "classic".into(),
            mouse_volume: 1.,
            keyboard_volume: 0.8,
        }
    }
}

fn load(data: &[u8], classic: bool) -> Vec<i16> {
    let mut samples: Vec<_> = data
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    if classic
        && let Some(i) = samples.iter().position(|s| s.unsigned_abs() >= 256)
        && i > 144
    {
        samples.drain(..i - 144);
    }
    samples
}

static CLASSIC: LazyLock<[Vec<i16>; 2]> = LazyLock::new(|| {
    [
        load(include_bytes!("../assets/classic-down.pcm"), true),
        load(include_bytes!("../assets/classic-up.pcm"), true),
    ]
});
static MECHANICAL: LazyLock<[Vec<i16>; 2]> = LazyLock::new(|| {
    [
        load(include_bytes!("../assets/mechanical-down.pcm"), false),
        load(include_bytes!("../assets/mechanical-up.pcm"), false),
    ]
});
static KEYS: LazyLock<[Vec<i16>; 4]> = LazyLock::new(|| {
    [
        load(include_bytes!("../assets/keyboard-1.pcm"), false),
        load(include_bytes!("../assets/keyboard-2.pcm"), false),
        load(include_bytes!("../assets/keyboard-3.pcm"), false),
        load(include_bytes!("../assets/keyboard-4.pcm"), false),
    ]
});

struct Voice {
    start: i64,
    pcm: &'static [i16],
    gain: f32,
}
#[derive(Default)]
pub struct ActionTrack {
    voices: Vec<Voice>,
    first: usize,
}
impl ActionTrack {
    pub fn new(
        timeline: &Timeline,
        track: &PointerTrack,
        sounds: &Sounds,
        first: i64,
    ) -> Result<Self, String> {
        if !(0.0..=1.).contains(&sounds.mouse_volume)
            || !(0.0..=1.).contains(&sounds.keyboard_volume)
        {
            return Err("操作音量无效".into());
        }
        track.validate()?;
        let end = frame(timeline.duration());
        let mut budget = EventBudget::for_items::<Voice>();
        let mut voices = Vec::new();
        let mut add = |at: f64, pcm: &'static [i16], volume: f32| {
            let start = frame(at);
            if start < end && start + pcm.len() as i64 > first {
                voices.push(Voice {
                    start,
                    pcm,
                    gain: volume / 32768.,
                });
            }
        };
        if sounds.mouse && sounds.mouse_volume > 0. && !track.clicks.is_empty() {
            budget.check(timeline, &track.clicks, |e| e.time)?;
            let mut releases = Vec::new();
            let mut j = 0;
            let samples = &track.samples;
            for click in &track.clicks {
                while j < samples.len() && samples[j].time < click.time {
                    j += 1;
                }
                if j < samples.len() && samples[j].down && samples[j].time - click.time < 0.04 {
                    while j < samples.len() && samples[j].down {
                        j += 1;
                    }
                    if let Some(s) = samples.get(j) {
                        releases.push(s.time);
                    }
                } else {
                    releases.push(click.time + 0.09);
                }
            }
            releases.sort_by(f64::total_cmp);
            budget.check(timeline, &releases, |&t| t)?;
            let pair = if sounds.preset == "mechanical" {
                &*MECHANICAL
            } else {
                &*CLASSIC
            };
            for (at, _, _) in timeline.events(&track.clicks, |e| e.time) {
                add(at, &pair[0], sounds.mouse_volume);
            }
            for (at, _, _) in timeline.events(&releases, |&t| t) {
                add(at, &pair[1], sounds.mouse_volume);
            }
        }
        if sounds.keyboard && sounds.keyboard_volume > 0. {
            let fallback: Vec<_>;
            let taps = if track.taps.is_empty() {
                fallback = track.keys.iter().map(|k| k.time).collect();
                &fallback
            } else {
                &track.taps
            };
            budget.check(timeline, taps, |&t| t)?;
            for (at, i, _) in timeline.events(taps, |&t| t) {
                let index = ((taps[i] * 1000.).round_ties_even() as usize)
                    .wrapping_add(i.wrapping_mul(7))
                    % 4;
                add(at, &KEYS[index], sounds.keyboard_volume);
            }
        }
        voices.sort_by_key(|v| v.start);
        Ok(Self { voices, first: 0 })
    }
    pub fn has_audio(&self) -> bool {
        self.first < self.voices.len()
    }
    /// Monotonic streaming from the requested first frame. Rebuild on seek.
    pub fn mix(&mut self, output: &mut [Stereo], position: i64) {
        let end = position + output.len() as i64;
        for i in self.first..self.voices.len() {
            let voice = &self.voices[i];
            if voice.start >= end {
                break;
            }
            let src = (position - voice.start).max(0) as usize;
            let dst = (voice.start - position).max(0) as usize;
            for (pair, &s) in output[dst..].iter_mut().zip(voice.pcm.iter().skip(src)) {
                let sample = s as f32 * voice.gain;
                pair[0] += sample;
                pair[1] += sample;
            }
            if voice.start + voice.pcm.len() as i64 <= end && i == self.first {
                self.first += 1;
            }
        }
    }
}
