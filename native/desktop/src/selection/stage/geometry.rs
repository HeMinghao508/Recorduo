//! BoxGeometry and AnnotationGeometry operate on physical canvas units. The
//! opposite edge or corner remains pinned, even if it lies outside the canvas.
use super::*;
#[derive(Clone, Copy, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Handle {
    Move,
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    Start,
    End,
}
pub type Point = [f64; 2];

#[derive(Clone, Copy, Debug)]
pub(super) struct Mark {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub reverse: [bool; 2],
    pub kind: Outline,
    pub circle: bool,
    pub ellipse: bool,
    pub stroke: f32,
}
impl Mark {
    pub fn read(raw: &Value, aspect: f64) -> Self {
        let scalar =
            |key: &str, default: f32| raw[key].as_f64().map(|n| n as f32).unwrap_or(default);
        let kind = match raw["Kind"].as_str() {
            Some("line" | "arrow") => Outline::Line,
            Some("spotlight") => Outline::Spot,
            Some("loupe") => Outline::Loupe,
            _ => Outline::Box,
        };
        let circle = kind == Outline::Loupe
            || (kind == Outline::Spot
                && raw["Spot"].is_object()
                && !matches!(raw["Spot"]["Shape"].as_str(), Some("ellipse" | "rect")));
        let width = scalar("Width", 0.25);
        Self {
            center: [scalar("X", 0.5), scalar("Y", 0.5)],
            size: [
                width,
                if circle {
                    width * aspect as f32
                } else {
                    scalar("Height", 0.18)
                },
            ],
            reverse: ["ReverseX", "ReverseY"].map(|k| raw[k] == true),
            kind,
            circle,
            ellipse: circle || kind == Outline::Spot && raw["Spot"]["Shape"] == "ellipse",
            stroke: scalar("Size", 2.),
        }
    }
    pub fn screen(self, pose: Pose, display: Point) -> [f32; 4] {
        let a = pose.to_screen(std::array::from_fn(|i| self.center[i] - self.size[i] * 0.5));
        let mut r = [
            a[0],
            a[1],
            a[0] + self.size[0] * pose.scale,
            a[1] + self.size[1] * pose.scale,
        ];
        if self.kind == Outline::Line {
            if self.reverse[0] {
                r.swap(0, 2)
            }
            if !self.reverse[1] {
                r.swap(1, 3)
            }
        }
        std::array::from_fn(|i| (r[i] as f64 * display[i % 2]) as f32)
    }
    fn line(&mut self, h: Handle, delta: Point) {
        for i in 0..2 {
            let direction = if self.reverse[i] ^ (i == 1) { -1. } else { 1. };
            let sign = if h == Handle::Start { -1. } else { 1. };
            let half = sign * direction * self.size[i] as f64 * 0.5;
            let fixed = self.center[i] as f64 - half;
            let margin = (-fixed).max(fixed - 1.).clamp(0., 0.5);
            let moved = (self.center[i] as f64 + half + delta[i]).clamp(margin, 1. - margin);
            self.center[i] = ((fixed + moved) / 2.) as f32;
            self.size[i] = ((fixed - moved).abs() as f32).max(1e-6);
            self.reverse[i] = if i == 0 {
                (moved - fixed) * sign < 0.
            } else {
                (moved - fixed) * sign > 0.
            };
        }
    }
    pub fn apply(
        &mut self,
        h: Handle,
        delta: Point,
        aspect: f64,
        shift: bool,
    ) -> Result<(), String> {
        if h == Handle::Move {
            self.center = std::array::from_fn(|i| (self.center[i] + delta[i] as f32).clamp(0., 1.));
            return Ok(());
        }
        if self.kind == Outline::Line {
            if !matches!(h, Handle::Start | Handle::End) {
                return Err("线段控制点无效".into());
            }
            self.line(h, delta);
            return Ok(());
        }
        let dir = match h {
            Handle::TopLeft => [-1., -1.],
            Handle::Top => [0., -1.],
            Handle::TopRight => [1., -1.],
            Handle::Right => [1., 0.],
            Handle::BottomRight => [1., 1.],
            Handle::Bottom => [0., 1.],
            Handle::BottomLeft => [-1., 1.],
            Handle::Left => [-1., 0.],
            _ => return Err("标注控制点无效".into()),
        };
        let edge = [aspect, 1.];
        let mut start = [0.; 2];
        let mut anchor = [0.; 2];
        let mut room = [0.; 2];
        let mut min = [0.; 2];
        let mut extent = [0.; 2];
        for i in 0..2 {
            start[i] = self.size[i] as f64 * edge[i];
            anchor[i] = self.center[i] as f64 * edge[i] - dir[i] * start[i] * 0.5;
            let a = anchor[i];
            room[i] = if dir[i] < 0. {
                a.clamp(0., edge[i])
            } else if dir[i] > 0. {
                (edge[i] - a).clamp(0., edge[i])
            } else {
                (2. * a.min(edge[i] - a).max(0.)).max(start[i])
            };
            min[i] = start[i]
                .min(0.001 * edge[i])
                .max(2. * (-a).max(a - edge[i]));
            extent[i] = start[i] + dir[i] * delta[i] * edge[i];
        }
        let ratio = if self.circle {
            1.
        } else if shift {
            start[0] / start[1]
        } else {
            0.
        };
        if ratio > 0. && ratio.is_finite() {
            let height = if dir[0] == 0. {
                extent[1]
            } else if dir[1] == 0. {
                extent[0] / ratio
            } else {
                (extent[0] * ratio + extent[1]) / (ratio * ratio + 1.)
            };
            let lo = (min[0] / ratio).max(min[1]);
            let hi = (room[0] / ratio).min(room[1]);
            let h = height.clamp(lo.min(hi), hi);
            extent = [(h * ratio).min(room[0]), h];
        } else {
            for i in 0..2 {
                if dir[i] != 0. {
                    extent[i] = extent[i].clamp(min[i].min(room[i]), room[i]);
                }
            }
        }
        if extent.iter().all(|v| *v > 0.) {
            for i in 0..2 {
                self.center[i] = ((anchor[i] + dir[i] * extent[i] * 0.5) / edge[i]) as f32;
                self.size[i] = (extent[i] / edge[i]) as f32;
            }
        }
        Ok(())
    }
}
pub(super) fn lens_rect(z: ZoomClip, pose: Pose) -> [f64; 4] {
    let half = 0.5 / z.scale.clamp(1., 10.) as f64;
    let c = pose.crop;
    let p = [(z.x - c.left) / c.width(), (z.y - c.top) / c.height()];
    let f = pose.frame;
    let sizes = [f.width(), f.height()];
    let [x, y] =
        [0, 1].map(|i| 0.5 + ((p[i] as f64).clamp(half, 1. - half) - 0.5) * sizes[i] as f64);
    [x - half, y - half, x + half, y + half]
}
pub(super) fn lens_center(z: ZoomClip, pose: Pose, from: Point, to: Point) -> [f32; 2] {
    let box_rect = lens_rect(z, pose);
    let inside = (0..2).all(|i| from[i] >= box_rect[i] && from[i] <= box_rect[i + 2]);
    let half = 0.5 / z.scale.clamp(1., 10.) as f64;
    let f = pose.frame;
    let c = pose.crop;
    [0, 1].map(|i| {
        let grab = if inside {
            from[i] - (box_rect[i] + box_rect[i + 2]) * 0.5
        } else {
            0.
        };
        let u = (to[i] - grab - [f.left, f.top][i] as f64) / [f.width(), f.height()][i] as f64;
        [c.left, c.top][i] + u.clamp(half, 1. - half) as f32 * [c.width(), c.height()][i]
    })
}
