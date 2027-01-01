//! Time-domain exposure planning shared by playback and export. No frame
//! history or presentation timestamps are used in the shutter equation.

use crate::{ExposurePass, FrameSize, Rect, invalid};
use windows::core::Result;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CameraPose {
    pub scale: f32,
    pub offset: [f32; 2],
}

impl CameraPose {
    fn validate(self) -> Result<()> {
        if !(1.0..=10.0).contains(&self.scale) || !self.offset.iter().all(|x| x.is_finite()) {
            return Err(invalid("Invalid shutter camera pose"));
        }
        Ok(())
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CursorSweep {
    pub scale: f32,
    pub translation: [f32; 2],
}

impl CursorSweep {
    /// Screen displacement expressed in unzoomed canvas pixels.
    pub fn at(self, point: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| self.scale * point[i] + self.translation[i])
    }
}

#[derive(Debug, PartialEq)]
pub struct ExposurePlan {
    size: FrameSize,
    passes: Vec<ExposurePass>,
    sweep: CursorSweep,
}

impl ExposurePlan {
    /// Sample the camera on the edit clock. Returning None skips the shutter,
    /// leaving the source frame unchanged.
    pub fn camera(
        size: FrameSize,
        time: f64,
        amount: f32,
        mut pose_at: impl FnMut(f64) -> CameraPose,
    ) -> Result<Option<Self>> {
        if !time.is_finite() || !amount.is_finite() {
            return Err(invalid("Invalid exposure time or amount"));
        }
        let center = pose_at(time);
        center.validate()?;
        if amount <= 0.0 || center.scale <= 1.0 {
            return Ok(None);
        }

        let amount = amount.min(5.0);
        let half = amount * 0.976 / 240.0;
        let step = (half as f64).max(1.0 / 240.0);
        let a = pose_at(time - step);
        let b = pose_at(time + step);
        a.validate()?;
        b.validate()?;
        let gain = half / (step * 2.0) as f32;
        let mut log_scale = (b.scale / a.scale).ln() * gain;
        let extent = [size.width() as f32, size.height() as f32];
        let mut delta: [f32; 2] = std::array::from_fn(|i| {
            extent[i] * ((b.offset[i] - a.offset[i]) * gain - center.offset[i] * log_scale)
        });
        let far = |i: usize| delta[i].abs().max((delta[i] + extent[i] * log_scale).abs());
        let (x, y) = (far(0), far(1));
        let distance = (x * x + y * y).sqrt();
        if !distance.is_finite() {
            return Err(invalid("Shutter travel overflow"));
        }
        if distance < 0.33 {
            return Ok(None);
        }
        let limit = 42.0 * (amount / 2.0).max(1.0);
        let cap = (limit * extent[0].min(extent[1]) / (1080.0 * distance)).min(1.0);
        log_scale *= cap;
        delta[0] *= cap;
        delta[1] *= cap;
        let radius = distance * cap;

        let sweep = CursorSweep {
            scale: 2.0 * log_scale,
            translation: std::array::from_fn(|i| {
                2.0 * (delta[i] + extent[i] * center.offset[i] * log_scale) / center.scale
            }),
        };

        Ok(Some(Self::affine(size, log_scale, delta, radius, sweep)?))
    }
    /// One affine shutter for the transparent picture-in-picture tile.
    pub fn inset(
        size: FrameSize,
        a: [f32; 4],
        b: [f32; 4],
        center: [f32; 4],
        travel: f32,
    ) -> Result<Self> {
        if !travel.is_finite() || travel < 0.85 || travel > 65536. || a[2] <= a[0] || b[2] <= b[0] {
            return Err(invalid("Invalid inset exposure"));
        }
        let scale = ((b[2] - b[0]) / (a[2] - a[0])).ln() * 0.5;
        let delta = std::array::from_fn(|i| (b[i] - a[i]) * 0.5 - center[i] * scale);
        Self::affine(
            size,
            scale,
            delta,
            travel * 0.5,
            CursorSweep {
                scale: scale * 2.,
                translation: delta.map(|x| x * 2.),
            },
        )
    }
    fn affine(
        size: FrameSize,
        log_scale: f32,
        delta: [f32; 2],
        radius: f32,
        sweep: CursorSweep,
    ) -> Result<Self> {
        let extent = [size.width() as f32, size.height() as f32];
        // The two uniform kernels cover 5/8 and 3/8 of the exposure. Every
        // pass doubles the sample count without changing the current clip.
        let project = |fraction: f32| {
            let log = log_scale * fraction;
            let scale = log.exp();
            let travel = if log.abs() < 0.0001 {
                fraction * (1.0 + 0.5 * log)
            } else {
                (scale - 1.0) / log_scale
            };
            Rect::from_xywh(
                delta[0] * travel,
                delta[1] * travel,
                extent[0] * scale,
                extent[1] * scale,
            )
        };
        let depth = (radius.log2().ceil() as usize).saturating_sub(1);
        let mut passes = Vec::with_capacity(2 * depth + 1);
        for i in (0..=2 * depth).rev() {
            let divisor = (1u32 << i.div_ceil(2)) as f32;
            let mut fraction = if i % 2 == 0 { 0.3125 } else { 0.375 } / divisor;
            let fade = if i == 0 {
                (radius - 0.33) / 0.67
            } else {
                2.0 * (radius / divisor - 1.0)
            };
            fraction *= fade.clamp(0.0, 1.0);
            let pass = ExposurePass {
                past: project(-fraction),
                future: project(fraction),
            };
            pass.validate(size)?;
            passes.push(pass);
        }
        Ok(Self {
            size,
            passes,
            sweep,
        })
    }

    pub fn size(&self) -> FrameSize {
        self.size
    }
    pub fn passes(&self) -> &[ExposurePass] {
        &self.passes
    }
    pub fn cursor_sweep(&self) -> CursorSweep {
        self.sweep
    }
}
