use super::*;
pub struct Image {
    api: &'static Api,
    raw: Ptr,
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe { (self.api.image_unref)(self.raw) }
    }
}
impl Image {
    pub fn copy(pixels: &[u8], width: usize, height: usize, opaque: bool) -> Result<Self> {
        if !(1..=16384).contains(&width)
            || !(1..=16384).contains(&height)
            || width * height > 67108864
            || pixels.len() < width * height * 4
        {
            return Err("图像尺寸无效".into());
        }
        let info = Info {
            space: null_mut(),
            width: width as i32,
            height: height as i32,
            color: 6,
            alpha: if opaque { 1 } else { 2 },
        };
        let api = api()?;
        let raw = check(unsafe { (api.image_new_raster_copy)(&info, pixels.as_ptr(), width * 4) })?;
        Ok(Self { api, raw })
    }
}
impl Canvas<'_> {
    pub fn image(
        &mut self,
        image: &Image,
        source: Option<[f32; 4]>,
        target: [f32; 4],
        opacity: f32,
        sigma: f32,
        clamp: bool,
    ) -> Result<()> {
        if !opacity.is_finite()
            || !sigma.is_finite()
            || sigma < 0.
            || sigma > 8192.
            || !target.iter().all(|x| x.is_finite())
        {
            return Err("图层参数无效".into());
        }
        // SKSamplingOptions in the pinned x64 ABI. MaxAniso, UseCubic,
        // Cubic.B/C, FilterMode.Linear and MipmapMode.None.
        let sampling = [0u32, 0, 0, 0, 1, 0];
        let a = self.api;
        let rgba = [1., 1., 1., opacity.clamp(0., 1.)];
        unsafe {
            let filter = if sigma > 0. {
                check((a.imagefilter_new_blur)(
                    sigma,
                    sigma,
                    if clamp { 0 } else { 3 },
                    null_mut(),
                    null_mut(),
                ))?
            } else {
                null_mut()
            };
            let brush = (a.paint_new)();
            if brush.is_null() {
                if !filter.is_null() {
                    (a.imagefilter_unref)(filter)
                }
                return Err("绘图资源不足".into());
            }
            (a.paint_set_color4f)(brush, &rgba, null_mut());
            if !filter.is_null() {
                (a.paint_set_imagefilter)(brush, filter);
                (a.imagefilter_unref)(filter)
            }
            (a.canvas_draw_image_rect)(
                self.raw,
                image.raw,
                source.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                &target,
                &sampling,
                brush,
            );
            (a.paint_delete)(brush);
        }
        Ok(())
    }
    pub fn clear_shape(&mut self, shape: &Contour) -> Result<()> {
        self.paint([0; 4], 0., 0.)?;
        unsafe { (self.api.paint_set_blendmode)(self.brush, 0) }
        self.path(shape);
        unsafe { (self.api.paint_set_blendmode)(self.brush, 3) }
        Ok(())
    }
    pub fn line(&mut self, from: [f32; 2], to: [f32; 2]) {
        unsafe { (self.api.canvas_draw_line)(self.raw, from[0], from[1], to[0], to[1], self.brush) }
    }
    pub fn round_pen(&mut self) {
        unsafe {
            (self.api.paint_set_stroke_cap)(self.brush, 1);
            (self.api.paint_set_stroke_join)(self.brush, 1);
        }
    }
}

impl Canvas<'_> {
    /// SkSamplingOptions with cubic Mitchell weights at the chosen size.
    pub fn mitchell(&mut self, image: &Image, width: usize, height: usize) -> Result<()> {
        if !(1..=16384).contains(&width) || !(1..=16384).contains(&height) {
            return Err("图像尺寸无效".into());
        }
        let third = (1f32 / 3.).to_bits();
        let sampling = [0, 1, third, third, 0, 0];
        let target = [0., 0., width as f32, height as f32];
        // SAFETY: target and sampling match the pinned x64 ABI. Native
        // canvas and image handles remain live over the synchronous draw.
        unsafe {
            (self.api.canvas_draw_image_rect)(
                self.raw,
                image.raw,
                std::ptr::null(),
                &target,
                &sampling,
                null_mut(),
            );
        }
        Ok(())
    }
    /// Draw the source and shadow together before uploading the sprite.
    pub fn shadowed_image(
        &mut self,
        image: &Image,
        point: [f32; 2],
        drop: f32,
        sigma: [f32; 2],
        alpha: u8,
    ) -> Result<()> {
        if !point.iter().all(|v| v.is_finite())
            || !(0.0..=4096.).contains(&drop)
            || !sigma.iter().all(|v| (0.0..=4096.).contains(v))
        {
            return Err("阴影参数无效".into());
        }
        let api = self.api;
        let sampling = [0; 6];
        // SAFETY: the paint holds a reference to the filter until deletion.
        // Transparent padding is already owned by the destination canvas.
        unsafe {
            let brush = check((api.paint_new)())?;
            let filter = (api.imagefilter_new_drop_shadow)(
                0.,
                drop,
                sigma[0],
                sigma[1],
                (alpha as u32) << 24,
                null_mut(),
                null_mut(),
            );
            if filter.is_null() {
                (api.paint_delete)(brush);
                return Err("阴影资源不足".into());
            }
            (api.paint_set_imagefilter)(brush, filter);
            (api.imagefilter_unref)(filter);
            (api.canvas_draw_image)(self.raw, image.raw, point[0], point[1], &sampling, brush);
            (api.paint_delete)(brush);
        }
        Ok(())
    }
}
