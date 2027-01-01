mod edge;
mod click;
use super::{
    canvas::{GpuCanvas, check_budget},
    *,
};
#[cfg(test)]
#[path = "sweep_tests.rs"]
mod sweep_tests;
#[derive(Copy, Clone)]
pub struct Optic {
    pub center: [f32; 2],
    pub radius: f32,
    pub zoom: f32,
    pub bend: f32,
    pub shadow: f32,
    pub amount: f32,
    pub drift: [f32; 2],
    pub expansion: f32,
}
impl Optic {
    fn power(&self) -> f32 {
        1. / self.zoom - self.expansion
    }
    fn travel(&self) -> f32 {
        let [dx,dy] = self.drift;
        (dx * dx + dy * dy).sqrt() + self.expansion.abs() * self.radius
    }
    fn exclusions<'a>(&self, detail: Option<Detail<'a>>) -> Option<Detail<'a>> {
        detail.filter(|d| self.travel() <= 0.25 && self.zoom > 1. && !d.protected.is_empty())
    }
}
#[derive(Copy, Clone)]
pub struct Detail<'a> {
    /// Unzoomed output-pixel blur bounds. Never sample decoder detail there.
    pub protected: &'a [crate::Rect],
    pub frame: [f32; 4],
    pub crop: [f32; 4],
    pub offset: [f32; 2],
    pub scale: f32,
    pub margin: f32,
}
#[derive(Copy, Clone)]
pub struct Aperture {
    pub center: [f32; 2],
    pub radii: [f32; 2],
    pub feather: f32,
    pub alpha: u8,
}
#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Data {
    resolution: [f32; 4],
    lens: [f32; 4],
    glass: [f32; 4],
    motion: [f32; 4],
    domain: [f32; 4],
    mode: [f32; 4],
    frame: [f32; 4],
    crop: [f32; 4],
    edge_rect: [f32; 4],
    camera: [f32; 4],
    gate: [u32; 4],
}
pub(super) struct Effects {
    click: Option<ID3D11ComputeShader>,
    lens: ID3D11ComputeShader,
    sweep: ID3D11ComputeShader,
    spot: ID3D11ComputeShader,
    params: ID3D11Buffer,
    original: Option<Surface>,
    patch: Option<(FrameSize, Surface)>,
    edge: edge::Boundary,
    spot_mask: Option<Surface>,
    isolated: bool,
}
impl Effects {
    fn new(d: &ID3D11Device) -> Result<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<Data>() as u32,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let mut params = None;
        unsafe { d.CreateBuffer(&desc, None, Some(&mut params))? }
        let build = |entry| compile_entry(d, include_bytes!("effects.hlsl"), entry);
        Ok(Self {
            click: None,
            lens: build(s!("lens"))?,
            sweep: build(s!("sweep"))?,
            spot: build(s!("spot"))?,
            params: created(params)?,
            original: None,
            patch: None,
            edge: Default::default(),
            spot_mask: None,
            isolated: false,
        })
    }
    fn temporary(&mut self, gpu: &GpuShutter, size: FrameSize) -> Result<()> {
        if self.original.is_none() {
            check_budget(gpu, (size.width * size.height * 4) as u64)?;
            self.original = Some(Surface::new(&gpu.device, size)?);
        }
        Ok(())
    }
    fn scratch(&mut self, gpu: &GpuShutter, size: FrameSize, domain: [f32; 4]) -> Result<()> {
        let [_, _, w, h] = domain;
        let old = self.patch.as_ref().map(|(s, _)| *s);
        if old.is_some_and(|s| s.width >= w as usize && s.height >= h as usize) {
            return Ok(());
        }
        let fw = ((w as usize).next_multiple_of(128))
            .max(old.map_or(0, |s| s.width))
            .min(size.width);
        let fh = ((h as usize).next_multiple_of(128))
            .max(old.map_or(0, |s| s.height))
            .min(size.height);
        let shape = FrameSize::new(fw, fh)?;
        check_budget(gpu, (fw * fh * 4) as u64)?;
        self.patch = Some((shape, Surface::new(&gpu.device, shape)?));
        Ok(())
    }
    fn dispatch(
        &self,
        gpu: &GpuShutter,
        shader: &ID3D11ComputeShader,
        data: &Data,
        src: [Option<&Surface>; 5],
        dst: &Surface,
        w: u32,
        h: u32,
    ) -> Result<()> {
        let c = &gpu.context;
        let inputs = src.map(|s| s.map(|s| s.srv.clone()));
        // Every pass has distinct read and write surfaces. Bindings are cleared
        // before a texture is reused as a UAV or handed to the swap chain.
        unsafe {
            c.UpdateSubresource(&self.params, 0, None, std::ptr::from_ref(data).cast(), 0, 0);
            c.CSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            c.CSSetShader(shader, None);
            c.CSSetShaderResources(0, Some(&inputs));
            c.CSSetUnorderedAccessViews(0, 1, Some(&Some(dst.uav.clone())), None);
            c.Dispatch(w.div_ceil(16), h.div_ceil(16), 1);
            c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            c.CSSetShaderResources(0, Some(&[None, None, None, None, None]));
            c.CSSetConstantBuffers(0, Some(&[None]));
            gpu.device.GetDeviceRemovedReason()
        }
    }
}
impl GpuCanvas {
    fn init_effects(&mut self) -> Result<()> {
        if self.effects.is_none() {
            self.effects = Some(Effects::new(&self.gpu.device)?)
        }
        Ok(())
    }
    /// Keep Skia's exact premultiplied black alpha; each texel carries four
    /// adjacent mask bytes. Repeated frames reuse the previously uploaded mask.
    pub fn spotlight_mask(&mut self, alpha: Option<&[u8]>) -> Result<()> {
        self.init_effects()?;
        let pool = self.gpu.pool.as_ref().unwrap();
        let (w, h) = (pool.size.width, pool.size.height);
        let fx = self.effects.as_mut().unwrap();
        if let Some(bytes) = alpha {
            let size = FrameSize::new(w.div_ceil(4).max(2), h)?;
            let pitch = size.width * 4;
            if bytes.len() != pitch * h {
                return Err(invalid("Spotlight mask size"));
            }
            if fx.spot_mask.is_none() {
                check_budget(&self.gpu, bytes.len() as u64)?;
                fx.spot_mask = Some(Surface::new(&self.gpu.device, size)?);
            }
            super::canvas::copy_input(
                &self.gpu,
                fx.spot_mask.as_ref().unwrap(),
                Bgra {
                    pixels: bytes,
                    width: size.width,
                    height: h,
                    pitch,
                },
            )?;
        }
        let mask = fx
            .spot_mask
            .as_ref()
            .ok_or_else(|| invalid("Missing spotlight mask"))?;
        let data = Data {
            resolution: [w as f32, h as f32, 0., 0.],
            gate: [0, 1, 0, 0],
            ..Default::default()
        };
        fx.dispatch(
            &self.gpu,
            &fx.spot,
            &data,
            [
                Some(&pool.surfaces[pool.current]),
                None,
                None,
                None,
                Some(mask),
            ],
            &pool.surfaces[pool.current ^ 1],
            w as u32,
            h as u32,
        )?;
        self.gpu.pool.as_mut().unwrap().current ^= 1;
        Ok(())
    }
    pub fn spotlight(&mut self, a: Aperture) -> Result<()> {
        if a.alpha == 0 {
            return Ok(());
        }
        if !a.radii.iter().all(|r| *r > 0. && r.is_finite())
            || !a.center.iter().all(|v| v.is_finite())
        {
            return Err(invalid("Aperture"));
        }
        self.init_effects()?;
        let fx = self.effects.as_ref().unwrap();
        let pool = self.gpu.pool.as_ref().unwrap();
        let (w, h) = (pool.size.width as u32, pool.size.height as u32);
        let data = Data {
            resolution: [w as f32, h as f32, 0., 0.],
            lens: [a.center[0], a.center[1], a.radii[0], a.radii[1]],
            glass: [a.feather, a.alpha as f32, 0., 0.],
            ..Default::default()
        };
        fx.dispatch(
            &self.gpu,
            &fx.spot,
            &data,
            [Some(&pool.surfaces[pool.current]), None, None, None, None],
            &pool.surfaces[pool.current ^ 1],
            w,
            h,
        )?;
        self.gpu.pool.as_mut().unwrap().current ^= 1;
        Ok(())
    }
    /// Temporarily replace the completed background by a transparent canvas.
    /// The cursor can use both usual ping-pong surfaces, including its shadow.
    pub fn isolate_cursor(&mut self) -> Result<()> {
        self.init_effects()?;
        let fx = self.effects.as_mut().unwrap();
        if fx.isolated {
            return Err(invalid("Cursor already isolated"));
        }
        let size = self.gpu.pool.as_ref().unwrap().size;
        fx.temporary(&self.gpu, size)?;
        let pool = self.gpu.pool.as_mut().unwrap();
        let dst = &mut pool.surfaces[pool.current];
        std::mem::swap(dst, fx.original.as_mut().unwrap());
        unsafe {
            self.gpu
                .context
                .ClearUnorderedAccessViewUint(&dst.uav, &[0; 4]);
        }
        fx.isolated = true;
        Ok(())
    }
    /// Start only CPU coverage for this frame. The matching glass call still
    /// computes the privacy mask and performs every GPU operation in order.
    /// Omitting this hint, or changing its inputs, always works synchronously.
    pub fn begin_glass(
        &mut self,
        lenses: &[Optic],
        detail: Option<Detail<'_>>,
        raster: fn(&mut [u8], usize, [usize; 2], [f32; 2], f32) -> std::result::Result<(), String>,
    ) -> Result<()> {
        let [l] = lenses else { return Ok(()) };
        if !l.center.iter().all(|v| v.is_finite()) || !l.radius.is_finite() || l.radius <= 0. {
            return Err(invalid("Lens parameters"));
        }
        self.init_effects()?;
        let fx = self.effects.as_mut().unwrap();
        if !fx.isolated {
            let size = self.gpu.pool.as_ref().unwrap().size;
            fx.edge.begin(raster, edge::Region::new(l, size), l.exclusions(detail).is_some());
        }
        Ok(())
    }
    pub fn glass(
        &mut self,
        lenses: &[Optic],
        detail: Option<Detail<'_>>,
        raster: fn(&mut [u8], usize, [usize; 2], [f32; 2], f32) -> std::result::Result<(), String>,
    ) -> Result<()> {
        if lenses.is_empty() {
            return Ok(());
        }
        self.init_effects()?;
        let fx = self.effects.as_mut().unwrap();
        let cursor = fx.isolated;
        let size = self.gpu.pool.as_ref().unwrap().size;
        let (w, h) = (size.width as f32, size.height as f32);
        if cursor {
            let pool = self.gpu.pool.as_mut().unwrap();
            std::mem::swap(
                &mut pool.surfaces[pool.current],
                fx.original.as_mut().unwrap(),
            );
            fx.isolated = false;
        } else if lenses.len() > 1 {
            fx.temporary(&self.gpu, size)?;
            let pool = self.gpu.pool.as_ref().unwrap();
            unsafe {
                self.gpu.context.CopyResource(
                    &fx.original.as_ref().unwrap().image,
                    &pool.surfaces[pool.current].image,
                )
            }
        }
        for (i, l) in lenses.iter().enumerate().rev() {
            let [x, y] = l.center;
            let [dx, dy] = l.drift;
            let power = l.power();
            if ![x, y, dx, dy, power, l.radius, l.amount, l.shadow, l.bend]
                .iter()
                .all(|v| v.is_finite())
                || power <= 0.
                || l.radius <= 0.
            {
                return Err(invalid("Lens parameters"));
            }
            let travel = if cursor { 0. } else { l.travel() };
            let mut data = Data {
                resolution: [w, h, 0., 0.],
                lens: [x, y, l.radius, l.zoom],
                glass: [l.bend, l.shadow, l.amount, travel],
                motion: [dx, dy, l.expansion, power],
                mode: [
                    cursor as u8 as f32,
                    (i + 1 == lenses.len()) as u8 as f32,
                    (i == 0) as u8 as f32,
                    0.,
                ],
                ..Default::default()
            };
            let region = edge::Region::new(l, size);
            let [left, top] = region.origin;
            let [width, height] = region.clip;
            data.edge_rect = [left, top, width as f32, height as f32];
            let exclusions = if !cursor && lenses.len() == 1 {
                l.exclusions(detail)
            } else {
                None
            };
            if travel > 6. {
                let r = l.radius * power + 3.;
                let a = (x - dx - r).floor().clamp(0., w - 1.);
                let b = (y - dy - r).floor().clamp(0., h - 1.);
                data.domain = [
                    a,
                    b,
                    (x - dx + r).ceil().clamp(a + 1., w) - a,
                    (y - dy + r).ceil().clamp(b + 1., h) - b,
                ];
                fx.scratch(&self.gpu, size, data.domain)?;
            }
            let pool = self.gpu.pool.as_ref().unwrap();
            let prior = &pool.surfaces[pool.current];
            let base = if cursor || lenses.len() > 1 {
                fx.original.as_ref().unwrap()
            } else {
                prior
            };
            let mut inputs = [Some(base), Some(prior), None, None, None];
            if travel > 6. {
                let patch = &fx.patch.as_ref().unwrap().1;
                fx.dispatch(
                    &self.gpu,
                    &fx.sweep,
                    &data,
                    [Some(base), None, None, None, None],
                    patch,
                    data.domain[2] as u32,
                    data.domain[3] as u32,
                )?;
                inputs[2] = Some(patch);
            }
            // The sweep reads only baseImage. Submit it before consuming the
            // mask so motion integration can overlap any remaining CPU work.
            data.gate[0] = fx.edge.upload(&self.gpu, raster, region, l, exclusions)?;
            inputs[4] = Some(fx.edge.view());
            if !cursor
                && travel <= 0.25
                && l.zoom > 1.
                && lenses.len() == 1
                && let Some(d) = detail
                && let Some((src, video)) = &self.source
                && (src.width as f32) * (d.crop[2] - d.crop[0])
                    > (d.frame[2] - d.frame[0]) * d.scale
            {
                data.resolution[2] = src.width as f32;
                data.resolution[3] = src.height as f32;
                data.camera = [d.offset[0], d.offset[1], d.scale, d.margin];
                data.frame = d.frame;
                data.crop = d.crop;
                data.mode[3] = (255. * l.amount).floor() / 255.;
                inputs[3] = Some(video);
            }
            fx.dispatch(
                &self.gpu,
                &fx.lens,
                &data,
                inputs,
                &pool.surfaces[pool.current ^ 1],
                size.width as u32,
                size.height as u32,
            )?;
            self.gpu.pool.as_mut().unwrap().current ^= 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod spotlight_tests {
    use super::*;
    #[test]
    fn packed_black_mask_matches_full_sprite() -> Result<()> {
        let _hardware = crate::device::lifecycle::HARDWARE.lock().unwrap();
        let mut n = 0usize;
        for (w, h) in [(2usize, 7usize), (231, 193), (640, 360)] {
            let size = FrameSize::new(w, h)?;
            let mut canvas = GpuCanvas::new(size)?;
            let source = (0..w * h * 4)
                .map(|i| {
                    if i % 4 == 3 {
                        255
                    } else {
                        (i * 17 + i / 5) as u8
                    }
                })
                .collect::<Vec<_>>();
            let mut bgra = vec![0; w * h * 4];
            let pitch = w.div_ceil(4).max(2) * 4;
            let mut mask = vec![0; pitch * h];
            let (mut reference, mut actual) = (source.clone(), source.clone());
            for phase in 0..3 {
                for y in 0..h {
                    for x in 0..w {
                        let a = (x * 27 + y * 71 + phase * 103) as u8;
                        mask[y * pitch + x] = a;
                        bgra[(y * w + x) * 4 + 3] = a;
                    }
                }
                canvas.gpu.upload_bgra(size, &source, w * 4)?;
                let sprite = canvas.sprite(Bgra {
                    width: w,
                    height: h,
                    pitch: w * 4,
                    pixels: &bgra,
                })?;
                let output = crate::Placement {
                    rect: crate::Rect::from_xywh(0., 0., w as f32, h as f32),
                    center: [0.; 2],
                    angle: 0.,
                    axes: [1.; 2],
                    scale: [1.; 2],
                    taps: 1,
                    opacity: 1.,
                };
                canvas.stamp(
                    &sprite,
                    &[crate::Stamp {
                        output,
                        strip: None,
                    }],
                )?;
                canvas.read_bgra(&mut reference, w * 4)?;
                for input in [Some(mask.as_slice()), None] {
                    canvas.gpu.upload_bgra(size, &source, w * 4)?;
                    canvas.spotlight_mask(input)?;
                    canvas.read_bgra(&mut actual, w * 4)?;
                    assert!(reference == actual, "Packed spotlight differs at {w}x{h}");
                    n += actual.len();
                }
            }
        }
        println!("Spotlight {n} channel bytes exact");
        Ok(())
    }
}
