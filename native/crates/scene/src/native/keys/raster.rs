use mio_gpu::{Bgra, FrameSize, GpuCanvas, Placement, Rect, Sprite, Stamp};
use mio_skia::Canvas;

pub(in crate::native) fn union(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}
pub(in crate::native) fn scaled(r: Rect, u: f32) -> Rect {
    Rect {
        left: r.left * u,
        top: r.top * u,
        right: r.right * u,
        bottom: r.bottom * u,
    }
}

pub(super) fn extent(r: Rect, size: FrameSize) -> Option<(f32, f32, usize, usize)> {
    let x = (r.left.floor() - 3.).max(0.);
    let y = (r.top.floor() - 3.).max(0.);
    let w = ((r.right.ceil() + 3.).min(size.width() as f32) - x) as usize;
    let h = ((r.bottom.ceil() + 3.).min(size.height() as f32) - y) as usize;
    (w != 0 && h != 0).then(|| (x, y, w.next_multiple_of(64), h.next_multiple_of(64)))
}
#[derive(Copy, Clone)]
enum Blend {
    Premultiplied,
    Rounded,
    Mono,
}

#[derive(Default)]
pub(in crate::native) struct Raster {
    pub(super) bytes: Vec<u8>,
    packed: Vec<u8>,
    texture: Option<Sprite>,
    motion: Option<Sprite>,
    atlas: Option<Sprite>,
    #[cfg(test)]
    pub(in crate::native) force_dense: bool,
    #[cfg(test)]
    pub(in crate::native) unpacked: usize,
    high: Option<Sprite>,
    placement: Option<(Placement, Blend)>,
}
impl Raster {
    /// Encode only after drawing with the exact original clip and transform.
    /// None requests the dense path. Zero means fully transparent.
    fn pack_tiles(
        &mut self,
        gpu: &GpuCanvas,
        x: f32,
        y: f32,
        w: usize,
        h: usize,
    ) -> Result<Option<usize>, String> {
        if w % 32 != 0 || h % 32 != 0 || w > 8192 || h > 8192 {
            return Ok(None);
        }
        let src = &self.bytes;
        let atlas = &mut self.packed;
        const PITCH: usize = 1024 * 4;
        const ROW: usize = PITCH * 33;
        let mut count = 0usize;

        // A whole row of 32-pixel blocks fits in the stack bitmap. Scan
        // contiguous cache lines, including all four premultiplied channels.
        for j in (0..h).step_by(32) {
            let mut used = [false; 256];
            for row in src[j * w * 4..(j + 32) * w * 4].chunks_exact(4 * w) {
                for (flag, block) in used.iter_mut().zip(row.chunks_exact(128)) {
                    *flag |= block != [0; 128];
                }
            }
            for (column, _) in used[..w / 32].iter().enumerate().filter(|(_, v)| **v) {
                let i = column * 32;
                let offset = (j * w + i) * 4;
                if count == 4096 || count * 2 * 32 * 32 >= w * h {
                    return Ok(None);
                }
                let base = count / 32 * ROW + count % 32 * 128;
                if atlas.len() < (count / 32 + 1) * ROW {
                    atlas.resize((count / 32 + 1).next_power_of_two() * ROW, 0)
                }
                atlas[base..base + 2].copy_from_slice(&(x as u16 + i as u16).to_le_bytes());
                atlas[base + 2..base + 4].copy_from_slice(&(y as u16 + j as u16).to_le_bytes());
                for k in 0..32 {
                    let from = offset + k * w * 4;
                    let to = base + (k + 1) * PITCH;
                    atlas[to..to + 128].copy_from_slice(&src[from..from + 128]);
                }
                count += 1;
            }
        }
        if count == 0 {
            return Ok(Some(0));
        }
        let height = count.div_ceil(32) * 33;
        gpu.upload_ink(
            &mut self.atlas,
            Bgra {
                width: 1024,
                height,
                pitch: PITCH,
                pixels: &atlas[..height * PITCH],
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(count))
    }
    pub fn animate_ink(
        &mut self,
        gpu: &mut GpuCanvas,
        w: usize,
        h: usize,
        paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>,
    ) -> Result<&mut Sprite, String> {
        self::paint(&mut self.bytes, w, h, paint)?;
        #[cfg(test)]
        let allow_tiles = !self.force_dense;
        #[cfg(not(test))]
        let allow_tiles = true;
        if allow_tiles
            && w * h >= 256 * 1024
            && let Some(count) = self.pack_tiles(gpu, 0., 0., w, h)?
            && count > 0
        {
            let size = FrameSize::new(w, h).map_err(|e| e.to_string())?;
            gpu.unpack_ink(&mut self.motion, size, self.atlas.as_ref().unwrap(), count)
                .map_err(|e| e.to_string())?;
            #[cfg(test)]
            {
                self.unpacked += 1;
            }
            return Ok(self.motion.as_mut().unwrap());
        }
        gpu.upload_ink(
            &mut self.motion,
            Bgra {
                width: w,
                height: h,
                pitch: w * 4,
                pixels: &self.bytes,
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(self.motion.as_mut().unwrap())
    }
    pub fn upload(
        &mut self,
        gpu: &GpuCanvas,
        w: usize,
        h: usize,
        paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>,
    ) -> Result<&Sprite, String> {
        self::paint(&mut self.bytes, w, h, paint)?;
        self.upload_ready(gpu, w, h)
    }
    pub(super) fn upload_ready(
        &mut self,
        gpu: &GpuCanvas,
        w: usize,
        h: usize,
    ) -> Result<&Sprite, String> {
        if self.bytes.len() != w * h * 4 {
            return Err("图层尺寸与缓冲区不符".into());
        }
        gpu.upload_mask(
            &mut self.texture,
            Bgra {
                width: w,
                height: h,
                pitch: w * 4,
                pixels: &self.bytes,
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(self.texture.as_ref().unwrap())
    }
    /// Rasterize with the exact same transform and clip as direct(). Only
    /// fully transparent zero blocks may be elided. No color conversion.
    pub fn ink_tiles(
        &mut self,
        gpu: &mut GpuCanvas,
        bounds: Rect,
        size: FrameSize,
        paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.placement = None;
        let Some((x, y, w, h)) = extent(bounds, size) else {
            return Ok(());
        };
        if w > 8192 || h > 8192 || w * h > 16_777_216 {
            return Err("标注栅格过大".into());
        }
        self.bytes.resize(w * h * 4, 0);
        self.bytes.fill(0);
        {
            let mut c = Canvas::new(&mut self.bytes, w, h)?;
            c.translate(-x, -y);
            paint(&mut c)?;
        }
        let Some(count) = self.pack_tiles(gpu, x, y, w, h)? else {
            gpu.upload_mask(
                &mut self.texture,
                Bgra {
                    pixels: &self.bytes,
                    width: w,
                    height: h,
                    pitch: w * 4,
                },
            )
            .map_err(|e| e.to_string())?;
            self.placement = Some((placement(x, y, w, h), Blend::Premultiplied));
            return self.repeat(gpu);
        };
        if count == 0 {
            return Ok(());
        }
        gpu.stamp_tiles(
            self.atlas.as_ref().unwrap(),
            Rect::from_xywh(x, y, w as f32, h as f32),
            count,
        )
        .map_err(|e| e.to_string())
    }
    pub fn direct(
        &mut self,
        gpu: &mut GpuCanvas,
        bounds: Rect,
        size: FrameSize,
        u: f32,
        paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.direct_mode(gpu, bounds, size, u, Blend::Premultiplied, paint)
    }
    pub fn rounded(
        &mut self,
        gpu: &mut GpuCanvas,
        bounds: Rect,
        size: FrameSize,
        u: f32,
        paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.direct_mode(gpu, bounds, size, u, Blend::Rounded, paint)
    }
    pub(super) fn monochrome(
        &mut self,
        gpu: &mut GpuCanvas,
        bounds: Rect,
        size: FrameSize,
        u: f32,
        paint: impl Fn(&mut Canvas<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.direct_mode(gpu, bounds, size, u, Blend::Mono, &paint)?;
        let Some((p, _)) = self.placement else {
            return Ok(());
        };
        let w = p.rect.right as usize;
        let h = p.rect.bottom as usize;
        std::mem::swap(&mut self.texture, &mut self.high);
        let result = self
            .upload(gpu, w, h, |c| {
                c.paint([160, 224, 255, 255], 0., 0.)?;
                c.rounded([0., 0., w as f32, h as f32], 0.);
                c.translate(-p.center[0], -p.center[1]);
                c.scale(u, u);
                paint(c)
            })
            .map(|_| ());
        std::mem::swap(&mut self.texture, &mut self.high);
        result?;
        self.repeat(gpu)
    }
    fn direct_mode(
        &mut self,
        gpu: &mut GpuCanvas,
        bounds: Rect,
        size: FrameSize,
        u: f32,
        blend: Blend,
        paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.placement = None;
        let r = scaled(bounds, u);
        let Some((x, y, w, h)) = extent(r, size) else {
            return Ok(());
        };
        self.upload(gpu, w, h, |c| {
            if matches!(blend, Blend::Mono) {
                c.paint([0, 32, 96, 255], 0., 0.)?;
                c.rounded([0., 0., w as f32, h as f32], 0.);
            }
            c.translate(-x, -y);
            c.scale(u, u);
            paint(c)
        })?;
        let output = placement(x, y, w, h);
        self.placement = Some((output, blend));
        if matches!(blend, Blend::Mono) {
            return Ok(());
        }
        self.repeat(gpu)
    }
    pub fn repeat(&self, gpu: &mut GpuCanvas) -> Result<(), String> {
        let Some((output, blend)) = self.placement else {
            return Ok(());
        };
        let image = self.texture.as_ref().unwrap();
        match blend {
            Blend::Mono => {
                gpu.stamp_grayscale(image, self.high.as_ref().ok_or("缺少文字灰度层")?, output)
            }
            Blend::Rounded => gpu.stamp_rounded(image, output),
            Blend::Premultiplied => gpu.stamp(
                image,
                &[Stamp {
                    output,
                    strip: None,
                }],
            ),
        }
        .map_err(|e| e.to_string())
    }
}

pub(super) fn paint(
    bytes: &mut Vec<u8>,
    w: usize,
    h: usize,
    paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>,
) -> Result<(), String> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > 16_777_216 {
        return Err("文字栅格过大".into());
    }
    bytes.resize(w * h * 4, 0);
    bytes.fill(0);
    {
        let mut c = Canvas::new(bytes, w, h)?;
        paint(&mut c)?;
    }
    Ok(())
}

pub(super) fn placement(x: f32, y: f32, w: usize, h: usize) -> Placement {
    Placement {
        rect: Rect::from_xywh(0., 0., w as f32, h as f32),
        center: [x, y],
        angle: 0.,
        axes: [1., 1.],
        scale: [1., 1.],
        taps: 1,
        opacity: 1.,
    }
}
