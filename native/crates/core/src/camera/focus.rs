use super::{Input, Point, Rect, Sample, Settings, Shape, ZoomClip, suggestions::LEAD_IN};
use crate::motion::{Motion, Response, Tuning};
use std::sync::{Arc, LazyLock};

static PAN: LazyLock<Arc<Response>> =
    LazyLock::new(|| Response::for_camera(Motion::Fast, Tuning::default()));
const GRID: f64 = 1. / 30.;

#[derive(Copy, Clone)]
struct Move {
    start: f64,
    center: Point,
}

pub(super) struct Path {
    moves: Vec<Move>,
    scale: f32,
    rate: f32,
}

impl Path {
    pub fn new(input: &Input<'_>, lens: ZoomClip, settings: Settings) -> Self {
        let scale = lens.scale.clamp(1., 10.);
        let half = 0.5 / scale;
        let home = input
            .crop
            .normalize([lens.x, lens.y])
            .map(|x| x.clamp(half, 1. - half));
        let path = Self {
            moves: vec![Move {
                start: lens.start,
                center: home,
            }],
            scale,
            rate: settings.tracking(),
        };
        if !lens.follow || scale <= 1. || lens.start >= input.timeline.duration() {
            return path;
        }
        let rate = path.rate as f64;
        let mut builder = Builder {
            path,
            half,
            crop: input.crop,
            radius: half * settings.area(),
            landing: 0.25_f64.min(0.36 / rate),
            cruise: 0.4_f64.min(0.18 / rate - GRID * 0.5),
            floor: lens.start,
            opening: true,
            departure: f64::NEG_INFINITY,
            changed: f64::NEG_INFINITY,
            held_until: f64::NEG_INFINITY,
            parked: None,
        };
        builder.read(input, lens);
        builder.path
    }

    fn center(&self, count: usize, time: f64) -> Point {
        let mut center = self.moves[count - 1].center;
        for i in (1..count).rev() {
            let phase = (time - self.moves[i].start) * self.rate as f64;
            if phase >= 1. {
                break;
            }
            let residual = 1. - PAN.at(phase);
            for (axis, position) in center.iter_mut().enumerate() {
                *position +=
                    (self.moves[i - 1].center[axis] - self.moves[i].center[axis]) * residual;
            }
        }
        center
    }
    pub fn at(&self, time: f64) -> [f32; 3] {
        let n = self.moves.partition_point(|m| m.start <= time).max(1);
        let [x, y] = self.center(n, time);
        [
            self.scale - 1.,
            (0.5 - x) * self.scale,
            (0.5 - y) * self.scale,
        ]
    }
}

struct Builder {
    path: Path,
    crop: Rect,
    half: f32,
    radius: f32,
    landing: f64,
    cruise: f64,
    floor: f64,
    opening: bool,
    departure: f64,
    changed: f64,
    held_until: f64,
    parked: Option<Point>,
}
fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs())
}

impl Builder {
    fn reset(&mut self, time: f64) {
        self.opening = false;
        self.departure = f64::NEG_INFINITY;
        self.changed = f64::NEG_INFINITY;
        self.floor = time;
    }

    fn commit(&mut self, start: f64, center: Point) {
        let v = &mut self.path.moves;
        if v.len() > 1 && start - v.last().unwrap().start < 1. / 240. {
            v.pop();
        }
        v.push(Move { start, center });
    }

    fn observe(&mut self, time: f64, position: Point, click: bool) {
        if self.floor == f64::INFINITY {
            self.reset(time);
        }
        if !self.crop.contains(position) {
            self.reset(f64::INFINITY);
            return;
        }
        let point = self.crop.normalize(position);
        let aim = point.map(|x| x.clamp(self.half, 1. - self.half));
        if click && self.opening && time <= self.path.moves[0].start + LEAD_IN + 1e-8 {
            self.path.moves.truncate(1);
            self.path.moves[0].center = aim;
            self.reset(time);
            return;
        }
        let last = *self.path.moves.last().unwrap();
        let origin = last.center;
        let outside =
            (0..2).any(|i| aim[i] != origin[i] && (point[i] - origin[i]).abs() > self.radius);
        let moving = time <= self.departure + self.landing
            || time - self.changed <= if outside { 0.32 } else { 0.12 };
        let displaced = distance(aim, origin) > 0.005 * self.half;
        if click && distance(point, self.path.center(self.path.moves.len(), time)) > self.half {
            let start = self
                .floor
                .max(time - 0.65_f64.min(0.45 / self.path.rate as f64));
            while self.path.moves.len() > 1 && self.path.moves.last().unwrap().start >= start {
                self.path.moves.pop();
            }
            self.commit(start, aim);
            self.reset(time);
            return;
        }
        if moving && displaced {
            let u = ((time - self.departure - self.landing) / 0.4).clamp(0., 1.) as f32;
            let blend = (u * u * (3. - 2. * u)) as f64;
            let start = time - (self.landing + (self.cruise - self.landing) * blend);
            if start < last.start + GRID {
                self.path.moves.last_mut().unwrap().center = aim;
            } else {
                self.path.moves.push(Move { start, center: aim });
            }
            self.changed = time;
        } else if outside {
            self.departure = time;
            self.changed = time;
            self.commit(time, aim);
        }
        if click {
            self.reset(time);
        }
    }

    fn pointer(&mut self, time: f64, s: Sample) {
        let point = [s.x, s.y];
        if time <= self.held_until {
            self.parked = Some(point);
            return;
        }
        if self.parked == Some(point) {
            return;
        }
        self.parked = None;
        if s.shape == Shape::Hidden {
            self.reset(f64::INFINITY);
        } else {
            self.observe(time, point, false);
        }
    }

    fn read(&mut self, input: &Input<'_>, lens: ZoomClip) {
        let keys = &input.typing;
        let samples = &input.pointer.samples;
        let clicks = &input.pointer.clicks;
        let mut key = keys.partition_point(|k| k.time <= lens.start);
        let active = key > 0 && keys[key - 1].until > lens.start;
        if active {
            key -= 1;
        }
        if let Some(k) = keys.get(key)
            && k.time < lens.end
            && (active || k.position == [lens.x, lens.y])
        {
            self.held_until = lens.start.max(k.time);
        }
        let clips = input.timeline.clips();
        let first = input.timeline.locate(lens.start).0;
        for i in first..clips.len() {
            let clip = clips[i];
            let offset = input.timeline.start_of(i as isize);
            if offset >= lens.end {
                break;
            }
            let start = offset.max(lens.start);
            let end = lens.end.min(input.timeline.start_of(i as isize + 1));
            let lo = clip.input + (start - offset) * clip.speed;
            let hi = clip.out.min(clip.input + (lens.end - offset) * clip.speed);
            let mut s = samples.partition_point(|p| p.time < lo);
            let mut c = clicks.partition_point(|p| p.time < lo);
            if i == first || (clips[i - 1].out - clip.input).abs() > 0.000001 {
                if i != first {
                    self.reset(start);
                    self.parked = None;
                    self.held_until = f64::NEG_INFINITY;
                }
                if s > 0
                    && (s == samples.len() || samples[s].time > lo)
                    && samples[s - 1].shape != Shape::Hidden
                {
                    self.pointer(start, samples[s - 1]);
                }
            }
            // Merge the three streams without resampling. At equal timestamps,
            // a real click consumes a coincident motion sample.
            loop {
                let motion = samples.get(s).map_or(f64::INFINITY, |p| p.time);
                let press = clicks.get(c).map_or(f64::INFINITY, |p| p.time);
                let next = motion.min(press);
                let time = offset + (next - clip.input) / clip.speed;
                if let Some(k) = keys.get(key)
                    && k.time < end
                    && (next >= hi || k.time < time || k.time == time && motion < press)
                {
                    let stamp = start.max(k.time);
                    self.observe(stamp, k.position, stamp >= self.held_until);
                    self.floor = stamp;
                    self.held_until = k.until;
                    key += 1;
                    continue;
                }
                if next >= hi {
                    break;
                }
                if press <= motion {
                    self.held_until = f64::NEG_INFINITY;
                    self.parked = None;
                    self.observe(time, [clicks[c].x, clicks[c].y], true);
                    c += 1;
                    if motion == press {
                        s += 1;
                    }
                } else {
                    self.pointer(time, samples[s]);
                    s += 1;
                }
            }
        }
    }
}
