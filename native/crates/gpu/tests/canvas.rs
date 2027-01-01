use mio_gpu::{Bgra, Border, CameraPose, CanvasStyle, Fill, FrameSize, GpuCanvas, Rect};
#[test]
fn resident_canvas_and_pitched_video() {
    let size = FrameSize::new(97, 53).unwrap();
    let mut canvas = GpuCanvas::new(size).unwrap();
    let pitch = 97 * 4 + 17;
    let mut source = vec![33; pitch * 53];
    for (y, row) in source.chunks_mut(pitch).enumerate() {
        for (x, px) in row[..97 * 4].chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[x as u8, y as u8, (x + y) as u8, 255]);
        }
    }
    let layer = Bgra {
        width: 97,
        height: 53,
        pitch,
        pixels: &source,
    };
    let mut output = vec![33; pitch * 53];
    let pose = CameraPose {
        scale: 1.,
        offset: [0., 0.],
    };
    assert!(canvas.compose(layer, pose, &[]).is_err());
    let style = CanvasStyle {
        frame: Rect::from_xywh(0., 0., 97., 53.),
        crop: Rect::from_xywh(0., 0., 1., 1.),
        fill: Fill::Solid,
        base: [10, 20, 30, 255],
        accent: [0, 0, 0, 255],
        radius: 0.,
        strength: 0.,
        physical: false,
        angle: 333.,
        softness: 1.,
        length: 35.,
        border: Border {
            color: [0; 4],
            width: 0.,
        },
    };
    canvas.set_backdrop(style, None).unwrap();
    for _ in 0..3 {
        canvas.compose(layer, pose, &[]).unwrap();
    }
    assert_eq!(canvas.gpu().transfers().readbacks, 0);
    assert_eq!(canvas.gpu().transfers().frame_uploads, 3);
    canvas.read_bgra(&mut output, pitch).unwrap();
    assert!(output==source);
    let box1=Rect::from_xywh(21.,7.,31.,24.);
    canvas.begin_regions(None,pose).unwrap();
    canvas.region(pose,box1,Some([0,0,255,255])).unwrap();
    canvas.region(pose,box1,None).unwrap();
    canvas.finish_regions(pose).unwrap();
    canvas.read_bgra(&mut output,pitch).unwrap();
    let covered=output.clone();
    canvas.begin_regions(None,pose).unwrap();
    canvas.region(pose,box1,None).unwrap();
    canvas.finish_regions(pose).unwrap();
    canvas.read_bgra(&mut output,pitch).unwrap();
    assert_eq!(canvas.gpu().transfers().frame_uploads,3);
    for y in 7..31{
        assert_eq!(output[y*pitch+21*4..y*pitch+52*4],covered[y*pitch+21*4..y*pitch+52*4]);
    }
    canvas
        .set_border(Border {
            color: [255, 255, 255, 255],
            width: 12.,
        })
        .unwrap();
    canvas.compose(layer, pose, &[]).unwrap();
    canvas.read_bgra(&mut output, pitch).unwrap();
    assert_ne!(output, source);
    assert_eq!(canvas.stats().artwork_builds, 1);
    assert!(
        canvas
            .compose(Bgra { pitch: 19, ..layer }, pose, &[])
            .is_err()
    );
    assert!(
        canvas
            .compose(
                Bgra {
                    pixels: &source[..pitch * 52],
                    ..layer
                },
                pose,
                &[]
            )
            .is_err()
    );
    println!("{} {:?}", canvas.gpu().adapter_name(), canvas.stats());
}

#[test]
fn blur_region_preserves_legacy_pixels_and_rounds_only_authoring_corners() -> windows::core::Result<()> {
    let (w, h) = (360, 270);
    let mut canvas = GpuCanvas::new(FrameSize::new(w, h)?)?;
    let pose = CameraPose { scale: 1., offset: [0., 0.] };
    canvas.set_backdrop(CanvasStyle {
        frame: Rect::from_xywh(0., 0., w as f32, h as f32),
        crop: Rect::from_xywh(0., 0., 1., 1.),
        fill: Fill::Solid, base: [0; 4], accent: [0; 4], radius: 0., strength: 0.,
        physical: false, angle: 0., softness: 1., length: 0.,
        border: Border { width: 0., color: [0; 4] },
    }, None)?;
    let mut src = vec![0; w * h * 4];
    // Blue checkerboard exposes any unblurred sliver. Green step measures spread.
    for (i, p) in src.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        p.copy_from_slice(&[255 * ((x + y) % 2) as u8, 255 * u8::from(x >= 96), 0, 255]);
    }
    canvas.upload_bgra(Bgra { width: w, height: h, pitch: w * 4, pixels: &src })?;
    let rect = Rect::from_xywh(-32., 32., 224., 120.);
    let mut render = |settings| -> windows::core::Result<Vec<u8>> {
        canvas.begin_regions(None, pose)?;
        match settings {
            None => canvas.region(pose, rect, None)?,
            Some((radius, strength)) => canvas.blur_region(pose, rect, radius, strength)?,
        }
        canvas.finish_regions(pose)?;
        let mut pixels = vec![0; src.len()];
        canvas.read_bgra(&mut pixels, w * 4)?;
        Ok(pixels)
    };
    let at = |x: usize, y: usize| 4 * (y * w + x);
    let legacy = render(None)?;
    assert!(render(Some((0., 9.)))? == legacy);
    let round = render(Some((20., 9.)))?;
    let clipped = at(0, 32);
    assert_ne!(legacy[clipped], src[clipped]);
    assert_eq!(round[clipped], legacy[clipped]);
    assert_eq!(round[at(191, 32)], src[at(191, 32)]);
    // At (186.5, 38.5) the original corner centered at (172, 52)
    // crosses a single pixel, with full-strength coverage just inside.
    let edge = at(186, 38);
    assert!(src[edge] < round[edge] && round[edge] < legacy[edge]);
    assert_eq!(round[at(185, 38)], legacy[at(185, 38)]);
    let near_step = at(88, 90) + 1;
    assert_eq!(render(Some((0., 1.)))?[near_step], 0);
    assert!(render(Some((0., 40.)))?[near_step] > legacy[near_step]);
    assert_eq!(canvas.gpu().transfers().frame_uploads, 1);
    Ok(())
}

#[test]
fn fractional_velocity_strip_matches_scalar_integral() {
    use mio_gpu::{Placement, Stamp, Strip};
    let (w, h) = (933, 23);
    let mut c = GpuCanvas::new(FrameSize::new(w, h).unwrap()).unwrap();
    let rect = Rect::from_xywh(0., 0., w as f32, h as f32);
    c.set_backdrop(
        CanvasStyle {
            frame: rect,
            crop: Rect::from_xywh(0., 0., 1., 1.),
            fill: Fill::Solid,
            base: [0; 4],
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
    let pitch = w * 4;
    let bg = vec![0; pitch * h];
    let bitmap = Bgra {
        width: w,
        height: h,
        pitch,
        pixels: &bg,
    };
    c.compose(
        bitmap,
        CameraPose {
            scale: 1.,
            offset: [0.; 2],
        },
        &[],
    )
    .unwrap();
    let mut raw = bg.clone();
    for (y, row) in raw.chunks_exact_mut(pitch).enumerate() {
        for x in 325..642 {
            row[x * 4..x * 4 + 4].copy_from_slice(&[(x + y) as u8, (x / 2) as u8, 64, 255]);
        }
    }
    let sprite = c
        .sprite(Bgra {
            pixels: &raw,
            ..bitmap
        })
        .unwrap();
    let at = Placement {
        rect,
        center: [0.; 2],
        angle: 0.,
        axes: [1.; 2],
        scale: [1.; 2],
        taps: 1,
        opacity: 1.,
    };
    for distance in [0.9, 1., 1.75, 2., 3.25, 17.375, 92.4375, 300.5, 509.] {
        c.compose_resident(
            CameraPose {
                scale: 1.,
                offset: [0.; 2],
            },
            &[],
        )
        .unwrap();
        c.stamp(
            &sprite,
            &[Stamp {
                strip: Some(Strip {
                    width: w,
                    height: h,
                    distance,
                    paint: at,
                }),
                output: at,
            }],
        )
        .unwrap();
        let mut actual = bg.clone();
        c.read_bgra(&mut actual, pitch).unwrap();
        let radius = (distance.max(1.) - 1.) * 0.5;
        let m = radius as isize;
        let edge = radius - m as f32;
        for y in 0..h {
            let read = |x: isize| {
                if x < 0 || x >= w as isize {
                    0.
                } else {
                    raw[y * pitch + 4 * x as usize] as f32
                }
            };
            let mut total = (0..=m).map(read).sum::<f32>();
            for x in 0..w as isize {
                let value = total + edge * (read(x - m - 1) + read(x + m + 1));
                let expected = (value * (1. / distance.max(1.)) + 0.5) as u8;
                assert_eq!(
                    actual[y * pitch + x as usize * 4],
                    expected,
                    "{distance} {x},{y}"
                );
                total += read(x + m + 1) - read(x - m);
            }
        }
    }
}

#[test]
fn text_fringes_preserve_luma_and_leave_flat_and_colored_content_alone() {
    let (w, h) = (64, 16);
    let mut canvas = GpuCanvas::new(FrameSize::new(w, h).unwrap()).unwrap();
    canvas.set_text_defringe(true);
    canvas
        .set_backdrop(
            CanvasStyle {
                frame: Rect::from_xywh(0., 0., w as f32, h as f32),
                crop: Rect::from_xywh(0., 0., 1., 1.),
                fill: Fill::Solid,
                base: [0, 0, 0, 255],
                accent: [0, 0, 0, 255],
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
    // A dark stroke with complementary warm/cool lobes, flat gray, a
    // tinted background, and single-hue and saturated two-color edges.
    let row: Vec<_> = (0..w)
        .flat_map(|x| match x {
            0..=7 | 20..=23 => [240u8, 240, 240, 255],
            8..=9 => [132, 152, 172, 255],
            10..=11 => [24, 24, 24, 255],
            12..=13 => [172, 152, 132, 255],
            14..=19 => [240, 240, 240, 255],
            24..=34 => [29, 29, 29, 255],
            35..=42 => [249, 240, 240, 255],
            43..=46 => [90, 80, 65, 255],
            47..=54 => [36, 36, 36, 255],
            55..=58 => [240, 66, 32, 255],
            _ => [25, 180, 245, 255],
        })
        .collect();
    let pixels = row.repeat(h);
    let mut out = vec![0; pixels.len()];
    let frame = Bgra {
        width: w,
        height: h,
        pitch: w * 4,
        pixels: &pixels,
    };
    let pose = CameraPose {
        scale: 1.,
        offset: [0., 0.],
    };
    canvas.compose(frame, pose, &[]).unwrap();
    canvas.read_bgra(&mut out, w * 4).unwrap();
    for (i, (a, b)) in pixels.chunks_exact(4).zip(out.chunks_exact(4)).enumerate() {
        if matches!(i % w, 8 | 9 | 12 | 13) {
            let luma = |p: &[u8]| 722 * p[0] as i32 + 7152 * p[1] as i32 + 2126 * p[2] as i32;
            assert!(luma(a).abs_diff(luma(b)) <= 5000);
            assert_eq!(b[0], b[1]);
            assert_eq!(b[1], b[2]);
        } else {
            assert_eq!(a, b, "pixel {i}");
        }
    }
    canvas.set_text_defringe(false);
    canvas.compose_resident(pose, &[]).unwrap();
    canvas.read_bgra(&mut out, w * 4).unwrap();
    assert_eq!(pixels, out);
}

#[test]
fn split_preserves_wallpaper_coordinates_on_both_sides() -> windows::core::Result<()> {
    let (w,h)=(240usize,144usize);
    let mut canvas=GpuCanvas::new(FrameSize::new(w,h)?)?;
    let mut pixels=vec![0;w*h*4];
    // Unique rows and columns catch both edge replication and reframing.
    for (i,px) in pixels.chunks_exact_mut(4).enumerate() {
        px.copy_from_slice(&[(i%w) as u8,(i/w) as u8,72,255]);
    }
    let image=Bgra{width:w,height:h,pitch:w*4,pixels:&pixels};
    let pose=CameraPose{scale:1.,offset:[0.,0.]};
    let border=Border{width:0.,color:[0;4]};
    let mut actual=vec![0;pixels.len()];
    for strength in [0.,0.8] {
        canvas.set_backdrop(CanvasStyle{
            frame: Rect::from_xywh(8.,8.,224.,128.),
            crop:Rect::from_xywh(0.,0.,1.,1.),
            fill:Fill::Image,base:[0;4],accent:[0;4],radius:3.,strength,
            physical:true,angle:330.,softness:1.,length:45.,border
        },Some(image))?;
        for (x,cam_x,reserve) in [(60,120.,[0.,0.5]),(180,0.,[0.5,0.])] {
            let camera=[mio_gpu::WebcamPose{
                rect:[cam_x,0.,cam_x+120.,144.],reserve,opacity:1.,..Default::default()
            };2];
            canvas.prepare_webcam_layout(Some(camera))?;
            canvas.compose(image,pose,&[])?;
            canvas.compose_webcam(image,camera,false,border,Default::default())?;
            canvas.read_bgra(&mut actual,w*4)?;
            for y in [1,8,27,116,135,142] {
                let offset=4*(y*w+x);
                assert_eq!(&actual[offset..offset+4],&pixels[offset..offset+4],"at {x},{y}");
            }
        }
    }
    Ok(())
}
