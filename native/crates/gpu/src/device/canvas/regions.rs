//! Original pre-exposure order: video, old magnifiers, blur regions,
//! border, annotation ink, camera shutter. Areas always use the resident
//! decoder texture, independently of other visible regions.
use super::*;
pub(super) struct Pipeline {
    kernel: ID3D11ComputeShader,
    grid: Option<[Surface; 2]>,
}
impl GpuCanvas {
    pub fn begin_regions(&mut self, image: Option<Bgra<'_>>, pose: CameraPose) -> Result<()> {
        self.preflight(pose, &[])?;
        if let Some(image) = image {
            self.upload_bgra(image)?;
        }
        if self.marks.is_none() {
            let src = concat!(include_str!("../canvas.hlsl"), include_str!("regions.hlsl"));
            let kernel = compile_entry(&self.gpu.device, src.as_bytes(), s!("regionPass"))?;
            self.marks = Some(Pipeline { kernel, grid: None });
        }
        self.execute(pose, &[], true)
    }
    pub fn region(
        &mut self,
        pose: CameraPose,
        destination: Rect,
        magnifier: Option<[u8; 4]>,
    ) -> Result<()> {
        self.draw_region(pose, destination, magnifier, 0., 9.)
    }

    /// Blur a privacy mark at full opacity. Radius is in unzoomed canvas
    /// pixels. Strength controls the grid spacing at a 1080-pixel short edge.
    pub fn blur_region(
        &mut self,
        pose: CameraPose,
        destination: Rect,
        radius: f32,
        strength: f32,
    ) -> Result<()> {
        if !radius.is_finite() || !strength.is_finite() {
            return Err(invalid("Invalid blur region settings"));
        }
        self.draw_region(pose, destination, None, radius.clamp(0., 100.), strength.clamp(1., 40.))
    }

    fn draw_region(
        &mut self,
        pose: CameraPose,
        destination: Rect,
        magnifier: Option<[u8; 4]>,
        radius: f32,
        strength: f32,
    ) -> Result<()> {
        let mut p = self.params;
        let Some((src, video)) = &self.source else {
            return Err(invalid("Missing source video"));
        };
        let pipeline = self
            .marks
            .as_mut()
            .ok_or_else(|| invalid("Missing region pipeline"))?;
        p.canvas[2] = src.width as f32;
        p.canvas[3] = src.height as f32;
        p.pose[0] = pose.scale;
        p.pose[1] = pose.offset[0] * p.canvas[0];
        p.pose[2] = pose.offset[1] * p.canvas[1];
        let [x, y, r, b] = p.frame;
        let left = destination.left.max(x);
        let top = destination.top.max(y);
        let w = destination.right.min(r) - left;
        let h = destination.bottom.min(b) - top;
        if w <= 0. || h <= 0. {
            return Ok(());
        }
        p.art = [left, top, left + w, top + h];
        let sx = (p.crop[2] - p.crop[0]) * p.canvas[2] / (r - x);
        let sy = (p.crop[3] - p.crop[1]) * p.canvas[3] / (b - y);
        let inset = if magnifier.is_some() { 0.23 } else { 0. };
        p.light = [
            p.crop[0] * p.canvas[2] + (left - x) * sx + w * sx * inset,
            p.crop[1] * p.canvas[3] + (top - y) * sy + h * sy * inset,
            w * sx * (1. - 2. * inset),
            h * sy * (1. - 2. * inset),
        ];
        let mut blur = None;
        if let Some(color) = magnifier {
            p.base = color.map(f32::from);
            let a = p.crop[0] * p.canvas[2] + (left - x) * sx;
            let b = p.crop[1] * p.canvas[3] + (top - y) * sy;
            let c = a + w * sx;
            let d = b + h * sy;
            let u = (c - a) * 0.23;
            let v = (d - b) * 0.23;
            p.mapping(p.art, [a + u, b + v, c - u, d - v]);
            p.blur[2] = 4.;
        } else {
            let down = 1080. / p.canvas[0].min(p.canvas[1]) / strength;
            let size = FrameSize {
                width: ((w * down) as usize).clamp(1, 512),
                height: ((h * down) as usize).clamp(1, 512),
            };
            if pipeline.grid.is_none() {
                let limit = FrameSize::new(512, 512)?;
                check_budget(&self.gpu, 2 * 512 * 512 * 4)?;
                let create = || Surface::new(&self.gpu.device, limit);
                pipeline.grid = Some([create()?, create()?]);
            }
            let grid = pipeline.grid.as_ref().unwrap();
            p.blur = [size.width as f32, size.height as f32, 1., 0.];
            p.accent = [0., 0., p.blur[0], p.blur[1]];
            self.kernels.draw(
                &self.gpu,
                &pipeline.kernel,
                &p,
                [Some(video), None, None, None],
                &grid[0],
                size,
            )?;
            p.blur[2] = 2.;
            self.kernels.draw(
                &self.gpu,
                &pipeline.kernel,
                &p,
                [Some(&grid[0]), None, None, None],
                &grid[1],
                size,
            )?;
            p.blur[2] = 3.;
            // Clip only the sampling grid and dispatch. Camera motion or a
            // cropped video edge must never introduce a new rounded corner.
            p.base = [destination.left, destination.top, destination.right, destination.bottom];
            let short = (destination.right - destination.left)
                .min(destination.bottom - destination.top);
            p.blur[3] = radius.min(short * 0.5);
            blur = Some(grid[1].clone());
        }
        let pad = if magnifier.is_some() {
            p.shadow[1] * pose.scale + 2.
        } else {
            1.
        };
        let kernel = pipeline.kernel.clone();
        self.region_over(p, &kernel, blur.as_ref(), pad)
    }

    pub fn finish_regions(&self, pose: CameraPose) -> Result<()> {
        let mut p = self.params;
        if p.border[3] <= 0. || p.effects[0] <= 0. {
            return Ok(());
        }
        let pipeline = self
            .marks
            .as_ref()
            .ok_or_else(|| invalid("Missing region pipeline"))?;
        p.pose[0] = pose.scale;
        p.pose[1] = pose.offset[0] * p.canvas[0];
        p.pose[2] = pose.offset[1] * p.canvas[1];
        p.art = p.frame;
        p.blur[2] = 5.;
        self.region_over(p, &pipeline.kernel, None, 1.)
    }
    fn region_over(
        &self,
        mut p: Params,
        kernel: &ID3D11ComputeShader,
        blur: Option<&Surface>,
        pad: f32,
    ) -> Result<()> {
        let project = |v: f32, axis: usize| v * p.pose[0] + p.pose[axis + 1];
        let left = (project(p.art[0], 0) - pad).floor().max(0.) as u32;
        let top = (project(p.art[1], 1) - pad).floor().max(0.) as u32;
        let right = (project(p.art[2], 0) + pad).ceil().min(p.canvas[0]) as u32;
        let bottom = (project(p.art[3], 1) + pad).ceil().min(p.canvas[1]) as u32;
        if left >= right || top >= bottom {
            return Ok(());
        }
        let pool = self.gpu.pool.as_ref().unwrap();
        let output = &pool.surfaces[pool.current];
        let prior = &pool.surfaces[pool.current ^ 1];
        let copy = D3D11_BOX {
            left,
            top,
            right,
            bottom,
            front: 0,
            back: 1,
        };
        // SAFETY: clamped ROI, identical texture dimensions and formats.
        unsafe {
            self.gpu.context.CopySubresourceRegion(
                &prior.image,
                0,
                left,
                top,
                0,
                &output.image,
                0,
                Some(&copy),
            );
        }
        let size = FrameSize {
            width: (right - left) as usize,
            height: (bottom - top) as usize,
        };
        p.accent = [
            left as f32,
            top as f32,
            size.width as f32,
            size.height as f32,
        ];
        let video = &self.source.as_ref().unwrap().1;
        let mask = self.coverage[0].as_ref().map(|m| {
            p.window = m.window;
            p.repeat = m.repeat;
            &m.image
        });
        let detail = if p.blur[2] == 4. {
            self.coverage[1].as_ref().map(|m| {
                p.ring_window = m.window;
                p.ring_repeat = m.repeat;
                &m.image
            })
        } else {
            blur
        };
        self.kernels.draw(
            &self.gpu,
            kernel,
            &p,
            [Some(video), Some(prior), detail, mask],
            output,
            size,
        )
    }
    pub fn expose_scene(&mut self, passes: &[ExposurePass]) -> Result<()> {
        if passes.is_empty() {
            return Ok(());
        }
        self.gpu.dispatch(passes)
    }
}
