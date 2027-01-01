//! A cancellable readiness barrier. No devices, desktop queries or child processes.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

struct Waiting {
    ready: SyncSender<()>,
    disposed: AtomicBool,
}
impl Companions for Waiting {
    fn wait_ready(&self, token: &Cancel) -> Result<()> {
        self.ready.send(()).unwrap();
        token.delay(Duration::from_secs(5))?;
        Err("test timed out".into())
    }
    fn begin(&self, _: &Request) -> Result<()> {
        panic!("startup cancellation reached the sampler")
    }
    fn running(&self, _: bool) {
        panic!("late activation");
    }
    fn finish_pointer(&self) -> Result<PointerTrack> {
        panic!("unexpected project")
    }
    fn dispose(&self) {
        self.disposed.store(true, Ordering::Release);
    }
}

#[test]
fn cancel_during_startup_wakes_readiness_and_does_not_start_sampling() {
    let (tx, rx) = mpsc::sync_channel(1);
    let side = Arc::new(Waiting {
        ready: tx,
        disposed: AtomicBool::new(false),
    });
    let recorder = Recorder::new(PathBuf::new());
    let source = crate::source::Source::Window {
        handle: 1,
        owner: std::process::id().saturating_add(1),
    };
    let path = std::env::temp_dir().join(format!("mio-cancel-{}.mp4", uuid::Uuid::new_v4()));
    let req = Request::new(&source, &path, 60, None, None).unwrap();
    thread::scope(|scope| {
        let task = scope.spawn(|| recorder.start(req, side.clone()));
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let now = Instant::now();
        assert!(recorder.cancel_startup());
        assert!(!recorder.cancel_startup());
        assert_eq!(task.join().unwrap().unwrap_err(), "录制已取消");
        assert!(now.elapsed() < Duration::from_secs(2));
    });
    assert!(side.disposed.load(Ordering::Acquire));
    assert!(!path.exists());
    assert!(recorder.0.inner.lock().unwrap().process.is_none());
}

#[test]
fn startup_cancel_and_ack_are_mutually_exclusive() {
    let cancelled = Recorder::new(PathBuf::new());
    assert!(cancelled.cancel_startup());
    assert!(
        cancelled
            .0
            .status(Status::Stage(Stage::Recording))
            .unwrap()
            .is_err()
    );
    assert_eq!(cancelled.status().elapsed, 0.);
    assert!(cancelled.0.started.wait(Duration::ZERO).unwrap().is_err());
    let live = Recorder::new(PathBuf::new());
    assert!(live.0.status(Status::Stage(Stage::Recording)).is_none());
    assert!(!live.cancel_startup());
    assert!(live.0.status(Status::Stage(Stage::Paused)).is_none());
    assert!(!live.cancel_startup());
    assert!(!live.0.cancel.cancelled());
}
