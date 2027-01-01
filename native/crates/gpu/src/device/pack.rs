//! Owned encoder surface on the composition device. A caller keeps one
//! instance per in-flight slot and never remaps an active NVENC resource.
use super::*;
pub struct Nv12Target {
    image: ID3D11Texture2D,
    luma: ID3D11UnorderedAccessView,
    chroma: ID3D11UnorderedAccessView,
    y: ID3D11ComputeShader,
    uv: ID3D11ComputeShader,
    size: FrameSize,
}
impl Nv12Target {
    pub fn new(gpu: &GpuShutter) -> Result<Self> {
        let size = gpu
            .pool
            .as_ref()
            .ok_or_else(|| invalid("No composed frame"))?
            .size;
        let (w, h) = (size.width, size.height);
        if w % 32 != 0 || h % 4 != 0 || h < 16 {
            return Err(invalid("Unsupported 4:2:0 grid"));
        }
        canvas::check_budget(gpu, (w * h * 3 / 2) as u64)?;
        let d = &gpu.device;
        let image = texture(
            d,
            w,
            h,
            DXGI_FORMAT_NV12,
            D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE,
        )?;
        let plane = |format| -> Result<ID3D11UnorderedAccessView> {
            let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_UAV { MipSlice: 0 },
                },
            };
            let mut view = None;
            unsafe {
                d.CreateUnorderedAccessView(&image, Some(&desc), Some(&mut view))?;
            }
            created(view)
        };
        Ok(Self {
            luma: plane(DXGI_FORMAT_R8_UINT)?,
            chroma: plane(DXGI_FORMAT_R8G8_UINT)?,
            image,
            size,
            y: compile_entry(d, include_bytes!("pack.hlsl"), s!("packLuma"))?,
            uv: compile_entry(d, include_bytes!("pack.hlsl"), s!("packChroma"))?,
        })
    }
    pub fn image(&self) -> &ID3D11Texture2D {
        &self.image
    }
    pub fn convert(&mut self, gpu: &GpuShutter) -> Result<()> {
        let input = gpu
            .pool
            .as_ref()
            .ok_or_else(|| invalid("Missing video frame"))?;
        if self.size != input.size || unsafe { self.image.GetDevice()? } != gpu.device {
            return Err(invalid("NV12 encoder source mismatch"));
        }
        let ctx = &gpu.context;
        let (w, h) = (self.size.width as u32, self.size.height as u32);
        // SAFETY: resource views never overlap between passes. An NV12
        // texture is a single D3D11 subresource even though it has two planes.
        unsafe {
            ctx.CSSetShaderResources(0, Some(&[Some(input.surfaces[input.current].srv.clone())]));
            ctx.CSSetShader(&self.y, None);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.luma.clone())), None);
            ctx.Dispatch(w.div_ceil(16), h.div_ceil(16), 1);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShader(&self.uv, None);
            ctx.CSSetUnorderedAccessViews(1, 1, Some(&Some(self.chroma.clone())), None);
            ctx.Dispatch(w.div_ceil(32), h.div_ceil(32), 1);
            ctx.CSSetUnorderedAccessViews(1, 1, Some(&None), None);
            ctx.CSSetShaderResources(0, Some(&[None]));
        }
        gpu.check_device()
    }
}
