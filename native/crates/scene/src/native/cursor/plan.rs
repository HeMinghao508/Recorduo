//! Map the original CursorPainter transforms to bounded GPU raster passes.
use mio_core::camera::Point;
use mio_gpu::{Placement, Rect, Stamp, Strip};

fn length([x, y]: Point) -> f32 {
    (x * x + y * y).sqrt()
}
fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: Point, v: f32) -> Point {
    [a[0] * v, a[1] * v]
}
fn rotated(rect: Rect, angle: f32) -> Rect {
    let (s, c) = angle.to_radians().sin_cos();
    let mut x0 = f32::INFINITY;
    let mut x1 = f32::NEG_INFINITY;
    let mut y0 = f32::INFINITY;
    let mut y1 = f32::NEG_INFINITY;
    for x in [rect.left, rect.right] {
        for y in [rect.top, rect.bottom] {
            let a = x * c - y * s;
            let b = x * s + y * c;
            x0 = x0.min(a);
            x1 = x1.max(a);
            y0 = y0.min(b);
            y1 = y1.max(b);
        }
    }
    Rect {
        left: x0,
        top: y0,
        right: x1,
        bottom: y1,
    }
}
fn sample_count(rect: Rect, size: Point, density: f32) -> u32 {
    let reach = (-rect.left).max(rect.right).max(-rect.top).max(rect.bottom);
    let distance = (size[1] - size[0]).abs() * reach * density;
    if distance < 0.5 {
        1
    } else {
        (distance.ceil() as u32).clamp(2, 32)
    }
}

pub(super) struct Plan {
    pub rect: Rect,
    pub center: Point,
    pub roll: f32,
    pub zoom: f32,
    pub size: Point,
}
impl Plan {
    fn expose(&self, travel: Point, offset: f32, size: Point, opacity: f32) -> Stamp {
        let angle = travel[1].atan2(travel[0]) * 180. / std::f32::consts::PI;
        let r = rotated(self.rect, self.roll - angle);
        let scale = size[0].max(size[1]);
        let length = length(travel);
        let w = (r.right - r.left) * scale;
        let h = (r.bottom - r.top) * scale;
        let density = (180. / w.max(h)).clamp(self.zoom.clamp(1., 2.), 2.);
        let sx = density.min(1016. / (w + length));
        let sy = density.min(1018. / h);
        let margin = (0.5 * length * sx).ceil() as usize + 2;
        let width = (w * sx).ceil() as usize + 2 * margin;
        let height = (h * sy).ceil() as usize + 4;
        let x = margin as f32 - r.left * scale * sx;
        let y = 2. - r.top * scale * sy;
        let paint = Placement {
            rect: self.rect,
            center: [x, y],
            angle: self.roll - angle,
            axes: [sx, sy],
            scale: size,
            taps: sample_count(self.rect, size, self.zoom.min(sx.max(sy))),
            opacity: 1.,
        };
        let output = Placement {
            rect: Rect::from_xywh(-x / sx, -y / sy, width as f32 / sx, height as f32 / sy),
            center: add(self.center, mul(travel, offset * self.zoom)),
            angle,
            axes: [self.zoom; 2],
            scale: [1., 1.],
            taps: 1,
            opacity,
        };
        Stamp {
            output,
            strip: Some(Strip {
                width,
                height,
                distance: length * sx,
                paint,
            }),
        }
    }
    pub fn stamps(&self, incoming: Point, outgoing: Point) -> (Stamp, Option<Stamp>) {
        let travel = add(incoming, outgoing);
        let opposition = -(incoming[0] * outgoing[0] + incoming[1] * outgoing[1]);
        let bend = if opposition > 0. {
            let longer = length(incoming).max(length(outgoing));
            let x = ((opposition / longer - 0.75 / self.zoom) / longer).clamp(0., 1.);
            x * x * (3. - 2. * x)
        } else {
            0.
        };
        if bend > 0. {
            let a =
                std::array::from_fn(|j| (travel[j] * 0.5).mul_add(1. - bend, incoming[j] * bend));
            let b = add(travel, mul(a, -1.));
            let len = length(a) + length(b);
            if length(travel) * self.zoom < 0.5 && self.size[0] == self.size[1] {
                return (self.expose(a, -0.5, self.size, 1.), None);
            }
            let mid = (self.size[0] + self.size[1]) * 0.5;
            return (
                self.expose(a, -0.5, [self.size[0], mid], length(a) / len),
                Some(self.expose(b, 0.5, [mid, self.size[1]], length(b) / len)),
            );
        }
        if length(travel) * self.zoom > 0.75 {
            return (self.expose(travel, 0., self.size, 1.), None);
        }
        (
            Stamp {
                strip: None,
                output: Placement {
                    rect: self.rect,
                    center: self.center,
                    angle: self.roll,
                    axes: [self.zoom; 2],
                    scale: self.size,
                    taps: sample_count(self.rect, self.size, self.zoom),
                    opacity: 1.,
                },
            },
            None,
        )
    }
}
