//! ZoomResponse and zoom timing, matching the f64 integration and f32 table in Recorduo.
use serde::Deserialize;
use std::sync::{Arc, LazyLock, OnceLock};
pub const STEPS: usize = 2048;
pub const DEFAULT_TRANSITION: f32 = 1.522575;
#[derive(Debug, PartialEq, Clone, Copy, Default)]
#[repr(i32)]
pub enum Motion {
    #[default]
    Smooth = 0,
    LegacySmooth = 1,
    Responsive = 2,
    Fast = 3,
}
impl From<i64> for Motion {
    fn from(n: i64) -> Self {
        match n {
            1 => Self::LegacySmooth,
            2 => Self::Responsive,
            3 => Self::Fast,
            _ => Self::Smooth,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Profile {
    pub duration: f64,
    pub tracking: f32,
    pub area: f32,
    pub smooth: f32,
    pub sway: f32,
    pub blur: f32,
}
impl Motion {
    pub const MENU: [Self; 3] = [Self::Fast, Self::Smooth, Self::Responsive];
    pub fn profile(self) -> Profile {
        let (duration, tracking, area, smooth, sway, blur) = match self {
            Self::Smooth => (1., 1., 0.50, 0.63, 0.28, 0.47),
            Self::LegacySmooth => (1.22, 0.78, 0.44, 0.93, 0.17, 0.66),
            Self::Responsive => (0.72, 1.38, 0.32, 0.37, 0.54, 0.33),
            Self::Fast => (1. / DEFAULT_TRANSITION as f64, 1., 0.48, 0.55, 0.32, 0.44),
        };
        Profile {
            duration,
            tracking,
            area,
            smooth,
            sway,
            blur,
        }
    }
}
#[derive(Debug, Copy, Clone, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Spring {
    pub mass: f64,
    pub stiffness: f64,
    pub damping: f64,
}
impl Default for Spring {
    fn default() -> Self {
        Self {
            mass: 1.,
            stiffness: 100.,
            damping: 21.,
        }
    }
}
impl Spring {
    pub fn valid(self) -> bool {
        (0.25..=4.).contains(&self.mass)
            && (25.0..=400.).contains(&self.stiffness)
            && (2.0..=80.).contains(&self.damping)
    }
    pub fn damping_ratio(self) -> f64 {
        0.5 * self.damping / (self.stiffness * self.mass).sqrt()
    }
}
#[derive(Debug, Copy, Clone, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Tuning {
    pub enabled: bool,
    pub enter_scale: f64,
    pub exit_scale: f64,
    pub tracking: f32,
    pub safe_area: Option<f32>,
    pub connection_gap: f64,
    pub bias: f32,
    pub spring: Option<Spring>,
}
impl Default for Tuning {
    fn default() -> Self {
        Self {
            enabled: false,
            enter_scale: 1.,
            exit_scale: 1.,
            tracking: 1.,
            safe_area: None,
            connection_gap: 1.35,
            bias: 0.,
            spring: None,
        }
    }
}
impl Tuning {
    pub fn active(self) -> Self {
        if !self.enabled
            || !(0.25..=2.5).contains(&self.enter_scale)
            || !(0.25..=2.5).contains(&self.exit_scale)
            || !(0.25..=2.5).contains(&self.tracking)
            || self.safe_area.is_some_and(|v| !(0.1..=0.92).contains(&v))
            || !(0.0..=3.).contains(&self.connection_gap)
            || !(self.bias.abs() <= 0.9)
        {
            return Self::default();
        }
        Self {
            spring: self.spring.filter(|s| s.valid()),
            ..self
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub enter: f32,
    pub exit: Option<f64>,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            enter: DEFAULT_TRANSITION,
            exit: None,
        }
    }
}
impl Timing {
    pub fn seconds(self, mode: Motion, opts: Tuning) -> (f64, f64) {
        let tuning = opts.active();
        let enter = (self.enter as f64
            * if self.exit.is_some() {
                1.
            } else {
                mode.profile().duration
            })
        .max(0.04);
        let leave = self
            .exit
            .unwrap_or(if mode == Motion::Fast {
                enter
            } else {
                enter * 2. / 3.
            })
            .max(0.04);
        if self.exit.is_none() {
            (
                (enter * tuning.enter_scale).max(0.04),
                (leave * tuning.exit_scale).max(0.04),
            )
        } else {
            (enter, leave)
        }
    }
    pub fn pin(self, is_enter: bool, seconds: f64, mode: Motion, tuning: Tuning) -> Self {
        let (enter, exit) = self.seconds(mode, tuning);
        let (orig_enter, orig_exit) = self.seconds(Motion::Smooth, Tuning::default());
        let duration = seconds.clamp(
            0.04,
            5_f64.max(enter).max(exit).max(orig_enter).max(orig_exit),
        );
        if is_enter {
            Self {
                enter: duration as f32,
                exit: Some(exit),
            }
        } else {
            Self {
                enter: enter as f32,
                exit: Some(duration),
            }
        }
    }
}

static DRIVE: LazyLock<[f64; STEPS]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let target = (i as f64 + 0.5) / STEPS as f64;
        let (mut low, mut high) = (0., 1.);
        for _ in 0..20 {
            let u = (low + high) * 0.5;
            if u * (0.48 + u * (0.58 * u - 0.06)) >= target {
                high = u
            } else {
                low = u
            }
        }
        let d = 1. - (low + high) * 0.5;
        1. - d * d * d
    })
});
fn lerp(x: f32, y: f32, u: f32) -> f32 {
    // Match .NET Lerp: round y*u first and combine the remaining product before rounding to f32.
    (x as f64 * (1. - u) as f64 + (y * u) as f64) as f32
}
pub struct Response {
    samples: [f32; STEPS + 1],
    pub half_time: f64,
}
static PRESETS: [OnceLock<Arc<Response>>; 4] = [const { OnceLock::new() }; 4];
impl Response {
    pub fn for_camera(mode: Motion, tuning: Tuning) -> Arc<Self> {
        let t = tuning.active();
        if t.spring.is_none() && t.bias == 0. {
            PRESETS[mode as usize]
                .get_or_init(|| Arc::new(Self::generate(mode, t)))
                .clone()
        } else {
            Arc::new(Self::generate(mode, t))
        }
    }
    pub fn at(&self, phase: f64) -> f32 {
        if phase <= 0. {
            return 0.;
        }
        if phase >= 1. {
            return 1.;
        }
        let offset = STEPS as f64 * phase;
        let i = offset as usize;
        lerp(
            self.samples[i],
            self.samples[i + 1],
            (offset - i as f64) as f32,
        )
    }
    fn generate(mode: Motion, tuning: Tuning) -> Self {
        let mut values = [0f32; STEPS + 1];
        if mode == Motion::Fast && tuning.spring.is_none() {
            let (join, exponent, k) = (0.1444_f64, 2.13, 9.65);
            let shift = join * (1. - 1. / exponent);
            let end = 1. - ((shift - 1.) * k).exp();
            for (i, value) in values.iter_mut().enumerate().skip(1) {
                let t = i as f64 / STEPS as f64;
                let x = if t >= join {
                    t - shift
                } else {
                    (t / join).powf(exponent) * (join / exponent)
                };
                *value = ((1. - (-k * x).exp()) / end) as f32;
            }
        } else {
            let spring = tuning.spring.unwrap_or_default();
            let dt = 1.522575 / STEPS as f64;
            let (mut x, mut v) = (0., 0.);
            for (i, &target) in DRIVE.iter().enumerate() {
                let acceleration = |x: f64, v: f64| {
                    (spring.stiffness * (target - x) - spring.damping * v) / spring.mass
                };
                let x_half = x + dt * 0.5 * v;
                let v_half = v + dt * 0.5 * acceleration(x, v);
                v += dt * acceleration(x_half, v_half);
                x += dt * v_half;
                values[i + 1] = x as f32;
            }
            let last = values[STEPS];
            for (i, r) in values.iter_mut().enumerate().take(STEPS).skip(1) {
                let t = i as f32 / STEPS as f32;
                let s = ((t - 0.6) / 0.4).clamp(0., 1.);
                let settle = s * s * s * (10. + s * (6. * s - 15.));
                let p = if spring == Spring::default() {
                    *r / last
                } else {
                    lerp(*r, 1., settle)
                };
                *r = match mode {
                    Motion::Responsive => p * (1. + 0.52 * (1. - p)),
                    Motion::LegacySmooth => lerp(p, t * t * (3. - 2. * t), 0.68),
                    _ => p,
                };
            }
            values[STEPS] = 1.;
        }
        if tuning.bias != 0. {
            for r in &mut values[1..STEPS] {
                let x = *r as f64;
                *r = (x + tuning.bias as f64 * x.min(1.) * (1. - x)) as f32;
            }
        }
        let hi = values
            .iter()
            .position(|&v| v >= 0.5)
            .expect("the last node is one");
        let fraction = (0.5 - values[hi - 1] as f64) / (values[hi] - values[hi - 1]) as f64;
        Self {
            samples: values,
            half_time: ((hi - 1) as f64 + fraction) / STEPS as f64,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin_and_restore() {
        let t = Tuning {
            enabled: true,
            enter_scale: 1.5,
            exit_scale: 0.5,
            ..Default::default()
        };
        let base = Timing::default();
        let pinned = base.pin(false, 7., Motion::Fast, t);
        assert_eq!(pinned.seconds(Motion::Responsive, t), (1.5, 5.));
        assert_eq!(pinned.pin(true, 0., Motion::Smooth, t).enter, 0.04);
        assert_eq!(
            Timing {
                enter: 8.,
                exit: Some(9.)
            }
            .pin(true, 12., Motion::Fast, t)
            .enter,
            9.
        );
        assert_eq!(Motion::from(9), Motion::Smooth);
        assert_eq!(Motion::MENU.map(|m| m as i32), [3, 0, 2]);
        let invalid = Tuning {
            spring: Some(Spring {
                mass: 0.,
                ..Default::default()
            }),
            ..t
        }
        .active();
        assert_eq!(invalid.spring, None);
        assert_eq!(invalid.enter_scale, 1.5);
        assert_eq!(
            Tuning {
                enabled: false,
                ..t
            }
            .active()
            .enter_scale,
            1.
        );
        assert_eq!(Spring::default().damping_ratio(), 1.05);
    }
}
