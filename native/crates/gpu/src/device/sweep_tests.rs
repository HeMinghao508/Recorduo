//! The reference consists of unencoded original LoupeExposure patches.
//! Exercise the production HLSL branch, bypassing only subsequent glass shading.
use super::*;
use std::{fs, path::PathBuf};

fn packed(data: &mut &[u8]) -> u32 {
    let (bytes, tail) = data.split_at(4);
    *data = tail;
    u32::from_le_bytes(bytes.try_into().unwrap())
}

#[test]
fn dense_integral_and_pool() -> Result<()> {
    let _worker = crate::device::lifecycle::HARDWARE.lock().unwrap();
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene");
    let file = fs::read(root.join("sweep.bin")).expect("Generate scene/oracle -- --sweep");
    let mut data = file.as_slice();
    let size = FrameSize::new(packed(&mut data) as usize, packed(&mut data) as usize)?;
    let (input, tail) = data.split_at(size.width * size.height * 4);
    data = tail;
    let mut canvas = GpuCanvas::new(size)?;
    let raster = |_: &mut [u8], _: usize, _: [usize; 2], _: [f32; 2], _: f32| Ok(());
    let mut l = Optic {
        center: [187., 125.],
        radius: 55.,
        zoom: 2.,
        bend: 0.8,
        shadow: 0.6,
        amount: 1.,
        drift: [6., 0.],
        expansion: 0.,
    };
    canvas.gpu.upload_bgra(size, input, size.width * 4)?;
    canvas.glass(&[l], None, raster)?;
    assert!(
        canvas.effects.as_ref().unwrap().patch.is_none(),
        "travel=6 must not allocate a patch"
    );
    let (mut cases, mut all, mut errors) = (0, 0, 0);
    while !data.is_empty() {
        let mut f = || f32::from_bits(packed(&mut data));
        l.center = [f(), f()];
        l.radius = f();
        l.zoom = f();
        l.drift = [f(), f()];
        l.expansion = f();
        let mut field = || packed(&mut data) as usize;
        let grid = [field(), field()];
        let (left, top, width, height) = (field(), field(), field(), field());
        let (expected, tail) = data.split_at(width * height * 4);
        data = tail;
        canvas.gpu.upload_bgra(size, input, size.width * 4)?;
        canvas.glass(&[l], None, raster)?;
        let (shape, patch) = canvas.effects.as_ref().unwrap().patch.as_ref().unwrap();
        assert_eq!([shape.width, shape.height], grid);
        assert!(shape.width <= size.width && shape.height <= size.height);
        assert!(shape.width == size.width || shape.width % 128 == 0);
        assert!(shape.height == size.height || shape.height % 128 == 0);
        let mut actual = vec![0; expected.len()];
        // SAFETY: reading only the valid subrectangle from the same-format
        // staging texture, synchronously. No borrowed pointers survive Unmap.
        let staging = texture(
            &canvas.gpu.device,
            shape.width,
            shape.height,
            DXGI_FORMAT_R8G8B8A8_UINT,
            D3D11_BIND_FLAG(0),
        )?;
        let ctx = &canvas.gpu.context;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        assert!(width <= shape.width && height <= shape.height);
        unsafe {
            ctx.CopyResource(&staging, &patch.image);
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..height {
                let p = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                std::ptr::copy_nonoverlapping(p, actual.as_mut_ptr().add(y * width * 4), width * 4);
            }
            ctx.Unmap(&staging, 0);
        }
        let mut peak = 0;
        let mut diff = 0;
        for (&p, &q) in actual.iter().zip(expected) {
            let d = p.abs_diff(q);
            peak = peak.max(d);
            diff += usize::from(d != 0);
        }
        println!("#{cases} [{left},{top}] {width}x{height} -> {grid:?} peak={peak} diff={diff}");
        if cases == 1 || cases == 3 {
            let r = l.drift[0].min(80.) as usize;
            let row = (125 - top) * width;
            for x in 187 - r + 1..187 + r {
                let v = actual[4 * (row + x - left)];
                assert!(v > 0, "one-pixel highlight trail gap at {x}");
            }
        }
        assert!(peak <= 1);
        all += actual.len() / 4;
        errors += diff;
        cases += 1;
    }
    assert_eq!(cases, 10);
    assert_eq!(all, 266511);
    assert!(errors <= 5);
    println!("{all} integrated pixels, {errors} differing channels");
    Ok(())
}

#[test]
fn parallel_boundary_is_byte_identical_through_seeks_and_guards() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static WORK: AtomicUsize = AtomicUsize::new(0);
    fn circle(
        bytes: &mut [u8],
        stride: usize,
        [width, height]: [usize; 2],
        center: [f32; 2],
        radius: f32,
    ) -> std::result::Result<(), String> {
        if std::thread::current().name() == Some("mio-loupe") {
            WORK.fetch_add(1, Relaxed);
        }
        let mut canvas = mio_skia::Canvas::alpha(bytes, stride, height)?;
        canvas.clip([0., 0., width as f32, height as f32]);
        canvas.paint([255; 4], 0., 0.)?;
        canvas.circle(center, radius);
        Ok(())
    }
    let _worker = crate::device::lifecycle::HARDWARE.lock().unwrap();
    let path = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(path.parent().unwrap()).unwrap();
    let (w, h) = (257, 179);
    let size = FrameSize::new(w, h)?;
    let scene: Vec<u8> = (0..w*h*4)
        .map(|i| if i%4 == 3 { 255 } else { ((i*97 + i/23) % 223) as u8 })
        .collect();
    let native = [251, 13, 56, 255];
    let video = native.repeat(w*h*4);
    let mut reference = GpuCanvas::new(size)?;
    let mut parallel = GpuCanvas::new(size)?;
    for canvas in [&mut reference, &mut parallel] {
        canvas.upload_bgra(Bgra {
            pixels: &video, pitch: 8*w, width: 2*w, height: 2*h,
        })?;
    }
    let still = Optic {
        center: [128.5, 89.5], radius: 56.375, zoom: 2.1, bend: 0.8,
        shadow: 0.6, amount: 1., drift: [0.,0.], expansion: 0.,
    };
    let near = [crate::Rect::from_xywh(126., 86., 7., 7.)];
    let far = [crate::Rect::from_xywh(12., 8., 5., 9.)];
    let detail = Detail {
        protected: &near,
        frame: [0., 0., w as f32, h as f32],
        crop: [0., 0., 1., 1.],
        offset: [0., 0.],
        scale: 1.,
        margin: 2.,
    };
    let mut expected = vec![0; scene.len()];
    let mut actual = expected.clone();
    for phase in 0..16 {
        let mut l = still;
        match phase {
            2 => l.drift = [6., 0.],
            3 => { l.drift = [-6.001, 1.]; l.radius = 57.25; }
            4 => { l.expansion = -0.14; l.radius = 67.75; }
            5 => l.center = [-12.125, 14.875],
            6 => l.center = [246.5, 151.5],
            7 => l.center = [235.5, 89.5],
            8 => l.center = [43.5, 32.75],
            13 => l.center = [218.25, 63.875],
            14 => l.radius = 61.125,
            _ => {}
        }
        let lenses = [l, Optic { center: [94., 58.875], ..still }];
        let lenses = &lenses[..if phase == 12 { 2 } else { 1 }];
        let guard = match phase {
            9 | 11 => Some(detail),
            10 => Some(Detail { protected: &far, ..detail }),
            _ => None,
        };
        let calls = WORK.load(Relaxed);
        match phase {
            // Same local coordinates but a different raster clip.
            7 => parallel.begin_glass(&[Optic { center: [236.5,89.5], ..l }], guard, circle)?,
            // An abandoned hint must be recycled, including after a raster error.
            8 => {
                parallel.begin_glass(&[still], None, |_,_,_,_,_| Err("cancelled".into()))?;
                parallel.begin_glass(lenses, guard, circle)?;
            }
            // An unguarded hint must never overwrite the actual privacy mask.
            9 => parallel.begin_glass(lenses, None, circle)?,
            // Reuse coverage but always project the *current* protected area.
            10 => parallel.begin_glass(lenses, Some(detail), circle)?,
            _ => parallel.begin_glass(lenses, guard, circle)?,
        }
        for (canvas, out) in [(&mut reference, &mut expected), (&mut parallel, &mut actual)] {
            canvas.gpu.upload_bgra(size, &scene, w*4)?;
            canvas.glass(lenses, guard, circle)?;
            if phase == 13 {
                canvas.isolate_cursor()?;
                canvas.gpu.upload_bgra(size, &scene, w*4)?;
                canvas.glass(lenses, None, circle)?;
            }
            canvas.read_bgra(out, w*4)?;
        }
        assert!(actual == expected, "asynchronous coverage mismatch at phase {phase}");
        if matches!(phase, 9..=11) {
            let center = (89*w+128)*4;
            assert_eq!(actual[center..center+4] == native, phase == 10);
        }
        if matches!(phase, 1 | 2 | 12) {
            assert_eq!(WORK.load(Relaxed), calls, "static hit or multiple lenses");
        }
    }
    assert!(WORK.load(Relaxed) >= 10);
    println!("{} bytes exact, {} worker raster calls", 16 * scene.len(), WORK.load(Relaxed));
    // Dropping an unfinished frame must not require a consumer for the reply.
    parallel.begin_glass(&[still], Some(detail), circle)?;
    Ok(())
}
