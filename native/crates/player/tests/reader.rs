use mio_core::model::Model;
use mio_media::Codecs;
use mio_player::{Decoder, Grid, Stop, webcam::WebcamSource};
use std::{
    env, fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
fn tour() -> (Arc<Model>, Codecs) {
    let dir = PathBuf::from(env::var_os("MIO_TOUR_DIR").unwrap());
    let mut doc: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("示例工程.recorduo")).unwrap()).unwrap();
    for key in ["/Source", "/PointerPath", "/Webcam/Replacement/Path"] {
        let path = doc.pointer_mut(key).unwrap();
        *path = dir
            .join(path.as_str().unwrap().strip_prefix("./").unwrap())
            .to_str()
            .unwrap()
            .into();
    }
    let codecs = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    (Arc::new(Model::parse(doc).unwrap()), codecs)
}
#[test]
fn cancellation_is_request_local() {
    let (m, codecs) = tour();
    let mut d = Decoder::new(
        m.clone(),
        codecs,
        Grid::source(&m, m.width).unwrap(),
        0,
        Stop::default(),
    )
    .unwrap();
    let old = Stop::default();
    let first = d.frame_cancellable(0., false, &old).unwrap();
    old.cancel();
    let _ = d.frame(0.04, false).unwrap();
    assert_eq!(d.seeks(), 1);
    assert!(d.frame_cancellable(1., false, &old).is_err());
    assert_eq!(d.seeks(), 1);
    let cancel = Stop::default();
    let trigger = cancel.clone();
    let start = Instant::now();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(3));
        trigger.cancel();
    });
    let result = d.frame_cancellable(8.3, false, &cancel);
    handle.join().unwrap();
    assert!(result.is_err() && start.elapsed() < Duration::from_secs(4));
    let recovered = d.frame(0., false).unwrap();
    assert!(first == recovered);
    drop(d);
    assert!(first == recovered);
}
#[test]
fn camera_remains_separate_from_the_screen() {
    let (m, codecs) = tour();
    let mut camera = WebcamSource::new(m.clone(), codecs, 180, 0, Stop::default()).unwrap();
    let old = camera.frame(0.9, true).unwrap().unwrap();
    let edge = camera.edge();
    assert_eq!(old.len(), (edge * edge * 4) as usize);
    let changed = Arc::new(m.split(0.5).unwrap());
    camera.update(changed).unwrap();
    assert!(camera.frame(0.9, true).unwrap().unwrap() == old);
    let mut hidden = m.to_document();
    hidden["Webcam"]["Visible"] = false.into();
    camera
        .update(Arc::new(Model::parse(hidden).unwrap()))
        .unwrap();
    assert!(camera.frame(0., true).unwrap().is_none());
    assert_eq!(camera.edge(), 0);
    drop(camera);
    assert_eq!(old.len(), (edge * edge * 4) as usize);
}
