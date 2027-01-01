//! Opt-in bounded-queue and cancellation test on two separate D3D11 devices.
use mio_gpu::{FrameSize, GpuShutter};
use mio_nvenc::Encoder;
use std::{
    ffi::c_void,
    fs::File,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn GetProcessHandleCount(process: *mut c_void, handles: *mut u32) -> i32;
}
fn handles() -> u32 {
    let mut n = 0;
    // SAFETY: the current-process pseudo-handle needs no close.
    assert_ne!(
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) },
        0
    );
    n
}

#[test]
#[ignore = "Requires NVENC 13.0 and D3D11 NV12 stores"]
fn bounded_sessions() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join(format!(
        "nvenc-test-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let size = FrameSize::new(640, 368).unwrap();
    let make = |color| {
        let mut gpu = GpuShutter::new().unwrap();
        gpu.upload_bgra(size, &vec![color; 640 * 368 * 4], 640 * 4)
            .unwrap();
        gpu
    };
    let a = make(74);
    let b = make(136);
    let mut initial = None;
    let mut peak = 0;
    for round in 0..14 {
        let path = dir.join(format!("session-{round}.ts"));
        let file = File::create_new(&path).unwrap();
        let mut enc = Encoder::open(file, &a, 640, 368, 60, 21).unwrap();
        let err = enc.push(&b).unwrap_err().to_string();
        assert!(err.contains("cross-device"), "{err}");
        let frames = if round % 2 == 0 { 7 } else { 267 };
        for _ in 0..frames {
            enc.push(&a).unwrap();
        }
        if round % 2 == 0 {
            drop(enc);
        } else {
            let stats = enc.finish().unwrap();
            assert_eq!(stats.frames, frames);
            assert!(stats.peak_slots <= 32);
            peak = peak.max(stats.peak_slots);
        }
        assert_eq!(a.transfers().readbacks, 0);
        assert_eq!(b.transfers().readbacks, 0);
        assert_eq!(a.transfers().frame_uploads, 1);
        assert_eq!(b.transfers().frame_uploads, 1);
        let n = handles();
        if round == 3 {
            initial = Some(n);
        }
        if let Some(start) = initial {
            assert!(n <= start + 4, "process handles grew from {start} to {n}");
        }
    }
    println!(
        "14 sessions, 7 cancellations, peak {peak} slots, process handles after warm-up {} -> {}",
        initial.unwrap(),
        handles()
    );
}
