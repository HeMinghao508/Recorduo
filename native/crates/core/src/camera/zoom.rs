use super::{Settings, TypingFocus, ZoomClip, suggestions::READ_AFTER};
use crate::motion::Response;
use std::{collections::BTreeSet, sync::Arc};

/// At a tie process exits before entries. A temporarily covered lens becomes
/// active again at the precise instant the topmost overlapping edit ends.
pub(super) fn resolve(zooms: &[ZoomClip], connect: bool) -> Vec<ZoomClip> {
    let mut ordered: Vec<_> = zooms.iter().copied().filter(|z| z.end > z.start).collect();
    ordered.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    let mut edges = Vec::with_capacity(ordered.len() * 2);
    for (i, z) in ordered.iter().enumerate() {
        edges.push((z.start, true, i));
        edges.push((z.end, false, i));
    }
    edges.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap());
    let mut active = BTreeSet::<usize>::new();
    let mut result = Vec::<ZoomClip>::new();
    let (mut previous, mut last_id) = (0., None);
    for (time, enter, id) in edges {
        if time > previous
            && let Some(&index) = active.last()
        {
            let z = ZoomClip {
                start: previous,
                end: time,
                ..ordered[index]
            };
            if let Some(prev) = result.last_mut()
                && prev.end == previous
                && (last_id == Some(index)
                    || connect
                        && *prev
                            == (ZoomClip {
                                start: prev.start,
                                end: previous,
                                ..z
                            }))
            {
                prev.end = time;
            } else {
                result.push(z);
            }
            last_id = Some(index);
        }
        if enter {
            active.insert(id);
        } else {
            active.remove(&id);
        }
        previous = time;
    }
    result
}

struct Move {
    start: f64,
    end: f64,
    target: Option<usize>,
}

pub(super) struct Curve {
    moves: Vec<Move>,
    response: Arc<Response>,
}
impl Curve {
    fn add(&mut self, mut start: f64, duration: f64, target: Option<usize>) {
        let mut end = start + duration;
        if let Some(previous) = self.moves.last() {
            start = start.max(previous.start);
            end = (start + duration).max(previous.end);
        }
        self.moves.push(Move { start, end, target });
    }
    pub fn build(
        lenses: &[ZoomClip],
        settings: Settings,
        duration: f64,
        tail_key: Option<TypingFocus>,
    ) -> Self {
        let tuning = settings.active();
        let mut curve = Self {
            response: Response::for_camera(settings.motion, tuning),
            moves: Vec::with_capacity(lenses.len() * 2),
        };
        let mut first = 0;
        let mut left = 0.0_f64;
        while first < lenses.len() {
            let mut last = first;
            while settings.connect
                && last + 1 < lenses.len()
                && lenses[last + 1].start - lenses[last].end <= tuning.connection_gap
            {
                last += 1;
            }
            let (head, tail) = (lenses[first], lenses[last]);
            let right = lenses
                .get(last + 1)
                .map_or(f64::INFINITY, |z| (tail.end + z.start) * 0.5);
            let enter = head.timing(settings).0;
            let leave = tail.timing(settings).1;
            let missing = (enter + (if first == last { leave } else { 0. })
                - (head.end - head.start))
                .max(0.);
            let lead = (enter * 0.25).min(missing * 0.5);
            curve.add(left.max(head.start - lead), enter, Some(first));
            for i in first + 1..=last {
                let (a, b) = (lenses[i - 1], lenses[i]);
                let travel = a.timing(settings).1.max(b.timing(settings).0);
                let seam = (a.end + b.start) * 0.5;
                let start = ((a.start + a.end) * 0.5).max(seam - curve.response.half_time * travel);
                curve.add(start, travel, Some(i));
            }
            let mut release = (tail.end - leave).max(curve.moves.last().unwrap().end);
            if tail.follow
                && tail.exit_transition.is_none()
                && tail.end == duration
                && let Some(key) = tail_key
                && key.time >= tail.start
            {
                release = release.max(tail.end.min(key.time + READ_AFTER));
            }
            curve.add(release.min(right), leave, None);
            left = right;
            first = last + 1;
        }
        curve
    }

    /// Backward differences preserve residual motion, including signed
    /// overshoot. Only the active suffix is evaluated, with no per-frame heap.
    pub fn weights(&self, time: f64, mut visit: impl FnMut(usize, f32)) {
        let end = self.moves.partition_point(|m| m.start <= time);
        let mut covered = 0.0;
        for m in self.moves[..end].iter().rev() {
            let settled = time >= m.end;
            let progress = if settled {
                1.
            } else {
                self.response.at((time - m.start) / (m.end - m.start))
            };
            let weight = progress - covered;
            if let Some(index) = m.target
                && weight != 0.
            {
                visit(index, weight);
            }
            if settled {
                break;
            }
            covered = progress;
        }
    }
}
