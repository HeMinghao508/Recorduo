//! Shared coordinate plan for the scalar reference and the compute shader.
//! Keep arithmetic in f32 in the same order as the original SKRect mapping.

use crate::invalid;
use windows::core::Result;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FrameSize {
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl FrameSize {
    pub fn new(width: usize, height: usize) -> Result<Self> {
        if !(2..=8192).contains(&width)
            || !(2..=8192).contains(&height)
            || width * height > 8_388_608
        {
            return Err(invalid("Unsupported shutter dimensions"));
        }
        Ok(Self { width, height })
    }

    pub fn width(self) -> usize {
        self.width
    }
    pub fn height(self) -> usize {
        self.height
    }
    pub fn row_bytes(self) -> usize {
        self.width * 4
    }
    pub(crate) fn edge(self) -> usize {
        self.width.max(self.height)
    }

    pub(crate) fn validate(self, bytes: usize, stride: usize) -> Result<()> {
        // The final row need not contain padding.
        if stride < self.row_bytes()
            || stride > u32::MAX as usize
            || bytes < (self.height - 1) * stride + self.row_bytes()
        {
            return Err(invalid("Invalid BGRA buffer or pitch"));
        }
        Ok(())
    }

    pub fn fits_budget(self, budget: u64, used: u64) -> bool {
        budget.saturating_sub(used) >= (self.width * self.height * 12) as u64 + (32 << 20)
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn from_xywh(left: f32, top: f32, width: f32, height: f32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn axes(self, size: FrameSize) -> Result<[Axis; 2]> {
        Ok([
            Axis::new(size.width, self.left, self.right)?,
            Axis::new(size.height, self.top, self.bottom)?,
        ])
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ExposurePass {
    pub past: Rect,
    pub future: Rect,
}

#[derive(Copy, Clone)]
struct Axis {
    scale: f32,
    offset: f32,
}

impl Axis {
    fn new(length: usize, start: f32, end: f32) -> Result<Self> {
        let scale = length as f32 / (end - start);
        let offset = (0.5 - start) * scale - 0.5;
        if scale <= 0.0
            || !offset.is_finite()
            || !((length - 1) as f32 * scale + offset).is_finite()
        {
            return Err(invalid("Degenerate or nonfinite shutter projection"));
        }
        Ok(Self { scale, offset })
    }

    fn pack(self, index: usize, length: usize, precision: f32) -> u32 {
        let end = (length - 1) as f32;
        let mut p = (index as f32 * self.scale + self.offset).abs();
        if p > end {
            p = (2.0 * end - p).max(0.0);
        }
        let base = (p as usize).min(length - 2);
        let weight = ((p - base as f32) * precision + 0.5) as u32;
        base as u32 | (weight << 16)
    }
}

impl ExposurePass {
    pub(crate) fn validate(self, size: FrameSize) -> Result<()> {
        self.past.axes(size)?;
        self.future.axes(size)?;
        Ok(())
    }

    /// An R32G32_UINT texture with two rows. XY lanes store past and future.
    /// The low 16 bits are the texel index, the high bits the interpolation weight.
    pub fn coordinates(self, size: FrameSize, table: &mut [u32]) -> Result<()> {
        if table.len() != size.edge() * 4 {
            return Err(invalid("Wrong shutter map size"));
        }
        let past = self.past.axes(size)?;
        let future = self.future.axes(size)?;
        for (axis, length, precision) in [(0, size.width, 64.0), (1, size.height, 32767.0)] {
            let offset = axis * size.edge() * 2;
            for (i, pair) in table[offset..offset + 2 * length]
                .chunks_exact_mut(2)
                .enumerate()
            {
                pair[0] = past[axis].pack(i, length, precision);
                pair[1] = future[axis].pack(i, length, precision);
            }
        }
        Ok(())
    }
}

/// Portable scalar oracle and fallback, preserving the old fixed-point rounding on alpha too.
pub fn filter_bgra(
    size: FrameSize,
    source: &[u8],
    source_pitch: usize,
    destination: &mut [u8],
    destination_pitch: usize,
    pass: ExposurePass,
) -> Result<()> {
    size.validate(source.len(), source_pitch)?;
    size.validate(destination.len(), destination_pitch)?;
    let mut table = vec![0; size.edge() * 4];
    pass.coordinates(size, &mut table)?;
    let (xs, ys) = table.split_at(size.edge() * 2);
    for y in 0..size.height {
        let row = &mut destination[y * destination_pitch..][..size.row_bytes()];
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            for (channel, value) in pixel.iter_mut().enumerate() {
                let sample = |n: usize| {
                    let px = xs[2 * x + n];
                    let py = ys[2 * y + n];
                    let index =
                        (py & 65535) as usize * source_pitch + (px & 65535) as usize * 4 + channel;
                    let wx = (px >> 16) as i32;
                    let wy = (py >> 16) as i32;
                    let line =
                        |i: usize| i32::from(source[i]) * (64 - wx) + i32::from(source[i + 4]) * wx;
                    let a = line(index);
                    let b = line(index + source_pitch);
                    a + (((b - a) * wy + 16384) >> 15)
                };
                let sum = sample(0) + sample(1);
                *value = ((sum + 63 + ((sum >> 7) & 1)) >> 7) as u8;
            }
        }
    }
    Ok(())
}
