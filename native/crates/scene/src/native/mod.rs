//! A single sequential native presentation or export worker. The caller owns
//! source and destination storage, while intermediate surfaces stay resident.
mod aperture;
mod captions;
mod coverage;
mod cursor;
mod images;
mod keys;
mod marks;
mod webcam;
use super::Scene;
pub use cursor::{cursor_captured, cursor_preview, cursor_replacement};
pub use images::{WALLPAPERS, thumbnail, wallpaper_key};
use mio_core::{camera::PointerTrack, cursor::Style, model::Model, preferences::Scene as Look};
use mio_gpu::{
    Bgra, Border, CameraPose, CanvasStats, CanvasStyle, Fill, FrameSize, GpuCanvas, GpuShutter,
    Rect,
};
use mio_pointer::PointerTrack as Full;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct NativeRenderer {
    scene: Scene,
    /// Wall time for CPU work and submission stalls, in layer order.
    pub submission: [std::time::Duration; 10],
    edges: coverage::Edges,
    next_edge: Option<CameraPose>,
    marks: marks::Track,
    gpu: GpuCanvas,
    size: FrameSize,
    look: Look,
    wallpaper_dir: PathBuf,
    picture: Option<PathBuf>,
    ready: bool,
    inset: Option<webcam::Worker>,
    cursor: Option<cursor::Cursor>,
    keys: Option<keys::Keys>,
    captions: Option<captions::Captions>,
    optics: crate::optics::Track,
    mask: aperture::Mask,
}

fn check_layers(model: &Model, pointer: &PointerTrack, full: Option<&Full>) -> Result<(), String> {
    let style = Style::from_model(model)?;
    if full.is_none() && style.visible && !pointer.samples.is_empty() {
        return Err("可见光标轨需要完整指针数据".into());
    }
    let show_all = model.metadata["ShowAllKeys"] == true;
    if style.show_keys && full.is_none() && (!pointer.keys.is_empty() || show_all) {
        return Err("快捷键提示需要完整指针数据".into());
    }
    Ok(())
}

pub fn fitted_pixels(model: &Model, size: FrameSize, look: &Look) -> Rect {
    let (w, h) = (size.width() as f64, size.height() as f64);
    let inset = look.padding.clamp(0., 0.48) as f64 * w.min(h);
    let x = (model.width as f32 * (1. - look.crop_right - look.crop_left)) as f64;
    let y = (model.height as f32 * (1. - look.crop_bottom - look.crop_top)) as f64;
    let scale = ((w - 2. * inset) / x).min((h - 2. * inset) / y);
    let margin = |a: f64| {
        let px = (a as f32 * 0.5).max(0.);
        if look.padding <= 0. && px < 1. {
            0.
        } else {
            px
        }
    };
    let left = margin(w - x * scale);
    let top = margin(h - y * scale);
    Rect {
        left,
        top,
        right: w as f32 - left,
        bottom: h as f32 - top,
    }
}

fn color(text: &str, fallback: [u8; 4]) -> [u8; 4] {
    let key = text.trim().trim_start_matches('#');
    let Ok(n) = u32::from_str_radix(key, 16) else {
        return fallback;
    };
    match key.len() {
        6 => [n as u8, (n >> 8) as u8, (n >> 16) as u8, 255],
        8 => n.to_le_bytes(),
        3 | 4 => [
            (n & 15) as u8 * 17,
            ((n >> 4) & 15) as u8 * 17,
            ((n >> 8) & 15) as u8 * 17,
            if key.len() == 3 {
                255
            } else {
                (n >> 12) as u8 * 17
            },
        ],
        _ => fallback,
    }
}
fn border(look: &Look) -> Border {
    let mut col = color(&look.border_color, [107, 103, 103, 255]);
    col[3] = if look.border {
        (255. * look.border_opacity).round_ties_even() as u8
    } else {
        0
    };
    Border {
        color: col,
        width: look.border_width,
    }
}
fn definition(look: &Look, frame: Rect) -> CanvasStyle {
    CanvasStyle {
        frame,
        crop: Rect {
            left: look.crop_left,
            top: look.crop_top,
            right: 1. - look.crop_right,
            bottom: 1. - look.crop_bottom,
        },
        fill: match look.background.as_str() {
            "image" | "wallpaper" => Fill::Image,
            "gradient" => Fill::Gradient,
            "blur" => Fill::Blur,
            _ => Fill::Solid,
        },
        base: color(&look.color, [52, 43, 46, 255]),
        accent: color(&look.color2, [144, 156, 247, 255]),
        radius: look.radius,
        strength: look.shadow,
        physical: look.physical_shadow,
        angle: look.light_angle,
        softness: look.softness,
        length: look.shadow_length,
        border: border(look),
    }
}

impl NativeRenderer {
    pub fn new(
        model: Arc<Model>,
        pointer: &PointerTrack,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        Self::build(model, pointer, None, width, height)
    }
    pub fn new_with_pointer(
        model: Arc<Model>,
        pointer: &PointerTrack,
        full: Arc<Full>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        Self::build(model, pointer, Some(full), width, height)
    }
    fn build(
        model: Arc<Model>,
        pointer: &PointerTrack,
        full: Option<Arc<Full>>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        check_layers(&model, pointer, full.as_deref())?;
        let inset = webcam::Worker::new(&model, pointer)?;
        let captions = captions::Captions::new(&model)?;
        let keys = keys::Keys::new(&model, full.as_deref())?;
        let optics = crate::optics::Track::new(&model, pointer)?;
        let size = FrameSize::new(width as usize, height as usize).map_err(|e| e.to_string())?;
        let look = Look::from_model(&model)?;
        if !look.valid_crop() {
            return Err("无效的裁剪范围".into());
        }
        let scene = Scene::compile(model, pointer)?;
        let cursor = full
            .map(|p| cursor::Cursor::new(&scene, pointer, p, size, &look))
            .transpose()?
            .flatten();
        let mut gpu = GpuCanvas::new(size).map_err(|e| e.to_string())?;
        // Preview and export sample the same video before overlays and motion
        // exposure. Only high-contrast, opposing subpixel fringes are eligible.
        gpu.set_text_defringe(true);
        let wallpaper_dir = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("Wallpapers");
        Ok(Self {
            scene,
            gpu,
            size,
            look,
            wallpaper_dir,
            picture: None,
            submission: Default::default(),
            edges: Default::default(),
            next_edge: None,
            marks: Default::default(),
            ready: false,
            inset,
            cursor,
            keys,
            captions,
            optics,
            mask: Default::default(),
        })
    }
    pub fn set_wallpaper_dir(&mut self, path: &Path) {
        if self.wallpaper_dir != path {
            self.wallpaper_dir = path.into();
            self.ready = false;
        }
    }
    pub fn set_webcam(&mut self, pixels: Option<Arc<Vec<u8>>>, edge: u32) -> Result<(), String> {
        self.set_webcam_frame(pixels, edge, edge)
    }
    pub fn set_webcam_frame(&mut self, pixels: Option<Arc<Vec<u8>>>, width:u32, height:u32) -> Result<(), String> {
        if let Some(camera) = &mut self.inset {
            camera.source(pixels, [width,height])
        }
        Ok(())
    }
    pub fn set_sr_mode(&mut self, export: bool, play: bool, interactive: bool) {
        let meta = &self.scene.model().metadata;
        self.gpu.set_sr_mode(
            meta["VideoSR"] == true,
            meta["PreferRTX"] != false,
            export || (!play && !interactive),
        );
        if let Some(cursor) = self.cursor.as_mut() {
            cursor.set_sr_mode(export, interactive);
        }
    }
    pub fn gpu(&self) -> &GpuShutter {
        self.gpu.gpu()
    }
    /// Copy a borrowed decoder slice on the same D3D11 device.
    pub fn upload_nv12(
        &mut self,
        src: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
        index: u32,
        w: u32,
        h: u32,
    ) -> Result<(), String> {
        self.gpu
            .upload_nv12(src, index, w as usize, h as usize)
            .map_err(|e| e.to_string())
    }
    pub fn adapter_name(&self) -> &str {
        self.gpu().adapter_name()
    }
    pub fn stats(&self) -> CanvasStats {
        self.gpu.stats()
    }
    /// Only the webcam placement changed. The identity checks for the time
    /// and visual lanes are just as important on undo as on a forward edit.
    pub fn replace_webcam_placement(&mut self, next: Arc<Model>) -> Result<bool, String> {
        let Some(inset) = self.inset.as_mut() else {return Ok(false)};
        if !webcam::placement_only(self.scene.model(), &next) || !inset.reposition(&next)? {
            return Ok(false);
        }
        self.scene.model = next;
        Ok(true)
    }
    /// Replace the independent annotations lane on the same immutable source.
    /// The caller owns the pointer snapshot. No optical path may survive a
    /// changed stop, follow flag or index. LayerIndex checks the new array.
    pub fn replace_annotations(&mut self, model:Arc<Model>, pointer:impl FnOnce()->PointerTrack) -> Result<bool,String>{
        let before=self.scene.model();
        if !Arc::ptr_eq(&before.metadata,&model.metadata)
            || !std::ptr::eq(before.timeline.clips(),model.timeline.clips())
            || !Arc::ptr_eq(&before.visual[0],&model.visual[0])
            || !Arc::ptr_eq(&before.visual[1],&model.visual[1])
            || !Arc::ptr_eq(&before.music,&model.music)
            || (before.source_duration,before.fps,before.width,before.height)!=(model.source_duration,model.fps,model.width,model.height) {
            return Ok(false)
        }
        let optical=|c:&(usize,&mio_core::model::Cue)|matches!(c.1.detail["Kind"].as_str(),Some("spotlight"|"loupe"));
        let mut old=before.visual[2].iter().enumerate().filter(optical);
        let mut new=model.visual[2].iter().enumerate().filter(optical);
        let changed=loop{
            match (old.next(),new.next()){
                (None,None)=>break false,
                (Some((i,x)),Some((j,y))) if i==j && x.start==y.start && x.end==y.end && Arc::ptr_eq(&x.detail,&y.detail)=>continue,
                _=>break true
            }
        };
        if changed{self.optics=crate::optics::Track::new(&model,&pointer())?;}
        self.scene.model=model;
        Ok(true)
    }
    pub fn replace_project(
        &mut self,
        model: Arc<Model>,
        pointer: &PointerTrack,
    ) -> Result<(), String> {
        self.replace(model, pointer, None)
    }
    pub fn replace_with_pointer(
        &mut self,
        model: Arc<Model>,
        pointer: &PointerTrack,
        full: Arc<Full>,
    ) -> Result<(), String> {
        self.replace(model, pointer, Some(full))
    }
    fn replace(
        &mut self,
        model: Arc<Model>,
        pointer: &PointerTrack,
        full: Option<Arc<Full>>,
    ) -> Result<(), String> {
        check_layers(&model, pointer, full.as_deref())?;
        let inset = webcam::Worker::new(&model, pointer)?;
        let captions = captions::Captions::new(&model)?;
        let keys = keys::Keys::new(&model, full.as_deref())?;
        let optics = crate::optics::Track::new(&model, pointer)?;
        let next = Look::from_model(&model)?;
        if !next.valid_crop() {
            return Err("无效的裁剪范围".into());
        }
        let scene = Scene::compile(model, pointer)?;
        let cursor = full
            .map(|p| cursor::Cursor::new(&scene, pointer, p, self.size, &next))
            .transpose()?
            .flatten();
        let same = Look {
            border: next.border,
            border_width: next.border_width,
            border_color: next.border_color.clone(),
            border_opacity: next.border_opacity,
            ..self.look.clone()
        } == next
            && (self.scene.model().width, self.scene.model().height)
                == (scene.model().width, scene.model().height);
        if self.ready && same {
            self.gpu
                .set_border(border(&next))
                .map_err(|e| e.to_string())?;
        } else {
            self.ready = false;
        }
        self.look = next;
        self.scene = scene;
        self.inset = inset;
        self.cursor = cursor;
        self.keys = keys;
        self.captions = captions;
        self.optics = optics;
        Ok(())
    }
    fn prepare(&mut self) -> Result<(), String> {
        if self.ready {
            return Ok(());
        }
        let frame = fitted_pixels(self.scene.model(), self.size, &self.look);
        let style = definition(&self.look, frame);
        let path = images::background(&self.look, frame, self.size, &self.wallpaper_dir);
        if self.picture.is_some() && self.picture == path {
            self.gpu.reframe_picture(style).map_err(|e| e.to_string())?;
        } else {
            let picture = match &path {
                Some(file) if self.look.background == "wallpaper" => {
                    Some(images::decode(file, self.size)?)
                }
                Some(file) => images::decode(file, self.size).ok(),
                None => None,
            };
            self.gpu
                .set_backdrop(style, picture.as_ref().map(images::Picture::bgra))
                .map_err(|e| e.to_string())?;
            self.picture = picture.and(path);
        }
        self.ready = true;
        Ok(())
    }
    pub fn compose(
        &mut self,
        time: f64,
        source: &[u8],
        source_width: u32,
        source_height: u32,
        source_pitch: usize,
    ) -> Result<(), String> {
        let source = Bgra {
            width: source_width as usize,
            height: source_height as usize,
            pitch: source_pitch,
            pixels: source,
        };
        self.draw(time, Some(source), None, None)
    }

    /// Re-evaluate a still source without another upload, even after an out-of-order seek.
    pub fn compose_resident(&mut self, time: f64) -> Result<(), String> {
        self.draw(time, None, None, None)
    }
    pub fn compose_420(
        &mut self,
        time: f64,
        source: Option<&[u8]>,
        width: u32,
        height: u32,
        blur: Option<f32>,
    ) -> Result<(), String> {
        self.draw(time, None, blur, source.map(|bytes| (bytes, width, height)))
    }
    /// Preview-only override. Pass 0 when the user explicitly disables paused blur.
    pub fn compose_preview(&mut self, time: f64, input: Bgra<'_>, blur: f32) -> Result<(), String> {
        self.draw(time, Some(input), Some(blur), None)
    }
    fn draw(
        &mut self,
        time: f64,
        source: Option<Bgra<'_>>,
        blur: Option<f32>,
        yuv: Option<(&[u8], u32, u32)>,
    ) -> Result<(), String> {
        let mut previous = std::time::Instant::now();
        let mut times = [std::time::Duration::ZERO; 10];
        let mut tick = |i: usize| {
            let next = std::time::Instant::now();
            times[i] = next - previous;
            previous = next;
        };
        let next_edge = self.next_edge.take();
        self.prepare()?;
        let pixels = fitted_pixels(self.scene.model(), self.size, &self.look);
        let model = self.scene.model().clone();
        let scene_blur = self.scene.blur;
        let normalized = mio_core::camera::Rect::frame_from_model(
            &model,
            self.size.width() as u32,
            self.size.height() as u32,
        )?;
        let camera = self.scene.camera.clone();
        let frame = match blur {
            None => self.scene.at(time, self.size)?,
            Some(blur) => self.scene.evaluate(time, self.size, blur)?,
        };
        let plan = marks::Regions::from(&model, frame.marks, self.size)?;
        let shortcut = self
            .keys
            .as_mut()
            .and_then(|keys| keys.begin(time, self.size, blur == Some(0.)));
        let pose = CameraPose {
            scale: frame.pose.scale,
            offset: frame.pose.offset,
        };
        let passes = frame
            .exposure
            .as_ref()
            .map_or(&[][..], |plan| plan.passes());
        let still=blur==Some(0.);
        let layout=self.inset.as_ref().and_then(|cam|cam.layout(&model,self.size,time,still,frame.pose.webcam_progress));
        self.gpu.prepare_webcam_layout(layout).map_err(|e| e.to_string())?;
        if layout.is_none() && let Some(inset) = self.inset.as_mut() {
            inset.begin(camera, normalized, time, self.size, still)?;
        }
        let mut lenses = Vec::new();
        let protected: Vec<_>;
        let detail = if !frame.marks.is_empty() {
            let blur = blur.unwrap_or(scene_blur);
            for &i in frame.marks {
                let c = &model.visual[2][i];
                if c.detail["Kind"] == "loupe"
                    && let Some(s) = self.optics.sweep(i, c, time, frame.pose, self.size, blur)
                {
                    let l = s.lens;
                    lenses.push(mio_gpu::Optic {
                        center: l.center,
                        radius: l.radius,
                        zoom: l.zoom,
                        bend: l.bend,
                        shadow: l.shadow,
                        amount: l.amount,
                        drift: s.drift,
                        expansion: s.expansion,
                    });
                }
            }
            let f = frame.pose.frame;
            let c = frame.pose.crop;
            let (w, h) = (self.size.width() as f32, self.size.height() as f32);
            let border = if self.look.border {
                self.look.border_width
            } else {
                0.
            };
            if !lenses.is_empty() && frame.exposure.is_none() && !plan.ink && plan.magnify.is_empty() {
                // Keep lens detail sampling off the entire blur, including antialiased edges.
                protected = plan.blur.iter().map(|region| region.bounds).collect();
                Some(mio_gpu::Detail {
                    protected: &protected,
                    frame: [f.left * w, f.top * h, f.right * w, f.bottom * h],
                    crop: [c.left, c.top, c.right, c.bottom],
                    offset: [pose.offset[0] * w, pose.offset[1] * h],
                    scale: pose.scale,
                    margin: 2. + w.min(h) / 1080. * (self.look.radius * 1.62).max(border),
                })
            } else {
                None
            }
        } else {
            None
        };
        self.gpu
            .begin_glass(&lenses, detail, aperture::circle)
            .map_err(|e| e.to_string())?;
        // Overlap independent camera, keyboard and loupe rasterization
        // with the complete I420 upload. The previous source cannot be
        // sampled until all three original planes are available.
        if let Some((raw, width, height)) = yuv {
            self.gpu
                .upload_420(width as usize, height as usize, raw)
                .map_err(|e| e.to_string())?;
        }
        tick(0);
        self.edges
            .frame(&mut self.gpu, self.size, pose, pixels, &self.look)?;
        // Once this contour is bound, the worker can use the rest of the
        // current refresh period to rasterize the next candidate.
        if let Some(candidate) = next_edge {
            self.edges.forecast(self.size, candidate);
        }
        tick(1);
        if plan.any() {
            self.gpu
                .begin_regions(source, pose)
                .map_err(|e| e.to_string())?;
            for &(r, stroke) in &plan.magnify {
                tick(0);
                self.edges.ring(&mut self.gpu, self.size, pose, r, pixels)?;
                self.gpu
                    .region(pose, r, Some(stroke))
                    .map_err(|e| e.to_string())?;
            }
            for region in &plan.blur {
                self.gpu
                    .blur_region(pose, region.bounds, region.radius, region.strength)
                    .map_err(|e| e.to_string())?;
            }
            self.gpu.finish_regions(pose).map_err(|e| e.to_string())?;
        } else {
            match source {
                Some(src) => self.gpu.compose(src, pose, &[]),
                None => self.gpu.compose_resident(pose, &[]),
            }
            .map_err(|e| e.to_string())?;
        }
        tick(2);
        self.marks
            .draw(&mut self.gpu, &model, frame.marks, time, self.size, pose)?;
        tick(3);
        self.gpu.expose_scene(passes).map_err(|e| e.to_string())?;
        tick(4);
        self.gpu
            .glass(&lenses, detail, aperture::circle)
            .map_err(|e| e.to_string())?;
        tick(5);
        if let Some(cursor) = &self.cursor {
            cursor.optical_clicks(&mut self.gpu, time, frame.pose, pixels, self.size, &lenses)?;
        }
        if layout.is_none() && let Some(inset) = self.inset.as_mut() {
            inset.finish(&mut self.gpu)?;
        }
        if !frame.marks.is_empty() {
            for &i in frame.marks {
                let c = &model.visual[2][i];
                if c.detail["Kind"] == "spotlight" {
                    let a = self.optics.spot(c, time, frame.pose, self.size);
                    self.mask.apply(&mut self.gpu, self.size, a)?;
                }
            }
        }
        // A split moves every screen-space pixel together. Captions and
        // keycaps stay on the output canvas even when the camera fills it.
        let mut draw_cursor=|gpu:&mut GpuCanvas| -> Result<(), String> {
            if let Some(cursor) = self.cursor.as_mut() {
                if !lenses.is_empty() {
                    gpu.isolate_cursor().map_err(|e| e.to_string())?;
                }
                cursor.draw(
                    gpu,
                    time,
                    frame.pose,
                    pixels,
                    self.size,
                    frame.exposure.as_ref().map(|p| p.cursor_sweep()),
                    blur == Some(0.),
                )?;
                if !lenses.is_empty() {
                    gpu
                        .glass(&lenses, None, aperture::circle)
                        .map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        };
        if let Some(poses)=layout {
            draw_cursor(&mut self.gpu)?;
            if let Some(camera)=&self.inset {camera.composite(&mut self.gpu,poses,self.size)?;}
        }
        tick(6);
        let safe_y = self
            .captions
            .as_mut()
            .map(|c| c.draw(&mut self.gpu, &model, frame.captions, self.size))
            .transpose()?;
        tick(7);
        if let Some(keys) = self.keys.as_mut() {
            keys.draw(
                &mut self.gpu,
                time,
                self.size,
                safe_y,
                blur == Some(0.),
                shortcut,
            )?;
        }
        tick(8);
        if layout.is_none() { draw_cursor(&mut self.gpu)?; }
        tick(9);
        self.submission = times;
        Ok(())
    }
    /// Only a CPU coverage prediction. Hits require matching every f32 bit
    /// of the scene pose, and it never enters the transport or decoder queue.
    pub fn predict_edge_after_draw(&mut self, time: f64) {
        if let Ok(rect) = mio_core::camera::Rect::frame_from_model(
            self.scene.model(),
            self.size.width() as u32,
            self.size.height() as u32,
        ) {
            let pose = self.scene.camera.at(time, rect);
            self.next_edge = Some(CameraPose {
                scale: pose.scale,
                offset: pose.offset,
            });
        }
    }
    pub fn enqueue_readback(
        &mut self,
        slot: Option<mio_gpu::StagingFrame>,
    ) -> Result<mio_gpu::StagingFrame, String> {
        self.gpu.enqueue_readback(slot).map_err(|e| e.to_string())
    }
    pub fn read_bgra(&mut self, out: &mut [u8], out_pitch: usize) -> Result<(), String> {
        self.gpu
            .read_bgra(out, out_pitch)
            .map_err(|e| e.to_string())
    }
    pub fn render_bgra(
        &mut self,
        time: f64,
        source: &[u8],
        source_width: u32,
        source_height: u32,
        source_pitch: usize,
        out: &mut [u8],
        out_pitch: usize,
    ) -> Result<(), String> {
        self.compose(time, source, source_width, source_height, source_pitch)?;
        self.read_bgra(out, out_pitch)
    }
}
