//! Recorduo's two 1.8 s loaders share the same double-ring motion.
//! Evaluate the supplied SVG/Lottie curves in DIPs so neither GIF needs a frame cache.
use super::*;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows_numerics::Vector2;

const BLUE: u32 = 0x1945d6;
pub(super) const PERIOD: f32 = 1.8;

// Both easing curves use symmetric control points (x,y) and (1-x,1-y).
fn ease(time: f32, x: f32, y: f32) -> f32 {
    let t = time.clamp(0., 1.);
    let cubic = |u: f32, a: f32| {
        u * (3. * a + (1. - 3. * a) * u * (3. - 2. * u))
    };
    let mut u = t;
    for _ in 0..3 {
        u -= (cubic(u, x) - t) / (3. * x + 6. * (1. - 3. * x) * u * (1. - u));
    }
    cubic(u, y)
}

fn motion(seconds: f32) -> [(f32, f32); 2] {
    let t = seconds.rem_euclid(PERIOD) / PERIOD;
    let angle = ease(t, 0.4, 0.25);
    let opening = |peak: f32| ease(1. - (t - peak).abs() / 0.46, 0.37, 0.);
    [
        (-90. + 540. * angle, 73. * opening(0.46)),
        (60. + 600. * angle, 88. * opening(0.54)),
    ]
}

fn rings(b: &Board, x: f32, y: f32, scale: f32, seconds: f32, color: u32) -> windows::core::Result<()> {
    // One stroked path, split each arc in two to handle a completely closed logo.
    let rt = &b.k.rt;
    unsafe {
        let factory = rt.GetFactory()?;
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        for ((radius, offset), (angle, gap)) in [(350.5, 0.5), (223.5, -0.5)].into_iter().zip(motion(seconds)) {
            let r = radius * scale;
            let point = |degrees: f32| {
                let (dy, dx) = degrees.to_radians().sin_cos();
                Vector2 { X: x + offset * scale + dx * r, Y: y + offset * scale + dy * r }
            };
            let start = point(angle + gap);
            sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
            for end in [point(angle + 180.), if gap == 0. { start } else { point(angle - gap) }] {
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: end,
                    size: D2D_SIZE_F { width: r, height: r },
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                    rotationAngle: 0.,
                });
            }
            sink.EndFigure(if gap == 0. { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        }
        sink.Close()?;
        let style = factory.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1., ..Default::default()
        }, None)?;
        let [blue, green, red, _] = color.to_le_bytes();
        let brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F {
            r: red as f32 / 255., g: green as f32 / 255., b: blue as f32 / 255., a: b.opacity
        }, None)?;
        rt.DrawGeometry(&path, &brush, 80. * scale, &style);
    }
    Ok(())
}

pub(super) fn tile(b: &mut Board, r: R, seconds: f32, animate: bool) {
    b.k.surface(r, r.2 * 0.23, Some(BLUE), None, b.opacity);
    if rings(b, r.x(), r.y(), r.2 / 1254., if animate { seconds } else { 0. }, 0xffffff).is_err() {
        b.spinner(r.x(), r.y(), animate, seconds);
    }
    b.more |= animate;
}

pub(super) fn inline(b: &mut Board, x: f32, y: f32, diameter: f32, seconds: f32, animate: bool) {
    if rings(b, x, y, diameter / 781., if animate { seconds } else { 0. }, BLUE).is_err() {
        b.spinner(x, y, animate, seconds);
    }
    b.more |= animate;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loader_native_frames_have_the_supplied_colors_gaps_and_transparency() {
        let raster = Raster::new(800, 400);
        for frame in [0, 15, 30, 45, 60, 75] {
            let seconds = frame as f32 / 50.;
            let pixels = raster.frame(1., false, false, |b| {
                tile(b, R(0., 0., 400., 400.), seconds, true);
                inline(b, 600., 200., 400. * 781. / 1254., seconds, true);
            });
            pixels.near(200., 200., BLUE, 255);
            pixels.near(600., 200., 0, 0);
            if frame == 0 || frame == 45 {
                for (x, y) in [(88., 200.), (271., 200.)] {
                    if frame == 0 {
                        pixels.near(x, y, 0xffffff, 255);
                        pixels.near(x + 400., y, BLUE, 255);
                    } else {
                        pixels.near(x, y, BLUE, 255);
                        pixels.near(x + 400., y, 0, 0);
                    }
                }
            }
            if let Some(dir) = std::env::var_os("MIO_HUD_PROOF") {
                let data = unsafe { std::slice::from_raw_parts(pixels.data.as_ptr().cast(), pixels.data.len()*4) };
                let path = std::path::PathBuf::from(dir).join(format!("loader-{frame}.png"));
                crate::verify::observe::save(&path, data, 800, 400, 3200).unwrap();
            }
        }
    }

    #[test]
    fn both_loader_rings_match_source_timing_and_close_on_the_loop() {
        assert_eq!(motion(0.), motion(PERIOD));
        let [(outer, _), (inner, _)] = motion(0.9);
        assert!((outer - 180.).abs() < 0.001 && (inner - 360.).abs() < 0.001);
        assert!((motion(0.46 * PERIOD)[0].1 - 73.).abs() < 0.001);
        assert!((motion(0.54 * PERIOD)[1].1 - 88.).abs() < 0.001);
        // At frame 30 of both 50 fps GIFs the gaps center at 71° and 239°.
        let [(outer, _), (inner, _)] = motion(0.6);
        assert!((outer - 71.).abs() < 0.5 && (inner - 239.).abs() < 0.5);
        assert_eq!(motion(0.1)[1].1, 0.);
        assert_eq!(motion(1.7)[0].1, 0.);
    }
}
