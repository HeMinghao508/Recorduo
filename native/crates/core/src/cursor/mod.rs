//! Output-time cursor motion, with immutable indexes shared across workers.
pub mod icons;
mod path;
mod typing;
use crate::{
    camera::{Point, PointerTrack},
    clock::{Clip, Timeline},
    model::Model,
};
pub use icons::Style;
pub use path::Path;
pub use typing::TypingFade;
use serde::Deserialize;
use std::sync::Arc;

/// Multiplier on the original directional tilt. Old 100% settings retain their angles.
pub const MAX_SWAY: f32 = 1.5;
pub const MAX_PRESS_DURATION_MS: i32 = 800;
/// Relative times for the main travel of each phase. The last few percent
/// settle softly, and are interrupted immediately by a new button edge.
pub const CLICK_RELEASE_RATIO: f64 = 0.52;

/// Nominal press and release at 1×, excluding the time held down.
pub fn click_durations_ms(total_ms: i32) -> (f64, f64) {
    let total = total_ms.clamp(60, MAX_PRESS_DURATION_MS) as f64;
    let release = total * CLICK_RELEASE_RATIO;
    (total - release, release)
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub smooth: f32,
    pub press: f32,
    pub press_duration_ms: i32,
    pub drag_release_scale: bool,
    pub sway: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Style::default().motion()
    }
}
impl Settings {
    pub fn from_model(model: &Model) -> Result<Self, String> {
        model.metadata.get("Cursor").map_or_else(
            || Ok(Self::default()),
            |v| Self::deserialize(v).map_err(|e| e.to_string()),
        )
    }
}

#[derive(Clone, Copy)]
struct Run {
    start: f64,
    clip: Clip,
}

/// Each instance owns a cheap Timeline clone. Reuse it with a new Path or
/// smoothing amount; old plans keep their own runs and radii after edits.
#[derive(Clone)]
pub struct Continuity {
    timeline: Timeline,
    by_index: Arc<[usize]>,
    runs: Arc<[Run]>,
    duration: f64,
}
impl Continuity {
    pub fn new(timeline: &Timeline) -> Self {
        let clips = timeline.clips();
        let mut by_index = vec![0; clips.len()];
        let mut runs = vec![];
        let mut first = 0;
        let mut duration = 0.;
        while first < clips.len() {
            let mut clip = clips[first];
            let mut end = first + 1;
            while end < clips.len()
                && clip.speed == clips[end].speed
                && (clips[end - 1].out - clips[end].input).abs() < 1e-6
            {
                end += 1;
            }
            clip.out = clips[end - 1].out;
            by_index[first..end].fill(runs.len());
            runs.push(Run {
                start: duration,
                clip,
            });
            duration += clip.duration();
            first = end;
        }
        Self {
            timeline: timeline.clone(),
            by_index: by_index.into(),
            runs: runs.into(),
            duration,
        }
    }
    pub fn continuous_clip(&self, index: usize) -> Clip {
        self.runs[self.by_index[index]].clip
    }
    pub fn locate(&self, time: f64) -> (Clip, f64) {
        let (i, t) = self.timeline.locate(time);
        (self.continuous_clip(i), t)
    }
    fn run_at(&self, t: f64) -> usize {
        self.runs
            .partition_point(|r| r.start <= t)
            .saturating_sub(1)
    }
}

#[derive(Clone)]
pub struct EditedPointer {
    path: Path,
    continuity: Continuity,
    radius: Arc<[f64]>,
    settings: Settings,
}
impl EditedPointer {
    pub fn from_model(model: &Model, track: &PointerTrack) -> Result<Self, String> {
        Self::new(
            Continuity::new(&model.timeline),
            Path::new(track)?,
            Settings::from_model(model)?,
            model.width,
            model.height,
        )
    }
    pub fn new(
        continuity: Continuity,
        path: Path,
        settings: Settings,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        if !settings.smooth.is_finite() || !settings.press.is_finite() || !settings.sway.is_finite()
        {
            return Err("无效的光标运动设置".into());
        }
        let aspect = height as f64 / width.max(1) as f64;
        let smooth = settings.smooth;
        let runs = &continuity.runs;
        let mut radius = vec![0.; runs.len() + 1];
        for i in 1..runs.len() {
            let a = runs[i - 1].clip;
            let b = runs[i].clip;
            if !path.visible(a.out.next_down()) || !path.visible(b.input) {
                continue;
            }
            let pa = path.position(a.out, smooth, Some(a));
            let pb = path.position(b.input, smooth, Some(b));
            let (x, y) = (pa[0] - pb[0], pa[1] - pb[1]);
            let distance = ((x * x) as f64 + (y * y) as f64 * aspect * aspect).sqrt();
            radius[i] =
                0.085 + 0.065 * smooth as f64 + distance.min(1.35) * (0.23 + 0.12 * smooth as f64);
        }
        for i in 2..runs.len() {
            if radius[i] > 0. {
                radius[i] = radius[i].max(radius[i - 1] - 0.8 * runs[i - 1].clip.duration());
            }
        }
        for i in (1..runs.len() - 1).rev() {
            if radius[i] > 0. {
                radius[i] = radius[i].max(radius[i + 1] - 0.8 * runs[i].clip.duration());
            }
        }
        Ok(Self {
            path,
            continuity,
            radius: radius.into(),
            settings,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn continuity(&self) -> &Continuity {
        &self.continuity
    }

    fn position_at(&self, time: f64) -> Point {
        let runs = &self.continuity.runs;
        let mut first = self.continuity.run_at(time);
        while first > 0 && time < runs[first].start + self.radius[first] {
            first -= 1;
        }
        let mut sum = [0.; 2];
        let mut remaining = 1.;
        for i in first..runs.len() {
            let Run { start, clip } = runs[i];
            let len = clip.duration();
            let next = if i + 1 < runs.len() && self.radius[i + 1] > 0. {
                blend(0.5 + (time - runs[i + 1].start) / (2. * self.radius[i + 1]))
            } else {
                0.
            };
            let weight = remaining - next;
            let t = time - start;
            let local = if t < len * 0.5 {
                soft_start(t, (len * 0.5).min(self.radius[i] * 0.52))
            } else {
                len - soft_start(len - t, (len * 0.5).min(self.radius[i + 1] * 0.52))
            };
            let p = self.path.position(
                clip.input + local * clip.speed,
                self.settings.smooth,
                Some(clip),
            );
            for j in 0..2 {
                sum[j] += weight * p[j] as f64;
            }
            if next <= 0. {
                break;
            }
            remaining = next;
        }
        sum.map(|x| x as f32)
    }
    pub fn position(&self, time: f64) -> Point {
        self.position_at(time.clamp(0., self.continuity.duration))
    }
    fn source_time(&self, time: f64) -> f64 {
        let run = self.continuity.runs[self.continuity.run_at(time)];
        run.clip
            .out
            .next_down()
            .min(run.clip.input + (time - run.start) * run.clip.speed)
    }
    pub fn visible_position(&self, time: f64) -> Option<(Point, f64)> {
        if time < 0. || time >= self.continuity.duration {
            return None;
        }
        let t = self.source_time(time);
        self.path.visible(t).then(|| (self.position_at(time), t))
    }
    pub fn scale(&self, time: f64) -> f32 {
        let (clip, t) = self.continuity.locate(time);
        self.scale_at_source(t, clip)
    }
    /// Evaluate the same gesture at each source-time exposure sample.
    pub fn scale_at_source(&self, t: f64, clip: Clip) -> f32 {
        self.path.scale_with_release(
            t,
            self.settings.press,
            clip,
            self.settings.press_duration_ms,
            self.settings.drag_release_scale,
        )
    }
    pub fn velocity(&self, time: f64, window: f64, trailing: bool) -> Point {
        let a = (time - window * if trailing { 1. } else { 0.5 }).max(0.);
        let b = self
            .continuity
            .duration
            .min(if trailing { time } else { time + window * 0.5 });
        if b - a < 1e-6
            || !self.path.visible(self.source_time(a))
            || !self.path.visible(self.source_time(b))
        {
            return [0.; 2];
        }
        let (p, q) = (self.position_at(a), self.position_at(b));
        std::array::from_fn(|i| ((q[i] - p[i]) as f64 / (b - a)) as f32)
    }
    /// Frame dimensions in output pixels, crop dimensions in source fractions.
    pub fn tilt(&self, time: f64, frame: Point, crop: Point) -> f32 {
        if self.settings.sway <= 0. {
            return 0.;
        }
        let v = self.velocity(time, 0.062 + 0.087 * self.settings.smooth as f64, true);
        let unit = frame[0] / 1920.;
        let x = frame[0] / crop[0] / unit * v[0];
        let y = frame[1] / crop[1] / unit * v[1];
        let angle = (x + 0.48 * y) / (1250. * 1250. + x * x + y * y).sqrt();
        angle * 23. * self.settings.sway.clamp(0., MAX_SWAY)
    }
    pub fn follow(&self, time: f64, speed: f32) -> Option<Point> {
        let tau = 0.085 / speed.clamp(0.35, 3.) as f64;
        let mut sum = [0.; 2];
        let mut total = 0.;
        for i in 0..32 {
            let age = (i as f64 + 0.5) * 0.1875;
            let at = (time - tau * age).max(0.);
            if !self.path.visible(self.source_time(at)) {
                continue;
            }
            let p = self.position_at(at);
            let w = (-age).exp();
            for j in 0..2 {
                sum[j] += p[j] as f64 * w;
            }
            total += w;
        }
        (total > 0.).then(|| sum.map(|v| (v / total) as f32))
    }
}

fn blend(u: f64) -> f64 {
    const R: f64 = 0.34;
    if u <= 0. {
        return 0.;
    }
    if u >= 1. {
        return 1.;
    }
    if u > 0.5 {
        return 1. - blend(1. - u);
    }
    if u >= R {
        return (u - R / 2.) / (1. - R);
    }
    let f = u / R;
    R * f * f * f * (1. - 0.5 * f) / (1. - R)
}
fn soft_start(t: f64, width: f64) -> f64 {
    if t >= width {
        return t;
    }
    if t <= -width {
        return 0.;
    }
    let f = 0.5 * (t / width + 1.);
    width * f * f * f * (2. - f)
}
