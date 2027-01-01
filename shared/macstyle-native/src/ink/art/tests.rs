use super::*;

#[test]
fn tool_icons_preserve_round_joins_and_135_dip_strokes_at_six_scales() {
    crate::ink::test_skia();
    for d in [1f32, 1.25, 1.35, 1.5, 1.75, 2.] {
        let w = (14. * d).round() as u32;
        for id in [
            "line",
            "arrow",
            "fast",
            "smooth",
            "responsive",
            "loupe",
            "spotlight",
            "ellipse",
            "blur",
            "rect",
            "dashed",
        ] {
            let pixels = raster(id, w, w, 0xffffff, d).unwrap();
            let alpha = |x: u32, y: u32| pixels[((y * w + x) * 4 + 3) as usize] as f32 / 255.;
            let coverage = pixels
                .chunks_exact(4)
                .map(|rgba| rgba[3] as f32 / 255.)
                .sum::<f32>();
            assert!(
                coverage > 10. * d * d && coverage < (w * w) as f32 * 0.85,
                "{id} @ {d} coverage={coverage}"
            );
            if id == "rect" {
                // Integral of antialiased coverage across each straight side.
                let width = (0..w / 2).map(|n| alpha(w / 2, n)).sum::<f32>();
                let height = (0..w / 2).map(|n| alpha(n, w / 2)).sum::<f32>();
                eprintln!(
                    "U006 icon scale={d} top={width} left={height} target={}",
                    1.35 * d
                );
                for extent in [width, height] {
                    // Each edge can round to a quarter-pixel AA sample.
                    assert!((extent - 1.35 * d).abs() <= 0.25, "{extent} @ {d}");
                }
                assert_eq!(alpha(w / 2, w / 2), 0.);
                // All four corners must taper away from the upright stroke.
                for x in [0, w - 1] {
                    for y in [0, w - 1] {
                        assert!(alpha(x, y) < 0.25 * alpha(x, w / 2), "corner {x},{y} @ {d}");
                    }
                }
            }
            if id == "dashed" && d == 2. {
                // First 5.4px dash, 5.4px gap, next dash at 200%.
                assert!(alpha(7, 2) > 0.9 && alpha(13, 2) < 0.1 && alpha(18, 2) > 0.9);
            }
            if id == "line" {
                assert!(
                    alpha(0, w - 1) > 0.05 && alpha(w - 1, 0) > 0.05,
                    "round caps @ {d}"
                );
                assert_eq!(alpha(0, 0), 0.);
            }
        }
    }
}

#[test]
fn symbol_catalog_is_unique_and_every_entry_rasterizes() {
    crate::ink::test_skia();
    let mut seen = std::collections::HashSet::new();
    for &id in ICONS {
        assert!(seen.insert(id), "duplicate symbol {id}");
        let pixels =
            raster(id, 24, 24, 0xffffff, 1.).unwrap_or_else(|error| panic!("{id}: {error}"));
        assert!(
            pixels.chunks_exact(4).any(|pixel| pixel[3] > 0),
            "empty symbol {id}"
        );
    }
}
