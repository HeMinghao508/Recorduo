//! Group opacity for an inspector and a child control. D2D binds a layer
//! to its render target, so each Ink owns at most two, released on reset.
use super::*;
use std::{cell::RefMut, mem::ManuallyDrop};

#[must_use]
pub struct OpacityLayer<'a> {
    target: &'a ID2D1RenderTarget,
    _slot: RefMut<'a, Option<ID2D1Layer>>,
}
impl Drop for OpacityLayer<'_> {
    fn drop(&mut self) {
        // Each guard owns exactly one push and is held for the draw scope.
        unsafe { self.target.PopLayer() }
    }
}

impl Ink {
    pub fn opacity_layer(&self, bounds: R, alpha: f32) -> Option<OpacityLayer<'_>> {
        if !(0.0..1.0).contains(&alpha) || bounds.2 <= 0. || bounds.3 <= 0. {
            return None;
        }
        self.push_opacity(bounds, alpha, None)
    }

    /// Fade content at the top and bottom of a vertical viewport.
    pub fn vertical_edge_fade(&self, bounds: R) -> Option<OpacityLayer<'_>> {
        if bounds.2 <= 0. || bounds.3 <= 0. {
            return None;
        }
        let start = Vector2 { X: 0., Y: bounds.1 };
        let end = Vector2 { X: 0., Y: bounds.bottom() };
        let brush = self.edge_fade.get_or_init(|| unsafe {
            let stops = [(0., 0.), (0.16, 1.), (0.84, 1.), (1., 0.)]
                .map(|(position, a)| D2D1_GRADIENT_STOP { position, color: rgba(0xffffff, a) });
            let colors = self.rt.CreateGradientStopCollection(
                &stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP,
            ).ok()?;
            self.rt.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: start, endPoint: end },
                None, &colors,
            ).ok()
        }).as_ref()?;
        unsafe {
            brush.SetStartPoint(start);
            brush.SetEndPoint(end);
        }
        self.push_opacity(bounds, 1., Some(brush.clone().into()))
    }

    fn push_opacity(&self, bounds: R, alpha: f32, mask: Option<ID2D1Brush>) -> Option<OpacityLayer<'_>> {
        let mut slot = self.layers.iter().find_map(|s| s.try_borrow_mut().ok())?;
        // The layer grows to the required device bounds. On allocation
        // failure callers keep using their individual brush opacities.
        unsafe {
            if slot.is_none() {
                *slot = Some(
                    self.rt
                        .CreateLayer(Some(&D2D_SIZE_F {
                            width: bounds.2,
                            height: bounds.3,
                        }))
                        .ok()?,
                );
            }
            let layer = slot.as_ref()?;
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: rect(bounds),
                maskTransform: windows_numerics::Matrix3x2::identity(),
                opacity: alpha,
                opacityBrush: ManuallyDrop::new(mask),
                ..Default::default()
            };
            self.rt.PushLayer(&params, layer);
            ManuallyDrop::drop(&mut params.opacityBrush);
        }
        Some(OpacityLayer {
            target: &self.rt,
            _slot: slot,
        })
    }
}
