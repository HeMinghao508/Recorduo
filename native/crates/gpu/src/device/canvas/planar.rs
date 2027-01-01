//! Preserve the source's native 4:2:0 samples until they reach the device.
use super::*;
pub(super) struct Planar {
    size: FrameSize,
    image: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    kernel: ID3D11ComputeShader,
}
impl Planar {
    fn new(device: &ID3D11Device, size: FrameSize) -> Result<Self> {
        let image = texture(
            device,
            size.width,
            size.height * 3 / 2,
            DXGI_FORMAT_R8_UINT,
            D3D11_BIND_SHADER_RESOURCE,
        )?;
        let mut view = None;
        unsafe {
            device.CreateShaderResourceView(&image, None, Some(&mut view))?;
        }
        Ok(Self {
            size,
            image,
            view: created(view)?,
            kernel: compile_entry(device, include_bytes!("planar.hlsl"), s!("unpack"))?,
        })
    }
}
impl GpuCanvas {
    pub fn upload_420(&mut self, width: usize, height: usize, src: &[u8]) -> Result<()> {
        if !(2..=16384).contains(&width)
            || !(4..=10920).contains(&height)
            || width % 2 != 0
            || height % 4 != 0
            || width * height > 67108864
            || src.len() != width * height * 3 / 2
        {
            return Err(invalid("Invalid I420 layout"));
        }
        let size = FrameSize { width, height };
        if self.planar.as_ref().map(|p| p.size) != Some(size) {
            self.planar = None;
            check_budget(&self.gpu, (src.len() + 4 * width * height) as u64)?;
            self.planar = Some(Planar::new(&self.gpu.device, size)?);
        }
        if self.source.as_ref().map(|s| s.0) != Some(size) {
            self.source = None;
            check_budget(&self.gpu, (4 * width * height) as u64)?;
            self.source = Some((size, Surface::new(&self.gpu.device, size)?));
        }
        let p = self.planar.as_ref().unwrap();
        let out = &self.source.as_ref().unwrap().1;
        let c = &self.gpu.context;
        // SAFETY: the three planes fill exactly h*3/2 rows, no CPU pitch padding.
        // Distinct textures, both owned by the current device, are unbound on exit.
        unsafe {
            c.UpdateSubresource(&p.image, 0, None, src.as_ptr().cast(), width as u32, 0);
            c.CSSetShader(&p.kernel, None);
            c.CSSetShaderResources(0, Some(&[Some(p.view.clone())]));
            c.CSSetUnorderedAccessViews(0, 1, Some(&Some(out.uav.clone())), None);
            c.Dispatch((width as u32).div_ceil(32), (height as u32).div_ceil(32), 1);
            c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            c.CSSetShaderResources(0, Some(&[None]));
            self.gpu.device.GetDeviceRemovedReason()?;
        }
        self.gpu.transfers.frame_uploads += 1;
        self.gpu.transfers.frame_upload_bytes += (width * height * 3 / 2) as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
