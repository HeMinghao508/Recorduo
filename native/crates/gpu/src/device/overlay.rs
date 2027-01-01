//! Regional, post-exposure overlays. Reuse the noncurrent shutter target as
//! an immutable view of just the dirty rectangle; avoid copying an entire 4K
//! scene for a small moving hotspot.
mod defocus;
use super::canvas::{Bgra, GpuCanvas};
use super::*;
use crate::{Border, Rect};
pub(super) use defocus::Defocus;

pub struct Sprite {
    image: Surface,
    size: FrameSize,
    device: ID3D11Device,
}
impl Sprite {
    fn validate_atlas(&self, device: &ID3D11Device, count: usize) -> Result<()> {
        if self.device != *device
            || self.size.width != 1024
            || !(1..=4096).contains(&count)
            || self.size.height < count.div_ceil(32) * 33
        {
            return Err(invalid("Invalid ink atlas"));
        }
        Ok(())
    }
    fn storage_size(&self) -> FrameSize {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // The texture is held by this Sprite throughout GetDesc.
        unsafe {
            self.image.image.GetDesc(&mut desc);
        }
        FrameSize {
            width: desc.Width as usize,
            height: desc.Height as usize,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub rect: Rect,
    pub center: [f32; 2],
    pub angle: f32,
    pub axes: [f32; 2],
    pub scale: [f32; 2],
    pub taps: u32,
    pub opacity: f32,
}
impl Placement {
    pub fn valid(&self) -> bool {
        let r = self.rect;
        [
            r.left,
            r.top,
            r.right,
            r.bottom,
            self.center[0],
            self.center[1],
            self.angle,
        ]
        .iter()
        .all(|x| x.is_finite())
            && r.right > r.left
            && r.bottom > r.top
            && self
                .axes
                .iter()
                .chain(self.scale.iter())
                .all(|x| x.is_finite() && *x > 0.)
            && (1..=32).contains(&self.taps)
            && (0.0..=1.).contains(&self.opacity)
    }
    fn data(self, size: FrameSize) -> Layer {
        let (s, c) = self.angle.to_radians().sin_cos();
        let [x, y] = self.axes;
        // SkBitmapProcState maps one inverse matrix per scanline. Its
        // first x coordinate is rounded separately, then stepped in fixed
        // point. Mapping each texel in isolation changes exactly-on-phase
        // samples by a full 1/16 weight at some hotspot positions.
        let k = (self.scale[0] + self.scale[1]) * 0.5;
        let axis = |left: f32, right: f32, zoom: f32, center: f32, pixels: usize| {
            let low = left * k;
            let offset = center + low * zoom;
            let scale = ((right * k - low) / pixels as f32) * zoom;
            let inv = 1. / scale;
            (offset, inv, -offset * inv)
        };
        let (left, dx, ox) = axis(
            self.rect.left,
            self.rect.right,
            x,
            self.center[0],
            size.width,
        );
        let (_, dy, oy) = axis(
            self.rect.top,
            self.rect.bottom,
            y,
            self.center[1],
            size.height,
        );
        let first = left.round().max(0.) + 0.5;
        let start = first * dx + ox;
        Layer {
            axis: [first, start, dx, dy],
            translation: [oy, 0., 0., 0.],
            rect: [
                self.rect.left,
                self.rect.top,
                self.rect.right,
                self.rect.bottom,
            ],
            pivot: [self.center[0], self.center[1], self.scale[0], self.scale[1]],
            inverse: [c / x, s / y, -s / x, c / y],
            info: [
                size.width as f32,
                size.height as f32,
                self.taps as f32,
                self.opacity,
            ],
        }
    }
    fn bounds(self) -> Rect {
        let (s, c) = self.angle.to_radians().sin_cos();
        let [cx, cy] = self.center;
        let mut lo = cx;
        let mut hi = cx;
        let mut top = cy;
        let mut bottom = cy;
        for x in [self.rect.left, self.rect.right] {
            for y in [self.rect.top, self.rect.bottom] {
                let scale = self.scale[0].max(self.scale[1]);
                let l = cx + (c * x - s * y) * scale * self.axes[0];
                let t = cy + (s * x + c * y) * scale * self.axes[1];
                lo = lo.min(l);
                hi = hi.max(l);
                top = top.min(t);
                bottom = bottom.max(t);
            }
        }
        Rect {
            left: lo,
            top,
            right: hi,
            bottom,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Strip {
    pub width: usize,
    pub height: usize,
    pub distance: f32,
    pub paint: Placement,
}
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub output: Placement,
    pub strip: Option<Strip>,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Layer {
    rect: [f32; 4],
    pivot: [f32; 4],
    inverse: [f32; 4],
    info: [f32; 4],
    axis: [f32; 4],
    translation: [f32; 4],
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Data {
    region: [f32; 4],
    mode: [f32; 4],
    first: Layer,
    second: Layer,
    color: [f32; 4],
    circle: [f32; 4],
    targets: [[f32; 4]; 16],
    weights: [[f32; 4]; 4],
}
struct Scratch {
    size: FrameSize,
    raw: Surface,
    results: [Surface; 2],
}
struct Pipeline {
    stamp: ID3D11ComputeShader,
    integral: ID3D11ComputeShader,
    params: ID3D11Buffer,
}
impl Pipeline {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<Data>() as u32,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let mut params = None;
        unsafe {
            device.CreateBuffer(&desc, None, Some(&mut params))?;
        }
        let build = |entry| compile_entry(device, include_bytes!("overlay.hlsl"), entry);
        Ok(Self {
            params: created(params)?,
            stamp: build(s!("stamp"))?,
            integral: build(s!("integrate"))?,
        })
    }
    fn dispatch(
        &self,
        gpu: &GpuShutter,
        data: Data,
        sources: [Option<&Surface>; 3],
        output: &Surface,
        integrate: bool,
    ) -> Result<()> {
        let c = &gpu.context;
        let views = sources.map(|s| s.map(|v| v.srv.clone()));
        let [_, _, w, h] = data.region;
        // SAFETY: Data includes only initialized float4 arrays. All SRVs and
        // the destination UAV belong to this device and never alias.
        unsafe {
            c.UpdateSubresource(
                &self.params,
                0,
                None,
                std::ptr::from_ref(&data).cast(),
                0,
                0,
            );
            c.CSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            c.CSSetShader(
                if integrate {
                    &self.integral
                } else {
                    &self.stamp
                },
                None,
            );
            c.CSSetShaderResources(0, Some(&views));
            c.CSSetUnorderedAccessViews(0, 1, Some(&Some(output.uav.clone())), None);
            if integrate {
                c.Dispatch(1, h as u32, 1)
            } else if data.mode[0] == 6. && data.mode[3] > 0. {
                c.Dispatch(2, 2, data.mode[3] as u32);
            } else {
                c.Dispatch((w as u32).div_ceil(16), (h as u32).div_ceil(16), 1);
            }
            c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            c.CSSetShaderResources(0, Some(&[None, None, None]));
            c.CSSetConstantBuffers(0, Some(&[None]));
            gpu.device.GetDeviceRemovedReason()
        }
    }

    fn over(
        &self,
        gpu: &GpuShutter,
        mut data: Data,
        bounds: Rect,
        first: Option<&Surface>,
        second: Option<&Surface>,
    ) -> Result<()> {
        let pool = gpu
            .pool
            .as_ref()
            .ok_or_else(|| invalid("Overlay needs an active scene"))?;
        let left = (bounds.left.floor() - 1.).max(0.) as u32;
        let top = (bounds.top.floor() - 1.).max(0.) as u32;
        let right = (bounds.right.ceil() + 1.).min(pool.size.width as f32) as u32;
        let bottom = (bounds.bottom.ceil() + 1.).min(pool.size.height as f32) as u32;
        if left >= right || top >= bottom {
            return Ok(());
        }
        let dst = &pool.surfaces[pool.current];
        let prior = &pool.surfaces[pool.current ^ 1];
        let region = D3D11_BOX {
            left,
            top,
            right,
            bottom,
            front: 0,
            back: 1,
        };
        // SAFETY: the two textures have identical format and extent.
        unsafe {
            gpu.context.CopySubresourceRegion(
                &prior.image,
                0,
                left,
                top,
                0,
                &dst.image,
                0,
                Some(&region),
            );
        }
        data.region = [
            left as f32,
            top as f32,
            (right - left) as f32,
            (bottom - top) as f32,
        ];
        self.dispatch(gpu, data, [Some(prior), first, second], dst, false)
    }
}

pub(super) struct Overlay {
    kernels: Pipeline,
    scratch: Option<Scratch>,
}
impl Overlay {
    fn new(gpu: &GpuShutter) -> Result<Self> {
        Ok(Self {
            kernels: Pipeline::new(&gpu.device)?,
            scratch: None,
        })
    }
    fn ensure(&mut self, gpu: &GpuShutter, w: usize, h: usize) -> Result<()> {
        if self
            .scratch
            .as_ref()
            .is_some_and(|s| s.size.width >= w && s.size.height >= h)
        {
            return Ok(());
        }
        let old = self.scratch.take().map(|s| s.size);
        let width = w.next_multiple_of(64).max(old.map_or(0, |v| v.width));
        let height = h.next_multiple_of(64).max(old.map_or(0, |v| v.height));
        super::canvas::check_budget(gpu, (width * height * 12) as u64)?;
        let size = FrameSize { width, height };
        let make = || Surface::new(&gpu.device, size);
        self.scratch = Some(Scratch {
            size,
            raw: make()?,
            results: [make()?, make()?],
        });
        Ok(())
    }
    fn plot(
        &mut self,
        gpu: &GpuShutter,
        sprite: &Sprite,
        items: &[Stamp],
        kind: f32,
    ) -> Result<()> {
        if sprite.device != gpu.device || !(1..=2).contains(&items.len()) {
            return Err(invalid("Bad sprite or turn count"));
        }
        let mut w = 0;
        let mut h = 0;
        for item in items {
            if !item.output.valid() {
                return Err(invalid("Invalid sprite transform"));
            }
            if let Some(s) = item.strip {
                if !s.paint.valid()
                    || !(1..=1024).contains(&s.width)
                    || !(1..=1024).contains(&s.height)
                    || !(0.0..=1024.).contains(&s.distance)
                {
                    return Err(invalid("Invalid velocity strip"));
                }
                w = w.max(s.width);
                h = h.max(s.height);
            }
        }
        if w > 0 {
            self.ensure(gpu, w, h)?;
        }
        let mut layers = [Layer::default(); 2];
        let mut images = [None, None];
        let mut bounds = items[0].output.bounds();
        for (i, item) in items.iter().enumerate() {
            let r = item.output.bounds();
            bounds.left = bounds.left.min(r.left);
            bounds.top = bounds.top.min(r.top);
            bounds.right = bounds.right.max(r.right);
            bounds.bottom = bounds.bottom.max(r.bottom);
            if let Some(strip) = item.strip {
                let temp = self.scratch.as_ref().unwrap();
                let mut params = Data {
                    region: [0., 0., strip.width as f32, strip.height as f32],
                    mode: [0., 0., 1., strip.distance],
                    first: strip.paint.data(sprite.size),
                    ..Default::default()
                };
                let result = &temp.results[i];
                let dst = if strip.distance > 1. {
                    &temp.raw
                } else {
                    result
                };
                self.kernels.dispatch(
                    gpu,
                    params,
                    [None, Some(&sprite.image), None],
                    dst,
                    false,
                )?;
                if strip.distance > 1. {
                    params.first = Layer::default();
                    params.mode[0] = 1. / strip.distance;
                    self.kernels.dispatch(
                        gpu,
                        params,
                        [None, Some(&temp.raw), None],
                        result,
                        true,
                    )?;
                }
                layers[i] = item.output.data(FrameSize {
                    width: strip.width,
                    height: strip.height,
                });
                images[i] = Some(result);
            } else {
                layers[i] = item.output.data(sprite.size);
                images[i] = Some(&sprite.image);
            }
        }
        let data = Data {
            mode: [kind, (items.len() == 2) as u32 as f32, 0., 0.],
            first: layers[0],
            second: layers[1],
            ..Default::default()
        };
        self.kernels.over(gpu, data, bounds, images[0], images[1])
    }
}
impl GpuCanvas {
    pub fn sprite(&self, image: Bgra<'_>) -> Result<Sprite> {
        let size = image.dimensions()?;
        super::canvas::check_budget(&self.gpu, (size.width * size.height * 4) as u64)?;
        let texture = Surface::new(&self.gpu.device, size)?;
        super::canvas::copy_input(&self.gpu, &texture, image)?;
        Ok(Sprite {
            image: texture,
            size,
            device: self.gpu.device.clone(),
        })
    }
    /// Reuse an existing, same-size local mask. The caller owns the slot and
    /// cannot alias an in-progress D3D work item through this mutable reference.
    pub fn upload_mask(&self, slot: &mut Option<Sprite>, image: Bgra<'_>) -> Result<()> {
        let size = image.dimensions()?;
        if let Some(previous) = slot.as_mut()
            && previous.device == self.gpu.device
            && previous.size == size
        {
            return super::canvas::copy_input(&self.gpu, &previous.image, image);
        }
        *slot = Some(self.sprite(image)?);
        Ok(())
    }
    /// For frequently changing ink only. Keep the logical extent exact for
    /// sampling and blur. Avoid retaining a product of unrelated peak axes.
    pub fn upload_ink(&self, slot: &mut Option<Sprite>, image: Bgra<'_>) -> Result<()> {
        let size = image.dimensions()?;
        let sprite = self.ink_slot(slot, size)?;
        super::canvas::copy_input(&self.gpu, &sprite.image, image)?;
        sprite.size = size;
        Ok(())
    }
    fn ink_slot<'a>(
        &self,
        slot: &'a mut Option<Sprite>,
        size: FrameSize,
    ) -> Result<&'a mut Sprite> {
        let cached = slot
            .as_ref()
            .filter(|s| s.device == self.gpu.device)
            .map(Sprite::storage_size);
        if !cached.is_some_and(|s| s.width >= size.width && s.height >= size.height) {
            let mut cap = FrameSize {
                width: size.width.next_multiple_of(256),
                height: size.height.next_multiple_of(256),
            };
            if cap.width * cap.height > 16_777_216 {
                cap = size;
            }
            super::canvas::check_budget(&self.gpu, (cap.width * cap.height * 4) as u64)?;
            *slot = Some(Sprite {
                device: self.gpu.device.clone(),
                size,
                image: Surface::new(&self.gpu.device, cap)?,
            });
        }
        Ok(slot.as_mut().unwrap())
    }
    /// Reconstruct a sparse premultiplied image before motion or blur.
    /// Atlas coordinates are relative to the logical sprite, not the scene.
    pub fn unpack_ink(
        &mut self,
        slot: &mut Option<Sprite>,
        size: FrameSize,
        atlas: &Sprite,
        count: usize,
    ) -> Result<()> {
        atlas.validate_atlas(&self.gpu.device, count)?;
        let sprite = self.ink_slot(slot, size)?;
        let (gpu, state) = self.overlay()?;
        // Clear the full pooled allocation, including any omitted tiles and
        // padding left by the previous frame. Only the logical area is writable.
        unsafe {
            gpu.context.ClearUnorderedAccessViewUint(&sprite.image.uav, &[0; 4]);
        }
        let data = Data {
            region: [0., 0., size.width as f32, size.height as f32],
            mode: [6., 1., 0., count as f32],
            ..Default::default()
        };
        state.kernels.dispatch(
            gpu,
            data,
            [None, Some(&atlas.image), None],
            &sprite.image,
            false,
        )?;
        sprite.size = size;
        Ok(())
    }
    fn overlay(&mut self) -> Result<(&GpuShutter, &mut Overlay)> {
        if self.overlay.is_none() {
            self.overlay = Some(Overlay::new(&self.gpu)?);
        }
        Ok((&self.gpu, self.overlay.as_mut().unwrap()))
    }
    /// Premultiplied, integer-aligned 32x32 ink tiles. The first texel
    /// of the extra row holds the absolute x,y as two little-endian u16s.
    pub fn stamp_tiles(&mut self, sprite: &Sprite, area: Rect, count: usize) -> Result<()> {
        sprite.validate_atlas(&self.gpu.device, count)?;
        let (gpu, state) = self.overlay()?;
        let data = Data {
            mode: [6., 0., 0., count as f32],
            ..Default::default()
        };
        state
            .kernels
            .over(gpu, data, area, Some(&sprite.image), None)
    }
    pub fn stamp(&mut self, sprite: &Sprite, items: &[Stamp]) -> Result<()> {
        let (gpu, state) = self.overlay()?;
        state.plot(gpu, sprite, items, 0.)
    }
    /// Six endpoints reconstruct the 8-bit response of the full stack of
    /// dark shadows and light text on a video of arbitrary brightness.
    pub fn stamp_grayscale(
        &mut self,
        low: &Sprite,
        high: &Sprite,
        output: Placement,
    ) -> Result<()> {
        let (gpu, state) = self.overlay()?;
        if low.device != gpu.device
            || high.device != gpu.device
            || low.size != high.size
            || !output.valid()
        {
            return Err(invalid("Invalid grayscale ramp"));
        }
        let data = Data {
            mode: [3., 0., 0., 0.],
            first: output.data(low.size),
            ..Default::default()
        };
        state.kernels.over(
            gpu,
            data,
            output.bounds(),
            Some(&low.image),
            Some(&high.image),
        )
    }
    pub fn stamp_rounded(&mut self, sprite: &Sprite, output: Placement) -> Result<()> {
        let (gpu, state) = self.overlay()?;
        state.plot(
            gpu,
            sprite,
            &[Stamp {
                output,
                strip: None,
            }],
            4.,
        )
    }
    /// Reproject a midpoint island sprite along independent edge trajectories.
    /// Source extent can include a fractional last pixel. The caller has
    /// already converted all destination samples and clipping to device space.
    pub fn island(
        &mut self,
        sprite: &Sprite,
        extent: [f32; 2],
        clip: Rect,
        samples: &[(Rect, f32)],
        fast: bool,
    ) -> Result<()> {
        let (gpu, state) = self.overlay()?;
        let coordinates = |r: Rect| [r.left, r.top, r.right, r.bottom];
        let valid = |r: Rect| {
            coordinates(r).iter().all(|x| x.is_finite()) && r.left <= r.right && r.top <= r.bottom
        };
        if gpu.device != sprite.device
            || !(3..=16).contains(&samples.len())
            || !valid(clip)
            || extent.iter().any(|x| !x.is_finite() || *x <= 0.)
            || extent[0] > sprite.size.width as f32
            || extent[1] > sprite.size.height as f32
        {
            return Err(invalid("Invalid island projections"));
        }
        let mut data = Data {
            mode: [2., samples.len() as f32, 0., fast as i32 as f32],
            circle: [extent[0], extent[1], 0., 0.],
            first: Layer {
                rect: coordinates(clip),
                ..Default::default()
            },
            ..Default::default()
        };
        for (i, &(r, alpha)) in samples.iter().enumerate() {
            if !valid(r) || !(0.0..=1.).contains(&alpha) {
                return Err(invalid("Invalid island pose"));
            }
            data.targets[i] = coordinates(r);
            data.weights[i / 4][i % 4] = alpha;
        }
        state
            .kernels
            .over(gpu, data, clip, Some(&sprite.image), None)
    }
    pub fn circle(&mut self, center: [f32; 2], radius: f32, paint: Border) -> Result<()> {
        if !center.iter().all(|v| v.is_finite())
            || !radius.is_finite()
            || radius <= 0.
            || !paint.width.is_finite()
            || paint.width < 0.
        {
            return Err(invalid("Invalid feedback circle"));
        }
        let (gpu, state) = self.overlay()?;
        let r = radius + paint.width * 0.5;
        let [x, y] = center;
        let bounds = Rect::from_xywh(x - r, y - r, r * 2., r * 2.);
        let data = Data {
            mode: [1., 0., 0., 0.],
            color: paint.color.map(f32::from),
            circle: [x, y, radius, paint.width],
            ..Default::default()
        };
        state.kernels.over(gpu, data, bounds, None, None)
    }
}
mod inset;
