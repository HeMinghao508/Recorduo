//! Compose a camera over the finished screen layer, keeping all screen-space
//! effects together. Only the raw camera frame is uploaded, even in fullscreen.
use super::*;

#[derive(Clone, Copy, Default, Debug)]
pub struct WebcamPose {
    /// Destination and corner radius, in physical output pixels.
    pub rect: [f32; 4],
    pub radius: f32,
    pub opacity: f32,
    /// Fraction of the screen reserved for the camera on each side.
    pub reserve: [f32; 2],
    pub floating: f32,
}

/// The same track settings apply during layout motion and at rest.
#[derive(Clone, Copy, Debug, Default)]
pub struct WebcamShadow {
    pub strength: f32,
    pub physical: bool,
    pub angle: f32,
    pub softness: f32,
}

pub(super) struct Pipeline {
    shader: ID3D11ComputeShader,
    frame: Surface,
    dims: FrameSize,
}

// The forward transform used to shade the desktop and the inverse used
// to place it must agree, including at non-integer display scales.
fn desktop_map(p: &Params, reserve: [f32; 2]) -> [f32; 4] {
    let [left, right] = reserve;
    let pane = 1. - left - right;
    if pane >= 0.99999 {
        return [0., 0., 1., 0.];
    }
    let [w, h, _, _] = p.canvas;
    let [x, y, r, _] = p.frame;
    let scale = (pane * (w - 2. * x.min(y)) / (r - x).max(1.)).clamp(pane, 1.);
    [
        (left + 0.5 * (pane - scale)) * w,
        0.5 * (1. - scale) * h,
        scale,
        1.,
    ]
}

impl GpuCanvas {
    /// In a split, keep the desktop and its shadow in scene space, but
    /// sample the wallpaper in output space. Plan before the main draw so
    /// cursor, annotations and lenses keep the normal opaque scene path.
    pub fn prepare_webcam_layout(&mut self, shutter: Option<[WebcamPose; 2]>) -> Result<()> {
        self.split_map = [0.; 4];
        let Some([a, b]) = shutter else { return Ok(()) };
        let mut p = self.params;
        let map = desktop_map(
            &p,
            std::array::from_fn(|i| (a.reserve[i] + b.reserve[i]) * 0.5),
        );
        if map[3] == 0. {
            return Ok(());
        }
        // The usual backdrop already includes a baked shadow. Cache a
        // split variant with clean RGB and the shadow in the spare alpha
        // channel. No additional texture for unshadowed projects.
        if p.effects[2] > 0. && self.split_art.is_none() {
            let dims = FrameSize::new(p.art[0] as usize, p.art[1] as usize)?;
            check_budget(&self.gpu, (4 * dims.width * dims.height) as u64)?;
            let layer = Surface::new(&self.gpu.device, dims)?;
            p.ring_window = map;
            self.kernels.draw(
                &self.gpu,
                &self.kernels.artwork,
                &p,
                [self.picture.as_ref().map(|(_, s)| s), None, None, None],
                &layer,
                dims,
            )?;
            self.split_art = Some(layer);
        }
        self.split_map = map;
        Ok(())
    }

    pub fn compose_webcam(
        &mut self,
        input: Bgra<'_>,
        shutter: [WebcamPose; 2],
        mirror: bool,
        border: Border,
        shadow: WebcamShadow,
    ) -> Result<()> {
        let dims = input.dimensions()?;
        if self.webcam.as_ref().is_none_or(|v| v.dims != dims) {
            let shader = match self.webcam.take() {
                Some(old) => old.shader,
                None => {
                    let src = concat!(include_str!("../canvas.hlsl"), include_str!("webcam.hlsl"));
                    compile_entry(&self.gpu.device, src.as_bytes(), s!("cameraPass"))?
                }
            };
            check_budget(&self.gpu, (4 * dims.width * dims.height) as u64)?;
            let frame = Surface::new(&self.gpu.device, dims)?;
            self.webcam = Some(Pipeline {
                shader,
                frame,
                dims,
            });
        }
        let pipeline = self.webcam.as_ref().unwrap();
        copy_input(&self.gpu, &pipeline.frame, input)?;
        self.gpu.transfers.frame_uploads += 1;
        self.gpu.transfers.frame_upload_bytes += (4 * dims.width * dims.height) as u64;
        let [a, b] = shutter;
        let mut p = self.params;
        p.canvas[2] = dims.width as f32;
        p.canvas[3] = dims.height as f32;
        p.window = desktop_map(&p, a.reserve);
        p.light = desktop_map(&p, b.reserve);
        p.frame = a.rect;
        p.crop = b.rect;
        p.pose = [a.radius, b.radius, a.opacity, b.opacity];
        p.shadow = [a.floating, b.floating, shadow.strength, border.width];
        // cameraPass uses light for desktop mapping. The mask slot is free.
        let (sin, cos) = shadow.angle.to_radians().sin_cos();
        p.repeat = [-sin, cos, shadow.softness.clamp(0.1, 2.), if shadow.physical { 1. } else { 0. }];
        p.border = border.color.map(f32::from);
        let motion = (0..4)
            .map(|i| (a.rect[i] - b.rect[i]).abs())
            .fold(0., f32::max);
        p.phase = [
            u32::from(mirror),
            (motion / 3.).ceil().clamp(1., 9.) as u32,
            0,
            0,
        ];
        let pool = self.gpu.pool.as_ref().unwrap();
        let next = 1 - pool.current;
        self.kernels.draw(
            &self.gpu,
            &pipeline.shader,
            &p,
            [
                Some(&pool.surfaces[pool.current]),
                self.split_art.as_ref().or(self.art.as_ref()),
                Some(&pipeline.frame),
                self.blur.as_ref().map(|(_, layers)| &layers[1]),
            ],
            &pool.surfaces[next],
            self.size,
        )?;
        self.gpu.pool.as_mut().unwrap().current = next;
        Ok(())
    }
}
