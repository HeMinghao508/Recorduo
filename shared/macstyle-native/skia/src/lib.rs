//! Bounded, premultiplied BGRA glyph and mask rasters for the GPU compositor.
//! Canvas borrows its pixel storage exclusively. Native objects never outlive
//! the pinned Skia module and never transfer between renderer workers.
mod bindings;
mod text;
use bindings::{Api, Info, Ptr, api};
pub use bindings::{FILE_SHA256, set_home};
use std::{marker::PhantomData, ptr::null_mut};
type Result<T> = std::result::Result<T, String>;

fn check(p: Ptr) -> Result<Ptr> {
    if p.is_null() {
        Err("Skia 无法创建绘图对象".into())
    } else {
        Ok(p)
    }
}
pub struct Font {
    raw: Ptr,
    api: &'static Api,
}
impl Font {
    pub fn sans() -> Result<Self> {
        Self::family(c"Microsoft YaHei UI", c"Segoe UI", 400, true)
    }
    /// Same family and fallback order as TypePainter.
    pub fn bold() -> Result<Self> {
        Self::family(c"Microsoft YaHei UI", c"Segoe UI", 700, true)
    }
    pub fn size(&mut self, value: f32) {
        unsafe {
            (self.api.font_set_size)(self.raw, value);
        }
    }
    pub fn width(&self, text: &str) -> f32 {
        // UTF-8 byte lengths. No NUL termination or temporary encoding needed.
        unsafe {
            (self.api.font_measure_text)(
                self.raw,
                text.as_ptr(),
                text.len(),
                0,
                null_mut(),
                null_mut(),
            )
        }
    }
    pub fn break_text(&self, text: &str, width: f32) -> usize {
        let mut actual = 0.;
        unsafe {
            (self.api.font_break_text)(
                self.raw,
                text.as_ptr(),
                text.len(),
                0,
                width,
                &mut actual,
                null_mut(),
            )
        }
    }
    pub fn ascent_descent(&self) -> (f32, f32) {
        let mut metrics = [0.; 16];
        unsafe {
            (self.api.font_get_metrics)(self.raw, &mut metrics);
        }
        (metrics[2], metrics[3])
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe { (self.api.font_delete)(self.raw) }
    }
}

pub struct Canvas<'a> {
    _held: PhantomData<&'a mut [u8]>,
    raw: Ptr,
    brush: Ptr,
    api: &'static Api,
}
impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u8], width: usize, height: usize) -> Result<Self> {
        Self::raster(pixels, width, height, false)
    }

    /// One byte per pixel, in device coordinates. Used for coverage only.
    pub fn alpha(pixels: &'a mut [u8], width: usize, height: usize) -> Result<Self> {
        Self::raster(pixels, width, height, true)
    }

    fn raster(pixels: &'a mut [u8], width: usize, height: usize, alpha_only: bool) -> Result<Self> {
        let api = api()?;
        let channels = if alpha_only { 1 } else { 4 };
        if !(1..=16384).contains(&width)
            || !(1..=16384).contains(&height)
            || width * height > 16_777_216
            || pixels.len() < width * height * channels
        {
            return Err("绘图缓存尺寸无效".into());
        }
        let info = Info {
            space: null_mut(),
            width: width as _,
            height: height as _,
            color: if alpha_only { 1 } else { 6 },
            alpha: 2,
        };
        // SAFETY: SkCanvas borrows initialized, exclusively held, tightly
        // packed pixels until destruction. No native callbacks or GPU work.
        unsafe {
            let raw = check((api.canvas_new_from_raster)(
                &info,
                pixels.as_mut_ptr().cast(),
                width * channels,
                null_mut(),
            ))?;
            let brush = (api.paint_new)();
            if brush.is_null() {
                (api.canvas_destroy)(raw);
                return Err("Skia 无法创建画笔".into());
            }
            (api.paint_set_antialias)(brush, 1);
            Ok(Self {
                _held: PhantomData,
                raw,
                brush,
                api,
            })
        }
    }
    pub fn save(&mut self) -> i32 {
        unsafe { (self.api.canvas_save)(self.raw) }
    }
    pub fn restore(&mut self, save: i32) {
        unsafe { (self.api.canvas_restore_to_count)(self.raw, save.max(1)) }
    }
    pub fn translate(&mut self, x: f32, y: f32) {
        unsafe { (self.api.canvas_translate)(self.raw, x, y) }
    }
    pub fn scale(&mut self, sx: f32, sy: f32) {
        unsafe { (self.api.canvas_scale)(self.raw, sx, sy) }
    }
    pub fn clip(&mut self, rect: [f32; 4]) {
        unsafe { (self.api.canvas_clip_rect_with_operation)(self.raw, &rect, 1, 0) }
    }
    /// Unpremultiplied BGRA bytes. Stroke 0 means fill.
    pub fn paint(&mut self, color: [u8; 4], stroke: f32, sigma: f32) -> Result<()> {
        unsafe {
            let p = self.brush;
            let a = self.api;
            (a.paint_set_style)(p, (stroke > 0.) as i32);
            (a.paint_set_color)(p, u32::from_le_bytes(color));
            (a.paint_set_stroke_width)(p, stroke);
            let mask = if sigma > 0. {
                check((a.maskfilter_new_blur)(0, sigma))?
            } else {
                null_mut()
            };
            (a.paint_set_maskfilter)(p, mask);
            if !mask.is_null() {
                (a.maskfilter_unref)(mask);
            }
        }
        Ok(())
    }
    pub fn rounded(&mut self, rect: [f32; 4], radius: f32) {
        unsafe { (self.api.canvas_draw_round_rect)(self.raw, &rect, radius, radius, self.brush) }
    }
    pub fn circle(&mut self, center: [f32; 2], radius: f32) {
        unsafe { (self.api.canvas_draw_circle)(self.raw, center[0], center[1], radius, self.brush) }
    }
    pub fn text(&mut self, text: &str, font: &Font, x: f32, baseline: f32) {
        let x = x - font.width(text) * 0.5;
        unsafe {
            (self.api.canvas_draw_simple_text)(
                self.raw,
                text.as_ptr(),
                text.len(),
                0,
                x,
                baseline,
                font.raw,
                self.brush,
            )
        }
    }
}
impl Drop for Canvas<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.api.canvas_destroy)(self.raw);
            (self.api.paint_delete)(self.brush);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_library_metrics_and_premultiplied_storage() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../Program");
        set_home(&base).unwrap();
        assert!(set_home(std::path::Path::new(".")).is_err());
        let mut font = Font::bold().unwrap();
        font.size(36.);
        let width = font.width("测试");
        let (ascent, descent) = font.ascent_descent();
        println!("width {width}, ascent {ascent}, descent {descent}");
        assert_eq!(width, 72.);
        assert_eq!(font.break_text("测试", 50.), 3);
        assert!(ascent < 0. && descent > 0.);
        let mut pixels = vec![0; 320 * 128 * 4];
        {
            let mut raster = Canvas::new(&mut pixels, 320, 128).unwrap();
            raster.paint([30, 120, 210, 128], 0., 0.).unwrap();
            raster.rounded([10., 10., 80., 64.], 5.);
            raster.paint([255; 4], 0., 3.5).unwrap();
            raster.text("测试", &font, 180., 76.);
        }
        let p = 4 * (320 * 25 + 25);
        assert_eq!(&pixels[p..p + 4], &[15, 60, 105, 128]);
        assert!(pixels[4 * 320 * 65..].iter().any(|&p| p > 0));
    }
}
mod bitmap;
mod path;
pub use bitmap::Image;
pub use path::Path as Contour;

mod alpha;
pub use alpha::{Alpha, Mask};

mod codec;
pub use codec::decode_bgra;
