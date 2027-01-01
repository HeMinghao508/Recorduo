use super::*;
use std::ffi::CStr;

impl Font {
    pub fn latin() -> Result<Self> {
        Self::family(c"Times New Roman", c"Georgia", 400, false)
    }
    pub fn east_asian() -> Result<Self> {
        Self::family(c"SimSun", c"Microsoft YaHei UI", 400, true)
    }
    pub(super) fn family(
        primary: &CStr,
        fallback: &CStr,
        weight: i32,
        match_han: bool,
    ) -> Result<Self> {
        let api = api()?;
        // SAFETY: all names are NUL terminated. A font retains its own
        // reference to the face. Manager, style and face are temporary.
        unsafe {
            let manager = check((api.fontmgr_ref_default)())?;
            let style = (api.fontstyle_new)(weight, 5, 0);
            if style.is_null() {
                (api.fontmgr_unref)(manager);
                return Err("Skia 无法创建字重".into());
            }
            let mut face =
                (api.fontmgr_match_family_style)(manager, primary.as_ptr().cast(), style);
            if face.is_null() && match_han {
                let regular = (api.fontstyle_new)(400, 5, 0);
                if !regular.is_null() {
                    face = (api.fontmgr_match_family_style_character)(
                        manager,
                        std::ptr::null(),
                        regular,
                        null_mut(),
                        0,
                        '中' as i32,
                    );
                    (api.fontstyle_delete)(regular);
                }
            }
            if face.is_null() {
                face = (api.fontmgr_match_family_style)(manager, fallback.as_ptr().cast(), style);
            }
            (api.fontstyle_delete)(style);
            (api.fontmgr_unref)(manager);
            let face = check(face)?;
            let raw = (api.font_new_with_values)(face, 42., 1., 0.);
            (api.typeface_unref)(face);
            let raw = check(raw)?;
            (api.font_set_subpixel)(raw, 1);
            (api.font_set_linear_metrics)(raw, 1);
            (api.font_set_hinting)(raw, 0);
            Ok(Self { raw, api })
        }
    }
}
impl Canvas<'_> {
    /// A clipped text or plate layer, using transparent (Decal) blur edges.
    /// Restore to the caller's save count when done drawing its contents.
    pub fn blur_layer(&mut self, sx: f32, sy: f32) -> Result<()> {
        if !(0.0..=128.).contains(&sx) || !(0.0..=128.).contains(&sy) {
            return Err("模糊半径无效".into());
        }
        // SAFETY: the paint owns a retained reference, save_layer snapshots
        // the paint before its filter is cleared for the next pass.
        unsafe {
            if sx == 0. && sy == 0. {
                (self.api.canvas_save_layer)(self.raw, null_mut(), self.brush);
                return Ok(());
            }
            let filter = check((self.api.imagefilter_new_blur)(
                sx,
                sy,
                3,
                null_mut(),
                null_mut(),
            ))?;
            (self.api.paint_set_imagefilter)(self.brush, filter);
            (self.api.imagefilter_unref)(filter);
            (self.api.canvas_save_layer)(self.raw, null_mut(), self.brush);
            (self.api.paint_set_imagefilter)(self.brush, null_mut());
        }
        Ok(())
    }
}
