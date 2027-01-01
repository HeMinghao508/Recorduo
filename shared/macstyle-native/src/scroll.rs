//! Only whole mouse-wheel notches glide. The visible offset is always the
//! layout offset, so clicks, clipping, lazy cover reads and thumbs agree.
use crate::curve;

#[derive(Default)]
pub struct Wheel {
    motion: Option<Travel>,
}
struct Travel {
    from: f32,
    shown: f32,
    to: f32,
    elapsed: f32,
}
impl Wheel {
    pub fn stop(&mut self) {
        self.motion = None;
    }
    pub fn turn(&mut self, value: &mut f32, limit: f32, ticks: f32, step: f32, animate: bool) {
        if !ticks.is_finite() || ticks == 0. {
            return;
        }
        let delta = -ticks * step;
        let current = *value;
        if !animate || ticks.fract() != 0. {
            self.stop();
            *value = (current + delta).clamp(0., limit);
            return;
        }
        // Additional notches accumulate. Reversals cancel outstanding travel.
        let base = self
            .motion
            .as_ref()
            .filter(|a| a.shown == current && (a.to - current) * delta > 0.)
            .map_or(current, |a| a.to);
        let to = (base + delta).clamp(0., limit);
        self.motion = (to != current).then_some(Travel {
            from: current,
            shown: current,
            to,
            elapsed: 0.,
        });
    }
    pub fn advance(&mut self, value: &mut f32, limit: f32, dt: f32) -> bool {
        let Some(a) = &mut self.motion else {
            return false;
        };
        if a.shown != *value {
            self.stop();
            return false;
        }
        a.elapsed += if a.elapsed == 0. && dt < 1. {
            dt.min(1. / 60.)
        } else {
            dt
        };
        let t = (a.elapsed / 0.135).min(1.);
        let target = a.to.min(limit);
        *value = (a.from + (target - a.from) * curve(t)).clamp(0., limit);
        if t >= 1. || (*value - target).abs() < 0.12 {
            *value = target;
            self.stop();
            return false;
        }
        a.shown = *value;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_reverses_from_displayed_offset_and_stops_for_direct_input() {
        let mut w = Wheel::default();
        let mut y = 0.;
        w.turn(&mut y, 100., -1., 64., true);
        assert!(w.advance(&mut y, 100., 0.05));
        assert!(y > 0. && y < 32.);
        w.turn(&mut y, 100., -1., 64., true);
        assert!(!w.advance(&mut y, 100., 1.));
        assert_eq!(y, 100.);
        w.turn(&mut y, 100., 1., 64., true);
        assert!(w.advance(&mut y, 100., 0.01));
        let seen = y;
        w.turn(&mut y, 100., -1., 64., true);
        assert!(w.advance(&mut y, 100., 0.01) && y > seen);
        let seen = y;
        w.turn(&mut y, 100., 0.25, 64., true);
        assert_eq!(y, seen - 16.);
        assert!(!w.advance(&mut y, 100., 0.01));
        w.turn(&mut y, 100., 1., 64., false);
        assert_eq!(y, seen - 80.);
        w.turn(&mut y, 100., -1., 64., true);
        y = 5.;
        assert!(!w.advance(&mut y, 100., 0.01) && y == 5.);
    }
}
