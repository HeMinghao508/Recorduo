use mio_capture::{
    Cancel, Result,
    protocol::{self, Request, Status},
    session::{Companions, Recorder},
    source::Source,
};
use mio_pointer::PointerTrack;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
struct Pending(AtomicBool);
impl Companions for Pending {
    fn wait_ready(&self, token: &Cancel) -> Result<()> {
        self.0.store(true, Ordering::Release);
        while !token.cancelled() {
            thread::sleep(Duration::from_millis(2));
        }
        token.check()
    }
    fn begin(&self, _: &Request) -> Result<()> {
        panic!("waiting must not start other inputs")
    }
    fn running(&self, _: bool) {
        panic!("no input expected")
    }
    fn finish_pointer(&self) -> Result<PointerTrack> {
        panic!("no sidecar")
    }
    fn dispose(&self) {}
}
#[test]
fn reservation_before_camera_and_private_utf8_limits() {
    let file = std::env::temp_dir().join(format!("capture-{}.mp4", uuid::Uuid::new_v4()));
    let src = Source::Window {
        handle: 10,
        owner: 1,
    };
    for fps in [0, 121] {
        assert!(Request::new(&src, &file, fps, None, None).is_err());
    }
    let request = Request::new(&src, &file, 60, Some("".into()), None).unwrap();
    let mut input = std::io::Cursor::new(format!("{}\r\n", request.encode().unwrap()));
    let decoded: Request =
        serde_json::from_str(&protocol::line(&mut input).unwrap().unwrap()).unwrap();
    assert_eq!(request, decoded);
    for malformed in [vec![255, b'\n'], vec![0; 65550], b"partial".to_vec()] {
        assert!(protocol::line(&mut std::io::Cursor::new(malformed)).is_err());
    }
    assert!(Status::parse("mic-error {").is_err());
    let controller = Recorder::new(file.parent().unwrap().to_owned());
    let side = Arc::new(Pending(AtomicBool::new(false)));
    thread::scope(|s| {
        let startup = s.spawn(|| controller.start(request.clone(), side.clone()));
        let t = Instant::now();
        while !side.0.load(Ordering::Acquire) {
            assert!(t.elapsed() < Duration::from_secs(2));
            thread::yield_now();
        }
        assert!(controller.start(request.clone(), side.clone()).is_err());
        controller.dispose();
        controller.dispose();
        assert!(startup.join().unwrap().is_err());
    });
    assert!(!file.exists());
    assert!(controller.start(request, side).is_err());
}
