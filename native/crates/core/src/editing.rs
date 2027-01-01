mod clipboard;
mod reframe;
mod selection;
use crate::{
    clock::Timeline,
    model::{Cue, Model},
};
pub use clipboard::Clipboard;
pub use selection::{Grip, Item, Lane, Row, Span};
use std::sync::Arc;
const EPS: f64 = 1e-8;
const MIN: f64 = 0.04;
impl Model {
    fn retime(&self, timeline: Timeline, map: impl Fn(f64, bool) -> f64) -> Self {
        let visual = std::array::from_fn(|lane| {
            self.visual[lane]
                .iter()
                .filter_map(|c| {
                    let a = map(c.start, false).clamp(0., timeline.duration());
                    let b = map(c.end, true).clamp(0., timeline.duration());
                    (b > a).then(|| c.shifted(a, b))
                })
                .collect()
        });
        Self {
            timeline,
            visual,
            ..self.clone()
        }
    }
    pub fn split(&self, at: f64) -> Result<Self, String> {
        let (i, cut) = self.timeline.locate(at);
        let min = MIN.min(1. / self.fps.max(1.)) - EPS;
        if at - self.timeline.start_of(i as isize) < min
            || self.timeline.start_of(i as isize + 1) - at < min
        {
            return Ok(self.clone());
        }
        let mut clips: Vec<_> = self.timeline.segments().collect();
        let mut right = clips[i];
        clips[i].timing.out = cut;
        right.timing.input = cut;
        clips.insert(i + 1, right);
        Ok(Self {
            timeline: Timeline::from_segments(clips, self.source_duration)?,
            ..self.clone()
        })
    }
    pub fn speed(&self, i: usize, rate: f64) -> Result<Self, String> {
        let mut clips = self.timeline.clips().to_vec();
        let Some(clip) = clips.get_mut(i) else {
            return Err("无效的片段".into());
        };
        let start = self.timeline.start_of(i as isize);
        let length = clip.duration();
        let next = rate.clamp(0.25, 20.);
        let ratio = clip.speed / next;
        clip.speed = next;
        Ok(self.retime(
            self.timeline.retimed(clips, self.source_duration)?,
            |t, _| t + (t - start).clamp(0., length) * (ratio - 1.),
        ))
    }

    pub fn trim(&self, i: usize, left: bool, delta: f64) -> Result<Self, String> {
        if i >= self.timeline.clips().len() {
            return Err("无效的片段".into());
        }
        self.drag(
            &[Item(Lane::Video, i)],
            if left { Grip::Left } else { Grip::Right },
            delta,
        )
    }
    pub fn duplicate(&self, i: usize) -> Result<Self, String> {
        self.duplicate_item(Item(Lane::Video, i))
    }
    pub fn delete(&self, ids: &[usize]) -> Result<Self, String> {
        let all = self.timeline.clips();
        let mut selected = vec![false; all.len()];
        for &i in ids {
            *selected.get_mut(i).ok_or("无效的片段")? = true;
        }
        if selected.iter().all(|v| *v) {
            selected[0] = false
        }
        let mut removed = vec![0.];
        let mut clips = Vec::new();
        for (i, &clip) in all.iter().enumerate() {
            if !selected[i] {
                clips.push(self.timeline.segment(i));
            }
            removed.push(removed[i] + if selected[i] { clip.duration() } else { 0. });
        }
        if *removed.last().unwrap() == 0. {
            return Ok(self.clone());
        }
        Ok(self.retime(
            Timeline::from_segments(clips, self.source_duration)?,
            |t, _| {
                let mut low = 0;
                let mut high = all.len() + 1;
                while low < high {
                    let mid = (low + high) / 2;
                    if self.timeline.start_of(mid as isize) <= t {
                        low = mid + 1
                    } else {
                        high = mid
                    }
                }
                let n = low.saturating_sub(1);
                (if selected.get(n) == Some(&true) {
                    self.timeline.start_of(n as isize)
                } else {
                    t
                }) - removed[n]
            },
        ))
    }
    pub fn reorder(&self, ids: &[usize], slot: usize) -> Result<Self, String> {
        let clips = self.timeline.clips();
        let mut selected = vec![false; clips.len()];
        for &i in ids {
            *selected.get_mut(i).ok_or("无效的片段")? = true;
        }
        let order: Vec<_> = (0..slot.min(clips.len()))
            .filter(|&i| !selected[i])
            .chain((0..clips.len()).filter(|&i| selected[i]))
            .chain((slot..clips.len()).filter(|&i| !selected[i]))
            .collect();
        if order.iter().copied().eq(0..clips.len()) {
            return Ok(self.clone());
        }
        let mut runs = vec![];
        let (mut i, mut now) = (0, 0.);
        while i < order.len() {
            let start = self.timeline.start_of(order[i] as isize);
            while i + 1 < order.len() && order[i + 1] == order[i] + 1 {
                i += 1
            }
            let end = self.timeline.start_of(order[i] as isize + 1);
            runs.push((start, end, now - start));
            now += end - start;
            i += 1;
        }
        let visual = std::array::from_fn(|lane| {
            let mut out = Vec::<Cue>::new();
            for c in self.visual[lane].iter() {
                let mut piece = None::<Cue>;
                for &(a, b, offset) in &runs {
                    let x = a.max(c.start) + offset;
                    let y = b.min(c.end) + offset;
                    if y <= x {
                        continue;
                    }
                    if let Some(mut prev) = piece.take() {
                        if x - prev.end <= EPS {
                            prev.end = y;
                            piece = Some(prev);
                            continue;
                        }
                        out.push(prev);
                    }
                    piece = Some(c.shifted(x, y));
                }
                out.extend(piece);
            }
            Arc::from(out)
        });
        let timeline = Timeline::from_segments(
            order.iter().map(|&i| self.timeline.segment(i)),
            self.source_duration,
        )?;
        Ok(Self {
            timeline,
            visual,
            ..self.clone()
        })
    }
    pub fn remove_ranges(&self, ranges: &[(f64, f64)], head: f64) -> Result<(Self, f64), String> {
        let total = self.timeline.duration();
        let head = if head.is_finite() {
            head.clamp(0., total)
        } else {
            0.
        };
        let mut sorted = ranges
            .iter()
            .copied()
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .collect::<Vec<_>>();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cursor = 0.;
        let mut spans = Vec::new();
        for (a, b) in sorted {
            let (a, b) = (a.max(0.), b.min(total));
            if b - a <= EPS || b <= cursor {
                continue;
            }
            if a - cursor > EPS {
                spans.push((cursor, a));
            }
            cursor = b;
        }
        if cursor == 0. {
            return Ok((self.clone(), head));
        }
        if total - cursor > EPS {
            spans.push((cursor, total))
        }
        let mut kept = Vec::new();
        let mut clips = Vec::new();
        let (mut i, mut length) = (0, 0.);
        for (left, right) in spans {
            while i < self.timeline.clips().len() {
                let mut segment = self.timeline.segment(i);
                let c = &mut segment.timing;
                let start = self.timeline.start_of(i as isize);
                let end = self.timeline.start_of(i as isize + 1);
                if start >= right {
                    break;
                }
                let (a, b) = (left.max(start), right.min(end));
                if b - a > EPS {
                    if b < end - EPS {
                        c.out = c.input + (b - start) * c.speed;
                    }
                    if a > start + EPS {
                        c.input += (a - start) * c.speed;
                    }
                    if c.out > c.input {
                        clips.push(segment);
                        kept.push((a, b, length));
                        length += segment.timing.duration();
                    }
                }
                if end > right {
                    break;
                }
                i += 1;
            }
        }
        if clips.is_empty() {
            return Ok((self.clone(), head));
        }
        let map = |t: f64| {
            let index = kept.partition_point(|(_, b, _)| *b <= t);
            if let Some(&(a, _, out)) = kept.get(index) {
                if t < a {
                    (out, false)
                } else {
                    (out + (t - a), true)
                }
            } else {
                (length, false)
            }
        };
        let timeline = Timeline::from_segments(clips, self.source_duration)?;
        let mut edited = self.retime(timeline, |t, _| map(t).0);
        let mut captions = Vec::new();
        for cue in self.visual[1].iter() {
            let (a, b) = (map(cue.start).0, map(cue.end).0);
            if b <= a {
                continue;
            }
            let mut next = cue.shifted(a, b);
            if (b - a - (cue.end - cue.start)).abs() > EPS
                && let Some(beats) = cue.detail["Beats"].as_array().filter(|v| !v.is_empty())
            {
                let mut out = vec![];
                for beat in beats {
                    let Some(f) = beat["Fraction"].as_f64().filter(|v| (0.0..1.).contains(v))
                    else {
                        continue;
                    };
                    let (time, retained) = map(cue.start + f * (cue.end - cue.start));
                    if retained && time >= a && time < b {
                        let mut rebased = beat.clone();
                        rebased["Fraction"] = ((time - a) / (b - a)).into();
                        out.push(rebased);
                    }
                }
                let detail = Arc::make_mut(&mut next.detail);
                if out.is_empty() {
                    detail.as_object_mut().unwrap().remove("Beats");
                } else {
                    detail["Beats"] = out.into();
                }
            }
            captions.push(next);
        }
        edited.visual[1] = captions.into();
        Ok((edited, map(head).0.clamp(0., length)))
    }
}
