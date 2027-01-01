use super::{
    Click, Input, Point, PointerTrack, Rect, Settings, Shape, Timeline, TypingFocus, TypingPoint,
    ZoomClip,
};
use crate::clock::EventBudget;

pub(super) const LEAD_IN: f64 = 0.5;
pub(super) const READ_AFTER: f64 = 0.65;
const PAUSE: f64 = 1.8;

pub(super) fn typing(
    timeline: &Timeline,
    track: &PointerTrack,
    crop: Rect,
) -> Result<Vec<TypingFocus>, String> {
    if track.typing.as_ref().map_or(track.taps.len(), Vec::len) < 2 {
        return Ok(vec![]);
    }
    let mut budget = EventBudget::for_items::<TypingFocus>();
    // A classified empty array explicitly suppresses legacy tap inference.
    let events: Box<dyn Iterator<Item = (f64, usize, TypingPoint)> + '_> =
        if let Some(values) = &track.typing {
            budget.check(timeline, values, |e| e.time)?;
            Box::new(
                timeline
                    .events(values, |e| e.time)
                    .map(|(t, i, clip)| (t, clip, values[i])),
            )
        } else {
            budget.check(timeline, &track.taps, |&t| t)?;
            Box::new(
                timeline
                    .events(&track.taps, |t| *t)
                    .filter_map(|(time, i, clip)| {
                        let tap = track.taps[i];
                        let count = track.keys.partition_point(|v| v.time <= tap + 0.025);
                        (count == 0 || track.keys[count - 1].time < tap - 0.025).then_some((
                            time,
                            clip,
                            TypingPoint {
                                time: tap,
                                x: None,
                                y: None,
                            },
                        ))
                    }),
            )
        };
    let clips = timeline.clips();
    let continuous = |i: usize| (clips[i].out - clips[i + 1].input).abs() < 0.000001;
    let mut result = Vec::new();
    let (mut run_start, mut run_end) = (0., 0);
    let (mut last, mut previous_click, mut count, mut confirmed) = (0., 0, 0, false);
    let mut anchor = [0.; 2];
    let mut pending = [TypingFocus::default(); 2];
    for (time, clip, p) in events {
        // Cadence is measured before speed changes. Held focus ends at the
        // next cut or on the edit clock, whichever is earlier.
        if clip >= run_end {
            let mut start = clip;
            while start > 0 && continuous(start - 1) {
                start -= 1;
            }
            run_start = clips[start].input;
            run_end = clip + 1;
            while run_end < clips.len() && continuous(run_end - 1) {
                run_end += 1;
            }
            count = 0;
        }
        let click = track.clicks.partition_point(|k| k.time <= p.time);
        if click != previous_click || p.time - last > if confirmed { PAUSE } else { 1.05 } {
            count = 0;
        }
        previous_click = click;
        if count > 0 && p.time - last < 0.025 {
            continue;
        }
        if count == 0 {
            confirmed = false;
        }
        if let (Some(x), Some(y)) = (p.x, p.y) {
            anchor = [x, y];
        } else if count == 0 {
            if let Some(c) = track.clicks[..click].last()
                && c.button == 0
                && c.time >= run_start
                && p.time - c.time <= 4.
            {
                anchor = [c.x, c.y];
            } else {
                let n = track.samples.partition_point(|s| s.time <= p.time);
                let Some(s) = track.samples[..n].last().filter(|s| s.shape == Shape::Text) else {
                    continue;
                };
                anchor = [s.x, s.y];
            }
        }
        if !crop.contains(anchor) {
            count = 0;
            continue;
        }
        last = p.time;
        let key = TypingFocus {
            time,
            until: (time + PAUSE).min(timeline.start_of(run_end as isize)),
            position: anchor,
        };
        count += 1;
        if count == 1 || count == 2 && p.x.is_none() {
            pending[count - 1] = key;
            continue;
        }
        if !confirmed {
            confirmed = true;
            result.extend_from_slice(&pending[..count - 1]);
        }
        result.push(key);
    }
    Ok(result)
}

impl Input<'_> {
    pub fn first_typing(&self, start: f64, end: f64) -> Option<Point> {
        let mut active = None;
        for k in &self.typing {
            if k.time >= end {
                break;
            }
            if k.time == start {
                return Some(k.position);
            }
            if k.time > start {
                return active.or(Some(k.position));
            }
            if k.until > start {
                active = Some(k.position);
            }
        }
        active
    }

    fn clicks(&self) -> impl Iterator<Item = (f64, Click, usize)> + '_ {
        let clicks = &self.pointer.clicks;
        self.timeline
            .events(clicks, |v| v.time)
            .filter_map(|(t, i, c)| {
                let k = clicks[i];
                self.crop.contains([k.x, k.y]).then_some((t, k, c))
            })
    }

    pub fn can_suggest(&self) -> bool {
        self.timeline.duration() >= 2.2
            && (!self.typing.is_empty() || self.clicks().next().is_some())
    }

    pub fn suggest(&self, settings: Settings) -> Vec<ZoomClip> {
        let duration = self.timeline.duration();
        if duration < 2.2 {
            return vec![];
        }
        let mut result = Vec::<ZoomClip>::new();
        let mut include = |time: f64, end: f64, [x, y]: Point| {
            let start = (time - LEAD_IN).max(0.);
            let end = end.min(duration);
            if let Some(prev) = result.last_mut()
                && start - prev.end <= 2.1
            {
                prev.end = prev.end.max(end);
            } else {
                result.push(ZoomClip {
                    start,
                    end,
                    x,
                    y,
                    scale: 1.5,
                    ..Default::default()
                });
            }
        };
        let tail = ZoomClip::default().timing(settings).1 + READ_AFTER;
        let mut typing = self.typing.iter().peekable();
        let samples = &self.pointer.samples;
        let clips = self.timeline.clips();
        let mut previous = None;
        let mut up = 0;
        for (time, click, i) in self.clicks() {
            while let Some(k) = typing.next_if(|k| k.time < time) {
                include(k.time, k.time + tail, k.position);
            }
            if previous != Some(i) {
                previous = Some(i);
                up = 0;
            }
            let mut release = click.time;
            let n = samples.partition_point(|s| s.time <= click.time + 0.012);
            if n > 0 && samples[n - 1].down {
                up = up.max(n - 1);
                while up < samples.len() && samples[up].down {
                    up += 1;
                }
                let last = samples[up.min(samples.len() - 1)];
                if last.time - click.time >= 0.16
                    && ((last.x - click.x).abs() + (last.y - click.y).abs()) as f64 > 0.015
                {
                    release = last.time;
                }
            }
            let clip = clips[i];
            let mut end = time + (clip.out.min(release) - click.time) / clip.speed;
            let mut through = clip.out;
            for next in &clips[i + 1..] {
                if through >= release || (through - next.input).abs() > 0.000001 {
                    break;
                }
                through = next.out;
                end += (through.min(release) - next.input).max(0.) / next.speed;
            }
            include(time, end + LEAD_IN, [click.x, click.y]);
        }
        for k in typing {
            include(k.time, k.time + tail, k.position);
        }
        // Minimum duration is applied before joining. The shot generator
        // always uses the default connection gap, even with custom tuning.
        let minimum = duration.min(3.2);
        let mut count = 0;
        for i in 0..result.len() {
            let mut shot = result[i];
            if shot.end - shot.start < minimum {
                shot.start =
                    ((shot.start + shot.end - minimum) * 0.5).clamp(0., duration - minimum);
                shot.end = duration.min(shot.start + minimum);
            }
            if count > 0 && shot.start - result[count - 1].end < 1.35 {
                result[count - 1].end = result[count - 1].end.max(shot.end);
            } else {
                result[count] = shot;
                count += 1;
            }
        }
        result.truncate(count);
        result
    }
}
