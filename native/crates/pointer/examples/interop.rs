//! Test adapter for reference/Check.ps1. All output stays in its unique fixture folder.
use mio_pointer::{load, read_library, replace_library, save};
use serde_json::Value;
use std::{env, fs, path::PathBuf};

fn main() {
    let dir = PathBuf::from(env::args_os().nth(1).unwrap());
    let mut doc: Value =
        serde_json::from_slice(&fs::read(dir.join("reference.recorduo")).unwrap()).unwrap();
    let track = load(&dir.join("reference.miopointer"), 1.).unwrap();
    assert_eq!(track.samples.len(), 4);
    assert_eq!(track.typing.as_ref().unwrap().len(), 2);
    assert_eq!(track.displayed_keys(true).len(), 2);
    let library = read_library(&doc).unwrap();
    assert_eq!(library[0].image, track.assets[0]);
    replace_library(&mut doc, &library).unwrap();
    save(&dir.join("roundtrip.miopointer"), &track, 1.).unwrap();
    doc["PointerPath"] = "./roundtrip.miopointer".into();
    fs::write(
        dir.join("roundtrip.recorduo"),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();

    let tour = PathBuf::from(env::var_os("MIO_TOUR_DIR").unwrap());
    let track = load(&tour.join("示例工程.miopointer"), 21.716667).unwrap();
    save(&dir.join("tour.miopointer"), &track, 21.716667).unwrap();
    // Reference ProjectStore checks local paths; reuse only the temporary
    // fixture media path. No footage is needed for sidecar verification.
    doc["SourceDuration"] = 21.716667.into();
    doc["PointerPath"] = "./tour.miopointer".into();
    fs::write(
        dir.join("tour.recorduo"),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
    let dense = load(&dir.join("dense.miopointer"), 3600.).unwrap();
    assert_eq!(dense.samples.len(), 450_000);
    save(&dir.join("dense-return.miopointer"), &dense, 3600.).unwrap();
    doc["SourceDuration"] = 3600.into();
    doc["PointerPath"] = "./dense-return.miopointer".into();
    fs::write(
        dir.join("dense-return.recorduo"),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
}
