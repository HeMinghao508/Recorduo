//! A single transition for a dimmed, softly defocused background and
//! sharp foreground card. Popovers and menus do not use this treatment.
use crate::{Board, R, Skin, curve, ink::OpacityLayer};

pub const DURATION: f32 = 0.16;
pub const BACKDROP_DURATION: f32 = 0.22;
pub const SIGMA: f32 = 3.6;
pub const DIM: f32 = 0.43;

#[derive(Clone, Copy)]
pub struct Modal {
    pub moving: bool,
    pub rise: f32,
    pub alpha: f32,
    backdrop: f32,
}
impl Modal {
    pub fn new(progress: f32) -> Self {
        let t = progress.clamp(0., 1.);
        let backdrop = curve(t);
        Self {
            moving: t < 1.,
            rise: (1. - backdrop) * 7.,
            alpha: 0.45 + 0.55 * t,
            backdrop,
        }
    }
    /// Keep the background continuous when a card is replaced or reopened.
    /// The host can finish fading it with Ink::modal_backdrop after dismissal.
    pub fn with_backdrop(mut self, amount: f32) -> Self {
        self.backdrop = amount.clamp(0., 1.);
        self
    }
    /// Render after all background content. Keep the returned layer until
    /// the last foreground widget, then restore Board.opacity to one.
    pub fn show<'a, L: Skin>(
        &self,
        b: &mut Board<'a, L>,
        bounds: R,
        r: R,
    ) -> Option<OpacityLayer<'a>> {
        b.hits.clear();
        b.more |= self.moving;
        b.k.modal_backdrop(bounds, self.backdrop);
        let layer = b.k.opacity_layer(r.pad(-7.), self.alpha);
        b.opacity = if layer.is_some() { 1. } else { self.alpha };
        for (spread, alpha) in [(6., 0.025), (4., 0.035), (2., 0.045), (1., 0.05)] {
            let mut shadow = r.pad(-spread);
            shadow.1 += 1.;
            b.k.rect(shadow, 0, alpha * b.opacity, 17. + spread);
        }
        b.k.surface(r, 17., Some(b.t.panel), Some(b.t.edge), b.opacity);
        layer
    }
}

#[cfg(all(test, feature = "window"))]
mod tests {
    use super::*;
    use crate::window::{App, Controls};
    use std::cell::Cell;
    use std::rc::Rc;
    struct Sample(Rc<Cell<f32>>);
    impl App for Sample {
        fn size(&self) -> (u32, u32) {
            (280, 168)
        }
        fn draw(&mut self, b: &mut Board<'_>, w: f32, h: f32, _: f32) {
            b.k.rect(R(0., 0., w, h), 0, 1., 0.);
            b.k.rect(R(60., 0., w - 60., h), 0xffffff, 1., 0.);
            b.hit(R(0., 0., w, h), "behind", "", crate::Value::Null);
            let t = self.0.get();
            if t < 0. {
                return;
            }
            let pose = Modal::new(t);
            let _frame = pose.show(b, R(0., 0., w, h), R(120., 24., 132., 116.));
            b.k.rect(R(140., 58., 40., 36.), 0, 1., 0.);
            b.k.rect(R(180., 58., 40., 36.), 0xffffff, 1., 0.);
            b.hit(R(140., 58., 80., 36.), "front", "", crate::Value::Null);
            b.opacity = 1.;
        }
    }

    #[test]
    fn modal_blurs_only_the_backdrop_and_dismisses_without_accumulation()
    -> crate::window::Result<()> {
        let t = Rc::new(Cell::new(-1.));
        let mut c = Controls::new(Sample(t.clone()));
        for d in [1., 1.5] {
            let (w, _, before) = c.raster(d)?;
            let at = |data: &[u8], x: f32| {
                data[((76. * d) as usize * w as usize + (x * d) as usize) * 3]
            };
            assert_eq!(at(&before, 59.), 0);
            t.set(0.25);
            let (_, _, mid) = c.raster(d)?;
            t.set(1.);
            let (_, _, full) = c.raster(d)?;
            assert_eq!(c.hits()[0].id, "front");
            assert!(at(&mid, 90.) > at(&full, 90.) && at(&mid, 90.) < 255);
            assert!(at(&full, 90.).abs_diff(145) <= 2);
            assert!(
                (15..80).contains(&at(&full, 59.)),
                "edge {} at DPI scale {d}",
                at(&full, 59.)
            );
            assert!(at(&full, 61.) > at(&full, 59.) && at(&full, 61.) < 145);
            assert_eq!(at(&full, 179.), 0);
            assert_eq!(at(&full, 180.), 255);
            assert_eq!(full, c.raster(d)?.2);
            t.set(-1.);
            assert_eq!(before, c.raster(d)?.2);
            assert_eq!(c.hits()[0].id, "behind");
        }
        Ok(())
    }
}
