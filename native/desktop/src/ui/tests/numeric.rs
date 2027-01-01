use super::*;

#[test]
fn rolling_text_carries_reverses_and_settles_at_60fps() {
    let output = std::env::var_os("MIO_NUMERIC_FRAMES").map(std::path::PathBuf::from);
    let scale = if output.is_some() { 2 } else { 1 };
    let raster = Raster::new(480 * scale, 270 * scale);
    let mut motion = HashMap::new();
    let mut suffix = None;
    for frame in 0..180 {
        // Cross the hundreds place in both directions, then drag and reverse twice.
        let value = match frame {
            0..18 => 98,
            18..43 => 99,
            43..67 => 100,
            67..93 => 99,
            93..111 => 100 + (frame - 93),
            111..137 => 116 - (frame - 111),
            137..150 => 92 + (frame - 137),
            _ => 104,
        };
        let pixels = raster.frame(scale as f32, false, false, |b| {
            // Raster creates a new Board each frame. Keep the same motion state as Ui::draw.
            std::mem::swap(b.motion, &mut motion);
            for m in b.motion.values_mut() { m.used = false; }
            b.dt = 1. / 60.;
            b.k.rect(R(0., 0., 480., 270.), b.t.base, 1., 0.);
            b.rolling_text("roll:scale", R(36., 46., 408., 114.), &format!("{value}.0%"),
                value as f64, 76., true, 1, b.t.text);
            if matches!(frame, 18 | 43 | 67 | 111 | 137) { assert!(b.more); }
            if matches!(frame, 17 | 42 | 66 | 92 | 179) { assert!(!b.more); }
            if (93..150).contains(&frame) { b.pressed = "slide:scale"; }
            b.slider(R(76., 171., 328., 32.), "slide:scale", value as f64, 80., 120., 1.);
            b.motion.retain(|_, m| m.used);
            std::mem::swap(b.motion, &mut motion);
        });
        if matches!(frame, 17 | 21 | 42) {
            // The unchanged fractional digit and percent sign stay still as 98 becomes 99.
            let ink = pixels.count(R(242., 46., 160., 114.), |rgb| rgb & 255 > 150);
            assert!(ink > 200);
            assert_eq!(*suffix.get_or_insert(ink), ink);
        }
        if let Some(dir) = &output {
            let bytes: Vec<_> = pixels.data.iter().flat_map(|v| v.to_le_bytes()).collect();
            crate::verify::observe::save(&dir.join(format!("numeric-{frame:03}.png")), &bytes,
                pixels.width, pixels.data.len() / pixels.width, pixels.width * 4).unwrap();
        }
    }
}
