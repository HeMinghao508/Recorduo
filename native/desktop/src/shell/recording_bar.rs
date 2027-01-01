//! The existing top-level window becomes the recorder bar. Keep its taskbar
//! identity and restore its exact shell state even on an early return.
use super::*;
use crate::recording::hud;
use mio_capture::source::Source;
#[cfg(test)]
mod tests;
const FRAME: u32 = WS_MAXIMIZEBOX | WS_THICKFRAME | WS_CAPTION | WS_POPUP;

pub(super) fn size(dpi: f32) -> POINT {
    let (w,h) = if COUNTDOWN.get() { (176.,144.) } else { (288.,60.) };
    POINT { x: (w * dpi).round() as i32, y: (h * dpi).round() as i32 }
}

pub(super) fn hit(left: i32, x: i32, dpi: f32) -> u32 {
    if ((x - left) as f32) < 26. * dpi { HTCAPTION } else { HTCLIENT }
}

pub(super) struct Bar {
    hwnd: HWND,
    style: u32,
    placement: WINDOWPLACEMENT,
    shape: [i32; 3],
    pub(super) source: Source,
    centered: bool,
    pending_show: Option<i32>,
}
impl Bar {
    pub(super) fn open(hwnd: HWND, source: Source, centered: bool) -> Result<Self, String> {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if placement.showCmd != SW_SHOWMAXIMIZED as u32 {
            placement.showCmd = SW_SHOWNORMAL as u32
        }
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        let mut bar = Self {
            hwnd,
            style,
            placement,
            shape: [0; 3],
            source,
            centered,
            pending_show: Some(SW_SHOW),
        };
        HUD.set(true);
        COUNTDOWN.set(centered);
        // A failed affinity check must never start capturing or leave the
        // temporary topmost, non-resizable style in place.
        mio_capture::source::exclude_from_capture(hwnd as isize)?;
        unsafe {
            if IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            ShowWindow(hwnd, SW_HIDE);
            let dimensions = size(GetDpiForWindow(hwnd) as f32 / 96.);
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if SetWindowLongW(hwnd, GWL_STYLE, ((style & !FRAME) | WS_POPUP) as i32) == 0
                || SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    dimensions.x,
                    dimensions.y,
                    SWP_NOMOVE | SWP_FRAMECHANGED,
                ) == 0
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
            hud::position(hwnd as isize, Some((&bar.source, centered)));
            if !bar.clip() {
                return Err("无法显示录制控制条|Cannot display recording controls".into());
            }
        }
        Ok(bar)
    }

    // Let Drop restore the frame, z-order and capture affinity as usual,
    // but apply the editor's maximized placement in that same operation.
    pub(super) fn into_editor(mut self) -> WINDOWPLACEMENT {
        let home = self.placement;
        self.placement.showCmd = SW_SHOWMAXIMIZED as u32;
        home
    }

    // Do not expose the previous DComp surface at the new size or location.
    // The pump calls this only after the first frame has been submitted.
    pub(super) fn reveal(&mut self) {
        if let Some(command) = self.pending_show.take() {
            unsafe { ShowWindow(self.hwnd, command); }
        }
    }
    fn clip(&mut self) -> bool {
        unsafe {
            let mut r = RECT::default();
            if IsIconic(self.hwnd) != 0 || GetWindowRect(self.hwnd, &mut r) == 0 {
                return false;
            }
            let (w, h, dpi) = (
                r.right - r.left,
                r.bottom - r.top,
                GetDpiForWindow(self.hwnd) as i32,
            );
            let shape = [w, h, dpi];
            if self.shape == shape {
                return true;
            }
            if self.centered {
                // No frame, region silhouette or DWM shadow around the numeral.
                if SetWindowRgn(self.hwnd, null_mut(), 0) == 0 { return false; }
                self.shape = shape;
                return true;
            }
            let d = dpi as f32 / 96.;
            // Leave the antialiased edge to the renderer, just as on the preflight bar.
            let bounds = R(0., 0., w as f32 / d, h as f32 / d);
            let region = surface_region(bounds.pad(-1.5), Ui::TOOLBAR_RADIUS, d);
            if region.is_null() {
                return false;
            }
            if SetWindowRgn(self.hwnd, region, 1) == 0 {
                DeleteObject(region);
                return false;
            }
            // On success the region is owned and retired by USER32.
            self.shape = shape;
            true
        }
    }
    // Move once per countdown / confirmed recording transition. Pauses,
    // confirmation sheets and elapsed-time updates must not undo a drag.
    pub(super) fn sync_phase(&mut self, centered: Option<bool>) -> bool {
        let Some(next) = centered else { return false };
        if next == self.centered || unsafe { IsIconic(self.hwnd) } != 0 { return false; }
        COUNTDOWN.set(next);
        COUNTDOWN_HIT.set(None);
        unsafe {
            let dimensions = size(GetDpiForWindow(self.hwnd) as f32 / 96.);
            let command = if GetForegroundWindow() == self.hwnd { SW_SHOW } else { SW_SHOWNOACTIVATE };
            if SetWindowPos(self.hwnd, null_mut(), 0, 0, dimensions.x, dimensions.y,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_HIDEWINDOW) == 0 {
                COUNTDOWN.set(self.centered);
                return false;
            }
            self.pending_show = Some(command);
        }
        self.centered = next;
        self.shape = [0; 3];
        hud::position(self.hwnd as isize, Some((&self.source, next)));
        self.reposition();
        true
    }
    pub(super) fn reposition(&mut self) {
        crate::recording::hud::position(self.hwnd as isize, None);
        if unsafe { IsIconic(self.hwnd) } == 0 && !self.clip() {
            // Never preserve a stale region that hides controls after a
            // resize. A later size or settings event retries the contour.
            unsafe {
                SetWindowRgn(self.hwnd, null_mut(), 1);
            }
            self.shape = [0; 3];
        }
    }
}
impl Drop for Bar {
    fn drop(&mut self) {
        COUNTDOWN_HIT.set(None);
        COUNTDOWN.set(false);
        HUD.set(false);
        unsafe {
            let hwnd = self.hwnd;
            SetWindowRgn(hwnd, null_mut(), 0);
            let now = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            SetWindowLongW(
                hwnd,
                GWL_STYLE,
                ((now & !FRAME) | (self.style & FRAME)) as i32,
            );
            SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
            if SetWindowPlacement(hwnd, &self.placement) == 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
    }
}
