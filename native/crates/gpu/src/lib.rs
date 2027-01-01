//! Recorduo D3D11 shutter. A worker owns one immediate context and two
//! persistent frame textures. No readback occurs until read_bgra is requested.
pub mod adapter;
pub mod sr;
mod device;
mod exposure;
mod plan;
pub use device::Nv12Target;

pub use plan::{CameraPose, CursorSweep, ExposurePlan};

pub use device::{GpuShutter, StagingFrame, Transfers};
pub use exposure::{ExposurePass, FrameSize, Rect, filter_bgra};

use windows::{Win32::Foundation::E_INVALIDARG, core::Error};

fn invalid(reason: &str) -> Error {
    Error::new(E_INVALIDARG, reason)
}

/// A small, synthetic hardware diagnostic. Never opens a project or capture device.
/// Returns an error on unsupported devices instead of counting a fallback as GPU work.
pub fn self_test() -> Result<String, String> {
    diagnose().map_err(|e| e.to_string())
}

fn diagnose() -> windows::core::Result<String> {
    let size = FrameSize::new(97, 53)?;
    let mut gpu = GpuShutter::new()?;
    let mut expected: Vec<_> = (0..size.row_bytes() * size.height())
        .map(|i| {
            if i % 4 == 3 {
                255
            } else {
                (i * 37 + i / 17 + 23) as u8
            }
        })
        .collect();
    let mut scratch = vec![0; expected.len()];
    let passes: Vec<_> = (1..=5)
        .map(|i| {
            let x = i as f32 * 0.375;
            let y = i as f32 * 0.625;
            ExposurePass {
                past: Rect {
                    left: -x,
                    top: y,
                    right: 97.0 + x,
                    bottom: 53.0 - y,
                },
                future: Rect {
                    left: x,
                    top: -y,
                    right: 97.0 - x,
                    bottom: 53.0 + y,
                },
            }
        })
        .collect();
    gpu.upload_bgra(size, &expected, size.row_bytes())?;
    gpu.dispatch(&passes)?;
    for pass in passes {
        filter_bgra(
            size,
            &expected,
            size.row_bytes(),
            &mut scratch,
            size.row_bytes(),
            pass,
        )?;
        std::mem::swap(&mut expected, &mut scratch);
    }
    gpu.read_bgra(&mut scratch, size.row_bytes())?;
    if scratch != expected {
        return Err(invalid("D3D11 shutter differs from the CPU reference"));
    }
    Ok(format!(
        "{} · D3D11 / HLSL · 97×53 BGRA · 5 passes · 0 mismatches",
        gpu.adapter_name()
    ))
}
pub use device::{Aperture, Detail, Optic};
pub use device::{Bgra, Border, CanvasStats, CanvasStyle, Fill, GpuCanvas, WebcamPose, WebcamShadow};
pub use device::{Placement, Sprite, Stamp, Strip};
