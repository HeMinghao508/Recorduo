//! Thread-local ownership of a top-down 32-bit GDI surface.
use super::*;

pub(super) struct Dib {
    pub(super) dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    data: *mut u32,
    pub(super) width: i32,
    pub(super) height: i32,
}
impl Dib {
    pub(super) fn for_client(hwnd: HWND) -> Option<Self> {
        unsafe {
            let mut rc = RECT::default();
            if GetClientRect(hwnd, &mut rc) == 0 {
                return None;
            }
            Self::new(rc.right, rc.bottom)
        }
    }
    pub(super) fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            if width <= 0 || height <= 0 || width.saturating_mul(height) > 2_097_152 {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut data = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() || data.is_null() {
                DeleteDC(dc);
                DeleteObject(bitmap);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                old,
                data: data.cast(),
                width,
                height,
            })
        }
    }
    pub(super) fn pixels(&mut self) -> &mut [u32] {
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.data, (self.width * self.height) as usize)
        }
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
