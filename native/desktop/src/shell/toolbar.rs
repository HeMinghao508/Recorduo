//! The preflight toolbar shares the shell HWND, not the recording HUD's
//! capture affinity or session. Never leave an invisible topmost rectangle.
use super::*;
// A captionless popup avoids a second DWM frame around the union of
// the toolbar and menu. Only the premultiplied DComp tree draws pixels.
const FRAME: u32 = WS_CAPTION | WS_POPUP | WS_MAXIMIZEBOX | WS_THICKFRAME;
pub(super) const WIDTH: f32 = Ui::TOOLBAR_WIDTH;
const HEIGHT: f32 = Ui::TOOLBAR_HEIGHT;

#[derive(Default)]
pub(super) struct Dock {
    home: Option<(WINDOWPLACEMENT, u32)>,
    parked: Option<(i32, i32)>,
    shape: Option<([i32; 4], Option<[i32; 4]>)>,
    above: i32,
}

impl Dock {
    pub(super) fn leave(&mut self, hwnd: HWND) -> bool {
        let Some((placement, style)) = self.home.take() else { return false };
        BAR.set(false);
        self.above = 0;
        self.shape = None;
        unsafe {
            SetWindowRgn(hwnd, null_mut(), 0);
            let flags = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            SetWindowLongW(hwnd, GWL_STYLE, ((flags & !FRAME) | (style & FRAME)) as i32);
            SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
            SetWindowPlacement(hwnd, &placement);
        }
        true
    }

    pub(super) fn sync(&mut self, ui: &mut Ui) -> bool {
        let hwnd = ui.hwnd();
        if !ui.compact_home() {
            return self.leave(hwnd);
        }
        unsafe {
            if IsIconic(hwnd) != 0 {
                return false;
            }
            let mut mon = MONITORINFO { cbSize: size_of::<MONITORINFO>() as _, ..Default::default() };
            if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mon) == 0 {
                return false;
            }
            let work = mon.rcWork;
            let first = self.home.is_none();
            if first {
                let mut place =
                    WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as _, ..Default::default() };
                if GetWindowPlacement(hwnd, &mut place) == 0 {
                    return false;
                }
                if place.showCmd != SW_SHOWMAXIMIZED as u32 {
                    place.showCmd = SW_SHOWNORMAL as u32;
                }
                if IsZoomed(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                self.home = Some((place, style));
                BAR.set(true);
                SetWindowLongW(hwnd, GWL_STYLE, ((style & !FRAME) | WS_POPUP) as i32);
            }
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r);
            let d = GetDpiForWindow(hwnd) as f32 / 96.;
            let width = ((WIDTH * d).round() as i32).min((work.right - work.left - 24).max(1));
            let scale = width as f32 / WIDTH;
            let px = |v: f32| (v * scale).round() as i32;
            let bar = px(HEIGHT);
            let (x, y) = if first {
                // Stagger new bars without resetting the user's drag position.
                let gap = px(HEIGHT + 10.).max(1);
                let base = work.bottom - bar - px(68.);
                let rows = 1 + (base - work.top).max(0) / gap;
                self.parked.unwrap_or((
                    work.left + (work.right - work.left - width) / 2 + (ui.host.slot / rows as u32) as i32 * px(30.),
                    base - (ui.host.slot % rows as u32) as i32 * gap,
                ))
            } else {
                (r.left, r.top + self.above)
            };
            let x = x.clamp(work.left, (work.right - width).max(work.left));
            let y = y.clamp(work.top, (work.bottom - bar).max(work.top));
            self.parked = Some((x, y));
            let top = y - work.top;
            let bottom = work.bottom - y - bar;
            let extra = px(Ui::TOOLBAR_SPACE).min(top.max(bottom).max(0));
            self.above = if extra > 0 && top >= extra { extra } else { 0 };
            let height = bar + extra;
            let y_bar = self.above as f32 / scale;
            let flyout = ui.position_toolbar(WIDTH, height as f32 / scale, y_bar);
            let shape = (
                [width, bar, self.above, height],
                flyout.map(|v| [px(v.0), px(v.1), px(v.right()), px(v.bottom())]),
            );
            let moved = first || r.right - r.left != width || r.bottom - r.top != height
                || r.left != x || r.top != y - self.above;
            if !moved && self.shape == Some(shape) {
                return false;
            }
            BAR_Y.set(self.above);
            // A menu must never move, resize or invalidate the bar underneath
            // it. Only placement/DPI changes can require a new backing surface.
            if moved {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y - self.above,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOCOPYBITS | if first { SWP_FRAMECHANGED } else { SWP_NOZORDER },
                );
            }
            if self.shape != Some(shape) {
                // A Win32 region is a binary input boundary, never the
                // visible edge. Leave room for the stroke and AA fringe.
                let clip = surface_region(R(0., y_bar, WIDTH, HEIGHT).pad(-1.5), Ui::TOOLBAR_RADIUS, scale);
                if !clip.is_null() {
                    if let Some(menu) = flyout {
                        let hint = menu.3 < 36.;
                        let mut area = menu.pad(-1.5);
                        if !hint {
                            // PressMenu translates by up to 4 DIP towards its anchor.
                            if area.1 > y_bar {
                                area.1 -= 4.;
                            }
                            area.3 += 4.;
                        }
                        let extra = surface_region(area, if hint { 9. } else { 15. }, scale);
                        if !extra.is_null() {
                            CombineRgn(clip, clip, extra, RGN_OR);
                            DeleteObject(extra);
                        }
                    }
                    if SetWindowRgn(hwnd, clip, 0) != 0 {
                        self.shape = Some(shape);
                    } else {
                        DeleteObject(clip);
                    }
                }
            }
            ui.dirty = true;
            true
        }
    }
}
