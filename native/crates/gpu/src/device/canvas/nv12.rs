//! Borrow Media Foundation decoder slices. Most video decode arrays cannot be
//! shader inputs, so copy the visible NV12 region into one private texture.
//! Neither the video surface nor the converted BGRA frame visits CPU memory.
use super::*;
use windows::core::{IUnknown, Interface};
pub(super) struct Texture {
    size: FrameSize,
    image: ID3D11Texture2D,
    luma: ID3D11ShaderResourceView,
    chroma: ID3D11ShaderResourceView,
    kernel: ID3D11ComputeShader,
}
impl Texture {
    fn new(d: &ID3D11Device, size: FrameSize) -> Result<Self> {
        let image = texture(
            d,
            size.width,
            size.height,
            DXGI_FORMAT_NV12,
            D3D11_BIND_SHADER_RESOURCE,
        )?;
        let view = |format| -> Result<ID3D11ShaderResourceView> {
            let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: windows::Win32::Graphics::Direct3D::D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            };
            let mut out = None;
            unsafe {
                d.CreateShaderResourceView(&image, Some(&desc), Some(&mut out))?;
            }
            created(out)
        };
        Ok(Self {
            size,
            luma: view(DXGI_FORMAT_R8_UINT)?,
            chroma: view(DXGI_FORMAT_R8G8_UINT)?,
            image,
            kernel: compile_entry(d, include_bytes!("planar.hlsl"), s!("unpackNv12"))?,
        })
    }
}
impl GpuCanvas {
    pub fn upload_nv12(
        &mut self,
        src: &ID3D11Texture2D,
        index: u32,
        width: usize,
        height: usize,
    ) -> Result<()> {
        if !(2..=16384).contains(&width)
            || !(2..=16384).contains(&height)
            || width % 2 != 0
            || height % 2 != 0
            || width * height > 67108864
        {
            return Err(invalid("Invalid NV12 dimensions"));
        }
        let mut info = D3D11_TEXTURE2D_DESC::default();
        let owner = unsafe {
            src.GetDesc(&mut info);
            src.GetDevice()?
        };
        if owner.cast::<IUnknown>()? != self.gpu.device.cast::<IUnknown>()?
            || info.Format != DXGI_FORMAT_NV12
            || info.SampleDesc.Count != 1
            || info.MipLevels != 1
            || index >= info.ArraySize
            || width > info.Width as usize
            || height > info.Height as usize
        {
            return Err(invalid("Incompatible NV12 decoder slice or device"));
        }
        let size = FrameSize { width, height };
        if self.nv12.as_ref().map(|p| p.size) != Some(size) {
            self.nv12 = None;
            check_budget(&self.gpu, (width * height * 3 / 2) as u64)?;
            self.nv12 = Some(Texture::new(&self.gpu.device, size)?);
        }
        if self.source.as_ref().map(|v| v.0) != Some(size) {
            self.source = None;
            check_budget(&self.gpu, (width * height * 4) as u64)?;
            self.source = Some((size, Surface::new(&self.gpu.device, size)?));
        }
        let p = self.nv12.as_ref().unwrap();
        let destination = &self.source.as_ref().unwrap().1;
        let ctx = &self.gpu.context;
        let bounds = D3D11_BOX {
            left: 0,
            top: 0,
            right: width as u32,
            bottom: height as u32,
            front: 0,
            back: 1,
        };
        // SAFETY: the decoder retains its IMFSample during this call. Copy and
        // compute are ordered by the device's protected immediate context.
        unsafe {
            ctx.CopySubresourceRegion(&p.image, 0, 0, 0, 0, src, index, Some(&bounds));
            ctx.CSSetShader(&p.kernel, None);
            ctx.CSSetShaderResources(0, Some(&[Some(p.luma.clone()), Some(p.chroma.clone())]));
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(destination.uav.clone())), None);
            ctx.Dispatch((width as u32).div_ceil(32), (height as u32).div_ceil(32), 1);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShaderResources(0, Some(&[None, None]));
            self.gpu.device.GetDeviceRemovedReason()?;
        }
        Ok(())
    }
}
