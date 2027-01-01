//! The canvas, shutter and optional readback use the same D3D11 device.
//! Static artwork survives source replacements, seeks, and border edits.
mod regions;
mod webcam;
pub use webcam::{WebcamPose, WebcamShadow};
mod planar;
mod nv12;
use super::*;
use crate::{CameraPose, Rect};

#[derive(Clone, Copy, Debug)]
pub struct Bgra<'a> {
    pub width: usize,
    pub height: usize,
    pub pitch: usize,
    pub pixels: &'a [u8],
}
impl Bgra<'_> {
    pub(super) fn dimensions(&self) -> Result<FrameSize> {
        if !(1..=16384).contains(&self.width)
            || !(1..=16384).contains(&self.height)
            || self.width * self.height > 67_108_864
        {
            return Err(invalid("Unsupported input image dimensions"));
        }
        let size = FrameSize {
            width: self.width,
            height: self.height,
        };
        size.validate(self.pixels.len(), self.pitch)?;
        Ok(size)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Fill {
    Solid,
    Gradient,
    Image,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    pub color: [u8; 4],
    pub width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasStyle {
    /// Unzoomed pixel bounds and normalized crop bounds, both LTRB.
    pub frame: Rect,
    pub crop: Rect,
    /// All four colors in this module are in BGRA order, straight alpha.
    pub fill: Fill,
    pub base: [u8; 4],
    pub accent: [u8; 4],
    pub radius: f32,
    pub strength: f32,
    pub physical: bool,
    pub angle: f32,
    pub softness: f32,
    pub length: f32,
    pub border: Border,
}
impl CanvasStyle {
    fn validate(&self) -> Result<()> {
        for r in [self.frame, self.crop] {
            if ![r.left, r.right, r.top, r.bottom]
                .iter()
                .all(|v| v.is_finite())
                || r.left >= r.right
                || r.top >= r.bottom
            {
                return Err(invalid("Invalid scene bounds"));
            }
        }
        if self.crop.left < 0.
            || self.crop.top < 0.
            || self.crop.right > 1.
            || self.crop.bottom > 1.
            || ![
                self.radius,
                self.strength,
                self.angle,
                self.softness,
                self.length,
                self.border.width,
            ]
            .iter()
            .all(|x| x.is_finite())
        {
            return Err(invalid("Invalid canvas parameters"));
        }
        Ok(())
    }
}

struct Kernels {
    compose: ID3D11ComputeShader,
    artwork: ID3D11ComputeShader,
    blur: ID3D11ComputeShader,
    vertical: ID3D11ComputeShader,
    params: ID3D11Buffer,
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct Params {
    canvas: [f32; 4], // output width, height, source width, height
    frame: [f32; 4],
    crop: [f32; 4],
    pose: [f32; 4], // scale, translation x/y, radius in pixels
    border: [f32; 4],
    effects: [f32; 4], // stroke, fill, density, physical shadow
    base: [f32; 4],
    accent: [f32; 4],
    light: [f32; 4],  // direction, reach, contact
    shadow: [f32; 4], // softness, unit, lightfield w/h
    art: [f32; 4],    // artwork w/h, picture w/h
    blur: [f32; 4],   // blur w/h, covered area, text defringe
    window: [f32; 4],
    repeat: [f32; 4],
    ring_window: [f32; 4],
    ring_repeat: [f32; 4],
    scan:[f32;4],
    origin:[f32;4],
    phase:[u32;4],
}

impl Params {
    fn mapping(&mut self,dst:[f32;4],source:[f32;4]){
        let axis=|i:usize| {
            let forward=(dst[i+2]-dst[i])/(source[i+2]-source[i]);
            let scale=1./(forward*self.pose[0]);
            let offset=self.pose[i+1]+(dst[i]-source[i]*forward)*self.pose[0];
            (scale,-offset*scale)
        };
        let (dx,ox)=axis(0);let (dy,oy)=axis(1);
        let first=(dst[0]*self.pose[0]+self.pose[1]).round().max(0.)+0.5;
        let start=first*dx+ox;
        self.scan=[first,start,dx,dy];
        self.origin=[oy,ox,0.,0.];
        let fixed=|v:f32|(v as f64*4294967296.) as i64 as u64;
        let (u,v)=(fixed(start),fixed(dx));
        self.phase=[u as u32,(u>>32) as u32,v as u32,(v>>32) as u32];
    }
}
impl Kernels {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<Params>() as u32,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let mut buffer = None;
        unsafe {
            device.CreateBuffer(&desc, None, Some(&mut buffer))?;
        }
        let build = |entry| compile_entry(device, include_bytes!("canvas.hlsl"), entry);
        Ok(Self {
            params: created(buffer)?,
            compose: build(s!("compose"))?,
            artwork: build(s!("artwork"))?,
            blur: build(s!("blurX"))?,
            vertical: build(s!("blurY"))?,
        })
    }
    fn draw(
        &self,
        gpu: &GpuShutter,
        kernel: &ID3D11ComputeShader,
        params: &Params,
        sources: [Option<&Surface>; 4],
        dst: &Surface,
        size: FrameSize,
    ) -> Result<()> {
        let c = &gpu.context;
        let views = sources.map(|v| v.map(|s| s.srv.clone()));
        // SAFETY: Params is a fully initialized cbuffer (19 float4s).
        // Each source view belongs to this device, with no UAV aliasing.
        unsafe {
            c.UpdateSubresource(
                &self.params,
                0,
                None,
                std::ptr::from_ref(params).cast(),
                0,
                0,
            );
            c.CSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            c.CSSetShader(kernel, None);
            c.CSSetShaderResources(0, Some(&views));
            c.CSSetUnorderedAccessViews(0, 1, Some(&Some(dst.uav.clone())), None);
            c.Dispatch(
                (size.width as u32).div_ceil(16),
                (size.height as u32).div_ceil(16),
                1,
            );
            c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            c.CSSetShaderResources(0, Some(&[None, None, None, None]));
            c.CSSetConstantBuffers(0, Some(&[None]));
            gpu.check_device()
        }
    }
}

pub(super) fn check_budget(gpu: &GpuShutter, bytes: u64) -> Result<()> {
    let (used,budget)=gpu.local_memory()?;
    if budget.saturating_sub(used).checked_sub(32 << 20).is_none_or(|remaining|remaining<bytes) {
        return Err(Error::new(
            E_FAIL,
            "D3D11 scene exceeds local memory budget",
        ));
    }
    Ok(())
}

pub(super) fn copy_input(gpu: &GpuShutter, surface: &Surface, bgra: Bgra<'_>) -> Result<()> {
    // The physical backing of a reusable mask may be wider or taller than
    // this input. Its pitch and last row cover only the logical rectangle.
    let extent=D3D11_BOX{left:0, top:0, front:0, right:bgra.width as u32, bottom:bgra.height as u32, back:1};
    unsafe {
        gpu.context.UpdateSubresource(
            &surface.image,
            0,
            Some(&extent),
            bgra.pixels.as_ptr().cast(),
            bgra.pitch as u32,
            0,
        );
        gpu.device.GetDeviceRemovedReason()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanvasStats {
    pub artwork_builds: u64,
    pub image_uploads: u64,
    pub dynamic_blurs: u64,
    pub composites: u64,
}

struct EdgeCoverage {
    size: FrameSize,
    image: Surface,
    window: [f32; 4],
    repeat: [f32; 4],
}
pub struct GpuCanvas {
    coverage: [Option<EdgeCoverage>; 2],
    pub(super) gpu: GpuShutter,
    pub(super) inset: Option<Pool>,
    pub(super) effects: Option<super::effects::Effects>,
    pub(super) overlay: Option<super::overlay::Overlay>,
    size: FrameSize,
    kernels: Kernels,
    webcam: Option<webcam::Pipeline>,
    split_map: [f32; 4],
    split_art: Option<Surface>,
    marks: Option<regions::Pipeline>,
    planar: Option<planar::Planar>,
    pub(super) defocus: Option<super::overlay::Defocus>,
    nv12: Option<nv12::Texture>,
    art: Option<Surface>,
    picture: Option<(FrameSize,Surface)>,
    pub(super) source: Option<(FrameSize, Surface)>,
    blur: Option<(FrameSize, [Surface; 2])>,
    params: Params,
    stats: CanvasStats,
    sr: upscale::Upscale,
}

impl GpuCanvas {
    pub fn new(size: FrameSize) -> Result<Self> {
        let mut gpu = GpuShutter::new()?;
        gpu.pool = Some(Pool::new(&gpu.device, &gpu.adapter, size)?);
        let kernels = Kernels::new(&gpu.device)?;
        Ok(Self {
            gpu,
            size,
            kernels,
            coverage: [None, None],
            webcam: None,
            split_map: [0.; 4],
            split_art: None,
            marks: None,
            planar: None,
            defocus: None,
            nv12: None,
            inset: None,
            effects: None,
            overlay: None,
            art: None,
            picture:None,
            source: None,
            blur: None,
            params: Params::default(),
            stats: CanvasStats::default(),
            sr: upscale::Upscale::default(),
        })
    }
    pub fn gpu(&self) -> &GpuShutter {
        &self.gpu
    }
    pub fn stats(&self) -> CanvasStats {
        self.stats
    }

    pub fn set_backdrop(&mut self, style: CanvasStyle, picture: Option<Bgra<'_>>) -> Result<()> {
        self.build_backdrop(style,picture,false)
    }
    /// Reframe the current picture without decoding and uploading it again.
    pub fn reframe_picture(&mut self,style:CanvasStyle)->Result<()>{
        if self.picture.is_none() || style.fill!=Fill::Image{return Err(invalid("No matching resident background picture"));}
        self.build_backdrop(style,None,true)
    }
    fn build_backdrop(&mut self,style:CanvasStyle,picture:Option<Bgra<'_>>,reuse:bool)->Result<()>{
        style.validate()?;
        let (w, h) = (self.size.width as f32, self.size.height as f32);
        let unit = w.min(h) / 1080.;
        let frame = style.frame;
        let radius = (style.radius.max(0.) * unit)
            .min((frame.right - frame.left).min(frame.bottom - frame.top) * 0.5 / 1.62);
        let softness = style.softness.clamp(0.1, 2.);
        let reach = unit * 12f32.max(style.length.clamp(0., 240.) * (1. + 0.8 * softness));
        let (sin, cos) = (style.angle * std::f32::consts::PI / 180.).sin_cos();
        let ratio = if style.fill == Fill::Image {
            1.
        } else {
            (1600. / w.max(h)).min(1.)
        };
        let aw = (w * ratio).ceil();
        let ah = (h * ratio).ceil();
        let art_size = FrameSize {
            width: aw as usize,
            height: ah as usize,
        };
        let light_scale = (960. / w.max(h)).min(1.);
        let blur_scale = (220. / w.max(h)).min(1.);
        let bw = (w * blur_scale).floor().max(1.);
        let bh = (h * blur_scale).floor().max(1.);
        let image_size = if reuse{self.picture.as_ref().map(|v|v.0)}else{picture.map(|p| p.dimensions()).transpose()?};
        let crop = style.crop;
        let mut params = Params {
            canvas: [w, h, 0., 0.],
            frame: [frame.left, frame.top, frame.right, frame.bottom],
            crop: [crop.left, crop.top, crop.right, crop.bottom],
            pose: [1., 0., 0., radius],
            border: style.border.color.map(f32::from),
            effects: [
                style.border.width * unit,
                style.fill as u32 as f32,
                style.strength.clamp(0., 1.),
                style.physical as u32 as f32,
            ],
            base: style.base.map(f32::from),
            accent: style.accent.map(f32::from),
            light: [-sin, cos, reach, unit * 12.],
            shadow: [
                softness,
                unit,
                (w * light_scale).ceil(),
                (h * light_scale).ceil(),
            ],
            art: [
                aw,
                ah,
                image_size.map_or(0., |s| s.width as f32),
                image_size.map_or(0., |s| s.height as f32),
            ],
            blur: [bw, bh, 0., self.params.blur[3]],
            ..Params::default()
        };
        if let Some(dims)=image_size{
            let (x,y)=(dims.width as f32,dims.height as f32);
            let (sw,sh)=(x.min(y*(w/h)),y.min(x/(w/h)));
            let (l,t)=((x-sw)*0.5,(y-sh)*0.5);
            params.mapping([0.,0.,aw,ah],[l,t,l+sw,t+sh]);
        }
        let upload_bytes = if reuse{0}else{image_size.map_or(0, |s| s.width * s.height * 4)};
        let blur_bytes = if style.fill == Fill::Blur {
            (bw * bh * 8.) as usize
        } else {
            0
        };
        check_budget(
            &self.gpu,
            (art_size.width * art_size.height * 4
                + upload_bytes
                + blur_bytes
                + self.size.width * self.size.height * 4) as u64,
        )?;
        let art = Surface::new(&self.gpu.device, art_size)?;
        let mut pic = if reuse {self.picture.as_ref().map(|v|v.1.clone())}else{None};
        if let (Some(input), Some(dims)) = (picture, image_size) {
            let uploaded = Surface::new(&self.gpu.device, dims)?;
            copy_input(&self.gpu, &uploaded, input)?;
            pic = Some(uploaded);
            self.stats.image_uploads += 1;
        }
        let blur = if style.fill == Fill::Blur {
            let small = FrameSize {
                width: bw as usize,
                height: bh as usize,
            };
            Some((
                small,
                [
                    Surface::new(&self.gpu.device, small)?,
                    Surface::new(&self.gpu.device, small)?,
                ],
            ))
        } else {
            None
        };
        self.kernels.draw(
            &self.gpu,
            &self.kernels.artwork,
            &params,
            [pic.as_ref(), None, None, None],
            &art,
            art_size,
        )?;
        self.split_art = None;
        self.split_map = [0.; 4];
        self.picture=image_size.zip(pic);
        self.art = Some(art);
        self.params = params;
        self.blur = blur;
        self.stats.artwork_builds += 1;
        Ok(())
    }

    /// Store the original contour's antialiased fill and stroke. Only
    /// constant spans through its straight sides are collapsed into one texel.
    pub fn set_coverage(
        &mut self,
        ring: bool,
        origin: [usize; 2],
        repeat: [usize; 4],
        pixels: Bgra<'_>,
    ) -> Result<()> {
        let slot = &mut self.coverage[ring as usize];
        let size = pixels.dimensions()?;
        if repeat[0] >= size.width
            || repeat[1] >= size.height
            || origin.into_iter().chain(repeat).any(|v| v > 16384)
        {
            return Err(invalid("Invalid coverage map bounds"));
        }
        if slot.as_ref().is_none_or(|m| m.size.width < size.width || m.size.height < size.height) {
            // The shader only addresses the live rectangle and two split points.
            // Bucket by 64 to avoid allocating a new SRV/UAV pair on every zoom tick.
            let size = FrameSize::new(size.width.next_multiple_of(64),size.height.next_multiple_of(64)).unwrap_or(size);
            check_budget(&self.gpu, (size.width * size.height * 4) as u64)?;
            *slot = Some(EdgeCoverage {
                size,
                image: Surface::new(&self.gpu.device, size)?,
                window: [0.; 4],
                repeat: [0.; 4],
            });
        }
        let data = slot.as_mut().unwrap();
        data.window = [
            origin[0],
            origin[1],
            size.width + repeat[2],
            size.height + repeat[3],
        ]
        .map(|v| v as f32);
        data.repeat = repeat.map(|v| v as f32);
        let region = D3D11_BOX { right:size.width as u32, bottom:size.height as u32, back:1, ..Default::default() };
        // SAFETY: the source pitches and last row were checked by dimensions(),
        // and the destination is at least this large. No bucket padding is read.
        unsafe {
            self.gpu.context.UpdateSubresource(&data.image.image,0,Some(&region),
                pixels.pixels.as_ptr().cast(),pixels.pitch as u32,0);
            self.gpu.device.GetDeviceRemovedReason()
        }
    }
    pub fn clear_coverage(&mut self, ring: bool) {
        self.coverage[ring as usize] = None
    }
    /// Suppress alternating subpixel fringes only in the primary video plane.
    pub fn set_sr_mode(&mut self, requested: bool, automatic: bool, active: bool) {
        self.sr.mode(requested, automatic, active);
    }
    pub fn set_text_defringe(&mut self, enabled: bool) {
        self.params.blur[3] = u8::from(enabled) as f32;
    }

    pub fn set_border(&mut self, border: Border) -> Result<()> {
        if !border.width.is_finite() {
            return Err(invalid("Invalid border width"));
        }
        self.params.border = border.color.map(f32::from);
        self.params.effects[0] = border.width * self.params.shadow[1];
        Ok(())
    }

    pub fn compose(
        &mut self,
        input: Bgra<'_>,
        pose: CameraPose,
        passes: &[ExposurePass],
    ) -> Result<()> {
        self.preflight(pose, passes)?;
        self.upload_bgra(input)?;
        self.execute(pose, passes, false)
    }

    /// Keep a still or paused decoder frame on this worker. This upload never
    /// aliases either mutable shutter texture.
    pub fn upload_bgra(&mut self, input: Bgra<'_>) -> Result<()> {
        let size = input.dimensions()?;
        if self.source.as_ref().map(|s| s.0) != Some(size) {
            self.source = None;
            check_budget(
                &self.gpu,
                (4 * (size.width * size.height + self.size.width * self.size.height)) as u64,
            )?;
            self.source = Some((size, Surface::new(&self.gpu.device, size)?));
        }
        let source = &self.source.as_ref().unwrap().1;
        copy_input(&self.gpu, source, input)?;
        self.gpu.transfers.frame_uploads += 1;
        self.gpu.transfers.frame_upload_bytes += (size.width * size.height * 4) as u64;
        Ok(())
    }

    pub fn compose_resident(&mut self, pose: CameraPose, passes: &[ExposurePass]) -> Result<()> {
        self.preflight(pose, passes)?;
        self.execute(pose, passes, false)
    }
    fn preflight(&self, pose: CameraPose, passes: &[ExposurePass]) -> Result<()> {
        if !(1.0..=10.).contains(&pose.scale) || !pose.offset.iter().all(|v| v.is_finite()) {
            return Err(invalid("Invalid scene camera"));
        }
        for pass in passes {
            pass.validate(self.size)?;
        }
        self.art
            .as_ref()
            .ok_or_else(|| invalid("Missing scene backdrop"))?;
        Ok(())
    }
    fn execute(
        &mut self,
        pose: CameraPose,
        passes: &[ExposurePass],
        defer_border: bool,
    ) -> Result<()> {
        let split = self.split_map[3] > 0.;
        let art = self
            .art
            .as_ref()
            .ok_or_else(|| invalid("Missing backdrop"))?;
        let art = if split { self.split_art.as_ref().unwrap_or(art) } else { art };
        let (size, source) = self
            .source
            .as_ref()
            .ok_or_else(|| invalid("Missing resident video input"))?;
        let mut params = self.params;
        if defer_border {
            params.border[3] = 0.;
        }
        params.canvas[2] = size.width as f32;
        params.canvas[3] = size.height as f32;
        params.pose[0] = pose.scale;
        params.pose[1] = pose.offset[0] * params.canvas[0];
        params.pose[2] = pose.offset[1] * params.canvas[1];
        let [a,b,c,d]=params.crop;
        let [_,_,w,h]=params.canvas;
        params.mapping(params.frame,[a*w,b*h,c*w,d*h]);
        let dx = 2.;
        let dy = params.pose[3] * 1.62 + 2.;
        let [l, t, r, b] = params.frame;
        // A split leaves the wallpaper visible even when zoom fills the input.
        params.ring_window = self.split_map;
        let covered = !split && -params.pose[1] / pose.scale >= l + dx
            && -params.pose[2] / pose.scale >= t + dy
            && (params.canvas[0] - params.pose[1]) / pose.scale <= r - dx
            && (params.canvas[1] - params.pose[2]) / pose.scale <= b - dy;
        params.blur[2] = covered as u32 as f32;
        let mut dynamic = None;
        if let Some((small, layers)) = &self.blur
            && !covered
        {
            self.kernels.draw(
                &self.gpu,
                &self.kernels.blur,
                &params,
                [Some(source), None, None, None],
                &layers[0],
                *small,
            )?;
            self.kernels.draw(
                &self.gpu,
                &self.kernels.vertical,
                &params,
                [Some(&layers[0]), None, None, None],
                &layers[1],
                *small,
            )?;
            dynamic = Some(&layers[1]);
            self.stats.dynamic_blurs += 1;
        }
        let mask = self.coverage[0].as_ref().map(|m| {
            params.window = m.window;
            params.repeat = m.repeat;
            &m.image
        });
        // Background blur and all editor ink retain their original sampling.
        // Only the visible desktop uses the enhanced, padded source window.
        let source = if let Some((enhanced, [x, y, ew, eh])) = self.sr.resolve(
            &self.gpu, source, *size, [params.canvas[0], params.canvas[1]],
            [params.origin[1], params.origin[0]], [params.scan[2], params.scan[3]],
        ) {
            let [a, b, c, d] = params.crop;
            let bounds = [2.*(a*w-x), 2.*(b*h-y), 2.*(c*w-x), 2.*(d*h-y)];
            params.canvas[2] = ew;
            params.canvas[3] = eh;
            params.crop = [bounds[0]/ew, bounds[1]/eh, bounds[2]/ew, bounds[3]/eh];
            params.mapping(params.frame, bounds);
            enhanced
        } else { source };
        let dst = &self.gpu.pool.as_ref().unwrap().surfaces[0];
        self.kernels.draw(
            &self.gpu,
            &self.kernels.compose,
            &params,
            [Some(source), Some(art), dynamic, mask],
            dst,
            self.size,
        )?;
        self.gpu.pool.as_mut().unwrap().current = 0;
        self.stats.composites += 1;
        if !passes.is_empty() {
            self.gpu.dispatch(passes)?;
        }
        Ok(())
    }
    pub fn read_bgra(&mut self, out: &mut [u8], pitch: usize) -> Result<()> {
        self.gpu.read_bgra(out, pitch)
    }
}

