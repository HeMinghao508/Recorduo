//! WGC sample ingestion, D3D11 surfaces and fragmented Media Foundation output.
mod sink;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::Common::*},
        Media::MediaFoundation::*,
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
    core::{Interface, Result as WinResult},
};
struct Runtime;
impl Runtime {
    fn init() -> WinResult<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            unsafe {
                RoUninitialize();
            }
            return Err(e);
        }
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            RoUninitialize();
        }
    }
}
struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}
impl Gpu {
    fn create() -> WinResult<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let gpu = Self {
            device: device.unwrap(),
            context: context.unwrap(),
        };
        let threaded: ID3D11Multithread = gpu.context.cast()?;
        unsafe {
            let _ = threaded.SetMultithreadProtected(true);
        }
        Ok(gpu)
    }
    fn texture(&self, w: u32, h: u32, pixels: Option<&[u8]>) -> WinResult<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
            ..Default::default()
        };
        let init = pixels.map(|p| {
            assert_eq!(p.len(), w as usize * h as usize * 4);
            D3D11_SUBRESOURCE_DATA {
                pSysMem: p.as_ptr().cast(),
                SysMemPitch: w * 4,
                SysMemSlicePitch: 0,
            }
        });
        let mut texture = None;
        unsafe {
            self.device.CreateTexture2D(
                &desc,
                init.as_ref().map(|d| d as *const _),
                Some(&mut texture),
            )?;
        }
        Ok(texture.unwrap())
    }
}
mod record;
mod wgc;
pub use record::record;
#[cfg(feature = "generated-audio")]
pub use record::generated::{GENERATED_LOOPBACK, GENERATED_MIC, record_generated};
