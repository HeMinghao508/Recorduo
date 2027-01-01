use super::*;
use crate::ui::{R, Raster};

#[test]
fn icon_hover_keeps_size_and_press_reverses_at_a_fixed_center() {
    let target = Raster::new(80, 80);
    let area = R(5.3, 5.1, 30., 30.);
    target.frame(1.5, false, false, |b| {
        let mut step = |hot: bool, pressed: bool, dt: f32| {
            b.hot = if hot { "fit" } else { "" };
            b.pressed = if pressed { "fit" } else { "" };
            b.dt = dt;
            b.more = false;
            for m in b.motion.values_mut() {
                m.used = false;
            }
            let (over, _, _) = b.anim("fit", None);
            let value = b.icon_scale("fit");
            assert_eq!(value, b.icon_scale("fit"));
            (value, b.more, over)
        };
        let (scale, more, over) = step(true, false, 0.4);
        assert_eq!(scale, 1.);
        assert!(more && over > 0. && over < 1.);
        assert_eq!(step(true, false, 0.2), (1., false, 1.));
        for i in 0..32 {
            assert_eq!(step(i % 2 == 0, false, 1. / 120.).0, 1.);
        }
        let first = step(true, true, 0.4).0;
        assert!((0.985..0.999).contains(&first));
        let before = step(true, true, 0.001).0;
        assert_eq!(step(false, false, 0.).0, before);
        let after = step(false, false, 0.001).0;
        assert!(after < before && ((after - before) - (before - first)).abs() < 0.0001);
        for i in 0..32 {
            let s = step(i % 2 == 0, i % 3 == 0, 1. / 120.).0;
            assert!((0.94..=1.).contains(&s));
        }
        for _ in 0..24 {
            step(true, false, 1. / 60.);
        }
        assert_eq!(step(true, false, 0.016), (1., false, 1.));
        assert_eq!(step(false, false, 1.), (1., false, 0.));
    });
    // Track the center of coverage across subpixel sizes, including odd
    // pixel widths. A per-frame snap moves the midpoint by half a pixel.
    for dpi in [1., 1.25, 1.5, 2.] {
        let center = |scale| {
            let p = target.ink_frame(dpi, |ink| {
                ink.icon_scaled("ellipse", area, 17., scale, 0xffffff, 1.)
            });
            let (mut x, mut y, mut mass) = (0., 0., 0.);
            for (i, pixel) in p.data.iter().enumerate() {
                let alpha = (pixel >> 24) as f32;
                x += alpha * (i % p.width) as f32;
                y += alpha * (i / p.width) as f32;
                mass += alpha;
            }
            (x / mass, y / mass, mass)
        };
        let base = center(1.);
        for scale in [0.94, 1.012, 1.043, 1.085] {
            let v = center(scale);
            assert!(
                (v.0 - base.0).abs() < 0.06 && (v.1 - base.1).abs() < 0.06,
                "{dpi} {scale} {v:?} {base:?}"
            );
            assert_eq!(v.2 > base.2, scale > 1.);
        }
    }
}

#[test]
fn recorduo_symbols_are_distinct_valid_paths_and_draw_at_control_sizes() {
    let symbols: Vec<_> = controls::CONTROLS
        .iter()
        .chain(media::MEDIA)
        .chain(TOOLS)
        .collect();
    let mut names = std::collections::HashSet::new();
    for &(id, _) in &symbols {
        assert!(names.insert(id), "duplicate {id}");
    }
    for code in (0xe000..=0xf8ff).filter_map(char::from_u32) {
        if let Some(id) = glyph(code) {
            assert!(path(id).is_some(), "{code:?} maps to missing {id}");
        }
    }
    for (dpi, side) in [(1., 15.), (1.5, 18.), (2., 20.)] {
        let w = (360. * dpi) as u32;
        let h = (symbols.len().div_ceil(10) as f32 * 36. * dpi) as u32;
        let surface = Raster::new(w, h);
        let cell = |i: usize| R((i % 10) as f32 * 36., (i / 10) as f32 * 36., 36., 36.);
        let render = |background: bool| {
            surface.ink_frame(dpi, |ink| {
                if background {
                    ink.rect(R(0., 0., 360., h as f32 / dpi), 0x18181b, 1., 0.);
                }
                for (i, &(id, _)) in symbols.iter().enumerate() {
                    ink.icon(id, cell(i), side, 0xf1f1f5, 1.);
                }
            })
        };
        let pixels = render(false);
        for (i, &(id, _)) in symbols.iter().enumerate() {
            let visible = pixels.count(cell(i), |argb| (argb & 255) > 24);
            assert!(visible > (9. * dpi * dpi) as usize, "empty {id} @ {dpi}");
            assert_eq!(pixels.at(cell(i).0 + 1., cell(i).y()), 0);
        }
        if dpi == 2.
            && let Some(dir) = std::env::var_os("MIO_HUD_PROOF")
        {
            let p = render(true);
            let bytes: Vec<_> = p.data.iter().flat_map(|p| p.to_le_bytes()).collect();
            let file = std::path::PathBuf::from(dir).join("Recorduo-icons.png");
            crate::verify::observe::save(&file, &bytes, w as usize, h as usize, p.width * 4)
                .unwrap();
        }
    }
}
