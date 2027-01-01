//! The small inspector previews share the target's bounded layer pool.
//! Drawing them here keeps all Direct2D resources scoped to their owning Ink.
use super::*;
use std::mem::ManuallyDrop;
use windows::core::Interface;

impl Ink {
    pub fn sample_blend(&self, r: R, from: u32, to: u32, alpha: f32) -> Result<()> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.,
                color: rgba(from, alpha),
            },
            D2D1_GRADIENT_STOP {
                position: 1.,
                color: rgba(to, alpha),
            },
        ];
        let brush = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 {
                X: r.0 + 0.09 * r.2,
                Y: r.1,
            },
            endPoint: Vector2 {
                X: r.0 + 0.91 * r.2,
                Y: r.bottom(),
            },
        };
        unsafe {
            let collection = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let fill = self
                .rt
                .CreateLinearGradientBrush(&brush, None, &collection)?;
            self.rt.FillRoundedRectangle(&round(r, 6.), &fill);
        }
        Ok(())
    }
    pub fn sample_image(&self, r: R, draw: impl FnOnce() -> bool) -> Option<bool> {
        struct Pushed<'a>(&'a ID2D1RenderTarget);
        impl Drop for Pushed<'_> {
            fn drop(&mut self) {
                unsafe { self.0.PopLayer() }
            }
        }
        let mut layer = self.layers.iter().find_map(|s| s.try_borrow_mut().ok())?;
        unsafe {
            if layer.is_none() {
                *layer = Some(
                    self.rt
                        .CreateLayer(Some(&D2D_SIZE_F {
                            width: r.2,
                            height: r.3,
                        }))
                        .ok()?,
                );
            }
            let mask = self
                .factory
                .CreateRoundedRectangleGeometry(&round(r, 6.))
                .ok()?;
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: rect(r),
                geometricMask: ManuallyDrop::new(Some(mask.cast().ok()?)),
                maskTransform: windows_numerics::Matrix3x2::identity(),
                opacity: 1.,
                ..Default::default()
            };
            self.rt.PushLayer(&params, layer.as_ref());
            // PushLayer retains the interface for use by the render target.
            ManuallyDrop::drop(&mut params.geometricMask);
        }
        let _guard = Pushed(&self.rt);
        Some(draw())
    }
}

impl Ink {
    // The gradient belongs to the entire 65 DIP scale, including the part
    // beyond the current peak. Keep one brush per target like the slider face.
    pub(super) fn monitor_brush(rt: &ID2D1RenderTarget) -> Result<ID2D1LinearGradientBrush> {
        let stop = |db: f32, code| D2D1_GRADIENT_STOP {
            position: (db + 25.) / 25.,
            color: rgba(code, 1.),
        };
        let stops = [
            stop(-25., 0x6ece9a),
            stop(-12., 0x6ece9a),
            stop(-6., 0xf1c35b),
            stop(0., 0xf16060),
        ];
        unsafe {
            let colors =
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            rt.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2::default(),
                    endPoint: Vector2 { X: 65., Y: 0. },
                },
                None,
                &colors,
            )
        }
    }
    pub fn monitor_fill(&self, track: R, db: f32) {
        let fill = R(
            track.0,
            track.1,
            track.2 * ((db + 25.) / 25.).clamp(0., 1.),
            track.3,
        );
        if fill.2 <= 0. {
            return;
        }
        if let Some(brush) = &self.meter {
            unsafe {
                brush.SetStartPoint(Vector2 {
                    X: track.0,
                    Y: track.1,
                });
                brush.SetEndPoint(Vector2 {
                    X: track.right(),
                    Y: track.1,
                });
                self.rt.FillRoundedRectangle(&round(fill, 2.), brush);
            }
        } else {
            let color = if db <= -12. {
                0x6ece9a
            } else if db <= -6. {
                0xf1c35b
            } else {
                0xf16060
            };
            self.rect(fill, color, 1., 2.)
        }
    }
}
