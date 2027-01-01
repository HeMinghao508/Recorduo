//! Two-slot movie readback. The command owner can submit the following scene
//! before it waits for this copy. Never map on another thread or expose a row
//! after Unmap. Only an already consumed slot may receive a second frame.
use super::*;
pub struct StagingFrame {
    image: ID3D11Texture2D,
    context: ID3D11DeviceContext,
    size: FrameSize,
    pending: bool,
    owner: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl StagingFrame {
    pub fn consume(&mut self, bytes: &mut [u8], pitch: usize) -> Result<()> {
        if !self.pending {
            return Err(invalid("No queued frame"));
        }
        let size = self.size;
        size.validate(bytes.len(), pitch)?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY Both objects are owned COM references. A successful blocking
        // Map synchronizes this particular CopyResource and supplies complete rows.
        unsafe {
            self.context
                .Map(&self.image, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let src = mapped.pData.cast::<u8>();
            let dst = bytes.as_mut_ptr();
            let step = mapped.RowPitch as usize;
            if step == pitch && pitch == size.row_bytes() {
                std::ptr::copy_nonoverlapping(src, dst, pitch * size.height)
            } else {
                for y in 0..size.height {
                    std::ptr::copy_nonoverlapping(
                        src.add(y * step),
                        dst.add(y * pitch),
                        size.row_bytes(),
                    )
                }
            }
            self.context.Unmap(&self.image, 0);
        }
        self.pending = false;
        Ok(())
    }
}
impl canvas::GpuCanvas {
    pub fn enqueue_readback(&mut self, slot: Option<StagingFrame>) -> Result<StagingFrame> {
        let gpu = &mut self.gpu;
        let pool = gpu.pool.as_ref().ok_or_else(|| invalid("Missing frame"))?;
        let size = pool.size;
        let mut frame = if let Some(old) = slot {
            if old.context != gpu.context || old.pending || old.size != size {
                return Err(invalid("Readback slot mismatch"));
            }
            old
        } else {
            canvas::check_budget(gpu, (size.width * size.height * 4) as u64)?;
            let image = texture(
                &gpu.device,
                size.width,
                size.height,
                DXGI_FORMAT_R8G8B8A8_UINT,
                D3D11_BIND_FLAG(0),
            )?;
            StagingFrame {
                image,
                context: gpu.context.clone(),
                size,
                pending: false,
                owner: std::marker::PhantomData,
            }
        };
        // SAFETY Equal extents and format on the same immediate context. Ordering
        // protects the source until copied, without an intermediate CPU fence.
        unsafe {
            gpu.context
                .CopyResource(&frame.image, &pool.surfaces[pool.current].image);
        }
        gpu.transfers.readbacks += 1;
        gpu.transfers.readback_bytes += (size.width * size.height * 4) as u64;
        frame.pending = true;
        Ok(frame)
    }
}
