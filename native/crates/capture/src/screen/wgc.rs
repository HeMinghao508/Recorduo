use super::*;
use crate::source::{Bounds, Desktop, Source, SystemDesktop};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{E_FAIL, HWND},
        Graphics::{
            Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile},
            Dxgi::IDXGIDevice,
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Error, PCSTR, factory, s},
};
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
fn shader(entry: PCSTR, profile: PCSTR) -> WinResult<Vec<u8>> {
    let program = include_bytes!("fit.hlsl");
    let mut code = None;
    unsafe {
        D3DCompile(
            program.as_ptr().cast(),
            program.len(),
            PCSTR::null(),
            None,
            None,
            entry,
            profile,
            0,
            0,
            &mut code,
            None,
        )?;
        let code = code.unwrap();
        Ok(
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
                .to_vec(),
        )
    }
}
struct Fit {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
}
impl Fit {
    fn new(gpu: &Gpu) -> WinResult<Self> {
        let (mut vs, mut ps, mut sampler) = (None, None, None);
        unsafe {
            gpu.device
                .CreateVertexShader(&shader(s!("vs"), s!("vs_5_0"))?, None, Some(&mut vs))?;
            gpu.device
                .CreatePixelShader(&shader(s!("ps"), s!("ps_5_0"))?, None, Some(&mut ps))?;
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            gpu.device.CreateSamplerState(&desc, Some(&mut sampler))?;
        }
        Ok(Self {
            vs: vs.unwrap(),
            ps: ps.unwrap(),
            sampler: sampler.unwrap(),
        })
    }
    fn render(
        &self,
        gpu: &Gpu,
        input: &ID3D11Texture2D,
        w: u32,
        h: u32,
    ) -> WinResult<ID3D11Texture2D> {
        let dst = gpu.texture(w, h, None)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            input.GetDesc(&mut desc);
            let c = &gpu.context;
            if desc.Width == w && desc.Height == h {
                c.CopyResource(&dst, input);
                return Ok(dst);
            }
            let scale = (w as f32 / desc.Width as f32).min(h as f32 / desc.Height as f32);
            let (width, height) = (scale * desc.Width as f32, scale * desc.Height as f32);
            let viewport = D3D11_VIEWPORT {
                TopLeftX: (w as f32 - width) * 0.5,
                TopLeftY: (h as f32 - height) * 0.5,
                Width: width,
                Height: height,
                MinDepth: 0.,
                MaxDepth: 1.,
            };
            let mut target = None;
            gpu.device
                .CreateRenderTargetView(&dst, None, Some(&mut target))?;
            let mut view = None;
            gpu.device
                .CreateShaderResourceView(input, None, Some(&mut view))?;
            c.ClearRenderTargetView(target.as_ref().unwrap(), &[0., 0., 0., 1.]);
            c.OMSetRenderTargets(Some(&[target]), None);
            c.RSSetViewports(Some(&[viewport]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.PSSetShaderResources(0, Some(&[view]));
            c.Draw(3, 0);
            c.PSSetShaderResources(0, Some(&[None]));
            c.OMSetRenderTargets(None, None);
        }
        Ok(dst)
    }
}
// The frame pool owns full monitor textures. Only the selected source box
// ever reaches a separate texture, the cadence buffer, or the encoder.
fn region_box(screen: Bounds, rect: Bounds, size: SizeInt32) -> WinResult<D3D11_BOX> {
    if !screen.contains_region(rect)
        || size.Width != screen.width() || size.Height != screen.height()
    {
        return Err(Error::new(E_FAIL, "显示器或录制区域已改变，请重新框选"));
    }
    let left = (rect.left as i64 - screen.left as i64) as u32;
    let top = (rect.top as i64 - screen.top as i64) as u32;
    Ok(D3D11_BOX {
        left, top, front: 0, back: 1,
        right: left + rect.width() as u32,
        bottom: top + rect.height() as u32,
    })
}
fn copy_region(gpu: &Gpu, input: &ID3D11Texture2D, area: &D3D11_BOX) -> WinResult<ID3D11Texture2D> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { input.GetDesc(&mut desc) };
    if area.right > desc.Width || area.bottom > desc.Height || desc.SampleDesc.Count != 1
        || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
    {
        return Err(Error::new(E_FAIL, "录制区域与捕获纹理不匹配"));
    }
    let dst = gpu.texture(area.right - area.left, area.bottom - area.top, None)?;
    unsafe { gpu.context.CopySubresourceRegion(&dst, 0, 0, 0, 0, input, 0, Some(area)) };
    Ok(dst)
}
enum Output {
    Frame(Fit),
    Region { source: Source, area: D3D11_BOX },
}
impl Output {
    fn verify(&self) -> WinResult<()> {
        if let Self::Region { source, .. } = self
            && !source.available(&SystemDesktop)
        {
            return Err(Error::new(E_FAIL, "显示器或录制区域已改变，请重新框选"));
        }
        Ok(())
    }
}
pub(super) enum FramePolicy<'a> {
    Latest,
    Paused,
    // Choose an active-time sample before making an independent GPU copy.
    Ordered(&'a mut dyn FnMut(i64) -> Option<i64>),
}
pub(super) struct Capture {
    #[cfg(test)]
    pub(super) skipped: u32,
    device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    closed: Arc<AtomicBool>,
    window: Option<(isize, u32)>,
    token: i64,
    size: SizeInt32,
    output: Output,
    pub width: u32,
    pub height: u32,
}
// A free-threaded worker may not receive GraphicsCaptureItem::Closed when
// another process destroys the HWND. Never keep encoding its last frame or
// accept a reused HWND belonging to another process. A minimized window still
// has its original owner and can resume without terminating the recording.
fn window_lost(window: Option<(isize, u32)>) -> bool {
    window.is_some_and(|(handle, owner)| owner == 0 || SystemDesktop.owner(handle) != owner)
}
impl Capture {
    pub fn open(gpu: &Gpu, source: &Source, fps: u32) -> WinResult<Self> {
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(Error::new(E_FAIL, "当前系统不支持 Windows 图形捕获"));
        }
        let window = match source {
            Source::Window { handle, owner } => Some((*handle, *owner)),
            Source::Display { .. } | Source::Region { .. } => None,
        };
        if window_lost(window) {
            return Err(Error::new(E_FAIL, "所选录制窗口已失效"));
        }
        let factory = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe {
            match source {
                Source::Window { handle, .. } => factory.CreateForWindow(HWND(*handle as _))?,
                Source::Display { monitor, .. } | Source::Region { monitor, .. } => {
                    factory.CreateForMonitor(HMONITOR(*monitor as _))?
                }
            }
        };
        let size = item.Size()?;
        if size.Width < 2 || size.Height < 2 {
            return Err(Error::new(E_FAIL, "源尺寸过小"));
        }
        let (output, width, height) = if let Source::Region { screen, rect, .. } = source {
            let area = region_box(*screen, *rect, size)?;
            let crop = Output::Region { source: source.clone(), area };
            crop.verify()?;
            (crop, rect.width() as u32, rect.height() as u32)
        } else {
            (Output::Frame(Fit::new(gpu)?), (size.Width as u32 + 1) & !1, (size.Height as u32 + 1) & !1)
        };
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, FORMAT, 3, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(false)?;
        let _ = session.SetMinUpdateInterval(TimeSpan {
            // A 60 Hz source on a faster display can update just under
            // 16.667 ms apart. Throttling WGC at the output rate then loses
            // a full source frame before the compositor queue sees it.
            Duration: if fps >= 60 { 0 } else { 10_000_000 / fps as i64 },
        });
        let closed = Arc::new(AtomicBool::new(false));
        let flag = closed.clone();
        let token = item.Closed(&TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::Release);
            Ok(())
        }))?;
        Ok(Self {
            device,
            item,
            pool,
            session,
            #[cfg(test)]
            skipped: 0,
            closed,
            window,
            token,
            size,
            output,
            width,
            height,
        })
    }
    pub fn start(&self) -> WinResult<()> {
        if window_lost(self.window) {
            return Err(Error::new(E_FAIL, "所选录制窗口已失效"));
        }
        self.output.verify()?;
        self.session.StartCapture()
    }
    pub fn latest(&mut self, gpu: &Gpu) -> WinResult<Option<ID3D11Texture2D>> {
        Ok(self
            .poll(gpu, FramePolicy::Latest)?
            .map(|(_, texture)| texture))
    }
    pub fn poll(
        &mut self,
        gpu: &Gpu,
        mut policy: FramePolicy<'_>,
    ) -> WinResult<Option<(i64, ID3D11Texture2D)>> {
        if self.closed.load(Ordering::Acquire) || window_lost(self.window) {
            return Err(Error::new(E_FAIL, "所选录制来源已关闭"));
        }
        // A removed monitor may stop producing frames without a Closed
        // event. Invalidate the selection even on an empty or paused poll.
        self.output.verify()?;
        let mut selected = None;
        #[cfg(test)]
        {
            self.skipped = 0;
        }
        for _ in 0..3 {
            let frame = match self.pool.TryGetNextFrame() {
                Ok(frame) => frame,
                Err(e) if e.code().is_ok() => break,
                Err(e) => return Err(e),
            };
            // Discard paused leases without allocating or touching a texture.
            if matches!(policy, FramePolicy::Paused) {
                frame.Close()?;
                continue;
            }
            let size = frame.ContentSize()?;
            if size != self.size && matches!(&self.output, Output::Region { .. }) {
                frame.Close()?;
                return Err(Error::new(E_FAIL, "显示器或录制区域已改变，请重新框选"));
            }
            if size.Width < 2 || size.Height < 2 {
                frame.Close()?;
                continue;
            }
            if size != self.size {
                frame.Close()?;
                drop(selected);
                self.pool.Recreate(&self.device, FORMAT, 3, size)?;
                self.size = size;
                return Ok(None);
            }
            let qpc = mio_audio::microphone::qpc_frame(frame.SystemRelativeTime()?.Duration);
            if let FramePolicy::Ordered(choose) = &mut policy {
                if let Some(at) = choose(qpc) {
                    selected = Some((at, frame));
                    break;
                }
                #[cfg(test)]
                {
                    self.skipped += 1;
                }
                frame.Close()?;
                continue;
            }
            // Startup has no active clock yet. Only here is newest sufficient.
            if let Some((_, old)) = selected.replace((qpc, frame)) {
                old.Close()?;
            }
        }
        let Some((sampled, frame)) = selected else {
            return Ok(None);
        };
        // Never return a leased WGC surface to the asynchronous sink writer.
        let frame_copy = (|| {
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            let tex: ID3D11Texture2D = unsafe { access.GetInterface()? };
            match &self.output {
                Output::Frame(fit) => fit.render(gpu, &tex, self.width, self.height),
                Output::Region { area, .. } => copy_region(gpu, &tex, area),
            }
        })();
        frame.Close()?;
        Ok(Some((sampled, frame_copy?)))
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        let _ = self.device.Close();
    }
}
#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn region_gpu_copy_preserves_exact_pixels_and_rejects_display_resize() {
        let screen = Bounds { left: -64, top: -8, right: 0, bottom: 40 };
        let rect = Bounds { left: -51, top: 1, right: -19, bottom: 19 };
        let size = SizeInt32 { Width: 64, Height: 48 };
        assert!(region_box(screen, rect, SizeInt32 { Width: 62, Height: 48 }).is_err());
        let area = region_box(screen, rect, size).unwrap();
        assert_eq!((area.left, area.top, area.right, area.bottom), (13, 9, 45, 27));

        // No monitor access. Use unique per-pixel coordinates, including the
        // outside border, to catch an off-by-one crop or an accidental rescale.
        let _runtime = Runtime::init().unwrap();
        let gpu = Gpu::create().unwrap();
        let pixels: Vec<u8> = (0..48u8).flat_map(|y| (0..64u8).flat_map(move |x| [x, y, 83, 255])).collect();
        let input = gpu.texture(64, 48, Some(&pixels)).unwrap();
        let result = copy_region(&gpu, &input, &area).unwrap();
        assert!(copy_region(&gpu, &result, &area).is_err());
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            result.GetDesc(&mut desc);
            assert_eq!((desc.Width, desc.Height), (32, 18));
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut cpu = None;
            gpu.device.CreateTexture2D(&desc, None, Some(&mut cpu)).unwrap();
            let cpu = cpu.unwrap();
            gpu.context.CopyResource(&cpu, &result);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context.Map(&cpu, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            for y in 0..18 {
                let row = std::slice::from_raw_parts(
                    (map.pData as *const u8).add(y * map.RowPitch as usize), 32 * 4,
                );
                let start = ((y + 9) * 64 + 13) * 4;
                assert_eq!(row, &pixels[start..start + 32 * 4]);
            }
            gpu.context.Unmap(&cpu, 0);
        }
    }
    #[test]
    fn hardware_resize_letterbox_and_identity() {
        let _runtime = Runtime::init().unwrap();
        let gpu = Gpu::create().unwrap();
        let fit = Fit::new(&gpu).unwrap();
        let input = gpu
            .texture(100, 50, Some(&vec![255; 100 * 50 * 4]))
            .unwrap();
        for (w, h) in [(100, 50), (160, 120)] {
            let result = fit.render(&gpu, &input, w, h).unwrap();
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                result.GetDesc(&mut desc);
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                let mut cpu = None;
                gpu.device
                    .CreateTexture2D(&desc, None, Some(&mut cpu))
                    .unwrap();
                let cpu = cpu.unwrap();
                gpu.context.CopyResource(&cpu, &result);
                let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                gpu.context
                    .Map(&cpu, 0, D3D11_MAP_READ, 0, Some(&mut map))
                    .unwrap();
                for y in 0..h {
                    let line = std::slice::from_raw_parts(
                        (map.pData as *const u8).add((y * map.RowPitch) as usize),
                        (w * 4) as usize,
                    );
                    let expected = if h == 120 && !(20..100).contains(&y) {
                        0
                    } else {
                        255
                    };
                    assert!(
                        line.chunks_exact(4)
                            .all(|p| p == [expected, expected, expected, 255])
                    );
                }
                gpu.context.Unmap(&cpu, 0);
            }
        }
    }
}
