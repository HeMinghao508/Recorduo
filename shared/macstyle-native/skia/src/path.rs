//! Original two-cubic continuous corners, shared by masks, labels and the webcam.
use super::*;
pub struct Path {
    api: &'static Api,
    raw: Ptr,
}
impl Drop for Path {
    fn drop(&mut self) {
        unsafe { (self.api.path_delete)(self.raw) }
    }
}
impl Canvas<'_> {
    fn draw_path(&mut self, inverse: bool, build: impl FnOnce(&Api, Ptr)) -> Result<()> {
        let path = Path::build(inverse, build)?;
        self.path(&path);
        Ok(())
    }
    pub fn path(&mut self, path: &Path) {
        unsafe { (self.api.canvas_draw_path)(self.raw, path.raw, self.brush) }
    }
    pub fn clip_path(&mut self, path: &Path) {
        unsafe { (self.api.canvas_clip_path_with_operation)(self.raw, path.raw, 1, 1) }
    }
}
impl Path {
    fn build(inverse: bool, build: impl FnOnce(&Api, Ptr)) -> Result<Self> {
        let api = api()?;
        let raw = check(unsafe { (api.path_new)() })?;
        let path = Path { api, raw };
        build(api, raw);
        // x64 C ABI, inverse even-odd = 3, path retained exclusively in this call.
        unsafe {
            if inverse {
                (api.path_set_filltype)(raw, 3);
            }
        }
        Ok(path)
    }
    /// Bounded local vector resources in the same logical units as the canvas.
    pub fn svg(data: &str) -> Result<Self> {
        if data.len() > 65536 {
            return Err("SVG path too long".into());
        }
        let bytes = std::ffi::CString::new(data).map_err(|e| e.to_string())?;
        let path = Self::build(false, |_, _| {})?;
        // The pinned x64 Skia C API borrows a terminated UTF-8 string.
        if unsafe { (path.api.path_parse_svg_string)(path.raw, bytes.as_ptr().cast()) } == 0 {
            return Err("Invalid icon path".into());
        }
        Ok(path)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        unsafe { (self.api.path_contains)(self.raw, x, y) != 0 }
    }
    /// Timeline pin in logical coordinates, matching the 6px circular cap and tip.
    pub fn playhead() -> Result<Self> {
        Self::build(false, |a, p| unsafe {
            (a.path_move_to)(p, 0., 14.);
            (a.path_line_to)(p, -4.4, 10.1);
            let arc = |x, y, u, v, s, t| (a.path_cubic_to)(p, x, y, u, v, s, t);
            arc(-5.43, 9., -6., 7.54, -6., 6.02);
            arc(-6., 2.71, -3.31, 0.02, 0., 0.02);
            arc(3.31, 0.02, 6., 2.71, 6., 6.02);
            arc(6., 7.54, 5.43, 9., 4.4, 10.1);
            (a.path_close)(p);
        })
    }
    pub fn webcam(side: f32, roundness: f32) -> Result<Self> {
        if roundness >= 1. {
            return Self::build(false, |a, p| unsafe {
                (a.path_add_circle)(p, side * 0.5, side * 0.5, side * 0.5, 0)
            });
        }
        Self::contour(
            [0., 0., side, side],
            side * 0.5 * roundness,
            ((roundness * 1.62 - 1.) / 0.62).max(0.),
            false,
        )
    }
}
impl Canvas<'_> {
    pub fn oval(&mut self, rect: [f32; 4], inverse: bool) -> Result<()> {
        self.draw_path(inverse, |a, p| unsafe { (a.path_add_oval)(p, &rect, 0) })
    }
    pub fn contour(&mut self, rect: [f32; 4], radius: f32, arc: f32, inverse: bool) -> Result<()> {
        let path = Path::contour(rect, radius, arc, inverse)?;
        self.path(&path);
        Ok(())
    }
}
impl Path {
    pub fn contour(rect: [f32; 4], radius: f32, arc: f32, inverse: bool) -> Result<Self> {
        let [l, t, r, b] = rect;
        if !rect.iter().all(|v| v.is_finite())
            || l >= r
            || t >= b
            || !radius.is_finite()
            || !(0.0..=1.0).contains(&arc)
        {
            return Err("连续轮廓尺寸无效".into());
        }
        if radius <= 0. {
            return Self::build(inverse, |a, p| unsafe { (a.path_add_rect)(p, &rect, 0) });
        }
        let d = (1.62 * radius.max(0.)).min((r - l).min(b - t) * 0.5);
        let f = |u: f32, v: f32| d * (u * (1. - arc) + v * arc);
        let m = f(0.18, 1. - std::f32::consts::FRAC_1_SQRT_2);
        let c = f(0.6, 1. - 0.26521649);
        let e = f(0.18, std::f32::consts::FRAC_1_SQRT_2 * 0.26521649);
        let (n, h) = (m - e, m + e);
        Self::build(inverse, |a, p| unsafe {
            let line = |x, y| (a.path_line_to)(p, x, y);
            let cubic = |a1, b1, a2, b2, x, y| (a.path_cubic_to)(p, a1, b1, a2, b2, x, y);
            (a.path_move_to)(p, l + d, t);
            line(r - d, t);
            cubic(r - c, t, r - h, t + n, r - m, t + m);
            cubic(r - n, t + h, r, t + c, r, t + d);
            line(r, b - d);
            cubic(r, b - c, r - n, b - h, r - m, b - m);
            cubic(r - h, b - n, r - c, b, r - d, b);
            line(l + d, b);
            cubic(l + c, b, l + h, b - n, l + m, b - m);
            cubic(l + n, b - h, l, b - c, l, b - d);
            line(l, t + d);
            cubic(l, t + c, l + n, t + h, l + m, t + m);
            cubic(l + h, t + n, l + c, t, l + d, t);
            (a.path_close)(p);
        })
    }
}
