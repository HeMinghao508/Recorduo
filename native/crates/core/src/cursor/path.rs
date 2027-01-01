//! Source-time reconstruction. Button gestures and positions never share knots.
use super::{Clip, Point, PointerTrack};
use crate::camera::Shape;
use std::sync::Arc;

#[derive(Clone, Copy)]
struct Knot {
    time: f64,
    raw: Point,
    stable: Point,
    hidden: bool,
}
struct Gesture {
    start: f64,
    end: f64,
    drag_at: f64,
    dragged: bool,
}
impl Gesture {
    fn press(start: f64) -> Self {
        Self {
            start,
            end: f64::INFINITY,
            drag_at: f64::INFINITY,
            dragged: false,
        }
    }
}

#[derive(Clone)]
pub struct Path {
    points: Arc<[Knot]>,
    gestures: Arc<[Gesture]>,
    edges: Arc<[f64]>,
}

// Quintic easing meets the stationary hold with zero velocity and acceleration.
fn ease(value: f64) -> f32 {
    let u = value.clamp(0., 1.);
    (u * u * u * (10. + u * (6. * u - 15.))) as f32
}

// Overdamped response: peak speed early, then settle without overshoot.
// About 6% remains at the nominal duration. Taper only the subpixel tail.
fn remaining(u: f64, rate: f64, ratio: f64) -> f32 {
    if u >= 1.75 {
        return 0.;
    }
    let x = -rate * u.max(0.);
    let left = (ratio * x.exp() - (x * ratio).exp()) / (ratio - 1.);
    left as f32 * (1. - ease((u - 1.25) * 2.))
}

impl Path {
    pub fn new(track: &PointerTrack) -> Result<Self, String> {
        let mut points = Vec::with_capacity(track.samples.len());
        let mut gestures = Vec::new();
        let mut edges = Vec::new();
        let mut down = None;
        let mut stable = [0.; 2];
        let mut moving_until = f64::NEG_INFINITY;
        let mut last = 0.;
        let mut shown = None;
        for sample in &track.samples {
            let time = sample.time;
            if !time.is_finite()
                || time < last
                || !(0.0..=1.).contains(&sample.x)
                || !(0.0..=1.).contains(&sample.y)
            {
                return Err("无效的光标采样".into());
            }
            last = time;
            let raw = [sample.x, sample.y];
            let hidden = sample.shape == Shape::Hidden;
            if shown != Some(!hidden) {
                edges.push(time);
                stable = raw;
                moving_until = f64::NEG_INFINITY;
                shown = Some(!hidden);
            } else {
                let dx = (raw[0] - stable[0]) * 1920.;
                let dy = (raw[1] - stable[1]) * 1080.;
                let d = dx * dx + dy * dy;
                if time < moving_until || d >= 4. {
                    if d >= 0.01 {
                        moving_until = time + 0.08;
                    }
                    stable = raw;
                }
            }
            points.push(Knot {
                time,
                stable,
                raw,
                hidden,
            });
            if sample.down && down.is_none() {
                down = Some((Gesture::press(time), raw, None));
            }
            if let Some((press, origin, moved)) = down.as_mut() {
                let dx = (raw[0] - origin[0]) * 1920.;
                let dy = (raw[1] - origin[1]) * 1080.;
                let displaced = dx * dx + dy * dy > 36.;
                // Optical feedback uses the entire recorded gesture, including
                // the up sample. A drag may return to its origin before release.
                press.dragged |= displaced;
                // The separate release accent still requires a sustained drag.
                if sample.down && !press.drag_at.is_finite() {
                    if sample.shape != Shape::Other || !displaced {
                        *moved = None;
                    } else {
                        let since = *moved.get_or_insert(time);
                        if time - since >= 0.060 && time - press.start >= 0.150 {
                            press.drag_at = since;
                        }
                    }
                }
            }
            if !sample.down
                && let Some((mut press, _, _)) = down.take()
            {
                press.end = time;
                gestures.push(press);
            }
        }
        if let Some((press, _, _)) = down {
            gestures.push(press);
        }
        let mut i = 0;
        let real = gestures.len();
        last = 0.;
        for hit in &track.clicks {
            if !hit.time.is_finite()
                || hit.time < last
                || !(0.0..=1.).contains(&hit.x)
                || !(0.0..=1.).contains(&hit.y)
            {
                return Err("无效的点击时间".into());
            }
            last = hit.time;
            while i < real && gestures[i].end < hit.time - 0.006 {
                i += 1;
            }
            if i == real || gestures[i].start > hit.time + 0.015 {
                gestures.push(Gesture {
                    end: hit.time,
                    ..Gesture::press(hit.time)
                });
            } else if gestures[i].start > hit.time {
                gestures[i].start = hit.time;
            }
        }
        if gestures.len() != real {
            gestures.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        // A click-only sidecar has no sampled up edge. Allow a short tap
        // ending no later than the next press. An open real hold stays open.
        gestures.dedup_by(|a, b| a.start == b.start && a.start == a.end);
        let mut next = f64::INFINITY;
        for g in gestures.iter_mut().rev() {
            if g.start == g.end {
                g.end = (g.start + 0.060).min(next);
            }
            next = g.start;
        }
        Ok(Self {
            points: points.into(),
            edges: edges.into(),
            gestures: gestures.into(),
        })
    }
    /// Each gesture has one optical trigger. Clip that edge alone so trimming
    /// away a drag's press cannot cause a second wave at its release.
    pub fn optical_triggers(&self, t: f64, clip: Clip) -> impl Iterator<Item = f64> + '_ {
        let last = self.gestures.partition_point(|g| g.start <= t);
        self.gestures[..last]
            .iter()
            .rev()
            .map(|g| if g.dragged { g.start } else { g.end })
            .take_while(move |&at| at >= clip.input)
            .filter(move |&at| at <= t && at < clip.out)
    }
    pub fn sample_index(&self, t: f64) -> Option<usize> {
        if self.points.is_empty() {
            return None;
        }
        Some(
            self.points
                .partition_point(|p| p.time <= t)
                .saturating_sub(1),
        )
    }
    pub fn visible(&self, t: f64) -> bool {
        self.sample_index(t).is_some_and(|i| !self.points[i].hidden)
    }
    fn at(&self, t: f64, raw: bool) -> Point {
        let Some(i) = self.sample_index(t) else {
            return [0.5; 2];
        };
        let a = self.points[i];
        let left = if raw { a.raw } else { a.stable };
        let Some(b) = self.points.get(i + 1) else {
            return left;
        };
        if t <= a.time || a.hidden || b.hidden {
            return left;
        }
        let right = if raw { b.raw } else { b.stable };
        let f = ((t - a.time) / (b.time - a.time)) as f32;
        std::array::from_fn(|j| left[j] + (right[j] - left[j]) * f)
    }

    // Exact integrals of the quadratic/biweight kernel and its first moment.
    // Preserve f32 subtraction of knot coordinates before accumulating in f64.
    fn filter(&self, t: f64, radius: f64, c: f64) -> Point {
        let end = t + radius;
        let mut i = self.sample_index(t - radius).unwrap();
        let mut sum = [0.; 2];
        let mut mass = 0.;
        let mut moment = 0.;
        while i + 1 < self.points.len() && self.points[i].time < end {
            let a = self.points[i];
            let b = self.points[i + 1];
            i += 1;
            if b.time <= a.time {
                continue;
            }
            let u = ((b.time - t) / radius).min(1.);
            let v = 1. - u * u;
            let area = 0.5 + u * (0.75 - 0.25 * u * u + c * 0.1875 * v * v);
            let m = v * v * (-0.1875 + c * (0.1875 - 0.15625 * v));
            let w = area - mass;
            let right = if a.hidden || b.hidden {
                0.
            } else {
                ((t - a.time) * w + radius * (m - moment)) / (b.time - a.time)
            };
            for (j, acc) in sum.iter_mut().enumerate() {
                *acc += a.stable[j] as f64 * w + (b.stable[j] - a.stable[j]) as f64 * right;
            }
            mass = area;
            moment = m;
        }
        std::array::from_fn(|j| (sum[j] + self.points[i].stable[j] as f64 * (1. - mass)) as f32)
    }
    pub fn position(&self, t: f64, smoothing: f32, clip: Option<Clip>) -> Point {
        if self.points.is_empty() {
            return [0.5; 2];
        }
        if smoothing <= 0. {
            return self.at(t, true);
        }
        let count = self.edges.partition_point(|&v| v <= t);
        let start = self.edges[count.saturating_sub(1)];
        let end = self
            .edges
            .get(count)
            .map_or_else(|| self.points.last().unwrap().time, |v| v.next_down());
        let before = t - start.max(clip.map_or(0., |c| c.input));
        let after = end.min(clip.map_or(f64::MAX, |c| c.out)) - t;
        let room = before.min(after);
        if room < 1e-6 {
            return self.at(t, false);
        }
        let extent = 0.19 * smoothing.clamp(0., 1.) as f64 * clip.map_or(1., |c| c.speed);
        let fraction = (room / (2. * extent)).min(1.);
        self.filter(
            t,
            extent * fraction * (2. - fraction),
            (1. - 1.6 * smoothing as f64).clamp(-0.6, 1.),
        )
    }
    pub fn scale(&self, t: f64, pressure: f32, clip: Clip, duration_ms: i32) -> f32 {
        self.scale_with_release(t, pressure, clip, duration_ms, true)
    }
    pub(super) fn scale_with_release(
        &self,
        t: f64,
        pressure: f32,
        clip: Clip,
        duration_ms: i32,
        drag_release_scale: bool,
    ) -> f32 {
        if pressure <= 0. || self.gestures.is_empty() || t < clip.input {
            return 1.;
        }
        let t = t.min(clip.out.next_down());
        let count = self.gestures.partition_point(|g| g.start <= t);
        let pressure = pressure.clamp(0., 1.);
        let (press_ms, release_ms) = super::click_durations_ms(duration_ms);
        let time_scale = 0.001 * clip.speed.min(1.);
        let press = press_ms * time_scale;
        let release = release_ms * time_scale;
        // An interrupted press starts at the previous scale at that edge.
        // Only look back while earlier gestures can still affect this frame.
        let (mut at, mut offset, mut weight) = (t, 0., 1.);
        for g in self.gestures[..count].iter().rev().take(32) {
            if g.end <= clip.input {
                break;
            }
            let age = at - g.end;
            if age > 0. && drag_release_scale && g.drag_at < clip.out {
                // The optional drag accent keeps its separate rise and tail.
                let duration = press + release;
                let rise = 0.33 * duration;
                let lift = 0.74 * pressure;
                if age >= rise {
                    let u = ((age - rise) / (2.7 * duration)).min(1.) as f32;
                    offset += weight * lift * (1. - u).powi(5) * (1. + 5. * u);
                    break;
                }
                let lifted = ease(age / rise);
                offset += weight * lift * lifted;
                weight *= 1. - lifted;
            } else if age > 0. {
                // At 500 ms, recovery reaches 50% in ~71 ms and 90% in ~216 ms.
                weight *= remaining(age / release, 2.89, 11.4);
            }
            if weight < 0.00001 {
                break;
            }
            // 75 ms to half travel at 500 ms. A short tap reverses from
            // its actual depth instead of squeezing in a full press.
            let elapsed = at.min(g.end) - g.start;
            let left = remaining(elapsed / press, 3.13, 3.9);
            offset -= weight * (0.28 * pressure) * (1. - left);
            weight *= left;
            if weight < 0.00001 {
                break;
            }
            at = g.start;
        }
        1. + offset
    }
}
