//! Two cubic segments per corner, sharing the control points used by Surface.
use super::*;
use std::collections::VecDeque;

type Key = ([u32; 5], bool);
#[derive(Default)]
pub(super) struct Contours {
    paths: HashMap<Key, ID2D1PathGeometry>,
    order: VecDeque<Key>,
}
pub fn points(rect: R, radius: f32) -> Option<[[Vector2; 7]; 4]> {
    let (w, h) = (rect.2 - 1., rect.3 - 1.);
    if w <= 0. || h <= 0. {
        return None;
    }
    let r = (radius * 1.42).clamp(0., w.min(h) * 0.5);
    let corners = [
        (w, 0., -1., 1., false),
        (w, h, -1., -1., true),
        (0., h, 1., -1., false),
        (0., 0., 1., 1., true),
    ];
    let curve = [
        (1., 0.),
        (0.55, 0.),
        (0.323, 0.),
        (0.162, 0.162),
        (0., 0.323),
        (0., 0.55),
        (0., 1.),
    ];
    Some(corners.map(|(x, y, dx, dy, flip)| {
        curve.map(|(u, v)| {
            let (a, b) = if flip { (v, u) } else { (u, v) };
            Vector2 {
                X: rect.0 + 0.5 + x + dx * r * a,
                Y: rect.1 + 0.5 + y + dy * r * b,
            }
        })
    }))
}
fn path(
    factory: &ID2D1Factory,
    corners: [[Vector2; 7]; 4],
    outside: Option<R>,
) -> Result<ID2D1PathGeometry> {
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        if let Some(r) = outside {
            // Even-odd fill leaves the same continuous contour open for the
            // underlying DComp video. Pad past the hard clip to avoid seams.
            let r = r.pad(-2.);
            sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
            sink.BeginFigure(Vector2 { X: r.0, Y: r.1 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&[
                Vector2 {
                    X: r.right(),
                    Y: r.1,
                },
                Vector2 {
                    X: r.right(),
                    Y: r.bottom(),
                },
                Vector2 {
                    X: r.0,
                    Y: r.bottom(),
                },
            ]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.BeginFigure(corners[3][6], D2D1_FIGURE_BEGIN_FILLED);
        for [start, a, b, c, d, e, f] in corners {
            sink.AddLine(start);
            sink.AddBeziers(&[
                D2D1_BEZIER_SEGMENT {
                    point1: a,
                    point2: b,
                    point3: c,
                },
                D2D1_BEZIER_SEGMENT {
                    point1: d,
                    point2: e,
                    point3: f,
                },
            ]);
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(path)
    }
}
impl Ink {
    pub(super) fn contour(&self, r: R, radius: f32) -> Option<ID2D1PathGeometry> {
        self.cached_path(r, radius, false)
    }
    fn cached_path(&self, r: R, radius: f32, mask: bool) -> Option<ID2D1PathGeometry> {
        let key = ([r.0, r.1, r.2, r.3, radius].map(f32::to_bits), mask);
        let mut cache = self.contours.borrow_mut();
        if !cache.paths.contains_key(&key) {
            let shape = path(&self.factory, points(r, radius)?, mask.then_some(r)).ok()?;
            // A scroll or resize can generate a new position every frame.
            if cache.order.len() >= 384
                && let Some(old) = cache.order.pop_front()
            {
                cache.paths.remove(&old);
            }
            cache.paths.insert(key, shape);
            cache.order.push_back(key);
        }
        cache.paths.get(&key).cloned()
    }
    pub fn preview_cutout(&self, r: R, stage: u32) {
        self.clip(r);
        unsafe {
            self.rt.Clear(Some(&Default::default()));
        }
        self.pop();
        self.mask_outside(r, 8., stage);
    }
    pub fn mask_outside(&self, r: R, radius: f32, color: u32) {
        self.clip(r);
        if let Some(mask) = self.cached_path(r, radius, true) {
            unsafe {
                self.rt.FillGeometry(&mask, self.pen(color, 1.), None);
            }
        } else {
            self.edge(r.pad(-radius), color, 1., radius * 2., radius * 2.);
        }
        self.pop();
    }
    pub fn surface(&self, r: R, radius: f32, fill: Option<u32>, stroke: Option<u32>, alpha: f32) {
        if r.2 <= 1. || r.3 <= 1. || alpha <= 0. {
            return;
        }
        let Some(shape) = self.contour(r, radius) else {
            if let Some(color) = fill {
                self.rect(r, color, alpha, radius)
            }
            if let Some(color) = stroke {
                self.edge(r.pad(0.5), color, alpha, radius, 1.)
            }
            return;
        };
        let shape = &shape;
        unsafe {
            if let Some(color) = fill {
                self.rt.FillGeometry(shape, self.pen(color, alpha), None)
            }
            if let Some(color) = stroke {
                self.rt
                    .DrawGeometry(shape, self.pen(color, alpha), 1., None)
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surface_contour_respects_half_pixel_and_short_side() {
        assert!(points(R(0., 0., 1., 100.), 9.).is_none());
        let p = points(R(3., 4., 101., 81.), 10.).unwrap();
        assert!((p[0][0].X - 89.3).abs() < 0.0001);
        assert_eq!(p[0][2].Y, 4.5);
        assert!((p[0][3].Y - 4.5 - 0.162 * 14.2).abs() < 0.0001);
        assert_eq!(p[0][5].X, 103.5);
        assert_eq!(p[1][6].Y, 84.5);
        assert_eq!(p[2][6].X, 3.5);
        assert_eq!(p[3][6].Y, 4.5);
        let tiny = points(R(0., 0., 4., 3.), 14.).unwrap();
        assert_eq!(tiny[0][6].Y, 1.5);
        assert_eq!(tiny[1][0].Y, 1.5);
    }
}
