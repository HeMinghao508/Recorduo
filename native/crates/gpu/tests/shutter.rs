use mio_gpu::{ExposurePass, FrameSize, GpuShutter, Rect, Transfers, filter_bgra};
use std::{fs, path::PathBuf};

fn fixture(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1 and run tools/Oracle");
    let path = PathBuf::from(dir).join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("Failed to read {path:?}: {e}"))
}

fn opaque_passes(size: FrameSize) -> Vec<ExposurePass> {
    let (w, h) = (size.width() as f32, size.height() as f32);
    (1..=5)
        .map(|n| {
            let (x, y) = (n as f32 * 0.375, n as f32 * 0.625);
            ExposurePass {
                past: Rect {
                    left: -x,
                    top: y,
                    right: w + x,
                    bottom: h - y,
                },
                future: Rect {
                    left: x,
                    top: -y,
                    right: w - x,
                    bottom: h + y,
                },
            }
        })
        .collect()
}

fn alpha_passes(size: FrameSize) -> Vec<ExposurePass> {
    let (w, h) = (size.width() as f32, size.height() as f32);
    (0..13)
        .map(|n| {
            let delta = w.min(h) * 0.053 / (1 << (n / 2)) as f32;
            let scale = if n % 3 == 0 { 0.0 } else { 0.024 };
            ExposurePass {
                past: Rect::from_xywh(-delta, 0.42 * delta, w * (1.0 + scale), h * (1.0 + scale)),
                future: Rect::from_xywh(delta, -0.42 * delta, w * (1.0 - scale), h * (1.0 - scale)),
            }
        })
        .collect()
}

fn assert_identical(a: &[u8], b: &[u8], what: &str) {
    assert_eq!(a.len(), b.len());
    if let Some(i) = a.iter().zip(b).position(|(x, y)| x != y) {
        panic!(
            "{what} mismatch at byte {i}: got {}, expected {}",
            a[i], b[i]
        );
    }
}

#[test]
fn coordinates_match_original_byte_for_byte() {
    for (w, h) in [(97, 53), (3840, 2160)] {
        let size = FrameSize::new(w, h).unwrap();
        let mut table = vec![0; 4 * w.max(h)];
        let mut all = vec![];
        for pass in opaque_passes(size) {
            pass.coordinates(size, &mut table).unwrap();
            all.extend(table.iter().flat_map(|word| word.to_le_bytes()));
        }
        assert_identical(&all, &fixture(&format!("maps-{w}.bin")), "projection maps");
        println!("PASS {w}×{h} / 5 tables / {} matching bytes", all.len());
    }
}

#[test]
fn scalar_alpha_matches_original_with_odd_widths_and_pitch() {
    for (w, h) in [(2, 3), (193, 417), (57, 17)] {
        let size = FrameSize::new(w, h).unwrap();
        let mut bytes = fixture(&format!("gpu-{w}-input.bgra"));
        let mut pitch = w * 4 + 16;
        for (i, pass) in alpha_passes(size).into_iter().enumerate() {
            let mut out = vec![0u8; w * h * 4];
            filter_bgra(size, &bytes, pitch, &mut out, w * 4, pass).unwrap();
            bytes = out;
            pitch = w * 4;
            if matches!(i, 0 | 4 | 12) {
                assert_identical(
                    &bytes,
                    &fixture(&format!("gpu-{w}-{}.bgra", i + 1)),
                    "scalar alpha",
                );
            }
        }
    }
}

#[test]
fn invalid_inputs_and_memory_boundaries() {
    for (w, h) in [(1, 2), (8193, 2), (8192, 1025), (usize::MAX, usize::MAX)] {
        assert!(FrameSize::new(w, h).is_err());
    }
    let size = FrameSize::new(2, 3).unwrap();
    let min = 2 * 3 * 12 + (32 << 20);
    assert!(!size.fits_budget(min, 1));
    assert!(!size.fits_budget(1, u64::MAX));
    assert!(size.fits_budget(min, 0));
    let mut target = [9; 24];
    let mut p = alpha_passes(size)[0];
    assert!(filter_bgra(size, &[0; 23], 8, &mut target, 8, p).is_err());
    assert!(filter_bgra(size, &[0; 24], 8, &mut target, 7, p).is_err());
    assert!(filter_bgra(size, &[0; 24], usize::MAX, &mut target, 8, p).is_err());
    p.future.right = f32::NAN;
    assert!(filter_bgra(size, &[0; 24], 8, &mut target, 8, p).is_err());
    assert_eq!(target, [9; 24]);
}

#[test]
fn hardware_no_fallback() {
    println!("{}", mio_gpu::self_test().unwrap());
    let mut gpu = GpuShutter::new().unwrap();
    {
        let second = GpuShutter::new().unwrap();
        assert!(GpuShutter::new().is_err());
        drop(second);
        drop(GpuShutter::new().unwrap());
    }
    assert!(gpu.current_texture().is_none());
    assert!(gpu.dispatch(&[]).is_err());
    assert!(gpu.read_bgra(&mut [0; 4], 4).is_err());
    let mut expected = Transfers::default();
    for (w, h) in [(97, 53), (3840, 2160)] {
        let size = FrameSize::new(w, h).unwrap();
        let bytes: Vec<_> = (0..4 * w * h)
            .map(|i| {
                if i % 4 == 3 {
                    255
                } else {
                    (i * 37 + i / 17 + 23) as u8
                }
            })
            .collect();
        let plan = opaque_passes(size);
        for n in [1, 5] {
            gpu.upload_bgra(size, &bytes, 4 * w).unwrap();
            expected.frame_uploads += 1;
            expected.frame_upload_bytes += (w * h * 4) as u64;
            gpu.dispatch(&plan[..n]).unwrap();
            expected.map_uploads += n as u64;
            expected.dispatches += n as u64;
            assert_eq!(gpu.transfers(), expected);
            let mut out = vec![0; bytes.len()];
            gpu.read_bgra(&mut out, 4 * w).unwrap();
            expected.readbacks += 1;
            expected.readback_bytes += (w * h * 4) as u64;
            assert_eq!(gpu.transfers(), expected);
            assert_identical(
                &out,
                &fixture(&format!("output-{w}-{n}.bgra")),
                "D3D11 opaque",
            );
            println!(
                "PASS {w}×{h} BGRA opaque / {n} passes / {} matching bytes",
                out.len()
            );
        }
    }
    for (w, h) in [(2, 3), (193, 417), (1920, 1080), (3840, 2160), (57, 17)] {
        let size = FrameSize::new(w, h).unwrap();
        let src = fixture(&format!("gpu-{w}-input.bgra"));
        let stride = w * 4 + 32;
        let mut out = vec![0xcd; stride * h];
        let plan = alpha_passes(size);
        for n in [1, 5, 13] {
            gpu.upload_bgra(size, &src, w * 4 + 16).unwrap();
            expected.frame_uploads += 1;
            expected.frame_upload_bytes += (w * h * 4) as u64;
            // A second submission must reuse the current GPU texture.
            gpu.dispatch(&plan[..1]).unwrap();
            if n > 1 {
                gpu.dispatch(&plan[1..n]).unwrap();
            }
            expected.map_uploads += n as u64;
            expected.dispatches += n as u64;
            assert!(gpu.current_texture().is_some());
            assert_eq!(gpu.transfers(), expected);
            gpu.read_bgra(&mut out, stride).unwrap();
            expected.readbacks += 1;
            expected.readback_bytes += (w * h * 4) as u64;
            let reference = fixture(&format!("gpu-{w}-{n}.bgra"));
            assert_eq!(reference.len(), w * h * 4);
            for (row, check) in out.chunks_exact(stride).zip(reference.chunks_exact(w * 4)) {
                assert_identical(&row[..w * 4], check, "D3D11 alpha");
                assert_eq!(&row[w * 4..], &[0xcd; 32]);
            }
            assert_eq!(gpu.transfers(), expected);
            println!(
                "PASS {w}×{h} BGRA alpha / {n} passes / {} matching bytes / padding intact",
                reference.len()
            );
        }
        assert!(gpu.upload_bgra(size, &src[..10], w * 4 + 16).is_err());
        assert!(gpu.read_bgra(&mut out, stride + 100).is_err());
        let mut invalid = plan[0];
        invalid.past.left = f32::NAN;
        assert!(gpu.dispatch(&[plan[0], invalid]).is_err());
        assert_eq!(gpu.transfers(), expected);
        gpu.release_textures();
        assert!(gpu.current_texture().is_none());
    }
    println!("Confirmed hardware transfers {expected:?}");
}
