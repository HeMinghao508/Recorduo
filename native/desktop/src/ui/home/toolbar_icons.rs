//! Small recorder glyphs on the same 24-unit grid as the other native controls.
//! The focus target and home share the circular Recorduo motif.
use super::{Board, R};
mod switch;
#[cfg(test)]
mod tests;
pub(in crate::ui) use switch::DeviceSwitch;

pub(super) fn draw(b: &Board, key: &str, r: R, color: u32, alpha: f32) {
    let scale = r.2.min(r.3) / 24.;
    let x = |u: f32| r.x() + (u - 12.) * scale;
    let y = |v: f32| r.y() + (v - 12.) * scale;
    let pen = (1.72 * scale).clamp(1.15, 1.4);
    let dot = |u, v, radius: f32| b.k.circle(x(u), y(v), radius * scale, color, alpha);
    let edge = |u, v, w: f32, h: f32, radius: f32| {
        b.k.edge(R(x(u), y(v), w * scale, h * scale), color, alpha, radius * scale, pen);
    };
    let ring = |u, v, radius: f32| {
        edge(u - radius, v - radius, radius * 2., radius * 2., radius);
    };
    let stroke = |points: &[(f32, f32)]| {
        for (&(u, v), &(s, t)) in points.iter().zip(points.iter().skip(1)) {
            b.k.line(x(u), y(v), x(s), y(t), pen, color, alpha);
        }
        for &(u, v) in points {
            b.k.circle(x(u), y(v), pen * 0.5, color, alpha);
        }
    };
    match key {
        "display" => {
            edge(2., 3., 20., 14., 2.5);
            stroke(&[(12., 17.), (12., 21.)]);
            stroke(&[(8., 21.), (16., 21.)]);
        }
        "window" => {
            edge(2., 4., 20., 16., 2.5);
            stroke(&[(2., 9.), (22., 9.)]);
            for u in [5.25, 8.25] {
                dot(u, 6.5, 0.9);
            }
        }
        "region" => {
            for (x, y) in [(2.5, 4.5), (17.5, 4.5), (2.5, 15.5), (17.5, 15.5)] {
                edge(x, y, 4., 4., 1.1);
            }
            for y in [6.5, 17.5] {
                stroke(&[(6.5, y), (17.5, y)]);
            }
            for x in [4.5, 19.5] {
                stroke(&[(x, 8.5), (x, 15.5)]);
            }
        }
        "pick_window" => {
            for (sx, sy) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
                let corner = |u: f32, v: f32| (12. + sx * u, 12. + sy * v);
                stroke(&[
                    corner(4., 9.6), corner(6.6, 9.6), corner(7.9, 9.4),
                    corner(8.9, 8.9), corner(9.4, 7.9), corner(9.6, 6.6),
                    corner(9.6, 4.),
                ]);
            }
            ring(12., 12., 4.6);
            dot(12., 12., 1.35);
        }
        "microphone" => {
            edge(8.4, 1.6, 7.2, 13., 3.6);
            stroke(&[(4.5, 10.6), (4.8, 12.9), (5.7, 14.8), (7.2, 16.3),
                     (9.4, 17.5), (12., 17.9), (14.6, 17.5), (16.8, 16.3),
                     (18.3, 14.8), (19.2, 12.9), (19.5, 10.6)]);
            stroke(&[(12., 17.9), (12., 22.)]);
            stroke(&[(8.8, 22.), (15.2, 22.)]);
        }
        "camera" => {
            edge(1.9, 5.1, 13.8, 13.8, 3.);
            stroke(&[(15.7, 9.7), (20.8, 6.9), (21.6, 6.8), (22.1, 7.5), (22.1, 16.5),
                     (21.6, 17.2), (20.8, 17.1), (15.7, 14.3)]);
        }
        "speakers" => {
            stroke(&[(12.2, 5.8), (12.2, 18.2), (11.9, 19.), (11.2, 19.2),
                     (10.5, 18.9), (6.4, 15.4), (3.8, 15.4), (2.8, 15.1),
                     (2.2, 14.3), (2.1, 13.5), (2.1, 10.5), (2.2, 9.7),
                     (2.8, 8.9), (3.8, 8.6), (6.4, 8.6), (10.5, 5.1),
                     (11.2, 4.8), (11.9, 5.), (12.2, 5.8)]);
            stroke(&[(15.9, 8.7), (16.7, 9.7), (17.1, 10.8), (17.3, 12.),
                     (17.1, 13.2), (16.7, 14.3), (15.9, 15.3)]);
            stroke(&[(19., 5.6), (20.5, 7.5), (21.4, 9.6), (21.7, 12.),
                     (21.4, 14.4), (20.5, 16.5), (19., 18.4)]);
        }
        "home" => {
            stroke(&[(2.1, 10.3), (10.5, 3.3), (11.3, 2.9), (12., 2.8),
                     (12.7, 2.9), (13.5, 3.3), (21.9, 10.3)]);
            stroke(&[(4.2, 8.6), (4.2, 18.3), (4.6, 20.), (5.6, 20.9), (7.3, 21.2),
                     (16.7, 21.2), (18.4, 20.9), (19.4, 20.), (19.8, 18.3), (19.8, 8.6)]);
            ring(12., 13.7, 3.);
        }
        _ => {}
    }
}
