//! A single moving stroke cuts its own clearance out of the persistent glyph.
use super::{Board, R};
use crate::ui::blend_rgb;
use windows_numerics::Matrix3x2;

#[derive(Default)]
pub(in crate::ui) struct DeviceSwitch {
    length: Option<f32>,
    speed: f32,
}

#[test]
fn reversing_the_slash_keeps_its_position_and_velocity() {
    let mut stroke = DeviceSwitch::default();
    assert!(!stroke.advance(false, 0.01));
    assert!(stroke.advance(true, 0.055));
    let (position, velocity) = (stroke.length, stroke.speed);
    assert!(position.unwrap() > 0. && position.unwrap() < 1. && velocity > 0.);
    assert!(stroke.advance(false, 0.));
    assert_eq!((position, velocity), (stroke.length, stroke.speed));
    stroke.advance(false, 0.001);
    assert!(stroke.length > position && stroke.speed > 0.);
    for frame in 0..75 {
        stroke.advance(frame % 5 < 3, 1. / 120.);
        assert!((-0.1..1.1).contains(&stroke.length.unwrap()));
    }
    for _ in 0..45 {
        stroke.advance(true, 1. / 60.);
    }
    assert_eq!((stroke.length, stroke.speed), (Some(1.), 0.));
    assert!(!stroke.advance(false, 1.));
    assert_eq!((stroke.length, stroke.speed), (Some(0.), 0.));
}

impl DeviceSwitch {
    // Exact damped spring step. An interruption changes only the equilibrium.
    fn advance(&mut self, disabled: bool, dt: f32) -> bool {
        const DECAY: f32 = 15.;
        const RATE: f32 = 17.;
        let target = u8::from(disabled) as f32;
        let length = self.length.get_or_insert(target);
        let delta = *length - target;
        let v = self.speed;
        if delta == 0. && v == 0. {
            return false;
        }
        if dt < 1. {
            let (s, c) = (RATE * dt).sin_cos();
            let decay = (-DECAY * dt).exp();
            let offset = decay * (delta * c + (v + DECAY * delta) * s / RATE);
            self.speed =
                decay * (v * c - (DECAY * v + (DECAY * DECAY + RATE * RATE) * delta) * s / RATE);
            if offset.abs() > 0.0008 || self.speed.abs() > 0.025 {
                *length = target + offset;
                return true;
            }
        }
        *length = target;
        self.speed = 0.;
        false
    }

    pub(in crate::ui::home) fn paint(
        &mut self,
        b: &mut Board,
        key: &str,
        r: R,
        state: &str,
        background: u32,
        scale: f32,
    ) {
        let disabled = matches!(state, "off" | "muted" | "unavailable");
        b.more |= self.advance(disabled, b.dt);
        let length = self.length.unwrap_or_default().max(0.);
        let inactive = match state {
            "unavailable" => b.t.red,
            "muted" => b.t.muted,
            _ => blend_rgb(b.t.text, b.t.muted, 0.28),
        };
        let active = blend_rgb(b.t.text, b.t.blue, 0.82);
        let color = blend_rgb(active, inactive, length);

        // Lean into the stroke, then settle around the same optical center.
        let kick = (self.speed / 11.).clamp(-1., 1.);
        let (sin, cos) = (kick * 0.095).sin_cos();
        let transform = Matrix3x2 {
            M11: cos,
            M12: sin,
            M21: -sin,
            M22: cos,
            M31: r.x(),
            M32: r.y(),
        };
        let _pose = b.k.popup_layer(r, transform, 1.);
        let size = 19.5 * scale * (1. + 0.036 * kick.abs());
        super::draw(b, key, R(-size / 2., -size / 2., size, size), color, 1.);
        if length <= 0. {
            return;
        }

        // Paint both round-ended paths before the bar's group opacity. The
        // wider stroke restores the button fill even when hovered or pressed.
        let start = -size * 0.375;
        let end = start + size * 0.75 * length;
        let reveal = (length * 9.).min(1.);
        for (width, ink) in [(4.15, background), (1.48, color)] {
            let width = width * scale * reveal;
            b.k.line(start, start, end, end, width, ink, 1.);
            for t in [start, end] {
                b.k.circle(t, t, width * 0.5, ink, 1.);
            }
        }
    }
}
