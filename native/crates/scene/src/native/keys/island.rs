use super::{
    Chord, Layout, Raster, Track,
    raster::{scaled, union},
    smooth, unit,
};
use mio_gpu::{FrameSize, GpuCanvas, Rect};
use mio_skia::Canvas;

fn spring(time: f64) -> f32 {
    const DECAY: f64 = 8. / 0.710;
    const OMEGA: f64 = 13.37;
    let phase = OMEGA * time;
    (1. - (-DECAY * time).exp() * (phase.cos() + DECAY / OMEGA * phase.sin())) as f32
}
#[derive(Debug, Clone, Copy)]
pub(super) struct Pose {
    pub x: f32,
    pub y: f32,
    pub sx: f32,
    pub sy: f32,
    pub size: f32,
    pub alpha: f32,
}
impl Pose {
    fn bounds(&self, pad: f32) -> Rect {
        let x = (self.size * 0.5 + pad) * self.sx;
        let y = (34. + pad) * self.sy;
        Rect {
            left: self.x - x,
            right: self.x + x,
            top: self.y - y,
            bottom: self.y + y,
        }
    }
}

impl Track {
    pub(super) fn pose(&self, i: usize, time: f64, l: &Layout<'_>) -> Pose {
        let key = &self.chords[i];
        let exit = smooth((time - key.time - self.style.hold as f64) / 0.5);
        let reveal = spring(time - key.began) * (1. - exit);
        let width = |k: &Chord| (103. + self.font.width(&k.label)).max(160.);
        let mut size = width(key);
        let mut press = 0.;
        for n in (0..=i).rev() {
            let chord = &self.chords[n];
            let t = time - chord.time;
            if chord.time < key.began || t >= 1.2 {
                break;
            }
            let last = if n > 0 && self.chords[n - 1].time >= key.began {
                width(&self.chords[n - 1])
            } else {
                160.
            };
            size -= (width(chord) - last) * (1. - spring(t));
            press += 1.96 * (-7.04 * t).exp() * (16.14 * t).sin();
        }
        size = size.max(160.);
        let squash = 0.257 * press.tanh() as f32;
        let scale = (l.scale * 1.35).min(l.width * 0.78 / size);
        let x = match l.position {
            "left" => (38. + size * 0.5) * scale,
            "right" => l.width - (38. + size * 0.5) * scale,
            _ => l.width * 0.5,
        };
        let sy = scale * reveal * (1. + squash);
        let lift = 12. * scale * (1. - reveal);
        let y = if l.position == "top"
            && let Some(top) = self.style.island_top_margin
        {
            let half = if self.style.island_stroke { 34.8 } else { 34. };
            (top + half * scale - lift).max(half * sy)
        } else {
            l.y - lift
        };
        Pose {
            x,
            y,
            sx: scale * reveal * (1. - squash * 0.55),
            sy,
            size,
            alpha: unit(reveal as f64),
        }
    }
    fn paint(&self, c: &mut Canvas<'_>, i: usize, time: f64, p: Pose) -> Result<(), String> {
        if p.alpha < 0.002 {
            return Ok(());
        }
        let key = &self.chords[i];
        let age = time - key.time;
        let half = p.size * 0.5;
        let a = p.alpha;
        c.translate(p.x, p.y);
        c.scale(p.sx, p.sy);
        let box_rect = [-half, -34., half, 34.];
        c.paint([0, 0, 0, (86. * a) as u8], 0., 9.)?;
        c.rounded([-half, -28., half, 40.], 34.);
        c.paint([0, 0, 0, (255. * a).round_ties_even() as u8], 0., 0.)?;
        c.rounded(box_rect, 34.);
        if self.style.island_stroke {
            let mut ink = super::super::color(&self.style.island_color, [60, 57, 57, 255]);
            ink[3] = (255. * a) as u8;
            c.paint(ink, 1.6, 0.)?;
            c.rounded(box_rect, 34.);
        }
        let saved = c.save();
        c.translate(-half + 26., -11.);
        let ink = [255, 255, 255, (209. * a) as u8];
        c.paint(ink, 2., 0.)?;
        c.rounded([0., 0., 34., 22.], 4.);
        c.paint(ink, 0., 0.)?;
        for n in 0..10 {
            c.circle([6. + (n % 5) as f32 * 5.5, 6. + (n / 5) as f32 * 5.], 1.4);
        }
        c.rounded([9., 15., 25., 17.3], 1.);
        c.restore(saved);
        c.clip([-half + 66., -33., half - 12., 33.]);
        c.translate(20., 0.);
        let blend = smooth(age / 0.21);
        if age < 0.21 && key.began < key.time {
            self.text(
                c,
                &self.chords[i - 1].label,
                12. - blend * 14.,
                255,
                (1. - blend) * a,
                blend * 9.,
            )?;
        }
        self.text(
            c,
            &key.label,
            12. + (1. - blend) * 14.,
            255,
            blend * a,
            (1. - blend) * 9.,
        )
    }
    pub(super) fn island(
        &self,
        pixels: &mut Vec<u8>,
        i: usize,
        time: f64,
        size: FrameSize,
        l: &Layout<'_>,
        suppress: bool,
    ) -> Result<Option<Layer>, String> {
        const EXPOSURE: f64 = 0.030;
        const PAD: f32 = 28.;
        let key = &self.chords[i];
        if time >= key.time + self.style.hold as f64 + 0.5 + EXPOSURE {
            return Ok(None);
        }
        let current = self.pose(i, time, l);
        let start = (time - EXPOSURE).max(key.began);
        let first = self.index(start).unwrap_or(0);
        let previous = self.pose(first, start, l);
        let a = previous.bounds(0.);
        let b = current.bounds(0.);
        let distance = (a.left - b.left)
            .abs()
            .max((a.right - b.right).abs())
            .max((a.top - b.top).abs())
            .max((a.bottom - b.bottom).abs());
        if suppress || distance < 0.45 {
            if current.alpha < 0.002 {
                return Ok(None);
            }
            let Some((x, y, w, h)) = raster::extent(scaled(current.bounds(48.), l.u), size) else {
                return Ok(None);
            };
            raster::paint(pixels, w, h, |c| {
                c.translate(-x, -y);
                c.scale(l.u, l.u);
                self.paint(c, i, time, current)
            })?;
            return Ok(Some(Layer {
                w,
                h,
                target: Target::Still(raster::placement(x, y, w, h)),
            }));
        }
        let mid = (start + time) * 0.5;
        let middle = self.index(mid).ok_or("灵动岛快门窗口无起始事件")?;
        let center = self.pose(middle, mid, l);
        let fast = distance >= 8.;
        let density = (center.sx.max(center.sy) * l.u * if fast { 1.25 } else { 1. })
            .clamp(0.3, 3.)
            .min(3072. / (center.size + PAD * 2.));
        let w = (center.size + PAD * 2.) * density;
        let h = (68. + PAD * 2.) * density;
        let width = ((w / 256.).ceil() as usize * 256).min(3328);
        let height = (h / 64.).ceil() as usize * 64;
        raster::paint(pixels, width, height, |c| {
            self.paint(
                c,
                middle,
                mid,
                Pose {
                    x: w * 0.5,
                    y: h * 0.5,
                    sx: density,
                    sy: density,
                    size: center.size,
                    alpha: 1.,
                },
            )
        })?;
        let count = ((distance * 0.7).ceil() as usize).clamp(3, 16);
        let mut index = first;
        let mut samples = [(a, 0.); 16];
        for (n, sample) in samples[..count].iter_mut().enumerate() {
            let at = start + (n as f64 + 0.5) / count as f64 * (time - start);
            while index < i && self.chords[index + 1].time <= at {
                index += 1;
            }
            let p = self.pose(index, at, l);
            let mut r = p.bounds(0.);
            let dx = PAD * p.sx * p.size / center.size;
            let dy = PAD * p.sy;
            r.left -= dx;
            r.right += dx;
            r.top -= dy;
            r.bottom += dy;
            *sample = (scaled(r, l.u), p.alpha);
        }
        let clip = scaled(union(previous.bounds(42.), current.bounds(42.)), l.u);
        Ok(Some(Layer {
            w: width,
            h: height,
            target: Target::Shutter {
                dimensions: [w, h],
                clip,
                samples,
                count,
                fast,
            },
        }))
    }
}

use super::raster;
use mio_gpu::{Placement, Stamp};

pub(super) struct Layer {
    w: usize,
    h: usize,
    target: Target,
}
enum Target {
    Still(Placement),
    Shutter {
        dimensions: [f32; 2],
        clip: Rect,
        samples: [(Rect, f32); 16],
        count: usize,
        fast: bool,
    },
}
impl Layer {
    pub(super) fn submit(self, raster: &mut Raster, gpu: &mut GpuCanvas) -> Result<(), String> {
        let sprite = raster.upload_ready(gpu, self.w, self.h)?;
        match self.target {
            Target::Still(output) => gpu.stamp(
                sprite,
                &[Stamp {
                    output,
                    strip: None,
                }],
            ),
            Target::Shutter {
                dimensions,
                clip,
                samples,
                count,
                fast,
            } => gpu.island(sprite, dimensions, clip, &samples[..count], fast),
        }
        .map_err(|e| e.to_string())
    }
}
