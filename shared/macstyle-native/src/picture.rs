//! Premultiplied BGRA rasters, uploaded lazily once per render target.
use crate::{R, ink::Ink};
use std::cell::RefCell;
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    Dxgi::Common::*,
};
pub struct Picture {
    pixels: Vec<u8>,
    w: u32,
    h: u32,
    gpu: RefCell<Option<(u64, ID2D1Bitmap)>>,
}
impl Picture {
    /// Use tightly packed, premultiplied BGRA pixels. Malformed buffers are never uploaded.
    pub fn new((w, h, pixels): (u32, u32, Vec<u8>)) -> Self {
        Self {
            w,
            h,
            pixels,
            gpu: RefCell::default(),
        }
    }
    pub fn dimensions(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
    /// A little-endian width and height followed by tightly packed BGRA.
    pub fn tile(bytes: Vec<u8>) -> Option<Self> {
        let w = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
        let h = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
        if w == 0 || h == 0 || w > 2048 || h > 2048 || bytes.len() != 8 + (w * h * 4) as usize {
            return None;
        }
        Some(Self::new((w, h, bytes[8..].to_vec())))
    }
    pub fn read(bytes: &[u8], limit: u32) -> Option<Self> {
        macstyle_skia::decode_bgra(bytes, [limit, limit])
            .ok()
            .map(Self::new)
    }
    pub fn aspect(&self) -> f32 {
        self.w as f32 / self.h as f32
    }
    pub fn show(&self, ink: &Ink, dest: R) {
        self.show_on(ink, &ink.rt, dest);
    }
    pub fn show_on(&self, ink: &Ink, target: &ID2D1RenderTarget, dest: R) -> bool {
        self.draw_alpha(ink, target, dest, 1.)
    }
    pub fn draw_alpha(&self, ink: &Ink, target: &ID2D1RenderTarget, dest: R, alpha: f32) -> bool {
        let Some(stride) = self.w.checked_mul(4) else {
            return false;
        };
        if self.w == 0
            || self.h == 0
            || (stride as usize).checked_mul(self.h as usize) != Some(self.pixels.len())
        {
            return false;
        }
        let mut gpu = self.gpu.borrow_mut();
        unsafe {
            if gpu.as_ref().is_none_or(|b| b.0 != ink.serial) {
                let Ok(bitmap) = ink.rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: self.w,
                        height: self.h,
                    },
                    Some(self.pixels.as_ptr().cast()),
                    stride,
                    &D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.,
                        dpiY: 96.,
                    },
                ) else {
                    return false;
                };
                *gpu = Some((ink.serial, bitmap));
            }
            target.DrawBitmap(
                &gpu.as_ref().unwrap().1,
                Some(&D2D_RECT_F {
                    left: dest.0,
                    top: dest.1,
                    right: dest.right(),
                    bottom: dest.bottom(),
                }),
                alpha,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            true
        }
    }
}
