//! The card, its single-DIP outline and shadow fade together. Each render
//! target retains only the last menu. Opening scale and position are not keys.
use super::*;
use std::fmt::Write;

const RADIUS: f32 = 15.;
const BLUR: f32 = 20.;
const DEPTH: f32 = 5.;
const PAD: f32 = BLUR + 2.;

#[derive(Clone, Copy, PartialEq)]
struct Card {
    w: f32,
    h: f32,
    d: f32,
    fill: u32,
    line: u32,
    dark: bool,
}
pub(super) struct Backdrop {
    card: Card,
    bitmap: Option<ID2D1Bitmap>,
}

impl Card {
    fn size(self) -> Option<(u32, u32)> {
        if self.w <= 1. || self.h <= 1. || self.d <= 0. {
            return None;
        }
        let w = ((self.w + 2. * PAD) * self.d).ceil() as u32;
        let h = ((self.h + 2. * PAD + DEPTH) * self.d).ceil() as u32;
        ((1..=2048).contains(&w) && (1..=2048).contains(&h)).then_some((w, h))
    }
    fn destination(self, visual: R, w: u32, h: u32) -> R {
        // The raster's final pixel may contain fractional padding. Preserve
        // the precise card dimensions at fractional display scales.
        let (sx, sy) = (visual.2 / self.w, visual.3 / self.h);
        R(
            visual.0 - PAD * sx,
            visual.1 - PAD * sy,
            w as f32 * sx / self.d,
            h as f32 * sy / self.d,
        )
    }
    fn raster(self, w: u32, h: u32) -> Option<Vec<u8>> {
        let corners = surface::points(R(PAD, PAD, self.w, self.h), RADIUS)?;
        let d = self.d;
        let first = corners[3][6];
        let mut data = format!("M{} {}", first.X * d, first.Y * d);
        for [start, a, b, c, e, f, g] in corners {
            write!(
                data,
                " L{} {} C{} {} {} {} {} {} C{} {} {} {} {} {}",
                start.X * d,
                start.Y * d,
                a.X * d,
                a.Y * d,
                b.X * d,
                b.Y * d,
                c.X * d,
                c.Y * d,
                e.X * d,
                e.Y * d,
                f.X * d,
                f.Y * d,
                g.X * d,
                g.Y * d
            )
            .ok()?;
        }
        data.push('Z');
        let shape = macstyle_skia::Contour::svg(&data).ok()?;
        let mut pixels = vec![0; (w * h * 4) as usize];
        let mut canvas = macstyle_skia::Canvas::new(&mut pixels, w as _, h as _).ok()?;
        let saved = canvas.save();
        canvas.translate(0., DEPTH * d);
        // Interpret the original 20 DIP blur radius as three Skia sigmas.
        let opacity = if self.dark { 0.50f32 } else { 0.18 };
        canvas
            .paint([0, 0, 0, (255. * opacity).round() as u8], 0., BLUR * d / 3.)
            .ok()?;
        canvas.path(&shape);
        canvas.restore(saved);
        let bgra = |c: u32| [c as u8, (c >> 8) as u8, (c >> 16) as u8, 255];
        canvas.paint(bgra(self.fill), 0., 0.).ok()?;
        canvas.path(&shape);
        canvas.paint(bgra(self.line), d, 0.).ok()?;
        canvas.path(&shape);
        drop(canvas);
        Some(pixels)
    }
    fn upload(self, rt: &ID2D1RenderTarget, w: u32, h: u32) -> Option<ID2D1Bitmap> {
        let pixels = self.raster(w, h)?;
        unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(pixels.as_ptr().cast()),
                w * 4,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                },
            )
        }
        .ok()
    }
}

/// Keep the shadow, backdrop, text and icon edges in the same transform and
/// opacity group. Nested layers (e.g. a pressed button) use the second slot.
#[must_use]
pub struct PopupPaint<'a> {
    rt: &'a ID2D1RenderTarget,
    old: windows_numerics::Matrix3x2,
    layer: Option<opacity::OpacityLayer<'a>>,
    pub alpha: f32,
}
impl Drop for PopupPaint<'_> {
    fn drop(&mut self) {
        drop(self.layer.take());
        unsafe { self.rt.SetTransform(&self.old) }
    }
}

impl Ink {
    pub fn popup_layer(
        &self,
        r: R,
        transform: windows_numerics::Matrix3x2,
        alpha: f32,
    ) -> PopupPaint<'_> {
        let mut old = windows_numerics::Matrix3x2::identity();
        unsafe {
            self.rt.GetTransform(&mut old);
            self.rt.SetTransform(&transform);
        }
        let layer = self.opacity_layer(r.pad(-PAD - DEPTH - 1.), alpha);
        PopupPaint {
            rt: &self.rt,
            old,
            alpha: if layer.is_some() { 1. } else { alpha },
            layer,
        }
    }
    pub fn menu_backdrop(&self, visual: R, base: R, fill: u32, line: u32, dark: bool, alpha: f32) {
        if alpha <= 0. {
            return;
        }
        let mut dpi = 96.;
        unsafe { self.rt.GetDpi(&mut dpi, &mut 0.) }
        let card = Card {
            w: base.2,
            h: base.3,
            d: dpi / 96.,
            fill,
            line,
            dark,
        };
        if let Some((w, h)) = card.size() {
            let mut cache = self.menu.borrow_mut();
            if cache.as_ref().is_none_or(|old| old.card != card) {
                *cache = Some(Backdrop {
                    card,
                    bitmap: card.upload(&self.rt, w, h),
                });
            }
            if let Some(bitmap) = cache.as_ref().and_then(|entry| entry.bitmap.as_ref()) {
                let dst = card.destination(visual, w, h);
                unsafe {
                    self.rt.DrawBitmap(
                        bitmap,
                        Some(&rect(dst)),
                        alpha,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    )
                }
                return;
            }
        }
        // Oversized or failed texture allocation must never hide the menu.
        self.surface(visual, RADIUS, Some(fill), Some(line), alpha)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_backdrop_blurs_below_a_single_dip_theme_stroke() {
        crate::ink::test_skia();
        let mut lower = [0; 2];
        for (i, (fill, line)) in [(0x1e1e1e, 0x3b3b3b), (0xf9f9f9, 0xd4d4d4)]
            .into_iter()
            .enumerate()
        {
            let card = Card {
                w: 128.,
                h: 66.,
                d: 2.,
                fill,
                line,
                dark: i == 0,
            };
            let (w, h) = card.size().unwrap();
            let buf = card.raster(w, h).unwrap();
            let at = |x: u32, y: u32| {
                let p = ((w * y + x) * 4) as usize;
                [buf[p], buf[p + 1], buf[p + 2], buf[p + 3]]
            };
            let x = w / 2;
            let top = (PAD * card.d) as u32;
            let bottom = ((PAD + card.h) * card.d) as u32;
            assert_eq!(at(0, 0), [0; 4]);
            assert!(at(top, top)[3] < 128);
            for y in [top, top + 1] {
                assert_eq!(at(x, y), [line as u8, line as u8, line as u8, 255])
            }
            assert_eq!(at(x, top + 2), [fill as u8, fill as u8, fill as u8, 255]);
            let near = at(x, bottom + 4)[3];
            let far = at(x, bottom + 20)[3];
            assert!(near > far && far > 0 && near > at(x, top - 5)[3]);
            assert_eq!(at(x, bottom + 4), [0, 0, 0, near]);
            lower[i] = near;
        }
        assert!(lower[0] as u16 > 2 * lower[1] as u16);
    }
    #[test]
    fn menu_backdrop_fractional_dpi_has_no_resize_drift() {
        let card = Card {
            w: 379.5,
            h: 374.,
            d: 1.35,
            fill: 0,
            line: 0,
            dark: true,
        };
        let (w, h) = card.size().unwrap();
        for s in [0.94, 1.] {
            let visual = R(117.3, 12.4, card.w * s, card.h * s);
            let dst = card.destination(visual, w, h);
            assert!(
                (dst.0 + (PAD + card.w) * card.d * dst.2 / w as f32 - visual.right()).abs() < 0.001
            );
            assert!(
                (dst.1 + (PAD + card.h) * card.d * dst.3 / h as f32 - visual.bottom()).abs()
                    < 0.001
            );
        }
        assert!(Card { d: 4., ..card }.size().is_some());
        assert!(Card { d: 20., ..card }.size().is_none());
    }
}
