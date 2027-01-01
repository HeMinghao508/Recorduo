//! Ten tabular DirectWrite figures per style. Rolling fields use a prefiltered
//! copy, while large stationary numerals animate a single cached GPU filter.
use super::*;
use std::collections::VecDeque;
use windows::core::Interface;

type Style = (u32, bool, u32, u32, u32, bool);
pub(super) type Atlases = VecDeque<(Style, Option<Sheet>)>;

enum Defocus {
    Fixed(ID2D1Bitmap),
    Variable(ID2D1DeviceContext, ID2D1Effect),
}
pub(super) struct Sheet {
    sharp: ID2D1Bitmap,
    soft: Option<Defocus>,
    cell: [f32; 2],
}
impl Sheet {
    fn build(ink: &Ink, px: u32, bold: bool, color: u32, dx: f32, dy: f32, variable: bool) -> Result<Self> {
        let em = px as f32 * 0.25;
        let w = (em * 1.45 * dx).ceil() as u32;
        let h = (em * 1.9 * dy).ceil() as u32;
        let dims = D2D_SIZE_U {
            width: w * 10,
            height: h,
        };
        let (width, height) = (w as f32 / dx, h as f32 / dy);
        let target = || unsafe {
            ink.rt.CreateCompatibleRenderTarget(
                None,
                Some(&dims),
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )
        };
        let strip = target()?;
        let box_ = R(0., 0., width, height);
        let glyphs = (0..10)
            .map(|n| text::layout(ink, &n.to_string(), box_, px, bold, 1))
            .collect::<Result<Vec<_>>>()?;
        unsafe {
            strip.SetDpi(dx * 96., dy * 96.);
            strip.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = strip.CreateSolidColorBrush(&rgba(color, 1.), None)?;
            strip.BeginDraw();
            strip.Clear(None);
            for (i, glyph) in glyphs.iter().enumerate() {
                strip.DrawTextLayout(
                    Vector2 {
                        X: i as f32 * width,
                        Y: 0.,
                    },
                    glyph,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            strip.EndDraw(None, None)?;
            let sharp = strip.GetBitmap()?;
            let defocus = || -> Result<Defocus> {
                let output = if variable { None } else { Some(target()?) };
                let ctx: ID2D1DeviceContext = match &output {
                    Some(bitmap) => {
                        bitmap.SetDpi(dx * 96., dy * 96.);
                        bitmap.cast()?
                    }
                    None => ink.rt.cast()?,
                };
                let fx = ctx.CreateEffect(&CLSID_D2D1GaussianBlur)?;
                fx.SetValue(
                    D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                    D2D1_PROPERTY_TYPE_ENUM,
                    &D2D1_BORDER_MODE_HARD.0.to_ne_bytes(),
                )?;
                fx.SetInput(0, &sharp, true);
                let Some(output) = output else {
                    return Ok(Defocus::Variable(ctx, fx));
                };
                let sigma = (em * 0.075).clamp(0.7, 3.6);
                fx.SetValue(
                    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &sigma.to_ne_bytes(),
                )?;
                let blurred = fx.GetOutput()?;
                output.BeginDraw();
                output.Clear(None);
                ctx.DrawImage(
                    &blurred,
                    None,
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_COPY,
                );
                output.EndDraw(None, None)?;
                Ok(Defocus::Fixed(output.GetBitmap()?))
            };
            Ok(Self {
                soft: defocus().ok(),
                sharp,
                cell: [width, height],
            })
        }
    }
}
impl Ink {
    /// Center a whole number as a unit and animate the Gaussian radius itself.
    pub fn defocused_number(
        &self, text: &str, bounds: R, size: f32, bold: bool, color: u32, opacity: f32, blur: f32,
    ) {
        if opacity < 0.002 || text.is_empty() || !text.bytes().all(|c| c.is_ascii_digit()) {
            return;
        }
        let advance = self.text_width("0123456789", size, bold) / 10.;
        let start = bounds.x() - (text.len() - 1) as f32 * advance * 0.5;
        let sigma = size * 0.15 * blur.clamp(0., 1.);
        for (i, c) in text.bytes().enumerate() {
            let center = [start + i as f32 * advance, bounds.y()];
            self.draw_digit(c - b'0', center, [0.; 2], size, bold, color, opacity, sigma, true);
        }
    }

    pub(crate) fn digit(
        &self,
        digit: u8,
        center: [f32; 2],
        offset: [f32; 2],
        size: f32,
        bold: bool,
        color: u32,
        opacity: f32,
        blur: f32,
    ) {
        self.draw_digit(digit, center, offset, size, bold, color, opacity, blur, false);
    }

    fn draw_digit(
        &self, digit: u8, center: [f32; 2], offset: [f32; 2], size: f32, bold: bool,
        color: u32, opacity: f32, blur: f32, variable: bool,
    ) {
        if opacity < 0.002 {
            return;
        }
        let (mut dx, mut dy) = (0., 0.);
        unsafe { self.rt.GetDpi(&mut dx, &mut dy) }
        let px = (size * 4.).round() as u32;
        let key = (px, bold, color, dx.to_bits(), dy.to_bits(), variable);
        let (dx, dy) = ((dx / 96.).max(0.5), (dy / 96.).max(0.5));
        let mut cache = self.digits.borrow_mut();
        let index = cache
            .iter()
            .position(|(k, _)| *k == key)
            .unwrap_or_else(|| {
                if cache.len() >= 8 {
                    cache.pop_front();
                }
                cache.push_back((key, Sheet::build(self, px, bold, color, dx, dy, variable).ok()));
                cache.len() - 1
            });
        let Some(sheet) = &cache[index].1 else {
            let _ = self.text(
                &digit.to_string(),
                R(
                    center[0] - size + offset[0],
                    center[1] - size + offset[1],
                    2. * size,
                    2. * size,
                ),
                size,
                bold,
                1,
                color,
                opacity,
            );
            return;
        };
        let [w, h] = sheet.cell;
        // Snap the resting position only. Preserve fractional travel between pixels.
        let x = ((center[0] - w * 0.5) * dx).round() / dx + offset[0];
        let y = ((center[1] - h * 0.5) * dy).round() / dy + offset[1];
        let src = rect(R(digit as f32 * w, 0., w, h));
        let scale = 1. - 0.18 * (offset[1].abs() / size).min(1.);
        let dst = rect(R(x, y, w, h).center(w * scale, h * scale));
        let draw = |image: &ID2D1Bitmap, amount: f32| {
            if amount > 0.002 {
                unsafe {
                    self.rt.DrawBitmap(
                        image,
                        Some(&dst),
                        opacity * amount,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        Some(&src),
                    )
                }
            }
        };
        match &sheet.soft {
            Some(Defocus::Fixed(soft)) if blur > 0.01 => {
                draw(soft, blur);
                draw(&sheet.sharp, 1. - blur);
            }
            Some(Defocus::Variable(ctx, fx)) if blur > 0.05 => unsafe {
                let filtered = fx.SetValue(
                    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &blur.to_ne_bytes(),
                ).and_then(|_| fx.GetOutput());
                if let Ok(image) = filtered {
                    let _fade = self.opacity_layer(R(x, y, w, h), opacity);
                    ctx.DrawImage(
                        &image, Some(&Vector2 { X: x, Y: y }), Some(&src),
                        D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER,
                    );
                } else {
                    draw(&sheet.sharp, 1.);
                }
            },
            _ => draw(&sheet.sharp, 1.),
        }
    }
}
