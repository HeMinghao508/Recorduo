//! Coverage uses the original antialiaser. The video and backdrop never
//! leave the GPU. Keep only the bent ends and one texel of each straight span.
use super::*;
use mio_skia::{Canvas, Contour};

#[derive(PartialEq, Clone, Copy)]
struct Key {
    area: Rect,
    radius: f32,
    stroke: f32,
    pose: CameraPose,
}
#[derive(Default)]
pub(super) struct Edges {
    last: [Option<Key>; 2],
    raster: Raster,
    forecast: Option<forecast::Forecast>,
}
mod forecast;
#[derive(Default)]
struct Raster {
    planes: Vec<u8>,
    rgba: Vec<u8>,
}

#[derive(Debug)]
struct Axis {
    start: usize,
    size: usize,
    sample: usize,
    skip: usize,
}
impl Axis {
    fn new(low: f32, high: f32, corner: f32, thickness: f32, limit: usize) -> Self {
        let start = (low - thickness - 2.).floor().max(0.) as usize;
        let end = ((high + thickness + 2.).ceil().max(0.) as usize).min(limit);
        let n = end.saturating_sub(start);
        let sample = (((low + corner + thickness + 3.).ceil() as usize).saturating_sub(start))
            .min(n.saturating_sub(1));
        let upper = (((high - corner - thickness - 3.).floor() as usize).saturating_sub(start))
            .min(n.saturating_sub(1));
        let skip = upper.saturating_sub(sample);
        Self {
            start,
            size: n - skip,
            sample,
            skip,
        }
    }
}

impl Edges {
    pub(super) fn frame(
        &mut self,
        gpu: &mut GpuCanvas,
        size: FrameSize,
        pose: CameraPose,
        area: Rect,
        style: &Look,
    ) -> Result<(), String> {
        let unit = size.width().min(size.height()) as f32 / 1080.;
        let stroke = if style.border && style.border_opacity > 0. {
            style.border_width * 2. * unit
        } else {
            0.
        };
        let radius = (style.radius.max(0.) * unit)
            .min((area.right - area.left).min(area.bottom - area.top) * 0.5 / 1.62);
        self.ensure(
            gpu,
            size,
            false,
            Key {
                area,
                radius,
                stroke,
                pose,
            },
        )
    }

    pub(super) fn ring(
        &mut self,
        gpu: &mut GpuCanvas,
        size: FrameSize,
        pose: CameraPose,
        area: Rect,
        frame: Rect,
    ) -> Result<(), String> {
        let area = Rect {
            left: area.left.max(frame.left),
            right: area.right.min(frame.right),
            top: area.top.max(frame.top),
            bottom: area.bottom.min(frame.bottom),
        };
        if area.left >= area.right || area.top >= area.bottom {
            return Ok(());
        }
        let radius = (area.right - area.left).min(area.bottom - area.top) * 0.5;
        let stroke = 2. * size.width().min(size.height()) as f32 / 1080.;
        self.ensure(
            gpu,
            size,
            true,
            Key {
                area,
                radius,
                stroke,
                pose,
            },
        )
    }

    fn ensure(
        &mut self,
        gpu: &mut GpuCanvas,
        size: FrameSize,
        ring: bool,
        key: Key,
    ) -> Result<(), String> {
        let parent = self.last[0];
        if !ring && parent != Some(key) {
            self.last[1] = None;
        }
        let slot = &mut self.last[ring as usize];
        if *slot == Some(key) {
            return Ok(());
        }
        let prepared = if ring {
            None
        } else {
            self.forecast.as_mut().and_then(|f| f.obtain(key))
        };
        let (axes, rgba) = if let Some((axes, data)) = prepared {
            (axes, data)
        } else {
            (
                self.raster.draw(size, ring, key, parent)?,
                self.raster.rgba.as_slice(),
            )
        };
        if let Some((x, y)) = axes {
            gpu.set_coverage(
                ring,
                [x.start, y.start],
                [x.sample, y.sample, x.skip, y.skip],
                Bgra {
                    width: x.size,
                    height: y.size,
                    pitch: x.size * 4,
                    pixels: rgba,
                },
            )
            .map_err(|e| e.to_string())?;
        } else {
            gpu.clear_coverage(ring)
        }
        *slot = Some(key);
        Ok(())
    }
    pub fn forecast(&mut self, size: FrameSize, pose: CameraPose) {
        if size.width() < 1920 || size.width() * size.height() > 16_777_216 {
            return;
        }
        let Some(current) = self.last[0] else { return };
        if pose == current.pose {
            return;
        }
        let next = Key { pose, ..current };
        if self.forecast.is_none() {
            self.forecast = forecast::Forecast::new()
        }
        if let Some(f) = &mut self.forecast {
            f.start(size, next)
        }
    }
}
impl Raster {
    fn draw(
        &mut self,
        size: FrameSize,
        ring: bool,
        key: Key,
        parent: Option<Key>,
    ) -> Result<Option<(Axis, Axis)>, String> {
        let Key {
            area,
            radius,
            stroke,
            pose,
        } = key;
        let (w, h) = (size.width(), size.height());
        let z = pose.scale;
        let center = [pose.offset[0] * w as f32, pose.offset[1] * h as f32];
        let d = (1.62 * radius).min((area.right - area.left).min(area.bottom - area.top) * 0.5) * z;
        let thick = stroke * z * 0.5;
        let (l, t, r, b) = (
            area.left * z + center[0],
            area.top * z + center[1],
            area.right * z + center[0],
            area.bottom * z + center[1],
        );
        let inside = l + d + thick <= 0.
            && t + d + thick <= 0.
            && r - d - thick >= w as f32
            && b - d - thick >= h as f32;
        let x = Axis::new(l, r, d, thick, w);

        let y = Axis::new(t, b, d, thick, h);
        if inside || x.size == 0 || y.size == 0 {
            return Ok(None);
        }
        // Clipping or translating the lower contour before rasterization
        // changes cubic subdivision. Preserve the complete device transform
        // on an A8 plane. Only the tight end caps are packed and uploaded.
        let rect = [area.left, area.top, area.right, area.bottom];
        let path = Contour::contour(rect, radius, 0., false)?;
        self.planes.resize(w * h, 0);
        self.rgba.resize(x.size * y.size * 4, 0);
        self.rgba.fill(0);
        for i in 0..=usize::from(stroke > 0.) {
            self.planes.fill(0);
            {
                let mut c = Canvas::alpha(&mut self.planes, w, h)?;
                c.translate(center[0], center[1]);
                c.scale(z, z);
                if ring
                    && let Some(p) = parent
                    && (p.radius > 0. || p.stroke > 0.)
                {
                    let a = p.area;
                    let contour =
                        Contour::contour([a.left, a.top, a.right, a.bottom], p.radius, 0., false)?;
                    c.clip_path(&contour);
                }
                if i == 0 || !ring {
                    c.clip_path(&path);
                }
                if i == 0 {
                    c.paint([255; 4], 0., 0.)?;
                    let pad = 3. / z;
                    c.rounded(
                        [rect[0] - pad, rect[1] - pad, rect[2] + pad, rect[3] + pad],
                        0.,
                    );
                } else {
                    c.paint([255; 4], stroke, 0.)?;
                    if ring {
                        c.round_pen();
                    }
                    c.path(&path);
                }
            }
            for (k, dst) in self.rgba.chunks_exact_mut(x.size * 4).enumerate() {
                let line = y.start + k + if k > y.sample { y.skip } else { 0 };
                let row = &self.planes[line * w..(line + 1) * w];
                for (j, p) in dst.chunks_exact_mut(4).enumerate() {
                    let column = x.start + j + if j > x.sample { x.skip } else { 0 };
                    p[i] = row[column];
                }
            }
        }
        // Start of each uniform AA run, used by Skia for the first
        // inverse transform of a scanline before fixed-point stepping.
        // Skia keeps a separate run when the edge enters a pixel during
        // the scanline, even if the 8-bit coverage rounds to opaque.
        let edge: Vec<_> = self
            .rgba
            .chunks_exact(x.size * 4)
            .map(|row| {
                row.chunks_exact(4)
                    .take(x.sample + 1)
                    .map(|p| (255 - p[0]) as i32)
                    .sum::<i32>()
            })
            .collect();
        for (k, row) in self.rgba.chunks_exact_mut(x.size * 4).enumerate() {
            let slope =
                edge[k.saturating_sub(1)].abs_diff(edge[(k + 1).min(y.size - 1)]) as f32 / 2.;
            let threshold = if slope > 255. {
                255. - 32512.5 / slope
            } else {
                slope / 2.
            };
            // The antialiasing raster uses fractional edge coordinates. A
            // one-64th pixel uncertainty spans up to four coverage levels,
            // shrinking with the crossing interval on a nearly flat arc.
            let quant = (255. / 64.) * (510. / slope.max(1.)).min(1.);
            let mut split = false;
            let mut first = 0;
            let mut last = 0;
            for (j, p) in row.chunks_exact_mut(4).enumerate() {
                if j == 0 || p[0] != last || split {
                    split = j > 0
                        && j < x.sample
                        && p[0] == 255
                        && slope > 0.
                        && last < 255
                        && (last as f32) < threshold + quant
                        && radius > 0.;
                    first = x.start + j + if j > x.sample { x.skip } else { 0 };
                    last = p[0];
                }
                p[2] = first as u8;
                p[3] = (first >> 8) as u8;
            }
        }
        Ok(Some((x, y)))
    }
}
