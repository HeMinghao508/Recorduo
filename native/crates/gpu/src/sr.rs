//! Shared 2x residual CNN for screen pixels and captured cursors.
//! Only numeric coefficients are read from the pinned MIT-licensed Anime4K
//! file. All executable shader code is compiled from local built-in HLSL.
use std::sync::{
    OnceLock,
    atomic::{AtomicU8, AtomicU64, Ordering},
};

pub(crate) type Weights = [[f32; 4]; 256];
pub(crate) static WEIGHTS: OnceLock<Weights> = OnceLock::new();
static REVISION: AtomicU64 = AtomicU64::new(0);
static ENGINE: AtomicU8 = AtomicU8::new(0);

pub fn ready() -> bool {
    WEIGHTS.get().is_some()
}
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}
pub fn changed() {
    REVISION.fetch_add(1, Ordering::Release);
}
pub(crate) fn report(engine: u8) {
    ENGINE.store(engine, Ordering::Release);
}
pub fn engine() -> &'static str {
    match ENGINE.load(Ordering::Acquire) {
        1 => "generic",
        2 => "rtx",
        3 => "fallback",
        4 => "unavailable",
        _ => "idle",
    }
}

fn parse(data: &[u8]) -> Option<Weights> {
    let mut weights = [[0.; 4]; 256];
    let mut count = 0;
    let mut layers = 0;
    for line in std::str::from_utf8(data).ok()?.lines() {
        let (args, n) = if let Some((_, rest)) = line.split_once("mat4(") {
            (rest, 16)
        } else if let Some(rest) = line.trim().strip_prefix("result += vec4(") {
            if [144, 436, 728, 1020].get(layers) != Some(&count) {
                return None;
            }
            layers += 1;
            (rest, 4)
        } else {
            continue;
        };
        let mut args = args.split_once(')')?.0.split(',');
        for _ in 0..n {
            let v = args.next()?.trim().parse::<f32>().ok()?;
            if !v.is_finite() {
                return None;
            }
            weights.get_mut(count / 4)?[count % 4] = v;
            count += 1;
        }
        if args.next().is_some() {
            return None;
        }
    }
    (layers == 4 && count == 1024).then_some(weights)
}

pub fn install_verified(data: &[u8]) -> Result<(), String> {
    if ready() {
        return Ok(());
    }
    let weights = parse(data).ok_or("无效的超分辨率模型")?;
    // This is invoked by the model worker. Do not compile on the first
    // frame requested by the timeline.
    crate::device::warm_sr();
    if WEIGHTS.set(weights).is_ok() {
        changed();
    }
    Ok(())
}

type Pixel = [f32; 4];

// Column-major matrices, dx then dy, positive and negative channels
// separated after the first convolution. Shares the GPU coefficient layout.
fn infer(input: &[Pixel], w: usize, h: usize, weights: &Weights) -> Vec<Pixel> {
    let mut a = input.to_vec();
    let mut b = vec![[0.; 4]; w * h];
    for base in [0, 37, 110, 183] {
        let first = base == 0;
        for y in 0..h {
            for x in 0..w {
                let mut acc = weights[base + if first { 36 } else { 72 }];
                let mut k = base;
                for dx in [x.saturating_sub(1), x, (x + 1).min(w - 1)] {
                    for dy in [y.saturating_sub(1), y, (y + 1).min(h - 1)] {
                        let sample = a[dy * w + dx];
                        for (c, v) in sample.into_iter().enumerate() {
                            let col = weights[k + c + if !first && v < 0. { 36 } else { 0 }];
                            let val = if first { v } else { v.abs() };
                            for j in 0..4 {
                                acc[j] += col[j] * val;
                            }
                        }
                        k += 4;
                    }
                }
                b[y * w + x] = acc;
            }
        }
        std::mem::swap(&mut a, &mut b);
    }
    a
}

/// Recover premultiplied edges by upscaling against both black and white.
/// This also reconstructs the silhouette of monochrome tools, without
/// introducing a matte or enlarging the logical cursor rectangle.
pub fn upscale_cursor(pixels: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let weights = WEIGHTS.get()?;
    if !(1..=256).contains(&w) || !(1..=256).contains(&h) || pixels.len() != w * h * 4 {
        return None;
    }
    let raw: Vec<Pixel> = pixels
        .chunks_exact(4)
        .map(|p| [p[2], p[1], p[0], p[3]].map(|v| v as f32 / 255.))
        .collect();
    let light: Vec<Pixel> = raw
        .iter()
        .map(|p| {
            let white = 1. - p[3];
            [p[0] + white, p[1] + white, p[2] + white, 1.]
        })
        .collect();
    let black = infer(&raw, w, h, weights);
    let white = infer(&light, w, h, weights);
    let mut result = Vec::with_capacity(16 * w * h);
    for y in 0..2 * h {
        for x in 0..2 * w {
            let i = y / 2 * w + x / 2;
            let j = (y % 2) * 2 + x % 2;
            let nx = if x % 2 == 0 {
                (x / 2).saturating_sub(1)
            } else {
                (x / 2 + 1).min(w - 1)
            };
            let ny = if y % 2 == 0 {
                (y / 2).saturating_sub(1)
            } else {
                (y / 2 + 1).min(h - 1)
            };
            let base = |c: usize| {
                (9. * raw[i][c]
                    + 3. * raw[y / 2 * w + nx][c]
                    + 3. * raw[ny * w + x / 2][c]
                    + raw[ny * w + nx][c])
                    * 0.0625
            };
            let coverage = base(3);
            if coverage == 0. {
                result.extend_from_slice(&[0; 4]);
                continue;
            }
            let delta = black[i][j].clamp(-0.22, 0.22);
            let alpha = if coverage >= 1. {
                1.
            } else {
                (coverage + delta - white[i][j].clamp(-0.22, 0.22)).clamp(0., 1.)
            };
            for c in [2, 1, 0] {
                result.push(((base(c) + delta).clamp(0., alpha) * 255.).round() as u8);
            }
            result.push((alpha * 255.).round() as u8);
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_partial_or_executable_model_data() {
        assert!(parse(b"void main() { discard; }").is_none());
        assert!(parse(b"result += vec4(0,0,0,0);").is_none());
        assert!(upscale_cursor(&[], usize::MAX, 1).is_none());
    }
}
