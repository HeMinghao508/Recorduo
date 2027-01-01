//! Clip the presentation HWND around controls painted by the sibling WebView.
//! All coordinates are physical pixels relative to the child, right/bottom exclusive.
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, HWND},
        Graphics::Gdi::{
            CombineRgn, CreateRoundRectRgn, DeleteObject, HRGN, RGN_DIFF, RGN_ERROR, SetWindowRgn,
        },
    },
    core::{Error, Result},
};

struct Region(HRGN);

impl Drop for Region {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

impl Region {
    fn rounded([left, top, right, bottom, radius]: [i32; 5]) -> Result<Self> {
        if left >= right
            || top >= bottom
            || !(0..=512).contains(&radius)
            || [left, top, right, bottom]
                .iter()
                .any(|v| !(-65536..=65536).contains(v))
        {
            return Err(Error::new(E_INVALIDARG, "Invalid preview clip"));
        }
        let d = (2 * radius).min(right - left).min(bottom - top);
        // GDI excludes the region's last scanline and column.
        let r = unsafe { CreateRoundRectRgn(left, top, right + 1, bottom + 1, d, d) };
        if r.0.is_null() {
            return Err(Error::new(E_FAIL, "Cannot create preview region"));
        }
        Ok(Self(r))
    }
}

pub(super) fn apply(hwnd: HWND, w: i32, h: i32, scale: f64, cuts: &[[i32; 5]]) -> Result<()> {
    if cuts.len() > 8 {
        return Err(Error::new(E_INVALIDARG, "Too many preview overlays"));
    }
    let radius = (8. * scale.clamp(0.5, 6.)).round() as i32;
    let body = Region::rounded([0, 0, w, h, radius])?;
    for &rect in cuts {
        let cut = Region::rounded(rect)?;
        let result = unsafe { CombineRgn(Some(body.0), Some(body.0), Some(cut.0), RGN_DIFF) };
        if result == RGN_ERROR {
            return Err(Error::new(E_FAIL, "Cannot clip preview region"));
        }
    }
    if unsafe { SetWindowRgn(hwnd, Some(body.0), true) } == 0 {
        return Err(Error::new(E_FAIL, "Cannot set preview region"));
    }
    // Windows takes ownership only on success. Temporary regions always drop.
    std::mem::forget(body);
    Ok(())
}
