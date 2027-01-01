use crate::optics::Spot;
use mio_gpu::{Aperture, FrameSize, GpuCanvas};
/// Alpha-only content. Cache one mask on the device, independently of video,
/// so pauses, fixed spotlights and unrelated edits need no further upload.
#[derive(Default)]
pub(super) struct Mask {
    last: Option<Spot>,
    alpha: Vec<u8>,
    pixels: Vec<u8>,
}
impl Mask {
    pub fn apply(&mut self, gpu: &mut GpuCanvas, size: FrameSize, a: Spot) -> Result<(), String> {
        if a.alpha == 0 {
            return Ok(());
        }
        if !a.rect && a.feather > 0. {
            return gpu
                .spotlight(Aperture {
                    center: a.center,
                    radii: a.radii,
                    feather: a.feather,
                    alpha: a.alpha,
                })
                .map_err(|e| e.to_string());
        }
        let (width, height) = (size.width(), size.height());
        let changed = self.last != Some(a);
        if changed {
            self.pixels.resize(width * height * 4, 0);
            self.pixels.fill(0);
            let mut canvas = mio_skia::Canvas::new(&mut self.pixels, width, height)?;
            let [x, y] = a.center;
            let [rx, ry] = a.radii;
            let bounds = [x - rx, y - ry, x + rx, y + ry];
            let r = rx.min(ry);
            let sigma = if a.rect { r * a.feather * 0.45 } else { 0. };
            canvas.paint([0, 0, 0, a.alpha], 0., sigma)?;
            if a.rect {
                canvas.contour(bounds, r * 0.28, 0., true)?
            } else {
                canvas.oval(bounds, true)?
            }
            drop(canvas);
            // Skia A8 and premultiplied BGRA round differently for black
            // opacity and blur. Pack only after applying the original paint.
            let pitch = width.div_ceil(4).max(2) * 4;
            self.alpha.resize(pitch * height, 0);
            for (src, dst) in self
                .pixels
                .chunks_exact(width * 4)
                .zip(self.alpha.chunks_exact_mut(pitch))
            {
                for (pixel, output) in src.chunks_exact(4).zip(dst) {
                    *output = pixel[3];
                }
            }
        }
        gpu.spotlight_mask(changed.then_some(self.alpha.as_slice()))
            .map_err(|e| e.to_string())?;
        self.last = Some(a);
        Ok(())
    }
}

pub(super) fn circle(
    pixels: &mut [u8],
    w: usize,
    [clip_w, clip_h]: [usize; 2],
    center: [f32; 2],
    r: f32,
) -> Result<(), String> {
    let mut c = mio_skia::Canvas::alpha(pixels, w, clip_h)?;
    c.clip([0., 0., clip_w as f32, clip_h as f32]);
    c.paint([255; 4], 0., 0.)?;
    c.circle(center, r);
    Ok(())
}
