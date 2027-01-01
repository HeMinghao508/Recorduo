//! D3D11 SR before scene composition. Sample only the magnified desktop,
//! leaving overlays, the camera, cursor, playback and live seeks independent.
use super::*;
use crate::sr;

#[derive(Default)]
pub(super) struct Upscale {
    enabled: bool,
    auto: bool,
    rtx_rejected: bool,
    disabled: bool,
    work: Option<Work>,
}

struct Work {
    size: FrameSize,
    input: Option<Surface>,
    output: Surface,
    engine: Engine,
}

enum Engine {
    Rtx(rtx::Rtx),
    Cnn(Cnn),
}

struct Cnn {
    features: [Surface; 2],
    weights: ID3D11Buffer,
    steps: [ID3D11Buffer; 4],
    shader: [ID3D11ComputeShader; 3],
}

// Each dispatch uses its own immutable control block. One model upload per
// texture set. No downloaded source is executable.
fn constants<T>(device: &ID3D11Device, data: &[T]) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(data) as u32,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        ..Default::default()
    };
    let mut buf = None;
    unsafe {
        device.CreateBuffer(&desc, Some(&init), Some(&mut buf))?;
    }
    created(buf)
}

impl Cnn {
    fn new(device: &ID3D11Device, size: FrameSize) -> Result<Self> {
        let weights = sr::WEIGHTS
            .get()
            .ok_or_else(|| invalid("SR model unavailable"))?;
        let feature = || Surface::with_format(device, size, DXGI_FORMAT_R16G16B16A16_FLOAT);
        let step = |i| constants(device, &[size.width as u32, size.height as u32, i, 0]);
        let kernel = |name| compile_entry(device, include_bytes!("upscale.hlsl"), name);
        Ok(Self {
            features: [feature()?, feature()?],
            weights: constants(device, weights)?,
            steps: [step(0)?, step(37)?, step(110)?, step(183)?],
            shader: [
                kernel(s!("srInput"))?,
                kernel(s!("srHidden"))?,
                kernel(s!("srOutput"))?,
            ],
        })
    }

    fn run(
        &self,
        gpu: &GpuShutter,
        size: FrameSize,
        input: &Surface,
        output: &Surface,
    ) -> Result<()> {
        let c = &gpu.context;
        let [a, b] = &self.features;
        // Texture views never alias a writable view in the same dispatch.
        unsafe {
            for (stage, (program, prev, target)) in [
                (0, None, a),
                (1, Some(a), b),
                (1, Some(b), a),
                (2, Some(a), output),
            ]
            .into_iter()
            .enumerate()
            {
                c.CSSetConstantBuffers(
                    0,
                    Some(&[Some(self.weights.clone()), Some(self.steps[stage].clone())]),
                );
                c.CSSetShader(&self.shader[program], None);
                c.CSSetShaderResources(
                    0,
                    Some(&[Some(input.srv.clone()), prev.map(|s| s.srv.clone())]),
                );
                let slot = u32::from(stage == 3);
                c.CSSetUnorderedAccessViews(slot, 1, Some(&Some(target.uav.clone())), None);
                c.Dispatch(
                    (size.width as u32).div_ceil(8),
                    (size.height as u32).div_ceil(8),
                    1,
                );
                c.CSSetUnorderedAccessViews(slot, 1, Some(&None), None);
                c.CSSetShaderResources(0, Some(&[None, None]));
            }
            c.CSSetConstantBuffers(0, Some(&[None, None]));
        }
        gpu.check_device()
    }
}

// The guard covers all four convolution radii and the subsequent bilinear
// lookup. Bucket to fixed sizes so a pan never reallocates the scratch views.
fn region(start: f32, step: f32, pixels: f32, bound: usize, block: usize) -> (usize, usize) {
    let end = (start + step * pixels).min(bound as f32);
    let a = (start.floor() as usize).saturating_sub(10);
    let b = (end.ceil() as usize).saturating_add(10).min(bound);
    let n = b
        .saturating_sub(a)
        .max(64)
        .next_multiple_of(block)
        .min(bound);
    (a.min(bound - n), n)
}

impl Upscale {
    pub(super) fn mode(&mut self, requested: bool, automatic: bool, active: bool) {
        if !requested || self.auto != automatic {
            self.work = None;
            self.rtx_rejected = false;
            self.disabled = false;
        }
        self.auto = automatic;
        self.enabled = requested && active;
    }

    fn allocate(&mut self, gpu: &GpuShutter, full: FrameSize, size: FrameSize) -> Result<Work> {
        let device = &gpu.device;
        // FrameSize's 8MP limit applies to actual output frames. This texture
        // is a private 2x intermediate, never a frame from a media decoder.
        let doubled = FrameSize {
            width: size.width * 2,
            height: size.height * 2,
        };
        let pixels = (size.width * size.height) as u64;
        if doubled.edge() > 16384 || pixels > 8_388_608 {
            return Err(invalid("SR extent"));
        }
        canvas::check_budget(gpu, pixels * 38 + (64 << 20))?;
        let input = if full == size {
            None
        } else {
            Some(Surface::new(device, size)?)
        };
        let output = Surface::new(device, doubled)?;
        let candidate = self.auto
            && !self.rtx_rejected
            && size.edge() <= 2048
            && size.width.min(size.height) <= 1152
            && size.width.min(size.height) >= 64
            && size.width % 2 == 0
            && size.height % 2 == 0;
        let engine = if candidate {
            match rtx::Rtx::new(device, &gpu.context, size) {
                Ok(rtx) => Engine::Rtx(rtx),
                Err(_) => {
                    self.rtx_rejected = true;
                    Engine::Cnn(Cnn::new(device, size)?)
                }
            }
        } else {
            Engine::Cnn(Cnn::new(device, size)?)
        };
        Ok(Work {
            size,
            input,
            output,
            engine,
        })
    }

    fn run(
        &mut self,
        gpu: &GpuShutter,
        source: &Surface,
        full: FrameSize,
        size: FrameSize,
        x: usize,
        y: usize,
    ) -> Result<()> {
        if self
            .work
            .as_ref()
            .is_none_or(|w| w.size != size || w.input.is_some() != (full != size))
        {
            self.work = None;
            self.work = Some(self.allocate(gpu, full, size)?);
        }
        let w = self.work.as_mut().unwrap();
        let input = if let Some(input) = &w.input {
            let rect = D3D11_BOX {
                left: x as u32,
                top: y as u32,
                right: (x + size.width) as u32,
                bottom: (y + size.height) as u32,
                front: 0,
                back: 1,
            };
            unsafe {
                gpu.context.CopySubresourceRegion(
                    &input.image,
                    0,
                    0,
                    0,
                    0,
                    &source.image,
                    0,
                    Some(&rect),
                )
            };
            input
        } else {
            source
        };
        if let Engine::Rtx(rtx) = &mut w.engine {
            if rtx.upscale(input, &w.output).is_ok() {
                sr::report(2);
                return Ok(());
            }
            self.rtx_rejected = true;
            w.engine = Engine::Cnn(Cnn::new(&gpu.device, size)?);
        }
        if let Engine::Cnn(cnn) = &w.engine {
            cnn.run(gpu, size, input, &w.output)?;
            sr::report(if self.auto { 3 } else { 1 });
        }
        Ok(())
    }

    pub(super) fn resolve<'a>(
        &'a mut self,
        gpu: &GpuShutter,
        source: &Surface,
        full: FrameSize,
        viewport: [f32; 2],
        origin: [f32; 2],
        step: [f32; 2],
    ) -> Option<(&'a Surface, [f32; 4])> {
        if !self.enabled || self.disabled || !sr::ready() || step[0].max(step[1]) >= 0.995 {
            return None;
        }
        let (x, width) = region(origin[0], step[0], viewport[0], full.width, 128);
        let (y, height) = region(origin[1], step[1], viewport[1], full.height, 64);
        let size = FrameSize::new(width, height).ok()?;
        if let Err(e) = self.run(gpu, source, full, size, x, y) {
            self.work = None;
            self.disabled = true;
            sr::report(4);
            eprintln!("Super resolution unavailable, retaining original pixels: {e}");
            return None;
        }
        Some((
            &self.work.as_ref()?.output,
            [x as f32, y as f32, 2. * width as f32, 2. * height as f32],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bgra, Border, CameraPose, CanvasStyle, Fill, GpuCanvas, Rect};
    #[test]
    #[ignore = "requires isolated MIO_SR_FIXTURE and a D3D11 device"]
    fn sr_gpu_zoom_is_resident_and_bypass_is_exact() -> Result<()> {
        let data = std::fs::read(std::env::var_os("MIO_SR_FIXTURE").unwrap()).unwrap();
        sr::install_verified(&data).unwrap();
        let mut canvas = GpuCanvas::new(FrameSize::new(640, 360)?)?;
        canvas.set_backdrop(
            CanvasStyle {
                frame: Rect::from_xywh(0., 0., 640., 360.),
                crop: Rect::from_xywh(0., 0., 1., 1.),
                fill: Fill::Solid,
                base: [0; 4],
                accent: [0; 4],
                radius: 0.,
                strength: 0.,
                physical: false,
                angle: 0.,
                softness: 1.,
                length: 0.,
                border: Border {
                    width: 0.,
                    color: [0; 4],
                },
            },
            None,
        )?;
        let mut src = [32, 32, 32, 255u8].repeat(640 * 360);
        for y in 120..240 {
            for x in 220..420 {
                if (x + y / 2) % 14 < 2 || y % 14 == 3 {
                    let i = (y * 640 + x) * 4;
                    src[i..i + 3].fill(245);
                }
            }
        }
        if let Some(path) = std::env::var_os("MIO_SR_PIXELS") {
            src = std::fs::read(path).unwrap();
            assert_eq!(src.len(), 640 * 360 * 4);
        }
        canvas.upload_bgra(Bgra {
            width: 640,
            height: 360,
            pitch: 2560,
            pixels: &src,
        })?;
        let pose = CameraPose {
            scale: 2.,
            offset: [-0.5, -0.5],
        };
        let mut render = |enabled, auto, active, p| -> Result<Vec<u8>> {
            canvas.set_sr_mode(enabled, auto, active);
            canvas.compose_resident(p, &[])?;
            let mut out = vec![0; src.len()];
            canvas.read_bgra(&mut out, 2560)?;
            Ok(out)
        };
        let original = render(false, false, false, pose)?;
        let enhanced = render(true, false, true, pose)?;
        assert_eq!(sr::engine(), "generic");
        assert_ne!(original, enhanced);
        assert_eq!(&original[..64], &enhanced[..64]);
        assert_eq!(render(true, false, false, pose)?, original);
        assert_eq!(
            render(
                true,
                false,
                true,
                CameraPose {
                    scale: 1.,
                    offset: [0., 0.]
                }
            )?,
            src
        );
        let auto = render(true, true, true, pose)?;
        eprintln!("Automatic SR backend: {}", sr::engine());
        assert_ne!(auto, original);
        assert_eq!(render(false, false, true, pose)?, original);
        assert_eq!(canvas.gpu().transfers().frame_uploads, 1);
        if let Some(dir) = std::env::var_os("MIO_SR_PROOF") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::write(dir.join("plain.bgra"), original).unwrap();
            std::fs::write(dir.join("cnn.bgra"), enhanced).unwrap();
        }
        Ok(())
    }
}
