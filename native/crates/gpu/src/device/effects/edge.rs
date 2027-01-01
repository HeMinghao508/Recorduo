//! Lossless per-row encoding of the original clipped Skia circle.
//! A row keeps two non-constant fringes plus four 16-bit x coordinates.
//! Always test the actual coverage bytes. No geometric approximation enters
//! the mask, even on the top and bottom rows or when the center is offscreen.
use super::*;
mod worker;

pub(super) type Raster =
    fn(&mut [u8], usize, [usize; 2], [f32; 2], f32) -> std::result::Result<(), String>;

#[derive(Default)]
struct Rows {
    bounds: Vec<[u16; 4]>,
    bytes: Vec<u8>,
    pitch: usize,
    gate: usize,
}
#[derive(Clone, Copy)]
pub(super) struct Region {
    pub origin: [f32; 2],
    pub clip: [usize; 2],
    local: [f32; 3],
}
impl Region {
    pub fn new(l: &Optic, size: FrameSize) -> Self {
        let [x, y] = l.center;
        let (w, h) = (size.width as f32, size.height as f32);
        let left = (x - l.radius - 2.).floor().clamp(0., w - 2.);
        let top = (y - l.radius - 2.).floor().clamp(0., h - 2.);
        let width = ((x + l.radius + 2.).ceil().clamp(left + 2., w) - left) as usize;
        let height = ((y + l.radius + 2.).ceil().clamp(top + 2., h) - top) as usize;
        Self {
            origin: [left, top],
            clip: [width, height],
            local: [x - left, y - top, l.radius],
        }
    }
    fn request(self, raster: Raster, guarded: bool) -> Request {
        Request { raster, guarded, key: self.local, clip: self.clip }
    }
}
#[derive(Clone, Copy)]
struct Request {
    raster: Raster,
    guarded: bool,
    key: [f32; 3],
    clip: [usize; 2],
}
impl Request {
    fn matches(self, other: Self) -> bool {
        self.key.map(f32::to_bits) == other.key.map(f32::to_bits)
            && self.clip == other.clip
            && self.guarded == other.guarded
            && std::ptr::fn_addr_eq(self.raster, other.raster)
    }
}
#[derive(Default)]
struct Coverage {
    alpha: Vec<u8>,
    rows: Rows,
}
impl Coverage {
    fn draw(&mut self, request: Request) -> std::result::Result<(), String> {
        let Request { raster, key, clip, guarded } = request;
        let [w, h] = clip;
        let stride = w.next_multiple_of(4);
        self.alpha.clear();
        self.alpha.resize(stride * h, 0);
        raster(&mut self.alpha, stride, clip, [key[0], key[1]], key[2])?;
        self.rows.encode(&self.alpha, stride, clip, key[0], guarded);
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct Boundary {
    coverage: Coverage,
    worker: Option<worker::Worker>,
    texture: Option<(FrameSize, Surface)>,
    last: Option<Request>,
}

#[inline]
fn run<const REVERSE: bool>(src: &[u8], value: u8) -> usize {
    let mut s = src;
    let block = [value; 16];
    if REVERSE {
        while let Some((end, rest)) = s.split_last_chunk::<16>() {
            if *end != block {
                break;
            }
            s = rest;
        }
        src.len() - s.len() + s.iter().rev().take_while(|&&v| v == value).count()
    } else {
        while let Some((start, rest)) = s.split_first_chunk::<16>() {
            if *start != block {
                break;
            }
            s = rest;
        }
        src.len() - s.len() + s.iter().take_while(|&&v| v == value).count()
    }
}
impl Rows {
    fn encode(&mut self, src: &[u8], stride: usize, [w, h]: [usize; 2], center: f32, guard: bool) {
        self.bounds.clear();
        let pivot = center.round().clamp(0., w as f32) as usize;
        let mut longest = 0;
        for line in src.chunks_exact(stride).take(h) {
            let line = &line[..w];
            let a = run::<false>(line, 0);
            let d = w - run::<true>(&line[a..], 0);
            let p = pivot.clamp(a, d);
            let b = p - run::<true>(&line[a..p], 255);
            let c = p + run::<false>(&line[p..d], 255);
            self.bounds.push([a, b, c, d].map(|v| v as u16));
            longest = longest.max((b - a) + (d - c));
        }
        // One texel holds four bytes. Keep the privacy bitset disjoint from
        // all fractional coverage, including rows with no opaque interval.
        let head = 8 + longest.next_multiple_of(4);
        self.gate = if guard { head } else { 0 };
        self.pitch = head + if guard { w.div_ceil(32) * 4 } else { 0 };
        self.bytes.resize(self.pitch * h, 0);
        for ((dst, line), &bounds) in self
            .bytes
            .chunks_exact_mut(self.pitch)
            .zip(src.chunks_exact(stride))
            .zip(&self.bounds)
        {
            dst[..8].copy_from_slice(bounds.map(u16::to_le_bytes).as_flattened());
            let [a, b, c, d] = bounds.map(|v| v as usize);
            let middle = 8 + (b - a);
            dst[8..middle].copy_from_slice(&line[a..b]);
            dst[middle..middle + d - c].copy_from_slice(&line[c..d]);
            if guard {
                dst[head..].fill(0);
            }
        }
    }
    fn exclude(&mut self, x0: usize, x1: usize, y0: usize, y1: usize) {
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let left = x0 / 8;
        let right = (x1 - 1) / 8;
        let lead = 255u8 << (x0 & 7);
        let tail = 255u8 >> (7 - ((x1 - 1) & 7));
        for y in y0..y1 {
            let row = &mut self.bytes[y * self.pitch + self.gate..(y + 1) * self.pitch];
            if left == right {
                row[left] |= lead & tail;
            } else {
                row[left] |= lead;
                row[left + 1..right].fill(255);
                row[right] |= tail;
            }
        }
    }
}

impl Boundary {
    pub(super) fn begin(&mut self, raster: Raster, region: Region, guarded: bool) {
        let request = region.request(raster, guarded);
        if self.last.is_some_and(|last| last.matches(request)) {
            return;
        }
        if self.worker.is_none() {
            self.worker = worker::Worker::new();
        }
        if let Some(worker) = &mut self.worker {
            worker.begin(request, &mut self.coverage);
        }
    }
    pub(super) fn upload(
        &mut self,
        gpu: &GpuShutter,
        raster: Raster,
        region: Region,
        lens: &Optic,
        exclusions: Option<Detail<'_>>,
    ) -> Result<u32> {
        let request = region.request(raster, exclusions.is_some());
        if self.last.is_some_and(|last| last.matches(request)) {
            return Ok(0);
        }
        let Region { origin, clip, .. } = region;
        let h = clip[1];
        let result = self.worker.as_mut()
            .and_then(|w| w.take(request, &mut self.coverage));
        result.unwrap_or_else(|| self.coverage.draw(request))
            .map_err(|msg| Error::new(E_FAIL, msg))?;
        if let Some(d) = exclusions {
            // Keep the source-detail projection and the original two-pixel
            // scene-space guard. Never weaken a privacy exclusion at a seam.
            let axis = |p: f32, axis: usize| {
                let scene = p * d.scale + d.offset[axis];
                let screen = lens.center[axis] + (scene - lens.center[axis]) * lens.zoom;
                (screen - origin[axis]).round().clamp(0., clip[axis] as f32) as usize
            };
            for r in d.protected {
                self.coverage.rows.exclude(
                    axis(r.left - 2., 0),
                    axis(r.right + 2., 0),
                    axis(r.top - 2., 1),
                    axis(r.bottom + 2., 1),
                );
            }
        }
        let rows = &self.coverage.rows;
        let width = rows.pitch / 4;
        let old = self.texture.as_ref().map(|(s, _)| *s);
        if old.is_none_or(|s| s.width < width || s.height < h) {
            let gw = width.next_multiple_of(16).max(old.map_or(0, |s| s.width));
            let gh = h.next_multiple_of(64).max(old.map_or(0, |s| s.height));
            let shape = FrameSize::new(gw, gh).or_else(|_| FrameSize::new(width, h))?;
            check_budget(gpu, (shape.width * shape.height * 4) as u64)?;
            self.texture = Some((shape, Surface::new(&gpu.device, shape)?));
        }
        let region = D3D11_BOX {
            right: width as u32,
            bottom: h as u32,
            back: 1,
            ..Default::default()
        };
        // SAFETY: the full live region has rows.pitch * h bytes, and
        // the shader cannot read the allocation's inactive trailing region.
        unsafe {
            gpu.context.UpdateSubresource(
                &self.view().image,
                0,
                Some(&region),
                rows.bytes.as_ptr().cast(),
                rows.pitch as u32,
                0,
            );
            gpu.device.GetDeviceRemovedReason()?;
        }
        self.last = exclusions.is_none().then_some(request);
        Ok(rows.gate as u32)
    }
    pub(super) fn view(&self) -> &Surface {
        &self.texture.as_ref().unwrap().1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_codec_and_guard() {
        let mut rows = Rows::default();
        for w in [2, 7, 8, 13, 16, 17, 97, 511, 2160, 8192] {
            let src = (0..(w * 7))
                .map(|i| {
                    let x = i % w;
                    match i / w {
                        0 => 0,
                        1 => 255,
                        2 => 37,
                        3 | 4 if 6 < x && x < w / 2 => 255,
                        3 | 4 if x < 5 || x > w / 2 + 4 => 0,
                        _ => (i * 213) as u8,
                    }
                })
                .collect::<Vec<_>>();
            for center in [-40., 0., 4., w as f32 * 0.33, w as f32 + 40.] {
                rows.encode(&src, w, [w, 7], center, true);
                rows.exclude(1, w, 2, 3);
                rows.exclude(w / 3, w / 3 + 1, 4, 7);
                for (y, row) in rows.bytes.chunks_exact(rows.pitch).enumerate() {
                    let [a, b, c, d] = std::array::from_fn(|i| {
                        u16::from_le_bytes([row[2 * i], row[2 * i + 1]]) as usize
                    });
                    for x in 0..w {
                        let val = if x < a || x >= d {
                            0
                        } else if x >= b && x < c {
                            255
                        } else {
                            row[8 + x - a - if x >= c { c - b } else { 0 }]
                        };
                        assert_eq!(val, src[y * w + x]);
                        let blocked = row[rows.gate + (x >> 3)] & (1 << (x & 7)) != 0;
                        assert_eq!(blocked, (y == 2 && x >= 1) || (y >= 4 && x == w / 3));
                    }
                }
            }
        }
    }

    #[test]
    fn skia_boundary_roundtrip() -> std::result::Result<(), String> {
        let path = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(path.parent().unwrap())?;
        let mut rows = Rows::default();
        let mut n = 0;
        for (w, h, center, radius) in [
            (2160usize, 2160usize, [1080.125, 1079.75], 1077.375),
            (1407, 1373, [710.2, 702.5], 700.175),
            (91, 719, [-31.25, 382.3], 370.612),
            (967, 29, [493., -398.2], 422.875),
            (123, 41, [82.01, 30.44], 0.445),
            (41, 17, [2.85, 0.42], 50.77),
        ] {
            let stride = w.next_multiple_of(4);
            let mut alpha = vec![0; stride * h];
            let mut canvas = mio_skia::Canvas::alpha(&mut alpha, stride, h)?;
            canvas.clip([0., 0., w as f32, h as f32]);
            canvas.paint([255; 4], 0., 0.)?;
            canvas.circle(center, radius);
            drop(canvas);
            for guard in [false, true] {
                rows.encode(&alpha, stride, [w, h], center[0], guard);
                println!(
                    "A8 {w}x{h} protected={guard} upload bytes {} vs {}",
                    rows.bytes.len(),
                    w * h * 4
                );
                if w == 2160 {
                    assert!(rows.bytes.len() < if guard { w * h / 3 } else { w * h / 12 });
                }
                for (y, row) in rows.bytes.chunks_exact(rows.pitch).enumerate() {
                    let [a, b, c, d] = std::array::from_fn(|i| {
                        u16::from_le_bytes([row[2 * i], row[2 * i + 1]]) as usize
                    });
                    for x in 0..w {
                        let value = if x < a || x >= d {
                            0
                        } else if x >= b && x < c {
                            255
                        } else {
                            row[8 + x - a - if x >= c { c - b } else { 0 }]
                        };
                        assert_eq!(value, alpha[y * stride + x]);
                        n += 1;
                    }
                }
            }
        }
        println!("{n} alpha values exact");
        Ok(())
    }
}
