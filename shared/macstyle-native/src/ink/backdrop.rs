//! A per-render-target GPU snapshot. Always copy the current background
//! before drawing the dialog so dragging a card cannot leave a ghost behind.
use super::*;
use std::cell::Cell;
use windows::core::Interface;

struct Blur {
    source: ID2D1Bitmap,
    effect: ID2D1Effect,
    context: ID2D1DeviceContext,
    dpi: (f32, f32),
}
impl Blur {
    fn new(rt: &ID2D1RenderTarget, dpi: (f32, f32)) -> Result<Self> {
        unsafe {
            let context: ID2D1DeviceContext = rt.cast()?;
            let source = rt.CreateBitmap(
                rt.GetPixelSize(),
                None,
                0,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: rt.GetPixelFormat(),
                    dpiX: dpi.0,
                    dpiY: dpi.1,
                },
            )?;
            let effect = context.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            effect.SetValue(
                D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &D2D1_BORDER_MODE_HARD.0.to_ne_bytes(),
            )?;
            Ok(Self {
                source,
                effect,
                context,
                dpi,
            })
        }
    }
    fn draw(&self, rt: &ID2D1RenderTarget, sigma: f32) -> Result<()> {
        unsafe {
            self.source.CopyFromRenderTarget(None, rt, None)?;
            self.effect.SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sigma.to_ne_bytes(),
            )?;
            self.effect.SetInput(0, &self.source, true);
            let image = self.effect.GetOutput()?;
            // Source copy preserves the alpha of video cutouts. Source-over
            // would accumulate alpha on partially transparent boundaries.
            self.context.DrawImage(
                &image,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_COPY,
            );
            Ok(())
        }
    }
}
#[derive(Default)]
pub(super) struct Backdrop {
    blur: RefCell<Option<Blur>>,
    sigma: Cell<f32>,
}
impl Ink {
    fn blur_background(&self, sigma: f32) -> Result<()> {
        let mut dpi = (0., 0.);
        unsafe {
            self.rt.GetDpi(&mut dpi.0, &mut dpi.1);
        }
        let mut cache = self.backdrop.blur.borrow_mut();
        if cache.as_ref().is_none_or(|b| b.dpi != dpi) {
            *cache = Some(Blur::new(&self.rt, dpi)?);
        }
        cache.as_ref().unwrap().draw(&self.rt, sigma)
    }
    /// Blur the current frame before drawing a sharp foreground. The compositor
    /// consumes the same sigma for external layers via `take_modal_blur`.
    pub fn gaussian_backdrop(&self, sigma: f32) {
        let sigma = sigma.clamp(0., 32.);
        if sigma >= 0.05 && self.blur_background(sigma).is_ok() {
            self.backdrop.sigma.set(sigma);
        }
    }

    /// Call outside all clips/layers and before any dialog content. On targets
    /// without Direct2D effects, retain the same dimming and input behavior.
    pub fn modal_backdrop(&self, bounds: R, amount: f32) {
        let t = amount.clamp(0., 1.);
        self.gaussian_backdrop(crate::modal::SIGMA * t);
        self.rect(bounds, 0, crate::modal::DIM * t, 0.);
    }

    /// Consume once at the end of every rendered frame. External composition
    /// layers can apply this same standard deviation in DIPs behind the UI.
    /// The first unobscured frame releases the temporary bitmap and effect.
    pub fn take_modal_blur(&self) -> f32 {
        let sigma = self.backdrop.sigma.replace(0.);
        if sigma == 0. {
            self.backdrop.blur.borrow_mut().take();
        }
        sigma
    }
}
