//! The inset's capacity can grow while its logical grid follows the original
//! animated size. Never stretch the image to bucket dimensions. A cropped
//! upload only omits bytes already known to be zero on the raster worker.
use super::*;

impl GpuCanvas {
    pub fn exposed_sprite(&mut self, src: Bgra<'_>, passes: &[ExposurePass]) -> Result<Sprite> {
        self.exposed_region(src, passes, [0, 0, src.width, src.height])
    }

    /// 'region' is the half-open nontransparent envelope in source coordinates.
    pub fn exposed_region(
        &mut self,
        src: Bgra<'_>,
        passes: &[ExposurePass],
        region: [usize; 4],
    ) -> Result<Sprite> {
        let size = src.dimensions()?;
        let [x, y, right, bottom] = region;
        if x >= right || y >= bottom || right > size.width || bottom > size.height {
            return Err(invalid("Invalid inset envelope"));
        }
        std::mem::swap(&mut self.gpu.pool, &mut self.inset);
        let result = self.gpu.inset(src, size, passes, region);
        std::mem::swap(&mut self.gpu.pool, &mut self.inset);
        result
    }
}
impl GpuShutter {
    fn inset(
        &mut self,
        src: Bgra<'_>,
        size: FrameSize,
        passes: &[ExposurePass],
        region: [usize; 4],
    ) -> Result<Sprite> {
        let [x, y, right, bottom] = region;
        let exact = !passes.is_empty() && (size.width % 16 != 0 || size.height % 16 != 0);
        let old = self.pool.as_ref().map(|p| p.size);
        if old
            .is_none_or(|s| s.width < size.width || s.height < size.height || (exact && s != size))
        {
            let capacity = if exact {
                size
            } else {
                let w = size
                    .width
                    .next_multiple_of(128)
                    .max(old.map_or(0, |v| v.width));
                let h = size
                    .height
                    .next_multiple_of(128)
                    .max(old.map_or(0, |v| v.height));
                FrameSize::new(w, h).unwrap_or(size)
            };
            self.pool = None;
            self.pool = Some(
                Pool::new(&self.device, &self.adapter, capacity).or_else(|e| {
                    if size != capacity {
                        Pool::new(&self.device, &self.adapter, size)
                    } else {
                        Err(e)
                    }
                })?,
            );
            self.transfers.inset_allocations += 1;
        }
        let pool = self.pool.as_mut().unwrap();
        pool.current = 0;
        let input = &pool.surfaces[0];
        let live = D3D11_BOX {
            left: x as u32,
            top: y as u32,
            right: right as u32,
            bottom: bottom as u32,
            front: 0,
            back: 1,
        };
        // SAFETY: dimensions() checked every source row, region is nonempty
        // and inside the live frame, the allocation is at least that large.
        unsafe {
            if region != [0, 0, size.width, size.height] {
                self.context
                    .ClearUnorderedAccessViewUint(&input.uav, &[0; 4]);
            }
            self.context.UpdateSubresource(
                &input.image,
                0,
                Some(&live),
                src.pixels[y * src.pitch + x * 4..].as_ptr().cast(),
                src.pitch as u32,
                0,
            );
        }
        self.check_device()?;
        let bytes = ((right - x) * (bottom - y) * 4) as u64;
        self.transfers.frame_uploads += 1;
        self.transfers.frame_upload_bytes += bytes;
        self.transfers.inset_upload_bytes += bytes;
        self.transfers.inset_full_bytes += (size.width * size.height * 4) as u64;
        if !passes.is_empty() {
            self.dispatch_grid(passes, Some(size))?;
        }
        let pool = self.pool.as_ref().unwrap();
        Ok(Sprite {
            image: pool.surfaces[pool.current].clone(),
            size,
            device: self.device.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dirty_inset_preserves_the_logical_exposure_grid() -> Result<()> {
        let _hardware = crate::device::lifecycle::HARDWARE.lock().unwrap();
        let mut canvas = GpuCanvas::new(FrameSize::new(320, 240)?)?;
        let mut count = 0;
        for (w, h, n) in [
            (240, 224, 0),
            (96, 48, 1),
            (192, 144, 3),
            (170, 133, 0),
            (64, 32, 5),
        ] {
            let size = FrameSize::new(w, h)?;
            let region = [8, 7, w - 3, h - 4];
            let stride = w * 4 + 92;
            let mut input = vec![173; stride * h];
            let mut expected = vec![0; w * h * 4];
            for y in 0..h {
                let line = &mut expected[y * w * 4..][..w * 4];
                if (7..h - 4).contains(&y) {
                    for (k, byte) in line[32..(w - 3) * 4].iter_mut().enumerate() {
                        *byte = (k * 7 + y * 13 + 21) as u8;
                    }
                }
                input[y * stride..][..w * 4].copy_from_slice(line);
            }
            let passes = vec![
                ExposurePass {
                    past: Rect::from_xywh(-8.25, 4.9, w as f32 + 2.5, h as f32),
                    future: Rect::from_xywh(14.75, -4.9, w as f32 - 3.125, h as f32),
                };
                n
            ];
            let frame = Bgra {
                pixels: &input,
                width: w,
                height: h,
                pitch: stride,
            };
            let out = canvas.exposed_region(frame, &passes, region)?;
            assert_eq!(out.size, size);
            let mut temp = vec![0; expected.len()];
            for pass in passes {
                crate::filter_bgra(size, &expected, 4 * w, &mut temp, 4 * w, pass)?;
                std::mem::swap(&mut temp, &mut expected);
            }
            std::mem::swap(&mut canvas.gpu.pool, &mut canvas.inset);
            let s = canvas.gpu.pool.as_ref().unwrap().size;
            let mut bytes = vec![0; s.width * s.height * 4];
            canvas.gpu.read_bgra(&mut bytes, s.width * 4)?;
            std::mem::swap(&mut canvas.gpu.pool, &mut canvas.inset);
            for y in 0..h {
                assert_eq!(
                    expected[y * w * 4..][..w * 4],
                    bytes[y * s.width * 4..][..w * 4]
                );
                count += w * 4;
            }
        }
        let t = canvas.gpu.transfers();
        assert_eq!(t.inset_allocations, 1);
        assert!(t.inset_upload_bytes < t.inset_full_bytes);
        println!("Inset {count} channel bytes exact, {t:?}");
        Ok(())
    }
}
