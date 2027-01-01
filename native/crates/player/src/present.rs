mod guides;
mod region;
pub use guides::{Guides, Outline};
use windows::{
    Win32::{
        Foundation::{E_FAIL, HWND},
        Graphics::{
            Direct3D::{
                D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile,
            },
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{Error, Interface, PCSTR, Result, s, w},
};

/// Windows owns the child until its parent is destroyed. Only the GUI thread
/// creates and positions it. The render thread owns the swap chain.
pub fn create_child(parent: isize) -> Result<isize> {
    unsafe {
        let win = CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!(""),
            WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED,
            0,
            0,
            1,
            1,
            Some(HWND(parent as _)),
            None,
            None,
            None,
        )?;
        Ok(win.0 as isize)
    }
}
pub fn position(
    child: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    show: bool,
    scale: f64,
    cutouts: &[[i32; 5]],
) -> Result<()> {
    if child == 0 {
        return Err(Error::new(E_FAIL, "Invalid preview window"));
    }
    let hwnd = HWND(child as _);
    unsafe {
        if !show {
            return SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW,
            );
        }
        let w = w.clamp(1, 32768);
        let h = h.clamp(1, 32768);
        region::apply(hwnd, w, h, scale, cutouts)?;
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    }
}
fn require<T>(v: Option<T>) -> Result<T> {
    v.ok_or_else(|| Error::new(E_FAIL, "Missing graphics object"))
}
fn compile(entry: PCSTR, profile: PCSTR) -> Result<Vec<u8>> {
    shader(include_bytes!("present.hlsl"), entry, profile)
}
fn shader(src: &[u8], entry: PCSTR, profile: PCSTR) -> Result<Vec<u8>> {
    let mut code = None;
    unsafe {
        D3DCompile(
            src.as_ptr().cast(),
            src.len(),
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
        let blob = require(code)?;
        Ok(
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec(),
        )
    }
}
fn display_device() -> Result<ID3D11Device> {
    mio_gpu::adapter::preferred().map(|(device,_,_,_)| device)
}
struct Blit {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    target: ID3D11RenderTargetView,
}
pub struct Presenter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap: IDXGISwapChain1,
    back: ID3D11Texture2D,
    blit: Option<Blit>,
    overlay: std::cell::OnceCell<guides::Pass>,
    width: u32,
    height: u32,
}
pub fn device_error(message: &str) -> bool {
    let upper = message.to_ascii_uppercase();
    ["0X887A0005","0X887A0006","0X887A0007","0X887A0020","DXGI_ERROR_DEVICE_"]
        .iter().any(|code| upper.contains(code))
}
impl Presenter {
    pub fn removed(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason().is_err() }
    }
    pub fn new(
        child: isize,
        width: u32,
        height: u32,
        from: Option<&ID3D11Texture2D>,
    ) -> Result<Self> {
        if child == 0 {return Err(Error::new(E_FAIL, "Invalid window"))}
        Self::build(Some(child),width,height,from)
    }
    pub(crate) fn layer(&self) -> (IDXGISwapChain1,u32,u32) { (self.swap.clone(),self.width,self.height) }
    pub(crate) fn build(child:Option<isize>, width:u32,height:u32,from:Option<&ID3D11Texture2D>)->Result<Self>{
        if !(2..=8192).contains(&width) || !(2..=8192).contains(&height) {
            return Err(Error::new(E_FAIL, "Invalid swap target"));
        }
        // SAFETY: the HWND is a live application-owned child. Swap chain and
        // rendering resources all use the compositor's own device on native frames.
        unsafe {
            let device = if let Some(src) = from {
                src.GetDevice()?
            } else {
                display_device()?
            };
            let context = device.GetImmediateContext()?;
            let dx: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = dx.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap = match child {
                Some(hwnd)=>factory.CreateSwapChainForHwnd(&device, HWND(hwnd as _), &desc, None, None)?,
                None=>factory.CreateSwapChainForComposition(&device,&desc,None)?,
            };
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let blit = if from.is_some() {
                let (mut vs, mut ps, mut target) = (None, None, None);
                device.CreateVertexShader(
                    &compile(s!("vertex"), s!("vs_5_0"))?,
                    None,
                    Some(&mut vs),
                )?;
                device.CreatePixelShader(
                    &compile(s!("display"), s!("ps_5_0"))?,
                    None,
                    Some(&mut ps),
                )?;
                device.CreateRenderTargetView(&back, None, Some(&mut target))?;
                Some(Blit {
                    vs: require(vs)?,
                    ps: require(ps)?,
                    target: require(target)?,
                })
            } else {
                None
            };
            Ok(Self {
                device,
                context,
                swap,
                back,
                blit,
                overlay: std::cell::OnceCell::new(),
                width,
                height,
            })
        }
    }
    pub fn show(&self, src: Option<&ID3D11Texture2D>, bytes: &[u8]) -> Result<()> {
        self.show_guided(src, bytes, None)
    }
    pub fn show_guided(
        &self,
        src: Option<&ID3D11Texture2D>,
        bytes: &[u8],
        guides: Option<&Guides>,
    ) -> Result<()> {
        self.paint(src, None, bytes, guides)?;
        self.flip()
    }
    pub(super) fn stage(
        &self,
        source: &ID3D11Texture2D,
        view: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        self.paint(Some(source), Some(view), &[], None)
    }
    fn paint(
        &self,
        src: Option<&ID3D11Texture2D>,
        cached: Option<&ID3D11ShaderResourceView>,
        bytes: &[u8],
        guides: Option<&Guides>,
    ) -> Result<()> {
        let c = &self.context;
        unsafe {
            if let (Some(s), Some(blit)) = (src, &self.blit) {
                if s.GetDevice()? != self.device {
                    return Err(Error::new(E_FAIL, "Preview device changed"));
                }
                let mut view = cached.cloned();
                if view.is_none() {
                    self.device
                        .CreateShaderResourceView(s, None, Some(&mut view))?;
                }
                c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: self.width as f32,
                    Height: self.height as f32,
                    MaxDepth: 1.,
                    ..Default::default()
                }]));
                c.OMSetRenderTargets(Some(&[Some(blit.target.clone())]), None);
                c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                c.VSSetShader(&blit.vs, None);
                c.PSSetShader(&blit.ps, None);
                c.PSSetShaderResources(0, Some(&[view]));
                c.Draw(3, 0);
                c.PSSetShaderResources(0, Some(&[None]));
                c.OMSetRenderTargets(None, None);
            } else if src.is_none()
                && self.blit.is_none()
                && bytes.len() == self.width as usize * self.height as usize * 4
            {
                c.UpdateSubresource(
                    &self.back,
                    0,
                    None,
                    bytes.as_ptr().cast(),
                    self.width * 4,
                    0,
                );
            } else {
                return Err(Error::new(E_FAIL, "显示缓冲与设备不匹配"));
            }
            if let Some(g) = guides {
                if self.overlay.get().is_none() {
                    let _ = self
                        .overlay
                        .set(guides::Pass::new(&self.device, &self.back)?);
                }
                self.overlay
                    .get()
                    .unwrap()
                    .paint(c, self.width, self.height, g);
            }
            Ok(())
        }
    }
    pub(super) fn flip(&self) -> Result<()> {
        // The render owner has finished writing this back buffer. Never flip
        // a cancelled frame just because its GPU work has completed.
        unsafe { self.swap.Present(0, DXGI_PRESENT(0)).ok() }
    }
}
impl Drop for Presenter {
    fn drop(&mut self) {
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.Flush();
        }
    }
}
