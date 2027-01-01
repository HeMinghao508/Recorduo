//! Source and project times are seconds. Clip boundaries are shared with the immutable list.
use crate::model::webcam::ClipWebcam;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq)]
pub struct Clip {
    #[serde(rename = "In")]
    pub input: f64,
    #[serde(rename = "Out")]
    pub out: f64,
    #[serde(rename = "Speed", default = "normal")]
    pub speed: f64,
}
const fn normal() -> f64 {
    1.0
}
impl Clip {
    pub fn duration(self) -> f64 {
        (self.out - self.input) / self.speed
    }

    fn event_range<T>(&self, values: &[T], stamp: &impl Fn(&T) -> f64) -> std::ops::Range<usize> {
        let first = values.partition_point(|e| stamp(e) < self.input);
        let count = values[first..].partition_point(|e| stamp(e) < self.out);
        first..first + count
    }
}

/// Bound materialized event tracks before expanding repeated source clips.
/// Streams feeding the same output share the budget (e.g. button down and up).
pub struct EventBudget {
    remaining: usize,
}
impl EventBudget {
    pub fn for_items<T>() -> Self {
        // Round the slot size up to allow for Vec's geometric growth.
        Self {
            remaining: (128 * 1024 * 1024) / std::mem::size_of::<T>().next_power_of_two(),
        }
    }

    /// As with Timeline::events, source timestamps must be nondecreasing.
    pub fn check<T>(
        &mut self,
        timeline: &Timeline,
        values: &[T],
        stamp: impl Fn(&T) -> f64,
    ) -> Result<(), String> {
        if values.is_empty() {
            return Ok(());
        }
        for clip in timeline.clips() {
            self.remaining = self
                .remaining
                .checked_sub(clip.event_range(values, &stamp).len())
                .ok_or("重复片段展开的事件过多，请减少片段数量")?;
        }
        Ok(())
    }
}

/// Keep the timing and any per-clip overrides together when editing or saving.
/// During playback the decoder can instead share just the immutable timings.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Segment {
    #[serde(flatten)]
    pub timing: Clip,
    #[serde(rename = "Webcam", default, skip_serializing_if = "Option::is_none")]
    pub webcam: Option<ClipWebcam>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    clips: Arc<[Clip]>,
    starts: Arc<[f64]>,
    webcams: Arc<BTreeMap<usize, ClipWebcam>>,
}
impl Timeline {
    pub fn new(clips: Vec<Clip>, source_duration: f64) -> Result<Self, String> {
        if clips.is_empty() || !source_duration.is_finite() || source_duration <= 0. {
            return Err("视频轨为空或源时长无效".into());
        }
        let mut starts = Vec::with_capacity(clips.len() + 1);
        let mut total = 0.;
        for &c in &clips {
            if !(c.input >= 0.
                && c.out > c.input
                && c.out <= source_duration + 0.001
                && (0.25..=20.).contains(&c.speed))
            {
                return Err("无效的视频区间或速度".into());
            }
            starts.push(total);
            total += c.duration();
            if total > 604800. {
                return Err("工程长于七天".into());
            }
        }
        starts.push(total);
        Ok(Self {
            clips: clips.into(),
            starts: starts.into(),
            webcams: Arc::default(),
        })
    }
    pub(crate) fn from_segments(
        segments: impl IntoIterator<Item = Segment>,
        source_duration: f64,
    ) -> Result<Self, String> {
        let segments = segments.into_iter();
        let mut clips = Vec::with_capacity(segments.size_hint().0);
        let mut webcams = BTreeMap::new();
        for segment in segments {
            if let Some(style) = segment.webcam {
                style.validate()?;
                webcams.insert(clips.len(), style);
            }
            clips.push(segment.timing);
        }
        let mut timeline = Self::new(clips, source_duration)?;
        timeline.webcams = Arc::new(webcams);
        Ok(timeline)
    }
    /// Speed and trim edits retain clip identity and order.
    pub(crate) fn retimed(&self, clips: Vec<Clip>, source_duration: f64) -> Result<Self, String> {
        debug_assert_eq!(clips.len(), self.clips.len());
        let mut next = Self::new(clips, source_duration)?;
        next.webcams = self.webcams.clone();
        Ok(next)
    }
    pub(crate) fn segment(&self, index: usize) -> Segment {
        Segment {
            timing: self.clips[index],
            webcam: self.clip_webcam(index),
        }
    }
    pub(crate) fn segments(&self) -> impl ExactSizeIterator<Item = Segment> + '_ {
        (0..self.clips.len()).map(|i| self.segment(i))
    }
    pub fn clip_webcam(&self, index: usize) -> Option<ClipWebcam> {
        self.webcams.get(&index).copied()
    }
    pub fn has_clip_webcam(&self) -> bool {
        !self.webcams.is_empty()
    }
    pub(crate) fn set_clip_webcam(
        &mut self,
        index: usize,
        style: Option<ClipWebcam>,
    ) -> Result<(), String> {
        if index >= self.clips.len() {
            return Err("无效的片段".into());
        }
        if style == self.clip_webcam(index) {
            return Ok(());
        }
        if let Some(value) = style {
            value.validate()?;
            Arc::make_mut(&mut self.webcams).insert(index, value);
        } else {
            Arc::make_mut(&mut self.webcams).remove(&index);
        }
        Ok(())
    }
    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }
    pub fn duration(&self) -> f64 {
        *self.starts.last().unwrap()
    }
    pub fn start_of(&self, index: isize) -> f64 {
        self.starts
            .get(index.max(0) as usize)
            .copied()
            .unwrap_or_else(|| self.duration())
    }
    pub fn locate(&self, time: f64) -> (usize, f64) {
        let i = self.starts[1..self.clips.len()].partition_point(|&t| time >= t - 1e-9);
        let c = self.clips[i];
        (
            i,
            c.out
                .min(c.input + (time - self.starts[i]).max(0.) * c.speed),
        )
    }
    pub fn frame_time(&self, time: f64, fps: f64) -> f64 {
        if time >= self.duration() {
            return self.duration();
        }
        let rate = if (1.0..=240.).contains(&fps) {
            fps
        } else {
            30.
        };
        ((time * rate).round() / rate).clamp(0., self.duration())
    }
    /// Events must have already been validated in nondecreasing source order.
    pub fn events<'a, T>(
        &'a self,
        values: &'a [T],
        stamp: impl Fn(&T) -> f64 + Copy + 'a,
    ) -> impl Iterator<Item = (f64, usize, usize)> + 'a {
        self.clips.iter().enumerate().flat_map(move |(clip, c)| {
            let range = c.event_range(values, &stamp);
            let first = range.start;
            let start = self.starts[clip];
            values[range]
                .iter()
                .enumerate()
                .map(move |(i, e)| (start + (stamp(e) - c.input) / c.speed, first + i, clip))
        })
    }
}
pub fn output_size(aspect: f64, short_edge: u32) -> (u32, u32) {
    fn even(x: f64) -> u32 {
        ((x / 2.).round_ties_even() * 2.).clamp(2., 8192.) as u32
    }
    let edge = (short_edge as f64).min(8192. * aspect.min(1. / aspect));
    if aspect >= 1. {
        (even(edge * aspect), even(edge))
    } else {
        (even(edge), even(edge / aspect))
    }
}

#[test]
fn event_budget_matches_half_open_cuts_and_counts_streams_together() {
    let clip = Clip {
        input: 1.,
        out: 2.,
        speed: 2.,
    };
    let timeline = Timeline::new(vec![clip; 2], 3.).unwrap();
    let events = [0., 1., 1., 1.5, 2., 2.5];
    let times: Vec<_> = timeline.events(&events, |&t| t).map(|e| e.0).collect();
    assert_eq!(times, [0., 0., 0.25, 0.5, 0.5, 0.75]);
    let mut budget = EventBudget { remaining: 6 };
    budget.check(&timeline, &events, |&t| t).unwrap();
    assert!(budget.check(&timeline, &[1.], |&t| t).is_err());
}
