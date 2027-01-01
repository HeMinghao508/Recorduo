//! U131–132. Use the real pinned models, WinHTTP transport and production
//! cancellation token. Never run inference or open devices in this check.
#![cfg(windows)]
#[path = "../../runtime/tests/support/mod.rs"]
mod support;
use mio_transcription::{
    Cancel,
    models::{Builtin, SILERO, TINY},
};
use std::{
    fs::{self, File},
    path::Path,
    io::Write,
    os::windows::fs::OpenOptionsExt,
};

#[test]
#[ignore = "Contacts the pinned Silero provider only with MIO_PINNED_HTTPS_TEST=speech"]
fn silero_cancel_retry_and_verified_reuse() {
    let home = support::fresh("speech");
    let path = SILERO.path(&home);
    let models = path.parent().unwrap();
    fs::create_dir(models).unwrap();
    let prior = b"synthetic incomplete cache";
    File::create_new(&path).unwrap().write_all(prior).unwrap();

    let cancel = Cancel::default();
    let result = SILERO.ensure(&home, &cancel, |fraction| {
        assert!(fraction > 0. && fraction < 1.);
        println!(
            "Silero VAD: cancelling live reception at {:.0}%",
            fraction * 100.
        );
        cancel.cancel();
    });
    assert_eq!(fs::read(&path).unwrap(), prior);
    assert_eq!(fs::read_dir(models).unwrap().count(), 1);
    assert!(
        cancel.is_cancelled(),
        "Transfer failed before cancellation: {result:?}"
    );
    assert_eq!(result.unwrap_err(), "语音任务已取消");
    println!("Cancelled: prior cache retained, partial file removed");

    install_and_reuse(&home, SILERO);
}

#[test]
#[ignore = "Contacts the pinned Tiny provider only with MIO_PINNED_HTTPS_TEST=speech"]
fn tiny_install_and_verified_reuse() {
    install_and_reuse(&support::fresh("speech"), TINY);
}

fn install_and_reuse(home: &Path, model: Builtin) {
    let token = Cancel::default();
    let path = model.path(home);
    let mut last = 0.;
    println!("Starting {} through WinHTTP", model.name());
    model
        .ensure(home, &token, |fraction| {
            assert!(fraction > last && fraction <= 1.);
            last = fraction;
        })
        .expect("pinned HTTPS model install");
    assert_eq!(last, 1.);
    assert_eq!(fs::metadata(&path).unwrap().len(), model.bytes());
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert!(model.installed(home, &token).unwrap());
    println!(
        "{}: received {} bytes, SHA-256 verified",
        model.name(),
        model.bytes()
    );

    // Deny modifications between the offline check and the cache hit.
    let _guard = File::options().read(true).share_mode(1).open(&path).unwrap();
    assert!(model.installed(home, &token).unwrap());
    model
        .ensure(home, &token, |_| {
            panic!("unexpected download during cache reuse")
        })
        .unwrap();
    println!("{}: verified cache reused without transfer", model.name());
}
