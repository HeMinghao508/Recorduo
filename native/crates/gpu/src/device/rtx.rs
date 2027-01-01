//! Optional NVIDIA driver VSR on this compositor's D3D11 device.
//! A successful stream extension call alone does not mean VSR is enabled.
use super::*;
use std::mem::ManuallyDrop;
use windows::core::{GUID, HRESULT, Interface};

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const TILE: usize = 64;

// ABI used by Chromium ui/gl/swap_chain_presenter.cc (ToggleNvidiaVpSuperResolution).
// Only this private processor's stream is configured. Never change driver settings.
const NVIDIA_PPE: GUID = GUID::from_u128(0xd43ce1b3_1f4b_48ac_baee_c3c25375e6f7);

pub(super) struct Rtx {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    video: ID3D11VideoContext1,
    vp: ID3D11VideoProcessor,
    input: ID3D11VideoProcessorInputView,
    output: ID3D11VideoProcessorOutputView,
    luma: ID3D11UnorderedAccessView,
    enhanced: ID3D11ShaderResourceView,
    pack: ID3D11ComputeShader,
    merge: ID3D11ComputeShader,
    frame: u32,
    size: FrameSize,
}

impl Rtx {
    pub(super) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        size: FrameSize,
    ) -> Result<Self> {
        let (w, h) = (size.width(), size.height());
        if w.min(h) < TILE || w % 2 != 0 || h % 2 != 0 || w.max(h) > 2048 || w.min(h) > 1152 {
            return Err(invalid("Unsupported RTX Video input size"));
        }
        // SAFETY All texture descriptors below use checked dimensions, one mip
        // and one slice. The caller owns the immediate context for this worker.
        unsafe {
            let adapter: IDXGIAdapter3 = device.cast::<IDXGIDevice>()?.GetAdapter()?.cast()?;
            let desc = adapter.GetDesc1()?;
            if desc.VendorId != 0x10de
                || !crate::adapter::name(&desc).contains("RTX")
                || context.GetDevice()? != *device
                || context.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE
            {
                return Err(invalid("RTX Video needs an NVIDIA RTX immediate context"));
            }
            let mut mem = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut mem)?;
            // NV12 source, x2 BGRA VP output, x2 scene destination and driver headroom.
            if mem.Budget.saturating_sub(mem.CurrentUsage) < (34 * w * h) as u64 + (192 << 20) {
                return Err(Error::new(
                    E_FAIL,
                    "Insufficient space for RTX Video resources",
                ));
            }
            let video: ID3D11VideoContext1 = context.cast()?;
            let vd: ID3D11VideoDevice = device.cast()?;
            let rate = DXGI_RATIONAL {
                Numerator: 30,
                Denominator: 1,
            };
            let enumerator =
                vd.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                    InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                    InputFrameRate: rate,
                    OutputFrameRate: rate,
                    InputWidth: w as u32,
                    InputHeight: h as u32,
                    OutputWidth: (2 * w) as u32,
                    OutputHeight: (2 * h) as u32,
                    Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                })?;
            let yuv = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
            let rgb = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
            if !enumerator
                .cast::<ID3D11VideoProcessorEnumerator1>()?
                .CheckVideoProcessorFormatConversion(DXGI_FORMAT_NV12, yuv, FORMAT, rgb)?
                .as_bool()
            {
                return Err(invalid("RTX Video format conversion unsupported"));
            }
            let vp = vd.CreateVideoProcessor(&enumerator, 0)?;
            video.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            video.VideoProcessorSetStreamColorSpace1(&vp, 0, yuv);
            video.VideoProcessorSetOutputColorSpace1(&vp, rgb);
            video.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            let src = texture(
                device,
                w,
                h,
                DXGI_FORMAT_NV12,
                D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
            )?;
            let dst = texture(
                device,
                2 * w,
                2 * h,
                FORMAT,
                D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
            )?;
            let (mut input, mut output, mut luma, mut enhanced) = (None, None, None, None);
            vd.CreateVideoProcessorInputView(
                &src,
                &enumerator,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut input),
            )?;
            vd.CreateVideoProcessorOutputView(
                &dst,
                &enumerator,
                &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut output),
            )?;
            device.CreateUnorderedAccessView(
                &src,
                Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R8_UINT,
                    ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_UAV { MipSlice: 0 },
                    },
                }),
                Some(&mut luma),
            )?;
            device.CreateShaderResourceView(&dst, None, Some(&mut enhanced))?;
            let mut rtx = Self {
                device: device.clone(),
                ctx: context.clone(),
                video,
                vp,
                input: created(input)?,
                output: created(output)?,
                luma: created(luma)?,
                enhanced: created(enhanced)?,
                pack: compile_entry(device, include_bytes!("pack.hlsl"), s!("packLuma"))?,
                merge: compile_entry(device, include_bytes!("rtx/merge.hlsl"), s!("rtxMerge"))?,
                frame: 0,
                size,
            };
            rtx.probe(&src, &dst)?;
            Ok(rtx)
        }
    }

    fn enable(&self, enabled: bool) -> Result<()> {
        let params = [1u32, 2, u32::from(enabled)];
        let status = unsafe {
            self.video.VideoProcessorSetStreamExtension(
                &self.vp,
                0,
                &NVIDIA_PPE,
                std::mem::size_of_val(&params) as u32,
                params.as_ptr().cast(),
            )
        };
        HRESULT(status).ok()
    }

    fn blit(&mut self) -> Result<()> {
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            InputFrameOrField: self.frame,
            pInputSurface: ManuallyDrop::new(Some(self.input.clone())),
            ..Default::default()
        };
        // The windows binding wraps the COM reference in ManuallyDrop.
        // Release exactly the borrowed call's extra reference, including on error.
        unsafe {
            let result = self.video.VideoProcessorBlt(
                &self.vp,
                &self.output,
                self.frame,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            self.frame = self.frame.wrapping_add(1);
            result
        }
    }

    // Only at setup, compare an artificial edge tile with PPE disabled/enabled.
    // A disabled control-panel switch can otherwise yield S_OK and plain scaling.
    // NV12 chroma is initialized here and stays neutral for the worker lifetime.
    fn probe(&mut self, src: &ID3D11Texture2D, dst: &ID3D11Texture2D) -> Result<()> {
        let (w, h) = (self.size.width(), self.size.height());
        let mut pattern = vec![128u8; w * h * 3 / 2];
        for (y, row) in pattern[..w * h].chunks_exact_mut(w).enumerate() {
            for (x, v) in row.iter_mut().enumerate() {
                *v = if ((x + y / 3) % 13 < 2) ^ (y % 19 < 5) {
                    208
                } else {
                    42
                };
            }
        }
        unsafe {
            self.ctx
                .UpdateSubresource(src, 0, None, pattern.as_ptr().cast(), w as u32, 0)
        };
        let staging = texture(&self.device, TILE, TILE, FORMAT, D3D11_BIND_FLAG(0))?;
        let left = (w - TILE / 2) as u32;
        let top = (h - TILE / 2) as u32;
        let region = D3D11_BOX {
            left,
            top,
            front: 0,
            right: left + TILE as u32,
            bottom: top + TILE as u32,
            back: 1,
        };
        let sample = |rtx: &mut Self, enabled: bool| -> Result<[u8; TILE * TILE]> {
            rtx.enable(enabled)?;
            rtx.blit()?;
            let mut out = [0; TILE * TILE];
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY Both resources have the same format, and the in-bounds
            // region covers exactly the mapped staging texture. Read G only.
            unsafe {
                rtx.ctx
                    .CopySubresourceRegion(&staging, 0, 0, 0, 0, dst, 0, Some(&region));
                rtx.ctx
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                for (i, v) in out.iter_mut().enumerate() {
                    *v = *mapped
                        .pData
                        .cast::<u8>()
                        .add(i / TILE * mapped.RowPitch as usize + i % TILE * 4 + 1);
                }
                rtx.ctx.Unmap(&staging, 0);
            }
            Ok(out)
        };
        let normal = sample(self, false)?;
        let enhanced = sample(self, true)?;
        let visible = normal
            .iter()
            .zip(&enhanced)
            .filter(|(a, b)| a.abs_diff(**b) >= 3)
            .count();
        if visible < TILE * TILE / 100
            || !enhanced.iter().any(|v| *v > 185)
            || !enhanced.iter().any(|v| *v < 68)
        {
            return Err(Error::new(
                E_FAIL,
                "RTX Video SR inactive or ignored by driver",
            ));
        }
        Ok(())
    }

    pub(super) fn upscale(&mut self, source: &Surface, dest: &Surface) -> Result<()> {
        let (w, h) = (self.size.width() as u32, self.size.height() as u32);
        // SAFETY Source and destination are single-slice textures on the
        // same immediate context. Unbind both passes before any fallible step.
        unsafe {
            for (image, factor) in [(&source.image, 1), (&dest.image, 2)] {
                let mut info = D3D11_TEXTURE2D_DESC::default();
                image.GetDesc(&mut info);
                if info.Format != DXGI_FORMAT_R8G8B8A8_UINT
                    || info.Width != w * factor
                    || info.Height != h * factor
                    || info.MipLevels != 1
                    || info.ArraySize != 1
                    || info.SampleDesc.Count != 1
                    || image.GetDevice()? != self.device
                {
                    return Err(invalid("Incompatible RTX Video surface"));
                }
            }
            let ctx = &self.ctx;
            ctx.CSSetShaderResources(0, Some(&[Some(source.srv.clone())]));
            ctx.CSSetShader(&self.pack, None);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.luma.clone())), None);
            ctx.Dispatch(w.div_ceil(16), h.div_ceil(16), 1);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShaderResources(0, Some(&[None]));
            self.blit()?;
            let ctx = &self.ctx;
            ctx.CSSetShaderResources(
                0,
                Some(&[Some(source.srv.clone()), Some(self.enhanced.clone())]),
            );
            ctx.CSSetShader(&self.merge, None);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(dest.uav.clone())), None);
            ctx.Dispatch(w.div_ceil(8), h.div_ceil(8), 1);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShaderResources(0, Some(&[None, None]));
            self.device.GetDeviceRemovedReason()
        }
    }
}

#[test]
#[ignore = "Optional hardware probe, requires driver RTX Video Super Resolution"]
fn rtx_driver_probe() -> Result<()> {
    let (d, c, _, desc) = crate::adapter::preferred()?;
    let size = FrameSize::new(960, 540)?;
    let name = crate::adapter::name(&desc);
    let mut rtx = match Rtx::new(&d, &c, size) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("RTX SR unavailable on {name}: {e:?}, use portable SR");
            if e.message().contains("inactive") || !name.contains("RTX") {
                return Ok(());
            }
            return Err(e);
        }
    };
    let source = Surface::new(&d, size)?;
    let dest = Surface::new(&d, FrameSize::new(1920, 1080)?)?;
    let color = [14u8, 123, 208, 255].repeat(960 * 540);
    unsafe { c.UpdateSubresource(&source.image, 0, None, color.as_ptr().cast(), 960 * 4, 0) }
    rtx.upscale(&source, &dest)?;
    let check = texture(&d, 1, 1, DXGI_FORMAT_R8G8B8A8_UINT, D3D11_BIND_FLAG(0))?;
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    let mut pixel = [0u8; 4];
    unsafe {
        c.CopySubresourceRegion(
            &check,
            0,
            0,
            0,
            0,
            &dest.image,
            0,
            Some(&D3D11_BOX {
                left: 64,
                top: 64,
                front: 0,
                right: 65,
                bottom: 65,
                back: 1,
            }),
        );
        c.Map(&check, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        std::ptr::copy_nonoverlapping(map.pData.cast::<u8>(), pixel.as_mut_ptr(), 4);
        c.Unmap(&check, 0);
    }
    assert_eq!(pixel, [14, 123, 208, 255]);
    eprintln!("RTX SR verified via A/B and color readback on {name}");
    Ok(())
}
