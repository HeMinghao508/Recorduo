//! Both render targets pass the same Ink to the same application draw path.
//! Snapshots only read back the offscreen WARP texture owned by this process.
use super::Result;
use super::controls::Controls;
use crate::ink::Ink;
use std::{fs::File, io::BufWriter, path::Path};
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const SAMPLE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC { Count: 1, Quality: 0 };
const BGRA: D3D11_CREATE_DEVICE_FLAG = D3D11_CREATE_DEVICE_BGRA_SUPPORT;

pub(super) struct Screen {
    ink: Option<Ink>,
    swap: IDXGISwapChain,
    size: (u32, u32),
}

impl Screen {
    pub fn new(hwnd: HWND, size: (u32, u32)) -> Result<Self> {
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Format: FORMAT,
                Width: size.0,
                Height: size.1,
                ..Default::default()
            },
            SampleDesc: SAMPLE,
            OutputWindow: hwnd,
            Windowed: true.into(),
            BufferCount: 2,
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            ..Default::default()
        };
        let create = |driver| unsafe {
            let mut swap = None;
            D3D11CreateDeviceAndSwapChain(
                None,
                driver,
                HMODULE::default(),
                BGRA,
                None,
                D3D11_SDK_VERSION,
                Some(&desc),
                Some(&mut swap),
                None,
                None,
                None,
            )?;
            swap.ok_or_else(windows::core::Error::empty)
        };
        let swap = create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
        unsafe {
            let factory: IDXGIFactory = swap.GetParent()?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
        }
        Ok(Self { ink: None, swap, size })
    }

    pub fn draw(&mut self, controls: &mut Controls, size: (u32, u32), scale: f32) -> Result<bool> {
        unsafe {
            if self.size != size {
                // Drop D2D's reference to the old back buffer before resizing it.
                self.ink = None;
                self.swap.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                self.size = size;
            }
            if self.ink.is_none() {
                self.ink = Some(Ink::new(self.swap.GetBuffer(0)?)?);
            }
            let more = controls.draw(self.ink.as_ref().unwrap(), size, scale, false)?;
            self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
            Ok(more)
        }
    }
}

pub(super) fn raster(controls: &mut Controls, scale: f32) -> Result<(u32, u32, Vec<u8>)> {
    let _apartment = super::Apartment::enter();
    let size = controls.view.size();
    if !scale.is_finite() || scale <= 0. {
        return Err("Window scale must be finite and positive".into());
    }
    let width = (size.0 as f32 * scale).round() as u32;
    let height = (size.1 as f32 * scale).round() as u32;
    if width == 0
        || height == 0
        || width > 16384
        || height > 16384
        || width as u64 * height as u64 > 32 * 1024 * 1024
    {
        return Err("Snapshot size is outside the renderable range".into());
    }
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    unsafe {
        let (mut dev, mut ctx) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            BGRA,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
        let dev = dev.ok_or("no D3D11 device")?;
        let ctx = ctx.ok_or("no D3D11 context")?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            Format: FORMAT,
            SampleDesc: SAMPLE,
            MipLevels: 1,
            ArraySize: 1,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as _,
            ..Default::default()
        };
        let (mut image, mut staging) = (None, None);
        dev.CreateTexture2D(&desc, None, Some(&mut image))?;
        dev.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                ..desc
            },
            None,
            Some(&mut staging),
        )?;
        let image = image.ok_or("no render target")?;
        let staging = staging.ok_or("no staging buffer")?;
        controls.draw(&Ink::new(image.cast()?)?, (width, height), scale, true)?;
        ctx.CopyResource(&staging, &image);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        for y in 0..height as usize {
            let row = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
            for pixel in std::slice::from_raw_parts(row, width as usize * 4).chunks_exact(4) {
                rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
            }
        }
        ctx.Unmap(&staging, 0);
    }
    Ok((width, height, rgb))
}

pub(super) fn snapshot(controls: &mut Controls, scale: f32, path: &Path) -> Result<()> {
    let (width, height, rgb) = raster(controls, scale)?;
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(())
}
