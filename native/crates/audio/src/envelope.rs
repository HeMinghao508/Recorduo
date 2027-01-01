use super::{RATE, Stereo, frame, lerp, source_segments};
use mio_core::clock::Timeline;
use serde::{Deserialize, Serialize};

const ATTACK: i64 = RATE * 120 / 1000;
const HOLD: i64 = RATE * 150 / 1000;
const RELEASE: i64 = RATE * 350 / 1000;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct VoiceRegion {
    pub start: f64,
    pub end: f64,
}

fn default_db() -> i32 {
    12
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Ducking {
    pub enabled: bool,
    pub microphone: bool,
    pub regions: Vec<VoiceRegion>,
    #[serde(default = "default_db")]
    pub reduction_db: i32,
}
impl Ducking {
    pub fn validate(&self, duration: f64) -> Result<(), String> {
        if !(1..=30).contains(&self.reduction_db) || !(1..=200_000).contains(&self.regions.len()) {
            return Err("配乐避让参数无效".into());
        }
        let mut previous = 0.;
        for &VoiceRegion { start, end } in &self.regions {
            if !(start >= previous && end > start && end <= duration + 0.001) {
                return Err("人声区域无效".into());
            }
            previous = end;
        }
        Ok(())
    }
    pub fn envelope(
        &self,
        timeline: &Timeline,
        duration: f64,
        source_gain: f64,
        mic_gain: Option<f64>,
        has_music: bool,
    ) -> Result<Option<Envelope>, String> {
        self.validate(duration)?;
        let audible = if self.microphone {
            mic_gain.is_some_and(|g| g > 0.)
        } else {
            mic_gain.is_none() && source_gain > 0.
        };
        if !has_music || !self.enabled || !audible {
            return Ok(None);
        }
        let mut spans: Vec<(i64, i64)> = vec![];
        for segment in source_segments(timeline) {
            let c = segment.clip;
            let first = self.regions.partition_point(|r| r.end <= c.input);
            for r in self.regions[first..].iter().take_while(|r| r.start < c.out) {
                let a = frame(segment.start + (c.input.max(r.start) - c.input) / c.speed);
                let b = frame(segment.start + (c.out.min(r.end) - c.input) / c.speed);
                if b <= a {
                    continue;
                }
                if let Some(last) = spans.last_mut()
                    && a - last.1 <= ATTACK + HOLD + RELEASE
                {
                    last.1 = b;
                } else {
                    spans.push((a, b));
                }
            }
        }
        Ok((!spans.is_empty()).then(|| Envelope {
            spans,
            low: 10f32.powf(-(self.reduction_db as f32) / 20.),
        }))
    }
}

pub struct Envelope {
    spans: Vec<(i64, i64)>,
    low: f32,
}
impl Envelope {
    /// Merged project-time narration spans, in absolute 48 kHz samples.
    pub fn spans(&self) -> &[(i64, i64)] {
        &self.spans
    }
    pub fn reduced_gain(&self) -> f32 {
        self.low
    }
    fn gain(&self, (a, b): (i64, i64), t: i64) -> f32 {
        if t < a - ATTACK {
            return 1.;
        }
        if t >= a && t <= b + HOLD {
            return self.low;
        }
        let x = if t < a {
            (a - t) as f32 / ATTACK as f32
        } else {
            (t - b - HOLD) as f32 / RELEASE as f32
        };
        lerp(self.low, 1., x * x * (3. - 2. * x))
    }
    fn index(&self, t: i64) -> usize {
        self.spans
            .partition_point(|&(_, b)| b + HOLD + RELEASE <= t)
    }
    pub fn gain_at(&self, t: i64) -> f32 {
        self.spans
            .get(self.index(t))
            .map_or(1., |&r| self.gain(r, t))
    }
    pub fn apply(&self, data: &mut [Stereo], start: i64) {
        let end = start + data.len() as i64;
        for &(a, b) in self.spans[self.index(start)..]
            .iter()
            .take_while(|s| s.0 - ATTACK < end)
        {
            for t in start.max(a - ATTACK)..end.min(b + HOLD + RELEASE) {
                let g = self.gain((a, b), t);
                let pair = &mut data[(t - start) as usize];
                pair[0] *= g;
                pair[1] *= g;
            }
        }
    }
}
