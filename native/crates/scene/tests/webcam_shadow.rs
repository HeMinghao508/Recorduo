//! Exercise the actual GPU/Skia handoff with a stationary camera on a flat screen.
use mio_core::{
    camera::PointerTrack,
    model::{
        Model,
        webcam::{ClipWebcam, Mode},
    },
};
use mio_gpu::Bgra;
use mio_scene::NativeRenderer;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};

#[test]
fn webcam_shadow_follows_the_track_through_fullscreen() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(dir.parent().unwrap())?;
    let (w, h) = (640, 360);
    let source = [255u8; 4].repeat(w * h);
    let camera = Arc::new([60, 70, 80, 255].repeat(64 * 64));
    let place = json!({"X":0.5,"Y":0.5,"Size":0.4});
    for (physical, angle, softness) in [
        (true, 270, 1.0),
        (true, 90, 0.5),
        (true, 325, 1.0),
        (false, 270, 1.4),
    ] {
        let model = Model::parse(json!({
            "Source":"screen.mp4","Width":w,"Height":h,"SourceDuration":4.,"Fps":60.,
            "Scene":{"Background":"solid","Padding":0.,"Shadow":0.},
            "Clips":[{"In":0.,"Out":1.},{"In":1.,"Out":2.},{"In":2.,"Out":3.},{"In":3.,"Out":4.}],
            "Webcam":{"Path":"cam.mp4","Duration":4.,"Keys":[{"Time":0.,"Placement":place}],
                "Shadow":1.,"PhysicalShadow":physical,"LightAngle":angle,"Softness":softness,
                "Roundness":1.,"Blur":2.,"Shrink":0.}
        }))
        .map_err(|e| e.to_string())?;
        let full = ClipWebcam {
            layout: Mode::Fullscreen,
            ..Default::default()
        };
        let overlay = ClipWebcam {
            placement: Some(serde_json::from_value(place.clone()).unwrap()),
            roundness: 1.,
            ..Default::default()
        };
        let model = model
            .with_clip_webcam(0, Some(full))?
            .with_clip_webcam(2, Some(full))?
            .with_clip_webcam(3, Some(overlay))?;
        let mut r = NativeRenderer::new(Arc::new(model), &PointerTrack::default(), w as _, h as _)?;
        r.set_webcam(Some(camera.clone()), 64)?;
        let mut pixels = vec![0; source.len()];
        let mut sample = |time, preview| -> Result<Vec<u8>, String> {
            if let Some(blur) = preview {
                r.compose_preview(
                    time,
                    Bgra {
                        pixels: &source,
                        width: w,
                        height: h,
                        pitch: 4 * w,
                    },
                    blur,
                )?;
            } else {
                r.compose(time, &source, w as _, h as _, 4 * w)?;
            }
            r.read_bgra(&mut pixels, 4 * w)?;
            // Horizontal and vertical rays, starting just beyond the 144px disk.
            let mut rays = Vec::new();
            for d in 74..124 {
                for (x, y) in [
                    (320 + d, 180),
                    (319 - d, 180),
                    (320, 180 + d),
                    (320, 179 - d),
                ] {
                    rays.push(pixels[4 * (y * w + x)]);
                }
            }
            Ok(rays)
        };
        // Moving preview and export must agree, including the shutter taps.
        assert_eq!(sample(1.15, Some(2.))?, sample(1.15, None)?);
        let settled = sample(1.5, None)?;
        let dark = match (physical, angle) {
            (true, 90) => 1,
            (true, _) => 0,
            _ => 2,
        };
        assert!(
            settled[dark ^ 1].saturating_sub(settled[dark]) > 25,
            "missing directional shadow {:?}",
            &settled[..4]
        );
        for (time, preview) in [
            (1.39999, Some(0.)),
            (1.39999, None),
            (1.80001, Some(0.)),
            (3.6, Some(0.)),
        ] {
            let frame = sample(time, preview)?;
            let peak = settled
                .iter()
                .zip(&frame)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            eprintln!("physical={physical} angle={angle} t={time} preview={preview:?} peak={peak}");
            assert!(peak <= 5, "camera shadow jumped by {peak} levels");
        }
    }
    Ok(())
}
