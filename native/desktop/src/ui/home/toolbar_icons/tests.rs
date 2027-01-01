use super::*;
use crate::ui::{Raster, Ui, tests::raster::isolated};

#[test]
fn slash_opens_a_gap_and_retracts_without_erasing_the_body() {
    let raster = Raster::new(200, 200);
    for light in [true, false] {
        let mut glyph = DeviceSwitch::default();
        let mut draw = |state| {
            raster.frame(5., light, false, |b| {
                b.dt = 1.;
                let area = R(0., 0., 40., 40.);
                let bg = super::super::hud::toolbar_background(b);
                b.k.rect(area, bg, 1., 0.);
                glyph.paint(b, "camera", area, state, bg, 1.);
                assert!(!b.more);
            })
        };
        let on = draw("ready");
        let off = draw("off");
        let bg = on.rgb(2., 2.);
        assert_eq!(on.rgb(20., 20.), bg);
        assert_ne!(off.rgb(20., 20.), bg);
        // Opposite sides of the cut through the rounded upper-left corner.
        for (x, y) in [(16., 14.4), (12.4, 14.8)] {
            assert_ne!(on.rgb(x, y), bg);
            assert_eq!(off.rgb(x, y), bg);
        }
        assert_ne!(off.rgb(21., 14.4), bg);
        assert_eq!(draw("starting").data, on.data);
    }
}

// Optional deterministic native frames. Never opens hardware or the user's projects.
#[test]
fn recorder_switch_motion_proof() {
    let Some(dir) = std::env::var_os("MIO_GLYPH_PROOF").map(std::path::PathBuf::from) else {
        return;
    };
    let mut ui = isolated("device-switch-motion");
    ui.start_toolbar();
    let (w, h) = (Ui::TOOLBAR_WIDTH as u32 * 5, Ui::TOOLBAR_HEIGHT as u32 * 5);
    ui.resize(w, h, 5.);
    ui.prefs["theme"] = "dark".into();
    ui.effects = true;
    let raster = Raster::new(w, h);
    for frame in 0..240 {
        for (i, wanted) in ui.lobby.wanted.iter_mut().enumerate() {
            let on = (18 + i * 18..94 + i * 12).contains(&frame)
                || (155..162).contains(&frame)
                || (169..174).contains(&frame)
                || (179..208).contains(&frame);
            *wanted = Some(on);
        }
        ui.last = std::time::Instant::now() - std::time::Duration::from_secs_f32(1. / 60.);
        ui.animation = true;
        let pixels = raster.ink_frame(5., |ink| {
            ui.draw(ink, false);
        });
        let raw = unsafe {
            std::slice::from_raw_parts(pixels.data.as_ptr().cast(), pixels.data.len() * 4)
        };
        crate::verify::observe::save(
            &dir.join(format!("glyph-{frame:03}.png")),
            raw,
            w as usize,
            h as usize,
            w as usize * 4,
        )
        .unwrap();
    }
    ui.shutdown();
}
