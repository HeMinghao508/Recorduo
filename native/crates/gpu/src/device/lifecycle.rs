use super::*;

// Keep the GPU unit tests below the process-wide two-worker limit.
pub(super) static HARDWARE: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[derive(Default)]
pub(super) struct Faults {
    pub memory: Option<(u64, u64)>,
    pub removed: bool,
}
#[test]
fn memory_pressure_and_loss() -> Result<()> {
    let _worker = HARDWARE.lock().unwrap();
    let size = FrameSize::new(193, 117)?;
    let mut gpu = GpuShutter::new()?;
    let bytes = size.width * size.height * 4;
    let src = vec![107; bytes];
    let mut out = vec![123; bytes];
    gpu.upload_bgra(size, &src, size.row_bytes())?;
    let used = 100 * 1024 * 1024;
    let needed = used + (32 << 20) + bytes as u64;
    for budget in [0, used - 1, needed - 1] {
        gpu.faults.memory = Some((used, budget));
        assert!(gpu.read_bgra(&mut out, size.row_bytes()).is_err());
        assert_eq!(gpu.transfers().readbacks, 0);
        assert!(out.iter().all(|&v| v == 123));
    }
    gpu.faults.memory = Some((used, needed));
    gpu.read_bgra(&mut out, size.row_bytes())?;
    assert_eq!(src, out);
    gpu.faults.removed = true;
    let error = gpu.upload_bgra(size, &src, size.row_bytes()).unwrap_err();
    assert_eq!(error.code(), DXGI_ERROR_DEVICE_REMOVED);
    assert_eq!(gpu.transfers().frame_uploads, 1);
    drop(gpu);
    let mut fresh = GpuShutter::new()?;
    fresh.upload_bgra(size, &src, size.row_bytes())?;
    fresh.read_bgra(&mut out, size.row_bytes())?;
    assert_eq!(src, out);
    Ok(())
}
