use super::*;
pub(in crate::device) struct Defocus {
    kernel: ID3D11ComputeShader,
    params: ID3D11Buffer,
    temp: Option<(FrameSize, Surface)>,
}
impl Defocus {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 32,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        let mut buffer = None;
        unsafe {
            device.CreateBuffer(&desc, None, Some(&mut buffer))?;
        }
        Ok(Self {
            kernel: compile_entry(device, include_bytes!("defocus.hlsl"), s!("defocus"))?,
            params: created(buffer)?,
            temp: None,
        })
    }
    fn reserve(&mut self, gpu: &GpuShutter, size: FrameSize) -> Result<()> {
        if self.temp.as_ref().map(|s| s.0) != Some(size) {
            self.temp = None;
            canvas::check_budget(gpu, (size.width * size.height * 4) as u64)?;
            self.temp = Some((size, Surface::new(&gpu.device, size)?));
        }
        Ok(())
    }
    fn execute(&mut self, gpu: &GpuShutter, mask: &Sprite, window: u32) -> Result<()> {
        let size = mask.size;
        self.reserve(gpu, mask.storage_size())?;
        let c = &gpu.context;
        let temp = &self.temp.as_ref().unwrap().1;
        let n = window + 1 - window % 2;
        let radius = (2 * window + n - 3) / 2;
        let divisor = window * window * n;
        // Both passes read distinct immutable SRVs. Clamp neither halo to the
        // tile edge. The kernel masks out stale texels beyond the live extent.
        unsafe {
            c.CSSetShader(&self.kernel, None);
            for vertical in 0..=1 {
                let (input, out, w, h) = if vertical == 0 {
                    (&mask.image, temp, size.width, size.height)
                } else {
                    (temp, &mask.image, size.height, size.width)
                };
                let args = [
                    window,
                    radius,
                    divisor,
                    vertical,
                    size.width as u32,
                    size.height as u32,
                    0,
                    0,
                ];
                c.UpdateSubresource(&self.params, 0, None, args.as_ptr().cast(), 0, 0);
                c.CSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
                c.CSSetShaderResources(0, Some(&[Some(input.srv.clone())]));
                c.CSSetUnorderedAccessViews(0, 1, Some(&Some(out.uav.clone())), None);
                c.Dispatch(w.div_ceil(128) as u32, h as u32, 1);
                c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                c.CSSetShaderResources(0, Some(&[None]));
            }
            c.CSSetConstantBuffers(0, Some(&[None]));
            gpu.device.GetDeviceRemovedReason()
        }
    }
}
impl GpuCanvas {
    pub fn backlight(&mut self, ink: &mut Sprite, light: &Sprite, style: Placement) -> Result<()> {
        if ink.device != self.gpu.device || light.device != self.gpu.device || !style.valid() {
            return Err(invalid("Invalid annotation lighting"));
        }
        if self.defocus.is_none() {
            self.defocus = Some(Defocus::new(&self.gpu.device)?)
        }
        if self.overlay.is_none() {
            self.overlay = Some(Overlay::new(&self.gpu)?)
        }
        let blur = self.defocus.as_mut().unwrap();
        blur.reserve(&self.gpu, ink.storage_size())?;
        let temp = &mut blur.temp.as_mut().unwrap().1;
        let data = Data {
            region: [0., 0., ink.size.width as f32, ink.size.height as f32],
            mode: [5., 0., 1., 0.],
            first: style.data(light.size),
            ..Data::default()
        };
        self.overlay.as_ref().unwrap().kernels.dispatch(
            &self.gpu,
            data,
            [Some(&ink.image), Some(&light.image), None],
            temp,
            false,
        )?;
        std::mem::swap(temp, &mut ink.image);
        Ok(())
    }
    pub fn defocus_mask(&mut self, mask: &mut Sprite, sigma: f32) -> Result<()> {
        if !(0.0..=64.).contains(&sigma) || mask.device != self.gpu.device {
            return Err(invalid("Invalid blur kernel"));
        }
        let window = (sigma * (3. * (std::f32::consts::TAU).sqrt() / 4.) + 0.5).floor() as u32;
        if window <= 1 {
            return Ok(());
        }
        if self.defocus.is_none() {
            self.defocus = Some(Defocus::new(&self.gpu.device)?)
        }
        self.defocus
            .as_mut()
            .unwrap()
            .execute(&self.gpu, mask, window)
    }
}
