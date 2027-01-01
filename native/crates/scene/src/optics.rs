//! Stateless evaluation of the lens stops on the edited clock, including the
//! exact shutter crossing a group boundary. Only the join key is rounded.
use mio_core::{
    camera::{Point, PointerTrack, Pose},
    cursor::EditedPointer,
    model::{Cue, Model},
};
use mio_gpu::FrameSize;
use serde_json::Value;
use std::collections::HashMap;
fn ease(x: f64) -> f32 {
    let t = x.clamp(0., 1.) as f32;
    t * t * (3. - 2. * t)
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1. - t) + b * t
}
fn length([x, y]: Point) -> f32 {
    (x * x + y * y).sqrt()
}
fn number(v: &Value, k: &str, d: f32) -> f32 {
    v[k].as_f64().map_or(d, |n| n as f32)
}
fn flag(v: &Value, k: &str, d: bool) -> bool {
    v[k].as_bool().unwrap_or(d)
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glass {
    zoom: f32,
    bend: f32,
    shadow: f32,
    follow: bool,
}
#[derive(Clone, Copy, Debug)]
struct Stop {
    start: f64,
    point: Point,
    width: f32,
    glass: Glass,
    group: usize,
    prev: Option<usize>,
    next: Option<usize>,
}
impl Stop {
    fn from(c: &Cue) -> Self {
        let v = &c.detail;
        let g = &v["Loupe"];
        Self {
            start: c.start,
            point: [number(v, "X", 0.5), number(v, "Y", 0.5)],
            width: number(v, "Width", 0.25),
            glass: Glass {
                zoom: number(g, "Zoom", 2.),
                bend: number(g, "Refraction", 0.72),
                shadow: number(g, "Shadow", 0.48),
                follow: flag(g, "Follow", false),
            },
            group: 0,
            prev: None,
            next: None,
        }
    }
    fn breath(&self, group: f64, t: f64, next: Option<f64>, amount: f32) -> f32 {
        let delay = if self.prev.is_none() { 0.10 } else { 0.28 };
        let mut w = amount * ease((t - self.start - delay) / 0.45);
        if let Some(n) = next {
            w *= ease((n - t) / 0.50)
        }
        if w <= 0. {
            return 1.;
        }
        let phase = (t - group) / 1.2;
        let seed = (group * 1000.).round_ties_even() as u64 as u32;
        let extreme = |i: i64| {
            let x = seed
                .wrapping_add(i as u32)
                .wrapping_add(1)
                .wrapping_mul(0x9E3779B9);
            let mut b = (x ^ (x >> 16)).wrapping_mul(0x85EBCA6B);
            b ^= b >> 13;
            let off = 0.32 * (b & 65535) as f64 / 65535.;
            let d = 0.004 + 0.003 * (b >> 16) as f32 / 65535.;
            (i as f64 + off, if i & 1 == 0 { d } else { -d })
        };
        let i = phase.floor() as i64;
        let pivot = extreme(i);
        let (a, b) = if phase < pivot.0 {
            (extreme(i - 1), pivot)
        } else {
            (pivot, extreme(i + 1))
        };
        1. + w * mix(a.1, b.1, ease((phase - a.0) / (b.0 - a.0)))
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Lens {
    pub center: Point,
    pub radius: f32,
    pub zoom: f32,
    pub bend: f32,
    pub shadow: f32,
    pub amount: f32,
}
impl Lens {
    fn glide(a: Self, b: Self, u: f32) -> Self {
        let travel = length([b.center[0] - a.center[0], b.center[1] - a.center[1]])
            / (a.radius + b.radius).max(1.);
        let d = ease(((travel - 0.35) / 0.52) as f64);
        let zoom = mix(a.zoom, b.zoom, u);
        let pull = d * u * (1. - u) * (1.16 + 1.91 * u * u);
        let size = u + d * u * (1. - u) * (0.07 + 0.14 * u);
        Self {
            center: std::array::from_fn(|i| mix(a.center[i], b.center[i], u)),
            radius: mix(a.radius, b.radius, size),
            zoom: zoom - (zoom - 1.) * pull,
            bend: mix(a.bend, b.bend, u),
            shadow: mix(a.shadow, b.shadow, u),
            amount: 1.,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    pub lens: Lens,
    pub drift: Point,
    pub expansion: f32,
}
impl Sweep {
    pub fn travel(self) -> f32 {
        length(self.drift) + self.expansion.abs() * self.lens.radius
    }
    pub fn power(self) -> f32 {
        1. / self.lens.zoom - self.expansion
    }
}
const SETTLE: f64 = 0.65;
fn response(age: f64, ramp: f64, p: f64, decay: f64) -> f32 {
    if age <= 0. {
        return 0.;
    }
    if age >= SETTLE {
        return 1.;
    }
    let offset = ramp * (1. - 1. / p);
    let t = if age < ramp {
        ramp / p * (age / ramp).powf(p)
    } else {
        age - offset
    };
    ((1. - (-decay * t).exp()) / (1. - (-decay * (SETTLE - offset)).exp())) as f32
}
fn power(age: f64, zoom: f32) -> f32 {
    let d = ease((zoom - 2.) as f64) as f64;
    response(age, 0.104 + 0.024 * d, 2. - 0.17 * d, 11.8 + 1.3 * d)
}
fn position(age: f64, a: &Stop, b: &Stop, aspect: f64) -> f32 {
    let dx = (a.point[0] - b.point[0]) as f64;
    let dy = (a.point[1] - b.point[1]) as f64 / aspect;
    let span = (dx * dx + dy * dy).sqrt() / ((a.width + b.width) as f64 * 0.5).max(0.001);
    let d = ease((span - 0.3) / 0.55) as f64;
    response(age, 0.104 + 0.0153 * d, 2.01 - 0.195 * d, 11.8 + 0.92 * d)
}
fn join(t: f64) -> i64 {
    (t * 1_000_000.).round_ties_even() as i64
}
pub struct Track {
    input: Option<EditedPointer>,
    aspect: f64,
    indices: HashMap<usize, usize>,
    stops: Vec<Stop>,
    groups: Vec<(f64, f64)>,
}
impl Track {
    pub fn new(m: &Model, p: &PointerTrack) -> Result<Self, String> {
        let mut out = Self {
            input: None,
            aspect: m.metadata["Scene"]["Aspect"]
                .as_f64()
                .filter(|a| *a > 0.)
                .unwrap_or(m.width as f64 / m.height as f64),
            indices: Default::default(),
            stops: vec![],
            groups: vec![],
        };
        let mut ends: HashMap<i64, usize> = HashMap::new();
        let mut order = vec![];
        let mut follow = false;
        for (i, c) in m.visual[2].iter().enumerate() {
            if c.detail["Kind"] == "loupe" {
                if flag(&c.detail, "Animate", true) {
                    order.push((i, c))
                }
                follow |= flag(&c.detail["Loupe"], "Follow", false);
            }
            if c.detail["Kind"] == "spotlight" && !c.detail["Spot"].is_null() {
                follow |= flag(&c.detail["Spot"], "Follow", true)
            }
        }
        if follow && !p.samples.is_empty() {
            out.input = Some(EditedPointer::from_model(m, p)?)
        }
        order.sort_by(|(_, a), (_, b)| a.start.total_cmp(&b.start));
        for (i, c) in order {
            let mut s = Stop::from(c);
            let mut id = out.stops.len();
            if let Some(prev) = ends.remove(&join(c.start)) {
                let last = &mut out.stops[prev];
                s.group = last.group;
                if last.point == s.point && last.width == s.width && last.glass == s.glass {
                    id = prev
                } else {
                    last.next = Some(id);
                    s.prev = Some(prev)
                }
            } else {
                s.group = out.groups.len();
                out.groups.push((s.start, c.end));
            }
            if id == out.stops.len() {
                out.stops.push(s)
            }
            out.groups[s.group].1 = c.end;
            ends.insert(join(c.end), id);
            out.indices.insert(i, id);
        }
        Ok(out)
    }
    fn center(
        &self,
        authored: Point,
        t: f64,
        pose: Pose,
        size: FrameSize,
        follow: Option<f32>,
    ) -> Point {
        let p = if let Some([x, y]) = follow.and_then(|s| self.input.as_ref()?.follow(t, s)) {
            let (f, c) = (pose.frame, pose.crop);
            [
                (f.left + (x - c.left) * f.width() / c.width()).clamp(f.left, f.right),
                (f.top + (y - c.top) * f.height() / c.height()).clamp(f.top, f.bottom),
            ]
        } else {
            authored
        };
        let [x, y] = pose.to_screen(p);
        [x * size.width() as f32, y * size.height() as f32]
    }
    pub fn at(&self, i: usize, c: &Cue, mut t: f64, pose: Pose, size: FrameSize) -> Lens {
        let stop_at = |s: &Stop, time: f64| Lens {
            center: self.center(s.point, time, pose, size, s.glass.follow.then_some(1.65)),
            radius: 0.5 * s.width * size.width() as f32 * pose.scale,
            zoom: s.glass.zoom,
            bend: s.glass.bend,
            shadow: s.glass.shadow,
            amount: 1.,
        };
        let Some(&id) = self.indices.get(&i) else {
            return stop_at(&Stop::from(c), t);
        };
        let mut current = &self.stops[id];
        let (a, b) = self.groups[current.group];
        t = t.clamp(a, b);
        while t < current.start
            && let Some(prev) = current.prev
        {
            current = &self.stops[prev]
        }
        while let Some(next) = current.next
            && t >= self.stops[next].start
        {
            current = &self.stops[next]
        }
        let mut point = Lens::default();
        let mut covered = 0.;
        let mut item = Some(current);
        while let Some(s) = item
            && covered < 1.
        {
            item = s.prev.map(|prev| &self.stops[prev]);
            let u = item.map_or(1., |prev| position(t - s.start, prev, s, self.aspect));
            let w = (1. - covered) * u;
            if w <= 0. {
                continue;
            }
            let here = stop_at(s, t);
            point = if covered == 0. {
                here
            } else {
                Lens::glide(here, point, covered / (covered + w))
            };
            covered += w;
        }
        let release = SETTLE.min((b - a) * 0.5);
        let mut amount = power(t - a, point.zoom);
        if release > 0. && b - t < release {
            amount *= 1. - power(SETTLE * (1. - (b - t) / release), point.zoom)
        }
        point.radius *= current.breath(a, t, current.next.map(|n| self.stops[n].start), amount);
        point.zoom = mix(1., point.zoom, amount);
        point.bend *= amount;
        point.shadow *= amount;
        point.amount = amount;
        point
    }
    pub fn sweep(
        &self,
        i: usize,
        c: &Cue,
        t: f64,
        pose: Pose,
        size: FrameSize,
        blur: f32,
    ) -> Option<Sweep> {
        let lens = self.at(i, c, t, pose, size);
        let [x, y] = lens.center;
        let r = lens.radius;
        if lens.amount <= 0.
            || r < 0.5
            || x + r < 0.
            || x - r > size.width() as f32
            || y + r < 0.
            || y - r > size.height() as f32
        {
            return None;
        }
        let shutter = blur.clamp(0., 5.) as f64 / 120.;
        let old = if shutter == 0. {
            lens
        } else {
            self.at(i, c, t - shutter, pose, size)
        };
        let expansion = 0.5 / lens.zoom - 0.5 / old.zoom;
        let scale = 0.5 * (1. - 1. / old.zoom);
        Some(Sweep {
            lens,
            drift: std::array::from_fn(|k| (lens.center[k] - old.center[k]) * scale),
            expansion,
        })
    }
    pub fn spot(&self, c: &Cue, t: f64, pose: Pose, size: FrameSize) -> Spot {
        let v = &c.detail;
        let s = &v["Spot"];
        let amount = if flag(v, "Animate", true) {
            let k = ((c.end - c.start) / 0.65).min(1.);
            let u = (((t - c.start) / 0.35).min((c.end - t) / 0.30) / k).clamp(0., 1.) as f32;
            u * u * u * (10. + u * (6. * u - 15.))
        } else {
            1.
        };
        let shape = s["Shape"]
            .as_str()
            .unwrap_or(if s.is_null() { "rect" } else { "circle" });
        let center = self.center(
            [number(v, "X", 0.5), number(v, "Y", 0.5)],
            t,
            pose,
            size,
            flag(s, "Follow", !s.is_null()).then_some(number(s, "Speed", 1.)),
        );
        let grow = (0.4 + 0.1 * amount) * pose.scale;
        let rx = number(v, "Width", 0.25).clamp(0.001, 1.) * size.width() as f32 * grow;
        let ry = if shape == "circle" {
            rx
        } else {
            number(v, "Height", 0.18).clamp(0.001, 1.) * size.height() as f32 * grow
        };
        Spot {
            center,
            radii: [rx, ry],
            rect: shape == "rect",
            amount,
            alpha: (255. * amount * number(s, "Darkness", 0.7).clamp(0., 1.)) as u8,
            feather: number(s, "Feather", 0.22).clamp(0., 0.95),
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq)] pub struct Spot {
    pub center: Point,
    pub radii: Point,
    pub rect: bool,
    pub amount: f32,
    pub alpha: u8,
    pub feather: f32,
}

