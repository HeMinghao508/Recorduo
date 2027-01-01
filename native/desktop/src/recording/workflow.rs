//! Enter through the same project handoff used after recorder finalization.
//! The fixture supplies generated assets only. Never start a Sampler or device.
use super::*;
use mio_pointer::PointerSample;

pub(crate) fn install(host: &Host, path: PathBuf, mic: PathBuf) {
    let pointer = PointerTrack {
        samples: [0., 5.7]
            .into_iter()
            .map(|time| PointerSample {
                time,
                x: 0.09,
                y: 0.08,
                ..Default::default()
            })
            .collect(),
        typing: Some(vec![]),
        ..Default::default()
    };
    let take = Recording {
        path,
        microphone: Some(mic),
        pointer,
        camera: None,
        camera_error: None,
        microphone_error: None,
        speakers_error: None,
        recovery_reason: None,
    };
    let prefs = Preferences::new_user();
    let (_, warnings) = project(host, &take, &prefs, true, false).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let sidecar = take.path.with_extension("miopointer");
    let doc = take.path.with_extension("recorduo");
    let before = fs::read(&doc).unwrap();
    let model = store::load(&doc).unwrap();
    assert_eq!(model.metadata["Source"], json!(take.path));
    assert_eq!(model.metadata["SystemAudio"], true);
    assert_eq!(model.metadata["Microphone"]["Path"], json!(take.microphone));
    assert_eq!(
        mio_pointer::load(&sidecar, model.source_duration).unwrap(),
        take.pointer
    );
    assert!(model.visual[0].is_empty());
    // A second take claiming the same paths must leave the original intact.
    assert!(project(host, &take, &prefs, true, false).is_err());
    assert_eq!(fs::read(&doc).unwrap(), before);
}
