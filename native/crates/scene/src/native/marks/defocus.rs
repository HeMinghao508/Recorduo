//! Draw at physical scale before application of the original animated
//! opacity. Include the outside of the viewport in the convolution halo.
use super::*;
use mio_gpu::{Placement, Stamp};
impl Track {
    pub(super) fn animate(
        &mut self,
        gpu: &mut GpuCanvas,
        items: &[Mark],
        size: FrameSize,
        pose: CameraPose,
        unit: f32,
        offset: [f32; 2],
    ) -> Result<(), String> {
        let scale = unit * pose.scale;
        let (width, height) = (size.width() as f32, size.height() as f32);
        for m in items {
            let sigma = m.motion.blur * m.motion.scale * scale;
            let a = m.region;
            let edge = (3. * sigma).ceil() + 4.;
            let left = (a.left * scale + offset[0] - 3.).floor().max(-edge);
            let top = (a.top * scale + offset[1] - 3.).floor().max(-edge);
            let right = (a.right * scale + offset[0] + 3.).ceil().min(width + edge);
            let bottom = (a.bottom * scale + offset[1] + 3.)
                .ceil()
                .min(height + edge);
            if right <= left || bottom <= top {
                continue;
            }
            let w = ((right - left) as usize).next_multiple_of(64);
            let h = ((bottom - top) as usize).next_multiple_of(64);
            if m.motion.opacity == 1. {
                self.lights.stamp(gpu, m, &mut self.text, scale, offset)?;
            }
            let mask = self.raster.animate_ink(gpu, w, h, |c| {
                c.translate(-left, -top);
                c.translate(offset[0], offset[1]);
                c.scale(pose.scale, pose.scale);
                c.scale(unit, unit);
                if m.motion.opacity < 1. {
                    let r = m.box_rect;
                    c.translate(x(r), y(r));
                    c.scale(m.motion.scale, m.motion.scale);
                    c.translate(-x(r), -y(r));
                    c.clip(corners(m.region));
                }
                m.shape.draw(c, m.box_rect, m.color, &mut self.text)
            })?;

            if m.motion.opacity < 1. {
                let r = m.box_rect;
                let origin = [
                    offset[0] - left + scale * x(r) * (1. - m.motion.scale),
                    offset[1] - top + scale * y(r) * (1. - m.motion.scale),
                ];
                self.lights.backlight(
                    gpu,
                    mask,
                    m,
                    &mut self.text,
                    scale * m.motion.scale,
                    origin,
                )?;
                gpu.defocus_mask(mask, if m.motion.blur < 0.05 { 0. } else { sigma })
                    .map_err(|e| e.to_string())?;
            }
            let output = Placement {
                rect: Rect::from_xywh(0., 0., w as f32, h as f32),
                center: [left, top],
                angle: 0.,
                axes: [1., 1.],
                scale: [1., 1.],
                taps: 1,
                opacity: (m.motion.opacity * 255.).round_ties_even() / 255.,
            };
            gpu.stamp(
                mask,
                &[Stamp {
                    output,
                    strip: None,
                }],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn compare_physical_defocus() {
    use mio_gpu::{Bgra, Border, CanvasStyle, Fill};
    let base = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let root = std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let rows: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(root.join("marks.json")).unwrap()).unwrap();
    let mut data = rows[0]["model"].clone();
    data["Annotations"] = serde_json::json!([{"Kind":"arrow","Start":0.,"End":2.1,"X":0.5,"Y":0.5,"Width":0.25,"Height":0.18,"Size":2.0},{"Kind":"rect","Start":1.6,"End":2.8,"X":0.5,"Y":0.5,"Width":0.25,"Height":0.18,"Size":2.0}]);
    let model = Model::parse(data).unwrap();
    let (w, h) = (3840, 2160);
    let size = FrameSize::new(w, h).unwrap();
    let mut gpu = GpuCanvas::new(size).unwrap();
    let style = CanvasStyle {
        frame: Rect::from_xywh(0., 0., w as f32, h as f32),
        crop: Rect::from_xywh(0., 0., 1., 1.),
        fill: Fill::Solid,
        base: [255; 4],
        accent: [255; 4],
        radius: 0.,
        strength: 0.,
        physical: false,
        angle: 0.,
        softness: 0.,
        length: 0.,
        border: Border {
            color: [0; 4],
            width: 0.,
        },
    };
    gpu.set_backdrop(style, None).unwrap();
    let grey = [128, 91, 38, 255].repeat(64 * 64);
    gpu.upload_bgra(Bgra {
        pixels: &grey,
        width: 64,
        height: 64,
        pitch: 256,
    })
    .unwrap();
    let mut old = Track {
        reference: true,
        ..Default::default()
    };
    let mut new = Track::default();
    let mut a = vec![0; w * h * 4];
    let mut b = a.clone();
    let mut worst = 0;
    let mut dense = Track::default();
    dense.raster.force_dense = true;
    let mut baseline = vec![0; w * h * 4];
    let mut verified = 0;
    for i in [
        1, 2, 4, 7, 9, 10, 11, 12, 13, 14, 97, 98, 100, 102, 104, 106, 108, 109, 110, 113, 116,
        120, 123, 125, 157, 159, 161, 165, 167,
    ] {
        let t = i as f64 / 60.;
        let active = if i < 97 {
            &[0][..]
        } else if i < 126 {
            &[0, 1][..]
        } else {
            &[1][..]
        };
        let s = if i <= 14 { 1.23 } else { 2.1 };
        let pose = CameraPose {
            scale: s,
            offset: [(1. - s) * 0.5, (1. - s) * 0.5],
        };
        let mut stats = [0.; 2];
        for (k, (track, out)) in [(&mut old, &mut a), (&mut new, &mut b)]
            .into_iter()
            .enumerate()
        {
            gpu.compose_resident(pose, &[]).unwrap();
            let now = std::time::Instant::now();
            track.draw(&mut gpu, &model, active, t, size, pose).unwrap();
            stats[k] = now.elapsed().as_secs_f64() * 1000.;
            gpu.read_bgra(out, w * 4).unwrap();
        }
        gpu.compose_resident(pose, &[]).unwrap();
        dense.draw(&mut gpu, &model, active, t, size, pose).unwrap();
        gpu.read_bgra(&mut baseline, w * 4).unwrap();
        assert!(
            b == baseline,
            "tile upload changed frame {i} at {:?}",
            b.iter().zip(&baseline).position(|(x, y)| x != y)
        );
        verified += b.len();
        let mut peak = 0;
        let mut changed = 0;
        let mut sum = 0;
        for (&x, &y) in a.iter().zip(&b) {
            let d = x.abs_diff(y);
            peak = peak.max(d);
            sum += d as u64;
            changed += (d > 2) as usize;
        }
        worst = worst.max(peak);
        println!(
            "frame {i} max {peak} distinct>2 {changed} sum {sum} time {:.2?}",
            stats
        );
    }
    assert!(new.raster.unpacked > 0);
    println!(
        "{} tiled masks, {verified} matching BGRA bytes",
        new.raster.unpacked
    );
    assert!(worst <= 3, "peak {worst}");
}

#[cfg(test)]
#[test]
fn sample_small_gaussian() {
    let base = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    for sigma in [
        0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.75, 0.9, 1.0, 1.15, 1.25, 1.5, 1.6, 1.8, 1.99, 2.00,
        2.01, 2.10, 2.2, 2.5,
    ] {
        let mut plane = vec![0; 64 * 64 * 4];
        let mut c = Canvas::new(&mut plane, 64, 64).unwrap();
        let state = c.save();
        c.paint([255; 4], 0., 0.).unwrap();
        c.blur_layer(sigma, sigma).unwrap();
        c.rounded([32., 0., 33., 64.], 0.);
        c.restore(state);
        drop(c);
        let measured = (0..8)
            .map(|k| plane[4 * (32 + 32 * 64 + k)])
            .collect::<Vec<_>>();
        let expected = match (sigma * 1.879971 + 0.5) as usize {
            0 | 1 => [255, 0, 0, 0, 0, 0, 0, 0],
            2 => [85, 64, 21, 0, 0, 0, 0, 0],
            3 => [66, 57, 28, 9, 0, 0, 0, 0],
            4 => [45, 41, 32, 19, 10, 3, 0, 0],
            5 => [39, 37, 31, 20, 12, 6, 2, 0],
            _ => unreachable!(),
        };
        assert_eq!(measured, expected, "sigma {sigma}");
    }
}
