//! The drawer has a single reversible clock. A quick second click retraces
//! the partly opened group without starting eight new animations.
use super::MARK_TOOLS;

const INTERVAL: f32 = 0.030;
const DURATION: f32 = 0.230;
const END: f32 = INTERVAL * (MARK_TOOLS.len() - 1) as f32 + DURATION;

#[derive(Default)]
pub(in crate::ui) struct MarksMotion {
    time: f32,
    speed: f32,
}

pub(super) struct Pose {
    pub alpha: f32,
    pub scale: f32,
    pub dy: f32,
}

impl MarksMotion {
    pub(super) fn advance(&mut self, open: bool, dt: f32) -> bool {
        let end = if open { END } else { 0. };
        if dt >= 1. || self.time == end {
            self.time = end;
            self.speed = 0.;
            return false;
        }
        // Integrate a short speed ramp exactly, including direction changes.
        let target = if open { 1. } else { -1.22 };
        const RAMP: f32 = 0.016;
        let delta = (target - self.speed) * (1. - (-dt / RAMP).exp());
        self.speed += delta;
        self.time = (self.time + target * dt - RAMP * delta).clamp(0., END);
        if self.time == end {
            self.speed = 0.;
        }
        self.time != end
    }

    pub(super) fn pose(&self, index: usize) -> Option<Pose> {
        let t = ((self.time - index as f32 * INTERVAL) / DURATION).min(1.);
        if t <= 0. {
            return None;
        }
        // A small overshoot settles with zero velocity. Reversing the curve
        // gives each departing icon a slight lift before it folds away.
        let ease = (1. - t).powi(2) * (1. - 2.8 * t);
        Some(Pose {
            alpha: t * t * (3. - 2. * t),
            scale: 1. - 0.18 * ease,
            dy: -9. * ease,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{R, Raster, tests::raster::isolated};

    #[test]
    fn reversing_preserves_motion_and_reduced_motion_is_immediate() {
        let mut m = MarksMotion::default();
        assert!(m.advance(true, 0.12));
        let before = m.pose(2).unwrap();
        assert!(m.pose(5).is_none());
        assert!(m.advance(false, 0.001));
        let after = m.pose(2).unwrap();
        assert!(m.speed > 0. && (before.dy - after.dy).abs() < 0.2);
        assert!((before.alpha - after.alpha).abs() < 0.01);
        assert!(m.advance(false, 0.04) && m.speed < 0.);
        assert!(!m.advance(true, 1.));
        assert_eq!(m.pose(7).unwrap().alpha, 1.);
        assert!(!m.advance(false, 1.));
        assert!(m.pose(0).is_none());
    }

    #[test]
    fn native_icons_enter_in_order_and_exit_in_reverse() {
        let mut ui = isolated("mark-reveal");
        let target = Raster::new(168, 750);
        ui.dpi = 1.5;
        let proof = std::env::var_os("MIO_MARKS_PROOF").map(std::path::PathBuf::from);
        let mut previous = [false; 8];
        let (mut entered, mut exited) = (Vec::new(), Vec::new());
        for frame in 0..100 {
            let open = (12..64).contains(&frame);
            ui.screen.marks_open = open;
            target.draw(&mut ui, |ui, b| {
                b.dt = 0.02;
                std::mem::swap(b.motion, &mut ui.motion);
                for item in b.motion.values_mut() { item.used = false; }
                b.k.rect(R(0., 0., 112., 500.), b.t.base, 1., 0.);
                ui.rail(b, true, 10., 480., 26.);
                ui.animation = b.more;
                std::mem::swap(b.motion, &mut ui.motion);
            });
            let p = target.pixels();
            for (i, shown) in previous.iter_mut().enumerate() {
                let cell = R(41., 152. + 42. * i as f32, 30., 36.);
                let visible = p.count(cell, |v| v & 255 > 54) > 5;
                if visible != *shown {
                    if visible { entered.push((frame, i)) } else { exited.push((frame, i)) }
                    *shown = visible;
                }
            }
            if !open { assert!(!ui.hits.iter().any(|h| h.id.starts_with("rail_tool:"))); }
            if let Some(dir) = &proof {
                let bytes: Vec<_> = p.data.iter().flat_map(|v| v.to_le_bytes()).collect();
                crate::verify::observe::save(&dir.join(format!("marks-{frame:03}.png")),
                    &bytes, p.width, p.data.len() / p.width, p.width * 4).unwrap();
            }
        }
        assert!(!ui.animation);
        for sequence in [&entered, &exited] {
            assert!(sequence.windows(2).all(|w| w[0].0 < w[1].0), "{sequence:?}");
        }
        assert!(entered.iter().map(|v| v.1).eq(0..8), "{entered:?}");
        assert!(exited.iter().map(|v| v.1).eq((0..8).rev()), "{exited:?}");
        ui.shutdown();
    }
}
