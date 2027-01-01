//! Controls are drawn on the existing click-through strips and badge.
use super::*;
use crate::shell::area_picker::RATIOS;

// The recorder and the live selection share the same pixel-aligned hairline.
// Resize hit targets are intentionally independent of its visual width.
pub(super) fn stroke(dpi: u32) -> i32 {
    ((dpi.clamp(96, 480) + 48) / 96) as i32
}

pub(super) fn handles(
    c: &mut Canvas<'_>,
    r: RECT,
    monitor: RECT,
    d: f32,
    pad: i32,
    blue: [u8; 4],
) -> Result<(), String> {
    // At a monitor boundary move the entire handle inside the visible strip.
    let radius = (4. * d).ceil() as i32;
    let axis = |a: i32, b: i32, lo: i32, hi: i32| {
        let first = (radius - (a - lo).clamp(0, pad)).clamp(0, (b - a) / 2);
        let last = (radius - (hi - b).clamp(0, pad)).clamp(0, (b - a) / 2);
        [first as f32, (b - a) as f32 * 0.5, (b - a - last) as f32]
    };
    let xs = axis(r.left, r.right, monitor.left, monitor.right);
    let ys = axis(r.top, r.bottom, monitor.top, monitor.bottom);
    for (color, size) in [([255; 4], 3.5), (blue, 2.25)] {
        c.paint(color, 0., 0.)?;
        for (i, x) in xs.into_iter().enumerate() {
            for (j, y) in ys.into_iter().enumerate() {
                if i != 1 || j != 1 {
                    c.circle([x, y], size * d);
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct RatioBar {
    x: i32,
    y: i32,
    height: i32,
    first: i32,
    step: i32,
}

impl RatioBar {
    fn left(self, index: usize) -> i32 {
        if index == 0 {
            self.x
        } else {
            self.x + self.first + (index as i32 - 1) * self.step
        }
    }

    pub(super) fn hit(self, (x, y): (i32, i32)) -> Option<usize> {
        if !(self.y..self.y + self.height).contains(&y) {
            return None;
        }
        (0..RATIOS.len()).find(|&i| (self.left(i)..self.left(i + 1)).contains(&x))
    }
}

impl PickOverlay {
    #[cfg(test)]
    pub(in crate::shell) fn ratio_center(&self, index: usize) -> (i32, i32) {
        let bar = self.ratios.unwrap();
        (
            (bar.left(index) + bar.left(index + 1)) / 2,
            bar.y + bar.height / 2,
        )
    }

    pub(in crate::shell) fn start_area(&mut self, owner: HWND, hint: &str) -> Result<(), String> {
        self.dim(owner)?;
        let mut point = POINT::default();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        let (mut dpi, mut dy) = (96, 96);
        unsafe {
            GetCursorPos(&mut point);
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        }
        self.invalid = false;
        while self.layers.len() < 5 {
            self.layers.push(Layer::new(owner)?);
        }
        self.area_bar(info.rcWork, dpi.clamp(96, 480) as f32 / 96., None, hint)
    }

    // One badge above the crop. While the mouse is held the smaller live
    // dimensions badge takes over and wheel events can still change the ratio.
    pub(super) fn area_bar(
        &mut self,
        work: RECT,
        scale: f32,
        rect: Option<RECT>,
        hint: &str,
    ) -> Result<(), String> {
        if self.font.is_none() {
            self.font = Some(Font::sans()?);
        }
        let font = self.font.as_mut().unwrap();
        let detail = match rect {
            Some(r) if !self.invalid => format!("{} × {}", r.right - r.left, r.bottom - r.top),
            _ => hint.to_owned(),
        };
        font.size(12.5);
        let label = font.width(&detail).ceil().max(94.);
        let first = (font.width(&self.free).ceil() + 20.).max(60.);
        let extra = if rect.is_some() { 60. } else { 0. };
        let natural = first + (RATIOS.len() - 1) as f32 * 45. + label + extra + 32.;
        let d = scale.min(((work.right - work.left - 12) as f32 / natural).max(0.5));
        let px = |n: f32| (n * d).round() as i32;
        let h = px(36.);
        let mut bar = RatioBar {
            x: px(5.),
            y: 0,
            height: h,
            first: px(first),
            step: px(45.),
        };
        let divider = bar.left(RATIOS.len()) + px(5.);
        let buttons_w = if rect.is_some() { Buttons::width(d) } else { 0 };
        let width = divider + px(label + 22.) + buttons_w;
        let center = rect.map_or(work.left + (work.right - work.left) / 2, |r| {
            r.left + (r.right - r.left) / 2
        });
        let x = (center - width / 2).clamp(work.left, (work.right - width).max(work.left));
        let gap = px(12.);
        let y = match rect {
            Some(r) if r.top - gap - h >= work.top => r.top - gap - h,
            Some(r) if r.bottom + gap + h <= work.bottom => r.bottom + gap,
            _ => work.top + gap,
        }
        .min((work.bottom - h).max(work.top));
        bar.x += x;
        bar.y = y;
        self.ratios = Some(bar);
        self.buttons = rect.map(|_| Buttons::new(x + width, y, h, d, !self.invalid));
        font.size(12.5 * d);
        let (above, below) = font.ascent_descent();
        let h_px = h as f32;
        let baseline = (h_px - above - below) * 0.5;
        self.layers[4].draw(x, y, width, h, |c| {
            c.paint([27, 24, 24, 246], 0., 0.)?;
            c.rounded([0., 0., width as f32, h_px], 11. * d);
            for (i, (name, _)) in RATIOS.iter().enumerate() {
                let left = (bar.left(i) - x) as f32;
                let right = (bar.left(i + 1) - x) as f32;
                let active = self.aspect == i;
                if active {
                    c.paint([246, 120, 52, 52], 0., 0.)?;
                    c.rounded([left, 5. * d, right, h_px - 5. * d], 7. * d);
                }
                c.paint(
                    if active {
                        [255, 181, 130, 255]
                    } else {
                        [238, 236, 236, 255]
                    },
                    0.,
                    0.,
                )?;
                c.text(
                    if i == 0 { &self.free } else { name },
                    font,
                    (left + right) * 0.5,
                    baseline,
                );
            }
            let mid = divider as f32;
            c.paint([255, 255, 255, 48], 1., 0.)?;
            c.line([mid, 10. * d], [mid, h_px - 10. * d]);
            c.paint(
                if self.invalid {
                    [112, 105, 255, 255]
                } else {
                    [220, 216, 215, 255]
                },
                0.,
                0.,
            )?;
            c.text(
                &detail,
                font,
                (mid + (width - buttons_w) as f32) * 0.5,
                baseline,
            );
            if let Some(buttons) = self.buttons {
                buttons.draw(c, x, y, d)?;
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Buttons {
    x: i32,
    y: i32,
    side: i32,
    step: i32,
    valid: bool,
}

impl Buttons {
    pub(super) fn width(d: f32) -> i32 {
        2 * (30. * d).round() as i32
    }

    pub(super) fn new(right: i32, top: i32, height: i32, d: f32, valid: bool) -> Self {
        let side = (26. * d).round() as i32;
        let width = Self::width(d);
        Self {
            x: right - width,
            y: top + (height - side) / 2,
            side,
            step: width / 2,
            valid,
        }
    }

    pub(super) fn action(self, (x, y): (i32, i32)) -> Option<bool> {
        if !(self.y..self.y + self.side).contains(&y) {
            return None;
        }
        let dx = x - self.x;
        if (0..self.side).contains(&dx) {
            return Some(false);
        }
        (self.valid && (self.step..self.step + self.side).contains(&dx)).then_some(true)
    }

    pub(super) fn draw(self, c: &mut Canvas<'_>, x: i32, y: i32, d: f32) -> Result<(), String> {
        let side = self.side as f32;
        let top = (self.y - y) as f32;
        c.round_pen();
        for confirm in [false, true] {
            let left = (self.x - x + if confirm { self.step } else { 0 }) as f32;
            let fill = if confirm && self.valid {
                (crate::ui::accent(false) | 0xff00_0000).to_le_bytes()
            } else {
                [255, 255, 255, if confirm { 16 } else { 28 }]
            };
            c.paint(fill, 0., 0.)?;
            c.rounded([left, top, left + side, top + side], 7. * d);
            let alpha = if confirm && !self.valid { 80 } else { 255 };
            c.paint([255, 255, 255, alpha], 1.9 * d, 0.)?;
            let p = |u: f32, v: f32| [left + side / 2. + u * d, top + side / 2. + v * d];
            if confirm {
                c.line(p(-5.5, 0.), p(-1.5, 4.));
                c.line(p(-1.5, 4.), p(5.5, -4.));
            } else {
                c.line(p(-4., -4.), p(4., 4.));
                c.line(p(-4., 4.), p(4., -4.));
            }
        }
        Ok(())
    }
}

#[test]
fn ratio_cells_are_contiguous_and_edges_stay_thin() {
    assert_eq!([96, 120, 144, 192].map(stroke), [1, 1, 2, 2]);
    let bar = RatioBar {
        x: -500,
        y: -36,
        height: 36,
        first: 70,
        step: 45,
    };
    for i in 0..RATIOS.len() {
        assert_eq!(bar.hit((bar.left(i), -36)), Some(i));
        assert_eq!(bar.hit((bar.left(i + 1) - 1, -1)), Some(i));
    }
    assert_eq!(bar.hit((bar.left(RATIOS.len()), -1)), None);
    assert_eq!(bar.hit((bar.x, 0)), None);
}

#[test]
fn area_actions_follow_screen_pixels_and_validity() {
    for d in [1., 1.25, 1.5, 2.] {
        let b = Buttons::new(-20, -80, (34_f32 * d).round() as i32, d, true);
        let y = b.y + b.side / 2;
        assert_eq!(b.action((b.x + b.side / 2, y)), Some(false));
        assert_eq!(b.action((b.x + b.side, y)), None);
        let ok = (b.x + b.step + b.side / 2, y);
        assert_eq!(b.action(ok), Some(true));
        assert_eq!(Buttons { valid: false, ..b }.action(ok), None);
        assert_eq!(b.action((ok.0, b.y + b.side)), None);
    }
}
