//! Immutable A8 masks and the exact lighting filter used by MarkPainter.
use super::*;

struct Bitmap(Ptr, &'static Api);
impl Bitmap {
    fn new(a: &'static Api) -> Result<Self> {
        Ok(Self(check(unsafe { (a.bitmap_new)() })?, a))
    }
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            (self.1.bitmap_destructor)(self.0);
        }
    }
}
pub struct Mask(Bitmap);
pub struct Alpha {
    image: Ptr,
    api: &'static Api,
}
impl Drop for Alpha {
    fn drop(&mut self) {
        unsafe {
            (self.api.image_unref)(self.image);
        }
    }
}
impl Alpha {
    pub fn width(&self) -> usize {
        unsafe { (self.api.image_get_width)(self.image) as usize }
    }
    pub fn height(&self) -> usize {
        unsafe { (self.api.image_get_height)(self.image) as usize }
    }
}
impl Mask {
    pub fn draw(
        width: usize,
        height: usize,
        paint: impl FnOnce(&mut Canvas<'_>) -> Result<()>,
    ) -> Result<Self> {
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Err("遮罩尺寸无效".into());
        }
        let api = api()?;
        let bitmap = Bitmap::new(api)?;
        let info = Info {
            space: null_mut(),
            width: width as _,
            height: height as _,
            color: 1,
            alpha: 2,
        };
        // SAFETY: the temporary canvas is destroyed before its parent bitmap.
        // The closure never sees the native handle and cannot retain a borrow.
        unsafe {
            if (api.bitmap_try_alloc_pixels)(bitmap.0, &info, 0) == 0 {
                return Err("遮罩内存不足".into());
            }
            let raw = check((api.canvas_new_from_bitmap)(bitmap.0))?;
            let brush = (api.paint_new)();
            if brush.is_null() {
                (api.canvas_destroy)(raw);
                return Err("遮罩画笔创建失败".into());
            }
            let mut canvas = Canvas {
                raw,
                brush,
                api,
                _held: PhantomData,
            };
            (api.canvas_clear)(raw, 0);
            (api.paint_set_antialias)(brush, 1);
            paint(&mut canvas)?;
            drop(canvas);
            (api.bitmap_set_immutable)(bitmap.0);
        }
        Ok(Self(bitmap))
    }
    pub fn soften(&self, sigma: f32) -> Result<Alpha> {
        if !(0.0..=128.).contains(&sigma) {
            return Err("遮罩模糊范围无效".into());
        }
        let api = self.0.1;
        // SAFETY: sk_image_new_from_bitmap takes a retained reference to
        // immutable pixels. The temporary blurred bitmap can then be dropped.
        unsafe {
            let image = if sigma == 0. {
                check((api.image_new_from_bitmap)(self.0.0))?
            } else {
                let dst = Bitmap::new(api)?;
                let mask = check((api.maskfilter_new_blur)(0, sigma))?;
                let brush = (api.paint_new)();
                if brush.is_null() {
                    (api.maskfilter_unref)(mask);
                    return Err("遮罩画笔创建失败".into());
                }
                (api.paint_set_maskfilter)(brush, mask);
                (api.maskfilter_unref)(mask);
                let mut offset = [0; 2];
                let ok = (api.bitmap_extract_alpha)(self.0.0, dst.0, brush, &mut offset);
                (api.paint_delete)(brush);
                if ok == 0 {
                    return Err("无法计算标注光影".into());
                }
                (api.bitmap_set_immutable)(dst.0);
                check((api.image_new_from_bitmap)(dst.0))?
            };
            Ok(Alpha { image, api })
        }
    }
}
impl Canvas<'_> {
    pub fn tint(&mut self, alpha: &Alpha, color: [u8; 4], x: f32, y: f32) -> Result<()> {
        let sample = [0, 0, 0, 0, 1, 0];
        self.paint(color, 0., 0.)?;
        unsafe {
            (self.api.paint_set_antialias)(self.brush, 0);
            (self.api.canvas_draw_image)(self.raw, alpha.image, x, y, &sample, self.brush);
            (self.api.paint_set_antialias)(self.brush, 1);
        }
        Ok(())
    }
    pub fn rotate_radians(&mut self, radians: f32) {
        unsafe {
            (self.api.canvas_rotate_radians)(self.raw, radians);
        }
    }
    pub fn ellipse(&mut self, bounds: [f32; 4]) {
        unsafe {
            (self.api.canvas_draw_oval)(self.raw, &bounds, self.brush);
        }
    }
    pub fn box_outline(&mut self, rect: [f32; 4], rounded: bool, dashed: bool) -> Result<()> {
        self.box_outline_radius(rect, if rounded { 12. } else { 0. }, dashed)
    }
    pub fn box_outline_radius(&mut self, rect: [f32; 4], radius: f32, dashed: bool) -> Result<()> {
        let shape = Contour::contour(rect, radius, 0., false)?;
        let rounded = radius > 0.;
        let intervals = [19f32, 14.];
        unsafe {
            let p = self.brush;
            let api = self.api;
            let dash = if dashed {
                check((api.path_effect_create_dash)(intervals.as_ptr(), 2, 0.))?
            } else {
                null_mut()
            };
            (api.paint_set_stroke_join)(p, rounded as i32);
            (api.paint_set_stroke_cap)(p, rounded as i32);
            (api.paint_set_path_effect)(p, dash);
            if !dash.is_null() {
                (api.path_effect_unref)(dash);
            }
            self.path(&shape);
            (api.paint_set_path_effect)(p, null_mut());
            self.round_pen();
        }
        Ok(())
    }
}
