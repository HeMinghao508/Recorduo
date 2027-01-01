//! Refract only the composited neighborhood. No readback or full-frame allocation.
use super::*;

// The cursor goes through glass after the click has been composited. Invert
// the same sampling transform here so its hotspot and the wave stay aligned.
fn wave_center(point: [f32; 2], lenses: &[Optic]) -> [f32; 2] {
    for lens in lenses.iter().rev() {
        let [x, y] = lens.center;
        let dx = point[0] + lens.drift[0] - x;
        let dy = point[1] + lens.drift[1] - y;
        let power = lens.power();
        if dx * dx + dy * dy <= (lens.radius * power).powi(2) {
            return [x + dx / power, y + dy / power];
        }
    }
    point
}

#[test]
fn optical_focus_tracks_magnified_pointer() {
    let lens = Optic {
        center: [100., 100.],
        radius: 100.,
        zoom: 2.,
        bend: 0.,
        shadow: 0.,
        amount: 1.,
        drift: [0., 0.],
        expansion: 0.,
    };
    assert_eq!(wave_center([130., 100.], &[lens]), [160., 100.]);
    assert_eq!(wave_center([220., 100.], &[lens]), [220., 100.]);
    let moving = Optic {
        drift: [2., -4.],
        ..lens
    };
    assert_eq!(wave_center([98., 104.], &[moving]), [100., 100.]);
}

impl GpuCanvas {
    /// Age in movie seconds. Unit is the output size of a pixel at 1080p.
    pub fn optical_click(
        &mut self,
        center: [f32; 2],
        unit: f32,
        age: f32,
        strength: f32,
        range: f32,
        lenses: &[Optic],
    ) -> Result<()> {
        if strength == 0. || !(0. < age && age < Self::OPTICAL_CLICK_LIFE) {
            return Ok(());
        }
        if !(0.0..=2.).contains(&strength) {
            return Err(invalid("Optical click strength"));
        }
        if !center.iter().all(|v| v.is_finite()) || !unit.is_finite() || unit <= 0.
            || !(0.25..=2.).contains(&range) {
            return Err(invalid("Optical click geometry"));
        }
        let size = self
            .gpu
            .pool
            .as_ref()
            .ok_or_else(|| invalid("Missing canvas"))?
            .size;
        let (w, h) = (size.width as f32, size.height as f32);
        // Radial profile in pixel space. The crest broadens quickly, while the
        // chromatic fringe follows on the inside of the travelling crest.
        let t = age * 3.;
        let crest = t.min(1.);
        let tail = t - crest;
        let spatial_unit = unit * range;
        let radius = (130. + crest * (155. + 63. * crest) + 175. * tail) * spatial_unit;
        let sigma = (40. + 18. * (t / 0.32).min(1.)) * spatial_unit;
        // The weaker trailing trough briefly pulls distant edges back in.
        let amplitude = if t < 1. {
            t * (1. - t) * (1.227 - t * (1.856 - 0.831 * t))
        } else {
            -0.20 * tail * (1. - tail / 0.85).powi(2)
        };
        if amplitude.abs() < 0.0001 {
            return Ok(());
        }
        let reach = radius + 4. * sigma;
        let [x, y] = wave_center(center, lenses);
        let left = (x - reach).floor().clamp(0., w) as u32;
        let top = (y - reach).floor().clamp(0., h) as u32;
        let right = (x + reach).ceil().clamp(0., w) as u32;
        let bottom = (y + reach).ceil().clamp(0., h) as u32;
        if left >= right || top >= bottom {
            return Ok(());
        }
        self.init_effects()?;
        let fx = self.effects.as_mut().unwrap();
        if fx.click.is_none() {
            fx.click = Some(compile_entry(
                &self.gpu.device,
                include_bytes!("../effects.hlsl"),
                s!("click"),
            )?);
        }
        let pool = self.gpu.pool.as_ref().unwrap();
        let src = &pool.surfaces[pool.current];
        let dst = &pool.surfaces[pool.current ^ 1];
        let data = Data {
            resolution: [w, h, 0., 0.],
            lens: [x, y, radius, sigma],
            // Change the area of influence without changing the RGB offset
            // in output pixels or the timing of the wave.
            glass: [amplitude * strength, unit, t, spatial_unit],
            domain: [
                left as f32,
                top as f32,
                (right - left) as f32,
                (bottom - top) as f32,
            ],
            ..Default::default()
        };
        fx.dispatch(
            &self.gpu,
            fx.click.as_ref().unwrap(),
            &data,
            [Some(src), None, None, None, None],
            dst,
            right - left,
            bottom - top,
        )?;
        // Only the affected rectangle in the spare surface is defined.
        let area = D3D11_BOX {
            left,
            top,
            right,
            bottom,
            front: 0,
            back: 1,
        };
        unsafe {
            self.gpu.context.CopySubresourceRegion(
                &src.image,
                0,
                left,
                top,
                0,
                &dst.image,
                0,
                Some(&area),
            );
        }
        Ok(())
    }

    pub const OPTICAL_CLICK_LIFE: f32 = 1.85 / 3.;
}
