//! Standalone executable so GetProcessHandleCount measures only this test.
use mio_core::model::Model;
use mio_media::Codecs;
use mio_player::{Decoder, Grid, Stop};
use std::{
    env, fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

fn count() -> u32 {
    let mut n = 0;
    assert_ne!(
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) },
        0
    );
    n
}
#[test]
fn repeated_failed_seek_and_close_do_not_leak() {
    let codecs = Codecs::open(&PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap();
    let tour = PathBuf::from(env::var_os("MIO_TOUR_DIR").unwrap());
    let mut doc: serde_json::Value =
        serde_json::from_slice(&fs::read(tour.join("示例工程.recorduo")).unwrap()).unwrap();
    let path = env::temp_dir().join(format!(
        "failed seek & raw ({}) 中文.mp4",
        std::process::id()
    ));
    fs::File::create_new(&path).unwrap();
    fs::write(&path, b"invalid source").unwrap();
    doc["Source"] = serde_json::json!(&path);
    let model = Arc::new(Model::parse(doc).unwrap());
    let run = |n| {
        for i in 0..n {
            let session = Stop::default();
            let mut decoder = Decoder::new(
                model.clone(),
                codecs.clone(),
                Grid::source(&model, if i % 2 == 0 { 640 } else { 128 }).unwrap(),
                0,
                session.clone(),
            )
            .unwrap();
            let request = Stop::default();
            let error = decoder.frame_cancellable(1., false, &request).unwrap_err();
            assert!(!error.is_empty() && error.chars().count() <= 4096);
            request.cancel();
            request.cancel();
            session.cancel();
            session.cancel();
        }
    };
    run(2);
    let before = count();
    let now = Instant::now();
    run(16);
    assert!(now.elapsed() < Duration::from_secs(15));
    let after = count();
    println!("16 failed anonymous/named seeks, handles {before} -> {after}");
    assert!(after <= before);
    fs::remove_file(path).unwrap();
}
