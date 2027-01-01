use super::*;
fn tangent(x: f32, y: f32, r: f32, dx: f32, dy: f32) -> f32 {
    let q = x * x + y * y;
    (r * (x * dx + y * dy) + (q - r * r).max(0.).sqrt() * (x * dy - y * dx)) / q.max(0.0001)
}
pub(super) fn make(t: &Track, path: &Contour) -> Result<Option<(Image, Bounds)>> {
    if t.shadow <= 0. {
        return Ok(None);
    }
    let reach = TILE * 0.35;
    let contact = TILE * 0.055;
    let offset = TILE * 0.045;
    let sigma = TILE * 0.064 * t.softness;
    let (sin, cos) = (t.light_angle * std::f32::consts::PI / 180.).sin_cos();
    let (lx, ly) = (-sin, cos);
    let aperture = |u: f32| (0.095 + 0.45 * u * u) * t.softness;
    let bounds = if t.physical_shadow {
        let pad = |x: f32| {
            if x < -aperture(1.) {
                contact.ceil() + 2.
            } else {
                reach.ceil() + 2.
            }
        };
        [-pad(-lx), -pad(-ly), TILE + pad(lx), TILE + pad(ly)]
    } else {
        let pad = (6. + 3. * sigma).ceil();
        [-pad, -pad, TILE + pad, TILE + pad + offset.ceil()]
    };
    let w = (bounds[2] - bounds[0]) as usize;
    let h = (bounds[3] - bounds[1]) as usize;
    let mut pixels = vec![0; w * h * 4];
    if t.physical_shadow {
        let r = TILE * 0.5 * t.roundness;
        let a = TILE * 0.5 - r;
        let overlap = 2. + 0.05 * r;
        for y in 0..h {
            let py = bounds[1] + y as f32 + 0.5 - TILE * 0.5;
            let qy = py.abs() - a;
            if qy >= r + reach {
                continue;
            }
            let dy = if py < 0. { -ly } else { ly };
            let ry = qy.max(0.);
            for x in 0..w {
                let px = bounds[0] + x as f32 + 0.5 - TILE * 0.5;
                let qx = px.abs() - a;
                if qx >= r + reach || qx < r - overlap && qy < r - overlap && (qx <= 0. || qy <= 0.)
                {
                    continue;
                }
                let rx = qx.max(0.);
                let d = (rx * rx + ry * ry).sqrt() - r;
                if d >= reach || d < -overlap {
                    continue;
                }
                let dx = if px < 0. { -lx } else { lx };
                let k = d.max(0.) * (1. / reach);
                let spread = aperture(k);
                if (qx > r && dx < -spread || qy > r && dy < -spread) && d >= contact {
                    continue;
                }
                let first = tangent(
                    if qy > r || qx <= 0. { qx + 2. * a } else { qx },
                    qy,
                    r,
                    dx,
                    dy,
                );
                let last = tangent(
                    if qx > r || qy <= 0. { qy + 2. * a } else { qy },
                    qx,
                    r,
                    dy,
                    dx,
                );
                let u = (0.5 + 0.5 * first.min(last) / spread).clamp(0., 1.);
                let blocked = u * u * (3. - 2. * u);
                let near = (1. - d / contact).clamp(0., 1.);
                let ambient = near * near * 0.24;
                let opacity = (1. - k) * (1. - k) * (ambient * (1. - blocked) + blocked);
                pixels[4 * (y * w + x) + 3] = (opacity * 153. + 0.5) as u8;
            }
        }
    } else {
        let mut c = Canvas::new(&mut pixels, w, h)?;
        c.translate(-bounds[0], -bounds[1]);
        let save = c.save();
        c.translate(0., offset);
        c.paint([0, 0, 0, 206], 0., sigma)?;
        c.path(path);
        c.restore(save);
        c.clear_shape(path)?;
    }
    Ok(Some((Image::copy(&pixels, w, h, false)?, bounds)))
}
