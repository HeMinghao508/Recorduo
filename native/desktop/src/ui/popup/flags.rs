//! Small language pictograms are local Skia shapes. The normal Picture cache
//! ties their Direct2D bitmaps to the active render target, not a global atlas.
use super::*;
use mio_skia::{Canvas, Contour};
use std::fmt::Write;

pub(in crate::ui) fn load_flags(images: &mut HashMap<String, Picture>) {
    for &(code, _) in locale::LANGUAGES {
        if let Ok(icon) = raster(code) {
            images.insert(format!("flag/{code}"), icon);
        }
    }
}

fn color(rgb: u32) -> [u8; 4] {
    (rgb | 0xff000000).to_le_bytes()
}

fn korea(c: &mut Canvas<'_>) -> Result<(), String> {
    let angle = (2_f32 / 3.).atan();
    let saved = c.save();
    c.translate(15., 10.);
    c.rotate_radians(angle);
    c.paint(color(0xcd2e3a), 0., 0.)?;
    c.circle([0., 0.], 5.);
    c.paint(color(0x0047a0), 0., 0.)?;
    let half = c.save();
    c.clip([-5., 0., 5., 5.]);
    c.circle([0., 0.], 5.);
    c.restore(half);
    c.circle([2.5, 0.], 2.5);
    c.paint(color(0xcd2e3a), 0., 0.)?;
    c.circle([-2.5, 0.], 2.5);
    c.restore(saved);
    c.paint(color(0x151515), 0.9, 0.)?;
    for (rotation, side, split) in [(angle, -1., 0), (angle, 1., 7), (-angle, -1., 2), (-angle, 1., 5)] {
        let saved = c.save();
        c.translate(15., 10.);
        c.rotate_radians(rotation);
        for i in 0..3 {
            let x = side * (7.5 + i as f32 * 1.4);
            if split & (1 << i) == 0 {
                c.line([x, -2.5], [x, 2.5]);
            } else {
                c.line([x, -2.5], [x, -0.5]);
                c.line([x, 0.5], [x, 2.5]);
            }
        }
        c.restore(saved);
    }
    Ok(())
}

fn raster(code: &str) -> Result<Picture, String> {
    let mut pixels = vec![0; 48 * 32 * 4];
    let mut c = Canvas::new(&mut pixels, 48, 32)?;
    c.scale(1.6, 1.6);
    let bounds = [0., 0., 30., 20.];
    c.clip_path(&Contour::contour(bounds, 3.2, 0., false)?);
    let base = match code {
        "zh" => 0xde2910,
        "zh-Hant" => 0xfe0000,
        "en" => 0x012169,
        "ja" | "ko" | "fr" => 0xffffff,
        "es" => 0xaa151b,
        _ => return Err(format!("Missing flag for {code}")),
    };
    c.paint(color(base), 0., 0.)?;
    c.rounded(bounds, 0.);
    match code {
        "en" => {
            c.paint(color(0xffffff), 4., 0.)?;
            c.path(&Contour::svg("M-3 -2L33 22M33 -2L-3 22")?);
            c.paint(color(0xc8102e), 1.5, 0.)?;
            c.path(&Contour::svg("M-3 -1L15 11M15 9L33 21M-3 21L15 9M15 11L33 -1")?);
            for (width, rgb) in [(6.6, 0xffffff), (4., 0xc8102e)] {
                c.paint(color(rgb), width, 0.)?;
                c.path(&Contour::svg("M0 10H30M15 0V20")?);
            }
        }
        "zh" => {
            let mut stars = String::new();
            for (x, y) in [(5_f32, 5_f32), (10., 2.), (12., 4.), (12., 7.), (10., 9.)] {
                let angle = if x == 5. { -std::f32::consts::FRAC_PI_2 } else { (5. - y).atan2(5. - x) };
                let radius = if x == 5. { 3. } else { 1. };
                for i in 0..10 {
                    let (s, c) = (angle + i as f32 * std::f32::consts::PI / 5.).sin_cos();
                    let r = if i % 2 == 0 { radius } else { radius * 0.381966 };
                    let command = if i == 0 { 'M' } else { 'L' };
                    let _ = write!(stars, "{command}{} {}", x + r * c, y + r * s);
                }
                stars.push('Z');
            }
            c.paint(color(0xffde00), 0., 0.)?;
            c.path(&Contour::svg(&stars)?);
        }
        "zh-Hant" => {
            c.paint(color(0x000095), 0., 0.)?;
            c.rounded([0., 0., 15., 10.], 0.);
            c.paint(color(0xffffff), 0., 0.)?;
            let saved = c.save();
            c.translate(7.5, 5.);
            let ray = Contour::svg("M-0.55 -2L0 -3.75L0.55 -2Z")?;
            for _ in 0..12 {
                c.path(&ray);
                c.rotate_radians(std::f32::consts::PI / 6.);
            }
            c.circle([0., 0.], 1.85);
            c.restore(saved);
        }
        "ja" => {
            c.paint(color(0xbc002d), 0., 0.)?;
            c.circle([15., 10.], 6.);
        }
        "ko" => korea(&mut c)?,
        "es" => {
            c.paint(color(0xf1bf00), 0., 0.)?;
            c.rounded([0., 5., 30., 15.], 0.);
            // The crest is only four pixels across at normal display scale.
            c.paint(color(0xaa151b), 0., 0.)?;
            c.path(&Contour::svg("M6 9H10V12Q8 15 6 12ZM6 7L7 7.5L8 6L9 7.5L10 7L9.5 8H6.5Z")?);
            c.paint(color(0xffffff), 0., 0.)?;
            c.rounded([8., 9., 10., 11.], 0.);
            c.rounded([6., 11., 8., 12.], 0.);
        }
        "fr" => {
            c.paint(color(0x002395), 0., 0.)?;
            c.rounded([0., 0., 10., 20.], 0.);
            c.paint(color(0xed2939), 0., 0.)?;
            c.rounded([20., 0., 30., 20.], 0.);
        }
        _ => unreachable!(),
    }
    drop(c);
    Ok(Picture::new((48, 32, pixels)))
}

pub(super) fn draw(images: &HashMap<String, Picture>, b: &Board, rect: R, code: &str, alpha: f32) {
    if !images.get(&format!("flag/{code}")).is_some_and(|icon| icon.draw_alpha(b.k, &b.k.rt, rect, alpha)) {
        let short = if code == "zh-Hant" { "繁" } else { code };
        let _ = b.k.text(short, rect, 10., true, 1, b.t.text, alpha);
    }
}
