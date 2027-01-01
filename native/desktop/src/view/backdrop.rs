//! The preview is a separate swap chain under the transparent cutout.
//! Apply blur after the child's fit transform so strength stays in display
//! pixels at every preview resolution. Chrome already carries the dim layer.
use super::*;

pub(super) struct VideoBackdrop {
    pub(super) visual: IDCompositionVisual,
    effect: Option<IDCompositionGaussianBlurEffect>,
    sigma: f32,
    unavailable: bool,
}

impl VideoBackdrop {
    pub(super) fn new(dc: &IDCompositionDevice, video: &IDCompositionVisual) -> Result<Self> {
        unsafe {
            let visual = dc.CreateVisual()?;
            visual.AddVisual(video, false, None::<&IDCompositionVisual>)?;
            Ok(Self {
                visual,
                effect: None,
                sigma: 0.,
                unavailable: false,
            })
        }
    }

    fn attach(
        &self,
        dc: &IDCompositionDevice,
        sigma: f32,
    ) -> Result<IDCompositionGaussianBlurEffect> {
        unsafe {
            let blur = dc
                .cast::<IDCompositionDevice3>()?
                .CreateGaussianBlurEffect()?;
            blur.SetBorderMode(D2D1_BORDER_MODE_HARD)?;
            blur.SetStandardDeviation2(sigma)?;
            self.visual.SetEffect(&blur)?;
            Ok(blur)
        }
    }

    // Commit alongside chrome and the video transform in Painter::submit.
    pub(super) fn update(&mut self, dc: &IDCompositionDevice, sigma: f32) -> Result<()> {
        if self.unavailable || self.sigma == sigma {
            return Ok(());
        }
        if let Some(effect) = &self.effect {
            if sigma > 0. && unsafe { effect.SetStandardDeviation2(sigma) }.is_ok() {
                self.sigma = sigma;
                return Ok(());
            }
            // Never leave an earlier blur attached after dismissal. A failed
            // detach uses the renderer's normal device-recovery path.
            unsafe { self.visual.SetEffect(None::<&IDCompositionEffect>)? };
            self.effect = None;
            self.sigma = 0.;
            self.unavailable = sigma > 0.;
        } else if sigma > 0. {
            match self.attach(dc, sigma) {
                Ok(effect) => {
                    self.effect = Some(effect);
                    self.sigma = sigma;
                }
                Err(_) => self.unavailable = true,
            }
        }
        Ok(())
    }
}

#[test]
#[ignore = "Isolated Win32 desktop with a private DComp target and generated swap chain."]
fn private_modal_blur_tracks_video_and_owner_enable() {
    use crate::shell::native_tests::{isolated_window, private_desktop};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    private_desktop(|| {
        isolated_window(|hwnd, _| {
            let mut p = Painter::new(hwnd as isize).unwrap();
            let v = Frame::new(&p, (160, 90, 1.)).unwrap();
            for (d, amount) in [(1., 0.), (1., 0.5), (1.5, 1.), (1.5, 0.)] {
                p.render(
                    720,
                    420,
                    d,
                    |ink| {
                        let area = R(0., 0., 720. / d, 420. / d);
                        ink.rect(area, 0xffffff, 1., 0.);
                        if amount > 0. {
                            ink.modal_backdrop(area, amount);
                        }
                        R(20., 20., 320., 180.)
                    },
                    Some((v.swap.clone(), 160, 90)),
                )
                .unwrap();
                p.submit(None, None, None).unwrap();
                assert!(
                    (p.backdrop.sigma - macstyle_ui_native::modal::SIGMA * d * amount).abs()
                        < 0.001
                );
                assert_eq!(p.backdrop.effect.is_some(), amount > 0.);
                unsafe {
                    EnableWindow(hwnd, 0);
                }
                assert_eq!(p.modal_owner.active(), amount == 0.);
                unsafe {
                    EnableWindow(hwnd, 1);
                }
                assert!(!p.modal_owner.active());
            }
        })
    });
}
