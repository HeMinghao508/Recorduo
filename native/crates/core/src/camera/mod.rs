//! Immutable, seekable camera motion. Input borrows a validated timestamp stream;
//! compiled cameras own only sparse plans and can outlive the input snapshot.
mod focus;
mod model;
mod suggestions;
mod zoom;

use crate::{
    clock::Timeline,
    motion::{Motion, Timing, Tuning},
};
use focus::Path;
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::Arc;
use zoom::Curve;

pub type Point = [f32; 2];

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl Default for Rect {
    fn default() -> Self {
        Self {
            left: 0.,
            top: 0.,
            right: 1.,
            bottom: 1.,
        }
    }
}
impl Rect {
    pub fn width(self) -> f32 {
        self.right - self.left
    }
    pub fn height(self) -> f32 {
        self.bottom - self.top
    }
    pub fn contains(self, [x, y]: Point) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    fn normalize(self, [x, y]: Point) -> Point {
        [
            (x - self.left) / self.width(),
            (y - self.top) / self.height(),
        ]
    }
    pub fn valid(self) -> bool {
        self.left >= 0.
            && self.right <= 1.
            && self.top >= 0.
            && self.bottom <= 1.
            && self.width() > 0.
            && self.height() > 0.
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub scale: f32,
    pub offset: Point,
    pub webcam_progress: f32,
    pub frame: Rect,
    pub crop: Rect,
}
impl Pose {
    pub fn to_scene(self, screen: Point) -> Point {
        std::array::from_fn(|i| (screen[i] - self.offset[i]) / self.scale)
    }
    pub fn to_screen(self, scene: Point) -> Point {
        std::array::from_fn(|i| scene[i] * self.scale + self.offset[i])
    }
    pub fn to_source(self, screen: Point) -> Point {
        let [x, y] = self.frame.normalize(self.to_scene(screen));
        [
            self.crop.left + x.clamp(0., 1.) * self.crop.width(),
            self.crop.top + y.clamp(0., 1.) * self.crop.height(),
        ]
    }
}

fn deserialize_motion<'de, D: Deserializer<'de>>(d: D) -> Result<Motion, D::Error> {
    Ok(Motion::from(i64::deserialize(d)?))
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub blur: f32,
    pub connect: bool,
    pub safe_area: f32,
    #[serde(deserialize_with = "deserialize_motion")]
    pub motion: Motion,
    pub tuning: Option<Tuning>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            blur: 2.,
            connect: true,
            safe_area: 0.5,
            motion: Motion::Smooth,
            tuning: None,
        }
    }
}
impl Settings {
    fn active(self) -> Tuning {
        self.tuning.unwrap_or_default().active()
    }
    pub fn tracking(self) -> f32 {
        self.active().tracking * self.motion.profile().tracking
    }
    pub fn area(self) -> f32 {
        self.active()
            .safe_area
            .unwrap_or(self.safe_area)
            .clamp(0.1, 0.92)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ZoomClip {
    pub start: f64,
    pub end: f64,
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    pub follow: bool,
    pub transition: f32,
    pub exit_transition: Option<f64>,
}
impl Default for ZoomClip {
    fn default() -> Self {
        Self {
            start: 0.,
            end: 0.,
            scale: 1.8,
            x: 0.5,
            y: 0.5,
            follow: true,
            transition: Timing::default().enter,
            exit_transition: None,
        }
    }
}
impl ZoomClip {
    pub fn with_timing(self, entering: bool, seconds: f64, s: Settings) -> Self {
        let timing = Timing {
            enter: self.transition,
            exit: self.exit_transition,
        }
        .pin(entering, seconds, s.motion, s.active());
        Self {
            transition: timing.enter,
            exit_transition: timing.exit,
            ..self
        }
    }
    pub fn use_preset_timing(self) -> Self {
        Self {
            transition: Timing::default().enter,
            exit_transition: None,
            ..self
        }
    }
    pub fn timing(self, s: Settings) -> (f64, f64) {
        Timing {
            enter: self.transition,
            exit: self.exit_transition,
        }
        .seconds(s.motion, s.active())
    }
    fn valid(self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && self.start >= 0.
            && self.scale.is_finite()
            && self.scale > 0.
            && self.transition.is_finite()
            && self.x.is_finite()
            && self.y.is_finite()
            && self.exit_transition.is_none_or(|x| x.is_finite() && x > 0.)
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Text,
    Hidden,
    #[serde(other)]
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Sample {
    pub time: f64,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub shape: Shape,
    #[serde(default)]
    pub down: bool,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Click {
    pub time: f64,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub button: i32,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TypingPoint {
    pub time: f64,
    pub x: Option<f32>,
    pub y: Option<f32>,
}
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Key {
    pub time: f64,
}

/// Read-only projection of sidecar data. Key labels and PNGs never enter this module.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PointerTrack {
    pub samples: Vec<Sample>,
    pub clicks: Vec<Click>,
    pub keys: Vec<Key>,
    pub taps: Vec<f64>,
    pub typing: Option<Vec<TypingPoint>>,
}

impl PointerTrack {
    fn valid(&self) -> bool {
        fn ordered(times: impl Iterator<Item = f64>) -> bool {
            let mut last = 0.;
            for time in times {
                if !time.is_finite() || time < last {
                    return false;
                }
                last = time;
            }
            true
        }
        let xy = |x: f32, y: f32| (0.0..=1.).contains(&x) && (0.0..=1.).contains(&y);
        ordered(self.samples.iter().map(|v| v.time))
            && ordered(self.clicks.iter().map(|v| v.time))
            && ordered(self.keys.iter().map(|v| v.time))
            && ordered(self.taps.iter().copied())
            && self.samples.iter().all(|s| xy(s.x, s.y))
            && self.clicks.iter().all(|s| xy(s.x, s.y))
            && self.typing.as_ref().is_none_or(|v| {
                ordered(v.iter().map(|p| p.time))
                    && v.iter().all(|p| match (p.x, p.y) {
                        (None, None) => true,
                        (Some(x), Some(y)) => xy(x, y),
                        _ => false,
                    })
            })
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TypingFocus {
    pub time: f64,
    pub until: f64,
    pub position: Point,
}

pub struct Input<'a> {
    timeline: &'a Timeline,
    pointer: &'a PointerTrack,
    crop: Rect,
    typing: Vec<TypingFocus>,
}

impl<'a> Input<'a> {
    pub fn new(
        timeline: &'a Timeline,
        pointer: &'a PointerTrack,
        crop: Rect,
    ) -> Result<Self, String> {
        if !crop.valid() || !pointer.valid() {
            return Err("Invalid camera crop or pointer track".into());
        }
        Ok(Self {
            timeline,
            pointer,
            crop,
            typing: suggestions::typing(timeline, pointer, crop)?,
        })
    }
    pub fn typing(&self) -> &[TypingFocus] {
        &self.typing
    }
    pub fn compile(&self, zooms: &[ZoomClip], settings: Settings) -> Result<Camera, String> {
        if !settings.area().is_finite() || zooms.iter().any(|z| !z.valid()) {
            return Err("Invalid camera settings or zoom".into());
        }
        let lenses = zoom::resolve(zooms, settings.connect);
        let curve = Curve::build(
            &lenses,
            settings,
            self.timeline.duration(),
            self.typing.last().copied(),
        );
        let paths = lenses
            .iter()
            .map(|&z| Path::new(self, z, settings))
            .collect();
        Ok(Camera {
            settings,
            crop: self.crop,
            curve,
            lenses: lenses.into(),
            paths,
            duration: self.timeline.duration(),
            last_key: self.typing.last().copied(),
        })
    }
}

pub struct Camera {
    settings: Settings,
    crop: Rect,
    curve: Curve,
    lenses: Arc<[ZoomClip]>,
    paths: Arc<[Path]>,
    duration: f64,
    last_key: Option<TypingFocus>,
}
impl Camera {
    pub fn lenses(&self) -> &[ZoomClip] {
        &self.lenses
    }

    /// A pure timing/spring change must not replay the pointer recording.
    /// A different connection mode, speed or area requires Input::compile.
    pub fn retime(&self, settings: Settings) -> Option<Self> {
        if settings.connect != self.settings.connect
            || settings.tracking() != self.settings.tracking()
            || settings.area() != self.settings.area()
        {
            return None;
        }
        let curve = Curve::build(&self.lenses, settings, self.duration, self.last_key);
        Some(Self {
            settings,
            curve,
            lenses: self.lenses.clone(),
            paths: self.paths.clone(),
            duration: self.duration,
            last_key: self.last_key,
            crop: self.crop,
        })
    }

    /// Frame is the fitted video rectangle in normalized unzoomed canvas space.
    pub fn at(&self, time: f64, frame: Rect) -> Pose {
        let mut pose = [0f32; 3];
        let mut inset = 0.;
        self.curve.weights(time, |i, weight| {
            let movement = self.paths[i].at(time);
            for j in 0..3 {
                pose[j] += movement[j] * weight;
            }
            inset += (movement[0] * 4.).min(1.) * weight;
        });
        let gain = pose[0].clamp(0., 9.);
        let bound = gain * 0.5;
        Pose {
            scale: 1. + gain,
            offset: [
                pose[1].clamp(-bound, bound) * frame.width() - bound,
                pose[2].clamp(-bound, bound) * frame.height() - bound,
            ],
            webcam_progress: inset.clamp(0., 1.),
            frame,
            crop: self.crop,
        }
    }
}
