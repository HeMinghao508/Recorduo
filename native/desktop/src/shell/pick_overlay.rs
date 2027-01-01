//! Physical desktop coordinates. Two constant-alpha windows shade the desktop
//! and tint the target. Only the outline and badge use premultiplied bitmaps.
use super::*;
use mio_skia::{Canvas, Font};
mod area;
mod guide;
pub(crate) use guide::AreaGuide;

#[derive(Default)]
pub(super) struct PickOverlay {
    area: bool,
    editing: bool,
    invalid: bool,
    margin: i32,
    buttons: Option<area::Buttons>,
    ratios: Option<area::RatioBar>,
    aspect: usize,
    free: String,
    shade: Option<Layer>,
    tint: Option<Layer>,
    desktop: Option<[i32; 4]>,
    layers: Vec<Layer>,
    font: Option<Font>,
    shown: Option<([i32; 4], String, [u32; 2])>,
}

impl PickOverlay {
    pub(super) fn area(free: &str) -> Self {
        Self { area: true, free: free.into(), ..Self::default() }
    }

    pub(super) fn set_aspect(&mut self, index: usize) {
        if self.aspect != index {
            self.aspect = index;
            if let Some(last) = &mut self.shown {
                // Invalidate just the badge even if the crop size is unchanged.
                last.2 = [0, 0];
            }
        }
    }

    pub(super) fn ratio_at(&self, pos: (i32, i32)) -> Option<usize> {
        self.ratios?.hit(pos)
    }

    pub(super) fn show_area(&mut self, owner: HWND, bounds: RECT, title: &str, size: [u32; 2],
                            editing: bool, valid: bool) -> Result<(), String> {
        // Releasing the pointer can change the controls without changing bounds.
        let invalid = !valid;
        if self.editing != editing || self.invalid != invalid {
            self.shown = None;
            self.editing = editing;
            self.invalid = invalid;
        }
        self.show(owner, bounds, title, size)
    }

    pub(super) fn area_action(&self, pos: (i32, i32)) -> Option<bool> {
        self.buttons?.action(pos)
    }

    pub(super) fn area_margin(&self) -> i32 {
        self.margin.max(7)
    }

    pub(super) fn dim(&mut self, owner: HWND) -> Result<(), String> {
        self.buttons = None;
        let had_bar = self.ratios.take().is_some();
        let screen = virtual_screen();
        if self.shown.is_none() && self.desktop == Some(screen) {
            if had_bar { self.layers[4].hide(); }
            return Ok(());
        }
        if let Err(error) = self.backdrop(owner, screen, None) {
            *self = Self::default();
            return Err(error);
        }
        for layer in &self.layers { layer.hide(); }
        self.shown = None;
        Ok(())
    }

    pub(super) fn show(&mut self, owner: HWND, bounds: RECT, title: &str, size: [u32; 2]) -> Result<(), String> {
        let rect = [bounds.left, bounds.top, bounds.right, bounds.bottom];
        let screen = virtual_screen();
        let same_bounds = self.desktop == Some(screen) && self.shown.as_ref().is_some_and(|last| last.0 == rect);
        if same_bounds && self.shown.as_ref().is_some_and(|last| last.1 == title && last.2 == size) {
            return Ok(());
        }
        if let Err(error) = self.update(owner, bounds, title, size, (!same_bounds).then_some(screen)) {
            // A failure can leave only part of the first frame on screen.
            *self = Self::default();
            return Err(error);
        }
        self.shown = Some((rect, title.to_owned(), size));
        Ok(())
    }

    pub(super) fn hide(&mut self) {
        self.buttons = None;
        self.ratios = None;
        if self.desktop.take().is_none() { return; }
        self.shown = None;
        if let Some(layer) = &self.shade { layer.hide(); }
        if let Some(layer) = &self.tint { layer.hide(); }
        for layer in &self.layers { layer.hide(); }
    }

    fn backdrop(&mut self, owner: HWND, screen: [i32; 4], target: Option<(RECT, i32)>) -> Result<(), String> {
        let [x, y, w, h] = screen;
        if w <= 0 || h <= 0 { return Err("无法确定桌面范围".into()); }
        let mask = Region::new(unsafe { CreateRectRgn(0, 0, w, h) })?;
        let mut fill = None;
        if let Some((r, diameter)) = target {
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            // Recorder areas expose the exact, untinted half-open crop. Window
            // targets reuse the same rounded region for the hole and the tint.
            // Convert from physical to window-local coordinates on both layers.
            let (dx, dy) = (r.left - x, r.top - y);
            let shape = Region::new(unsafe {
                if self.area {
                    CreateRectRgn(dx, dy, dx + width, dy + height)
                } else {
                    CreateRoundRectRgn(dx, dy, dx + width + 1, dy + height + 1, diameter, diameter)
                }
            })?;
            unsafe {
                if CombineRgn(mask.0, mask.0, shape.0, RGN_DIFF) == 0 || OffsetRgn(shape.0, -dx, -dy) == 0 {
                    return Err("无法创建选窗遮罩".into());
                }
            }
            if !self.area { fill = Some(([r.left, r.top, width, height], shape)); }
        }
        Layer::solid(&mut self.shade, owner, 0, 97, screen, mask)?;
        if let Some((bounds, shape)) = fill {
            Layer::solid(&mut self.tint, owner, crate::ui::accent(false), 18, bounds, shape)?;
        } else if let Some(layer) = &self.tint {
            layer.hide();
        }
        self.desktop = Some(screen);
        Ok(())
    }

    fn update(&mut self, owner: HWND, r: RECT, title: &str, size: [u32; 2], screen: Option<[i32; 4]>) -> Result<(), String> {
        let (w, h) = (r.right.saturating_sub(r.left), r.bottom.saturating_sub(r.top));
        if !(2..=16384).contains(&w) || !(2..=16384).contains(&h) {
            return Err("选取窗口的尺寸无效".into());
        }
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as _, ..Default::default() };
        let (mut dpi, mut dy) = (0, 0);
        unsafe {
            let monitor = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0 { return Err(std::io::Error::last_os_error().to_string()); }
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy) < 0 {
                dpi = GetDpiForWindow(owner);
            }
        }
        let d = dpi.clamp(96, 480) as f32 / 96.;
        self.margin = (7. * d).round() as i32;
        while self.layers.len() < 5 { self.layers.push(Layer::new(owner)?); }
        if let Some(screen) = screen {
            let band = ((12. * d).ceil() as i32).min(h / 2);
            let side_width = if self.editing { 12. } else { 4. };
            let side = ((side_width * d).ceil() as i32).min(w / 2);
            // Grow only the four strips, never allocate a selection-sized bitmap.
            let pad = if self.editing { ((6. * d).ceil() as i32).min((16384 - w) / 2) } else { 0 };
            let strips = [
                [-pad, -pad, w + 2 * pad, band + pad], [-pad, h - band, w + 2 * pad, band + pad],
                [-pad, band, side + pad, h - 2 * band], [w - side, band, side + pad, h - 2 * band],
            ];
            let stroke = if self.area { area::stroke(dpi) as f32 } else { (2. * d).round() };
            let stroke = stroke.min(w.min(h) as f32 * 0.5);
            let diameter = ((16. * d + stroke).round() as i32).min(w).min(h);
            self.backdrop(owner, screen, Some((r, diameter)))?;
            let inset = stroke * 0.5;
            let radius = if self.area { 0. } else { 8. * d };
            let edge = [inset, inset, w as f32 - inset, h as f32 - inset];
            let [blue, green, red, _] = crate::ui::accent(false).to_le_bytes();
            for (layer, [dx, dy, width, height]) in self.layers.iter().zip(strips) {
                if height == 0 { layer.hide(); continue; }
                layer.draw(r.left + dx, r.top + dy, width, height, |c| {
                    c.translate(-dx as f32, -dy as f32);
                    if !self.area {
                        c.paint([0, 0, 0, 72], stroke + 2., 0.)?;
                        c.rounded(edge, radius);
                    }
                    c.paint([blue, green, red, 255], stroke, 0.)?;
                    c.rounded(edge, radius);
                    if self.editing {
                        area::handles(c, r, info.rcMonitor, d, pad, [blue, green, red, 255])?;
                    }
                    Ok(())
                })?;
            }
        }

        // Keep the badge over the visible part of a partly offscreen window.
        // Elide just the name, preserving the complete recording dimensions.
        let work = info.rcWork;
        if self.editing {
            return self.area_bar(work, d, Some(r), title);
        }
        self.ratios = None;
        self.buttons = None;
        if self.font.is_none() { self.font = Some(Font::sans()?); }
        let font = self.font.as_mut().unwrap();
        font.size(13. * d);
        let resolution = format!("{} × {}", size[0], size[1]);
        let rw = font.width(&resolution);
        let max_width = (420. * d).min((work.right - work.left) as f32 - 12. * d);
        let spacing = (if self.area && title.is_empty() { 26. } else { 46. }) * d;
        let available = (max_width - rw - spacing).max(0.);
        let mut name: String = title.chars().take(512).map(|c| if c.is_control() { ' ' } else { c }).collect();
        if font.width(&name) > available || name.len() < title.len() {
            let end = font.break_text(&name, (available - font.width("…")).max(0.));
            name.truncate(end);
            name.push('…');
        }
        let tw = font.width(&name);
        let width = (tw + rw + spacing).ceil() as i32;
        let height = (34. * d).round() as i32;
        let left = r.left.max(work.left);
        let center = left + (r.right.min(work.right) - left) / 2;
        let x = (center - width / 2).clamp(work.left, (work.right - width).max(work.left));
        let gap = (12. * d) as i32;
        let y = if self.area && r.top - gap - height >= work.top {
            r.top - gap - height
        } else if self.area && r.bottom + gap + height <= work.bottom {
            r.bottom + gap
        } else {
            r.top.max(work.top) + gap
        }.clamp(work.top, (work.bottom - height).max(work.top));
        self.layers[4].draw(x, y, width, height, |c| {
            let (w, h) = (width as f32, height as f32);
            let plate = [0.5, 0.5, w - 0.5, h - 0.5];
            c.paint([27, 24, 24, 246], 0., 0.)?;
            c.rounded(plate, 10. * d);
            c.paint([255, 255, 255, 56], 1., 0.)?;
            c.rounded(plate, 10. * d);
            let mid = (23. * d + tw).round();
            if !self.area || !name.is_empty() {
                c.rounded([mid, 10. * d, mid + d, h - 10. * d], d * 0.5);
            }
            let (above, below) = font.ascent_descent();
            let baseline = (h - above - below) * 0.5;
            c.paint([255; 4], 0., 0.)?;
            c.text(&name, font, 13. * d + tw * 0.5, baseline);
            let color = if self.invalid { [112, 105, 255, 255] } else { [224, 212, 208, 255] };
            c.paint(color, 0., 0.)?;
            c.text(&resolution, font, w - 13. * d - rw * 0.5, baseline);
            Ok(())
        })
    }
}

fn virtual_screen() -> [i32; 4] {
    unsafe {
        [GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
         GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)]
    }
}

struct Region(HRGN);
impl Region {
    fn new(handle: HRGN) -> Result<Self, String> {
        if handle.is_null() { return Err("无法创建选窗区域".into()); }
        Ok(Self(handle))
    }
}
impl Drop for Region {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0); }
    }
}

struct Layer(HWND);

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as _,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
        WM_PAINT if unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } != 0 => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let color = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) - 1) as u32;
            SetDCBrushColor(dc, color);
            FillRect(dc, &ps.rcPaint, GetStockObject(DC_BRUSH));
            EndPaint(hwnd, &ps);
            0
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

impl Layer {
    fn new(owner: HWND) -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = windows_sys::w!("Mio.Native.WindowPicker");
            RegisterClassW(&WNDCLASSW {
                hInstance: instance, lpszClassName: class, lpfnWndProc: Some(overlay_proc),
                ..Default::default()
            });
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
                class, std::ptr::null(), WS_POPUP, 0, 0, 1, 1, owner, null_mut(), instance, std::ptr::null(),
            );
            if hwnd.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
            Ok(Self(hwnd))
        }
    }

    fn hide(&self) {
        unsafe {
            SetWindowPos(self.0, null_mut(), 0, 0, 0, 0,
                SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        }
    }

    // Keep these HWNDs separate from UpdateLayeredWindow surfaces. Their
    // backing stores are managed by Windows and reused between pointer moves.
    fn solid(slot: &mut Option<Self>, owner: HWND, rgb: u32, alpha: u8,
             bounds: [i32; 4], region: Region) -> Result<(), String> {
        if slot.is_none() {
            *slot = Some(Self::color(owner, rgb, alpha)?);
        }
        slot.as_ref().unwrap().place(HWND_TOPMOST, bounds, region)
    }

    fn color(owner: HWND, rgb: u32, alpha: u8) -> Result<Self, String> {
        let layer = Self::new(owner)?;
        unsafe {
            // Zero identifies the per-pixel surfaces. Store COLORREF + 1.
            SetWindowLongPtrW(layer.0, GWLP_USERDATA, (rgb.swap_bytes() >> 8) as isize + 1);
            if SetLayeredWindowAttributes(layer.0, 0, alpha, LWA_ALPHA) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(layer)
    }

    fn place(&self, after: HWND, [x, y, w, h]: [i32; 4], region: Region) -> Result<(), String> {
        unsafe {
            let hwnd = self.0;
            if SetWindowRgn(hwnd, region.0, 1) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            std::mem::forget(region); // User32 owns the region on success.
            if SetWindowPos(hwnd, after, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            UpdateWindow(hwnd);
        }
        Ok(())
    }

    fn draw(&self, x: i32, y: i32, w: i32, h: i32, paint: impl FnOnce(&mut Canvas<'_>) -> Result<(), String>) -> Result<(), String> {
        unsafe {
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _, biWidth: w, biHeight: -h,
                biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..Default::default()
            };
            let mut data = null_mut();
            let dib = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if dib.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
            let dc = CreateCompatibleDC(null_mut());
            let old = if dc.is_null() { null_mut() } else { SelectObject(dc, dib) };
            let _guard = Bitmap(dc, dib, old);
            if old.is_null() || data.is_null() { return Err("无法创建选窗提示".into()); }
            let pixels = std::slice::from_raw_parts_mut(data.cast::<u8>(), (w * h * 4) as usize);
            pixels.fill(0);
            paint(&mut Canvas::new(pixels, w as usize, h as usize)?)?;
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if UpdateLayeredWindow(self.0, null_mut(), &POINT { x, y }, &SIZE { cx:w, cy:h },
                dc, &POINT::default(), 0, &blend, ULW_ALPHA) == 0
                || SetWindowPos(self.0, HWND_TOPMOST, 0, 0, 0, 0,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0); }
    }
}

struct Bitmap(HDC, HBITMAP, HGDIOBJ);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            if !self.2.is_null() { SelectObject(self.0, self.2); }
            DeleteObject(self.1);
            if !self.0.is_null() { DeleteDC(self.0); }
        }
    }
}
