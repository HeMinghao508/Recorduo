use mio_gpu::{
    Bgra, Border, CameraPose, CanvasStyle, Fill, FrameSize, GpuCanvas, Placement, Rect, Stamp,
};
#[test]
fn alternating_ink_capacity_has_no_stale_halo() {
    let (w, h) = (400, 250);
    let mut canvas = GpuCanvas::new(FrameSize::new(w, h).unwrap()).unwrap();
    let rect = Rect::from_xywh(0., 0., w as f32, h as f32);
    canvas
        .set_backdrop(
            CanvasStyle {
                frame: rect,
                crop: Rect::from_xywh(0., 0., 1., 1.),
                fill: Fill::Solid,
                base: [255; 4],
                accent: [0; 4],
                radius: 0.,
                strength: 0.,
                physical: false,
                angle: 0.,
                softness: 1.,
                length: 0.,
                border: Border {
                    color: [0; 4],
                    width: 0.,
                },
            },
            None,
        )
        .unwrap();
    let pose = CameraPose {
        scale: 1.,
        offset: [0.; 2],
    };
    let bg = [113, 51, 31, 255].repeat(w * h);
    canvas
        .upload_bgra(Bgra {
            width: w,
            height: h,
            pitch: w * 4,
            pixels: &bg,
        })
        .unwrap();
    let mut slot = None;
    for (step, (width, height, sigma)) in [
        (313, 219, 4.5),
        (81, 47, 17.),
        (81, 47, 8.),
        (110, 51, 5.2),
        (350, 80, 2.),
        (59, 208, 0.8),
    ]
    .into_iter()
    .enumerate()
    {
        let pitch = width * 4 + 7;
        let mut pixels = vec![0; pitch * height - 7];
        for y in 0..height {
            for x in 0..width {
                let i = pitch * y + x * 4;
                if (x + y + step) % 5 != 0 {
                    pixels[i..i + 4].copy_from_slice(&[x as u8, y as u8, step as u8, 255]);
                }
            }
        }
        let image = Bgra {
            width,
            height,
            pitch,
            pixels: &pixels,
        };
        let mut original = None;
        canvas.upload_mask(&mut original, image).unwrap();
        if step == 2 {
            canvas.upload_mask(&mut slot, image).unwrap()
        } else {
            canvas.upload_ink(&mut slot, image).unwrap()
        }
        let mut frames = [bg.clone(), bg.clone()];
        for (out, layer) in frames
            .iter_mut()
            .zip([original.as_mut().unwrap(), slot.as_mut().unwrap()])
        {
            canvas.compose_resident(pose, &[]).unwrap();
            canvas.defocus_mask(layer, sigma).unwrap();
            let output = Placement {
                rect: Rect::from_xywh(0., 0., width as f32, height as f32),
                center: [12., 11.],
                angle: 0.,
                axes: [1.; 2],
                scale: [1.; 2],
                taps: 1,
                opacity: 0.61,
            };
            canvas
                .stamp(
                    layer,
                    &[Stamp {
                        output,
                        strip: None,
                    }],
                )
                .unwrap();
            canvas.read_bgra(out, w * 4).unwrap();
        }
        assert!(frames[0] == frames[1], "stale halo at step {step}");
    }
}
