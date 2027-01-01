//! Per-process installation of the small, hash-verified coefficient file.
//! Never fetch from a renderer, input handler, or timeline worker.
use mio_transcription::{Cancel, models::UPSCALE_X2};
use std::{
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU8, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const IDLE: u8 = 0;
const LOADING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;
static PHASE: AtomicU8 = AtomicU8::new(IDLE);
static WORKER: Mutex<Option<(Cancel, JoinHandle<()>)>> = Mutex::new(None);

pub fn engine() -> &'static str {
    mio_gpu::sr::engine()
}

pub fn status() -> &'static str {
    match PHASE.load(Ordering::Acquire) {
        READY => "ready",
        LOADING => "loading",
        FAILED => "failed",
        _ => "idle",
    }
}

fn load(home: &Path, cancel: &Cancel) -> Result<(), String> {
    if cancel.is_cancelled() {
        return Err("已取消下载".into());
    }
    UPSCALE_X2.ensure(home, cancel, |_| {})?;
    let data = UPSCALE_X2.checked_bytes(home, cancel)?;
    mio_gpu::sr::install_verified(&data)
}

pub fn request(home: &Path, retry: bool) {
    let mut worker = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let old = PHASE.load(Ordering::Acquire);
    if old != IDLE && !(retry && old == FAILED) {
        return;
    }
    PHASE.store(LOADING, Ordering::Release);
    let home = home.to_path_buf();
    let cancel = Cancel::default();
    let token = cancel.clone();
    match std::thread::Builder::new()
        .name("sr-model".into())
        .spawn(move || {
            let ok = crate::launch::guard(|| load(&home, &token)).is_ok();
            PHASE.store(if ok { READY } else { FAILED }, Ordering::Release);
        }) {
        Ok(handle) => *worker = Some((cancel, handle)),
        Err(_) => PHASE.store(FAILED, Ordering::Release),
    }
}

// Called after the preview and export workers have stopped requesting SR.
pub fn shutdown() {
    let job = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((cancel, thread)) = job {
        cancel.cancel();
        let _ = thread.join();
    }
}

// Export never switches from unenhanced to enhanced frames halfway through.
// A failed download leaves the destination untouched and permits a retry.
pub fn for_export(home: &Path, cancel: &Cancel) -> Result<(), String> {
    request(home, false);
    let start = Instant::now();
    loop {
        if cancel.is_cancelled() {
            return Err("已取消导出".into());
        }
        match PHASE.load(Ordering::Acquire) {
            READY => return Ok(()),
            LOADING if start.elapsed() < Duration::from_secs(25) => {
                std::thread::sleep(Duration::from_millis(30))
            }
            _ => return Err("超分辨率模型未就绪，请在设置中重试或关闭超分辨率后导出。".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sr_cancel_before_start_skips_installation() {
        let cancel = Cancel::default();
        cancel.cancel();
        let home = std::env::temp_dir().join(format!("sr-cancel-{}", std::process::id()));
        assert!(load(&home, &cancel).is_err());
        assert!(!home.exists());
    }
    #[test]
    #[ignore = "explicit pinned download to an isolated test profile"]
    fn sr_online_verified_model_and_cached_reopen() {
        let home = std::env::temp_dir().join(format!("sr-model-{}", std::process::id()));
        assert!(!UPSCALE_X2.path(&home).exists());
        load(&home, &Cancel::default()).unwrap();
        let path = UPSCALE_X2.path(&home);
        let modified = path.metadata().unwrap().modified().unwrap();
        load(&home, &Cancel::default()).unwrap();
        assert_eq!(modified, path.metadata().unwrap().modified().unwrap());
        assert!(mio_gpu::sr::ready());
        std::fs::write(&path, vec![0; UPSCALE_X2.bytes() as usize]).unwrap();
        assert!(UPSCALE_X2.checked_bytes(&home, &Cancel::default()).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
