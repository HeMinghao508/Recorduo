use mio_gpu::{FrameSize, GpuCanvas, GpuShutter};
use std::{
    process::Command,
    sync::mpsc::sync_channel,
    time::{Duration, Instant},
};

#[test]
fn two_owners_release_and_queued_lifetime() {
    let t = Instant::now();
    let (ready, started) = sync_channel(1);
    let (resume, wait) = sync_channel(1);
    let worker = std::thread::spawn(move || {
        let size = FrameSize::new(128, 64).unwrap();
        let first = GpuCanvas::new(size).unwrap();
        ready.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(30)).unwrap();
        drop(first);
    });
    let size = FrameSize::new(193, 117).unwrap();
    let mut second = GpuCanvas::new(size).unwrap();
    started.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(GpuShutter::new().is_err());
    println!("Two-owner cold start {:?}, third rejected", t.elapsed());
    let queued = second.enqueue_readback(None).unwrap();
    assert!(second.enqueue_readback(Some(queued)).is_err());
    resume.send(()).unwrap();
    worker.join().unwrap();
    let mut active = GpuCanvas::new(size).unwrap();
    let mut slot = second.enqueue_readback(None).unwrap();
    let mut out = vec![0; size.row_bytes() * size.height()];
    assert!(slot.consume(&mut out, 1).is_err());
    slot.consume(&mut out, size.row_bytes()).unwrap();
    assert!(slot.consume(&mut out, size.row_bytes()).is_err());
    assert!(active.enqueue_readback(Some(slot)).is_err());
    let mut held = second.enqueue_readback(None).unwrap();
    drop(second);
    held.consume(&mut out, size.row_bytes()).unwrap();
    drop(held);
    let mut released = GpuShutter::new().unwrap();
    for (w, h) in [(97, 53), (960, 540), (640, 480), (17, 19)] {
        let size = FrameSize::new(w, h).unwrap();
        let pixels = [43, 91, 77, 220].repeat(w * h);
        released.upload_bgra(size, &pixels, w * 4).unwrap();
        released.release_textures();
        assert!(released.current_texture().is_none());
    }
}
#[test]
fn forced_cpu_in_an_isolated_process() {
    if std::env::var_os("MIO_TEST_FORCE_CPU").is_some() {
        let failure = GpuShutter::new().err().unwrap();
        assert!(failure.message().contains("MIO_CPU_SHUTTER"));
        return;
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "forced_cpu_in_an_isolated_process"])
        .env("MIO_TEST_FORCE_CPU", "1")
        .env("MIO_CPU_SHUTTER", "1")
        .status()
        .unwrap();
    assert!(status.success());
}
