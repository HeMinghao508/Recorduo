//! Captured or replacement PNG processing. Runs once per atlas miss.
use super::super::images;
use super::atlas::Artwork;
use mio_core::cursor::icons::Asset;
use mio_gpu::Rect;

use mio_skia::{Canvas, Image};

fn sharpen(bytes: &mut [u8], w: usize, h: usize, s: f32, offset: usize) {
    let mut straight = bytes.to_vec();
    for px in straight.chunks_exact_mut(4) {
        // The original bitmap exposes unpremultiplied SKColor with
        // a 24-bit reciprocal table, including its tie behavior.
        let a = px[3] as u32;
        if a > 0 {
            let scale = ((255u32 << 24) + (a >> 1)) / a;
            for x in &mut px[..3] {
                *x = (((*x as u64 * scale as u64) + (1 << 23)) >> 24) as u8;
            }
        }
    }
    for (i, px) in bytes.chunks_exact_mut(4).enumerate() {
        if px[3] == 0 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        let neighbors = [
            i - x.min(offset),
            i + (w - 1 - x).min(offset),
            i - y.min(offset) * w,
            i + (h - 1 - y).min(offset) * w,
        ];
        let a = neighbors
            .iter()
            .map(|j| straight[4 * j + 3] as f32)
            .sum::<f32>();
        let alpha = px[3] as f32;
        px[3] = (alpha + (alpha - a * 0.25) * s * 1.25) as u8;
        for c in 0..3 {
            let center = straight[4 * i + c] as f32;
            let average = neighbors
                .iter()
                .map(|j| straight[4 * j + c] as f32 * straight[4 * j + 3] as f32)
                .sum::<f32>()
                * (1. / a.max(1.));
            let v = (center + ((center - average) * s).clamp(-26., 26.)) as u8;
            px[c] = ((v as u32 * px[3] as u32 + 127) / 255) as u8;
        }
    }
}
pub(super) fn make(
    asset: &Asset,
    strength: f32,
    reference: i32,
    shadow: bool,
) -> Result<Option<Artwork>, String> {
    let (w, h) = (asset.width as usize, asset.height as usize);
    if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
        return Ok(None);
    }
    let Some(input) = images::decode_cursor(&asset.png.png, w, h) else {
        return Ok(None);
    };
    render(asset, strength, reference, shadow, &input, 1).map(Some)
}

// Keep the recorded coordinate space for size and hotspot even when the
// artwork has twice as many pixels along both axes.
pub(super) fn render(
    asset: &Asset,
    strength: f32,
    reference: i32,
    shadow: bool,
    input: &[u8],
    density: usize,
) -> Result<Artwork, String> {
    let (w, h) = (asset.width as usize, asset.height as usize);
    let edge = w.max(h) as f32;
    let factor = (192. / edge).clamp(density as f32, 8.);
    let width = (w as f32 * factor).round_ties_even() as usize;
    let height = (h as f32 * factor).round_ties_even() as usize;
    let mut bytes = if density == 2 && factor == 2. {
        input.to_vec()
    } else {
        let mut bytes = vec![0u8; width * height * 4];
        let image = Image::copy(input, w * density, h * density, false)?;
        Canvas::new(&mut bytes, width, height)?.mitchell(&image, width, height)?;
        bytes
    };
    if strength > 0. {
        sharpen(
            &mut bytes,
            width,
            height,
            strength,
            ((factor as f64 * 0.44).round_ties_even() as usize).max(1),
        );
    }
    let size = 0.6
        * (if reference > 0 {
            reference as f32
        } else {
            edge
        })
        .min(96.)
        / edge;
    let rect = Rect::from_xywh(
        -(asset.hot_x as f32) * size,
        -(asset.hot_y as f32) * size,
        w as f32 * size,
        h as f32 * size,
    );
    let art = Artwork {
        width,
        height,
        rect,
        bytes,
    };
    if shadow { shadowed(art) } else { Ok(art) }
}
fn shadowed(art: Artwork) -> Result<Artwork, String> {
    let r = art.rect;
    let (w, h) = (art.width, art.height);
    let (dx, dy) = ((r.right - r.left) / w as f32, (r.bottom - r.top) / h as f32);
    let scale = ((r.right - r.left).max(r.bottom - r.top) / 22.).min(1.);
    let (sigma, drop) = (1.28 * scale, 1.55 * scale);
    let mx = (sigma * 3.5 / dx).ceil() as usize;
    let my = ((sigma * 3.5 + drop) / dy).ceil() as usize;
    let (width, height) = (w + 2 * mx, h + 2 * my);
    let mut bytes = vec![0u8; width * height * 4];
    let image = Image::copy(&art.bytes, w, h, false)?;
    Canvas::new(&mut bytes, width, height)?.shadowed_image(
        &image,
        [mx as f32, my as f32],
        drop / dy,
        [sigma / dx, sigma / dy],
        121,
    )?;
    let rect = Rect {
        left: r.left - mx as f32 * dx,
        top: r.top - my as f32 * dy,
        right: r.right + mx as f32 * dx,
        bottom: r.bottom + my as f32 * dy,
    };
    Ok(Artwork {
        width,
        height,
        rect,
        bytes,
    })
}
