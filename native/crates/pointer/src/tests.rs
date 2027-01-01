use super::*;
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Dir(PathBuf);
impl Dir {
    fn create() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "pointer-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("track.miopointer")
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.path());
        fs::remove_dir(&self.0).unwrap();
    }
}

fn archive(bytes: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(bytes).unwrap();
    gz.finish().unwrap()
}
fn decode(value: Value) -> Result<PointerTrack, String> {
    stream::decode(archive(&serde_json::to_vec(&value).unwrap()).as_slice(), 1.)
}
const BASE: &str = r#"{"Samples":[],"Clicks":[],"Keys":[]}"#;

#[test]
fn tour_load_and_atomic_round_trip() {
    let root = PathBuf::from(env::var_os("MIO_TOUR_DIR").expect("Load tools/Env.ps1"));
    let doc: Value =
        serde_json::from_slice(&fs::read(root.join("示例工程.recorduo")).unwrap()).unwrap();
    validate_library(&doc).unwrap();
    let sec = doc["SourceDuration"].as_f64().unwrap();
    let track = load(&root.join("示例工程.miopointer"), sec).unwrap();
    assert_eq!((track.samples.len(), track.clicks.len()), (951, 9));
    assert_eq!(track.samples[0].time, 0.07852522132472473);
    assert_eq!(track.samples[0].shape, "arrow");
    assert!(track.keys.is_empty() && track.typing.is_none());
    let dir = Dir::create();
    save(&dir.path(), &track, sec).unwrap();
    assert_eq!(load(&dir.path(), sec).unwrap(), track);
    let mut malformed = track.clone();
    malformed.samples[0].asset = 0;
    assert!(save(&dir.path(), &malformed, sec).is_err());
    assert_eq!(load(&dir.path(), sec).unwrap(), track);
    save(&dir.path(), &PointerTrack::default(), sec).unwrap();
    assert_eq!(load(&dir.path(), sec).unwrap(), PointerTrack::default());
}

#[test]
fn gzip_concatenation_crc_truncation_and_json_end() {
    let valid = archive(BASE.as_bytes());
    for n in [0, 1, 7, valid.len() / 2, valid.len() - 8, valid.len() - 1] {
        assert!(stream::decode(&valid[..n], 1.).is_err());
    }
    let mut corrupt = valid.clone();
    corrupt[valid.len() - 8] ^= 1;
    assert!(stream::decode(&corrupt[..], 1.).is_err());
    let split = [
        archive(&BASE.as_bytes()[..13]),
        archive(&BASE.as_bytes()[13..]),
    ]
    .concat();
    assert_eq!(
        stream::decode(&split[..], 1.).unwrap(),
        PointerTrack::default()
    );
    for suffix in [archive(BASE.as_bytes()), archive(b" x"), vec![1, 2, 3]] {
        let malformed = [valid.clone(), suffix].concat();
        assert!(stream::decode(&malformed[..], 1.).is_err());
    }
}

#[test]
fn actual_inflated_budget_across_members_exact_and_over() {
    let secs = 0.01;
    let limit = budget(secs).unwrap();
    assert_eq!(limit, 32 * 1024 * 1024 + 256_000);
    assert_eq!(budget(1.0001).unwrap(), limit + 256_000);
    assert_eq!(budget(f64::MAX).unwrap(), (i64::MAX / 2) as u64);
    for t in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(budget(t).is_err());
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    let mut rest = limit as usize - BASE.len();
    let chunk = [b' '; 65536];
    while rest != 0 {
        let n = rest.min(chunk.len());
        gz.write_all(&chunk[..n]).unwrap();
        rest -= n;
    }
    let mut bytes = [archive(BASE.as_bytes()), gz.finish().unwrap()].concat();
    assert!(bytes.len() < 1024 * 1024);
    assert!(stream::decode(&bytes[..], secs).is_ok());
    bytes.extend(archive(b" "));
    assert!(stream::decode(&bytes[..], secs).is_err());
    assert!(stream::decode(&bytes[..], 3600.).is_ok());
    assert!(stream::decode(&archive(BASE.as_bytes())[..], f64::MAX).is_ok());
}

#[test]
fn json_depth_including_unknown_extension_fields() {
    for depth in [15, 16] {
        let text = format!(
            r#"{{"Samples":[],"Clicks":[],"Keys":[],"Extra":{}{} }}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        );
        assert_eq!(
            stream::decode(&archive(text.as_bytes())[..], 2.).is_ok(),
            depth == 15
        );
    }
    let extension = format!("{}{}", "[".repeat(200), r#"\\""{"#);
    assert!(decode(json!({"Samples":[],"Clicks":[],"Keys":[],"Reserved":extension})).is_ok());
}

#[test]
fn sparse_sample_defaults_escaped_names_and_unshared_extensions() {
    let data = r#"{"Samples":[{},{"Sh\u0061pe":"\u0061rrow","Extra":[{"a":1}]},{"Shape":"Arrow"},{"Shape":"外部形态"},{"Shape":"外部形态"}],"Clicks":[{}],"Keys":[]}"#;
    let track = stream::decode(&archive(data.as_bytes())[..], 1.).unwrap();
    assert_eq!(track.samples[0], PointerSample::default());
    assert_eq!(track.samples[0].asset, -1);
    assert!(!track.samples[0].down);
    assert_eq!(
        track.samples[0].shape.as_ptr(),
        track.samples[1].shape.as_ptr()
    );
    assert!(matches!(track.samples[2].shape, Cow::Owned(_)));
    assert_ne!(
        track.samples[3].shape.as_ptr(),
        track.samples[4].shape.as_ptr()
    );
    assert_eq!(track.clicks[0], ClickEvent::default());
    for s in SHAPES {
        let item: PointerSample = serde_json::from_value(json!({"Shape":s})).unwrap();
        assert!(matches!(item.shape, Cow::Borrowed(_)));
    }
}

#[test]
fn required_arrays_and_order_for_every_event_type() {
    let root: Value = serde_json::from_str(BASE).unwrap();
    for key in ["Samples", "Clicks", "Keys"] {
        let mut invalid = root.clone();
        invalid.as_object_mut().unwrap().remove(key);
        assert!(decode(invalid).is_err());
    }
    for key in ["Samples", "Clicks", "Keys", "Taps", "DisplayKeys", "Typing"] {
        let mut v = root.clone();
        let event = |t: f64| {
            if key == "Taps" {
                json!(t)
            } else {
                json!({"Time":t,"Text":"Demo"})
            }
        };
        v[key] = json!([event(1.), event(1.)]);
        assert!(decode(v.clone()).is_ok());
        v[key] = json!([event(1.), event(0.)]);
        assert!(decode(v.clone()).is_err());
        v[key] = json!([event(-1.)]);
        assert!(decode(v.clone()).is_err());
        v[key] = json!([null]);
        assert!(decode(v).is_err());
    }
    for (key, value) in [
        ("Samples", json!([{"Asset":-2}])),
        ("Samples", json!([{"Asset":0}])),
        ("Samples", json!([{"X":-0.01}])),
        ("Clicks", json!([{"Y":1.01}])),
        ("Samples", json!([{"Shape":null}])),
        ("Keys", json!([{"Text":null}])),
        ("Taps", Value::Null),
        ("Assets", Value::Null),
    ] {
        let mut v = root.clone();
        v[key] = value;
        assert!(decode(v).is_err());
    }
    for t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(
            PointerTrack {
                taps: vec![t],
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}

#[test]
fn anonymous_typing_nullable_pair_and_legacy_distinction() {
    let mut data = json!({"Samples":[],"Clicks":[],"Keys":[],"Taps":[0.3,0.4]});
    let old = decode(data.clone()).unwrap();
    assert_eq!(old.typing, None);
    assert!(serde_json::to_value(&old).unwrap().get("Typing").is_none());
    data["Typing"] = json!([]);
    assert_eq!(decode(data.clone()).unwrap().typing, Some(vec![]));
    data["Typing"] = json!([{"Time":0.3},{"Time":0.4,"X":0,"Y":1}]);
    let track = decode(data.clone()).unwrap();
    let doc = serde_json::to_value(&track).unwrap();
    assert_eq!(doc["Typing"][0], json!({"Time":0.3}));
    let dir = Dir::create();
    save(&dir.path(), &track, 1.).unwrap();
    assert_eq!(load(&dir.path(), 1.).unwrap(), track);
    for bad in [
        json!({"X":0.4}),
        json!({"Y":0.4}),
        json!({"X":0.1,"Y":-1}),
        json!({"X":1.1,"Y":0}),
    ] {
        data["Typing"] = json!([bad]);
        assert!(decode(data.clone()).is_err());
    }
    let bad = TypingPoint {
        time: 0.,
        x: Some(f32::NAN),
        y: Some(0.),
    };
    assert!(
        PointerTrack {
            typing: Some(vec![bad]),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
}

#[test]
fn display_labels_use_utf16_units_and_explicit_opt_in() {
    let mut doc = json!({"Samples":[],"Clicks":[],"Keys":[{"Text":"Legacy"}],"DisplayKeys":[]});
    assert_eq!(
        decode(doc.clone()).unwrap().displayed_keys(true)[0].text,
        "Legacy"
    );
    doc["DisplayKeys"] = json!([{"Text":"Demo"}]);
    let track = decode(doc.clone()).unwrap();
    assert_eq!(track.displayed_keys(false)[0].text, "Legacy");
    assert_eq!(track.displayed_keys(true)[0].text, "Demo");
    for (label, ok) in [
        (String::new(), false),
        ("x".repeat(256), true),
        ("x".repeat(257), false),
        ("🖊".repeat(128), true),
        ("🖊".repeat(129), false),
    ] {
        doc["DisplayKeys"] = json!([{"Text":label}]);
        assert_eq!(decode(doc.clone()).is_ok(), ok);
    }
}

// Synthetic chunk envelopes exercise the pre-decode contract. Like the
// reference ProjectValidation, the future pixel decoder owns payload checks.
fn image(edge: u32, length: usize) -> CursorAsset {
    let mut png = vec![0_u8; length];
    png[..16].copy_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    png[16..20].copy_from_slice(&edge.to_be_bytes());
    png[20..24].copy_from_slice(&edge.to_be_bytes());
    png[33..37].copy_from_slice(&((length - 57) as u32).to_be_bytes());
    png[37..41].copy_from_slice(b"IDAT");
    png[length - 8..length - 4].copy_from_slice(b"IEND");
    CursorAsset {
        width: edge,
        height: edge,
        hot_x: 0,
        hot_y: 0,
        png,
    }
}
fn replacement(id: usize, asset: CursorAsset) -> CursorReplacement {
    CursorReplacement {
        fingerprint: format!("{id:064x}"),
        image: asset,
    }
}

#[test]
fn png_header_chunk_framing_and_hotspots() {
    let source = image(32, 64);
    let valid = |asset| assets::validate_assets(&[asset]).is_ok();
    assert!(valid(source.clone()));
    for bad in [
        image(0, 64),
        image(513, 64),
        image(1, 57),
        CursorAsset {
            hot_y: 32,
            ..source.clone()
        },
        CursorAsset {
            hot_x: 32,
            ..source.clone()
        },
        CursorAsset {
            height: 31,
            ..source.clone()
        },
        CursorAsset {
            width: 31,
            ..source.clone()
        },
        CursorAsset {
            png: vec![0; 56],
            ..source.clone()
        },
    ] {
        assert!(!valid(bad));
    }
    for index in [0, 11, 12, 19, 23, 33, 36, 37, 55, 56] {
        let mut bad = source.clone();
        bad.png[index] ^= 1;
        assert!(!valid(bad), "byte {index}");
    }
    let mut repeated = source.clone();
    repeated.png[37..41].copy_from_slice(b"IHDR");
    assert!(!valid(repeated));
    let mut tail = source.clone();
    tail.png.push(0);
    assert!(!valid(tail));
    let mut truncated = source;
    truncated.png.pop();
    assert!(!valid(truncated));
}

#[test]
fn library_identity_case_count_and_transactional_replace() {
    let mut doc = json!({"Cursor":{"Style":"tahoe"}});
    validate_library(&doc).unwrap();
    let mut entries: Vec<_> = (0..64).map(|i| replacement(i, image(1, 64))).collect();
    replace_library(&mut doc, &entries).unwrap();
    assert_eq!(read_library(&doc).unwrap(), entries);
    assert_eq!(doc["Cursor"]["Style"], "tahoe");
    let original = doc.clone();
    entries.push(replacement(64, image(1, 64)));
    assert!(replace_library(&mut doc, &entries).is_err());
    entries.pop();
    entries[0].fingerprint = entries[10].fingerprint.to_uppercase();
    assert!(replace_library(&mut doc, &entries).is_err());
    assert_eq!(doc, original);
    for id in [
        "g".repeat(64),
        "f".repeat(63),
        "F".repeat(65),
        "文".repeat(64),
    ] {
        doc["Cursor"]["Library"][0]["Fingerprint"] = id.into();
        assert!(validate_library(&doc).is_err());
    }
    for invalid in [
        json!({"Cursor":null}),
        json!({"Cursor":{"Library":null}}),
        json!({"Cursor":{"Library":[null]}}),
    ] {
        assert!(validate_library(&invalid).is_err());
    }
}

#[test]
fn exact_library_and_track_storage_limits() {
    const TWO: usize = 2 * 1024 * 1024;
    let png = image(1, TWO);
    let mut doc = json!({});
    let mut entries: Vec<_> = (0..3).map(|i| replacement(i, png.clone())).collect();
    replace_library(&mut doc, &entries).unwrap();
    validate_library(&doc).unwrap();
    entries.push(replacement(3, image(1, 64)));
    assert!(replace_library(&mut doc, &entries).is_err());
    let mut assets = vec![png; 8];
    assets::validate_assets(&assets).unwrap();
    assets.push(image(1, 64));
    assert!(assets::validate_assets(&assets).is_err());
    assert!(assets::validate_assets(&[image(1, TWO + 1)]).is_err());
    let mut decoded = vec![image(512, 64); 64];
    assets::validate_assets(&decoded).unwrap();
    decoded.push(image(1, 64));
    assert!(assets::validate_assets(&decoded).is_err());
    let mut count = vec![image(1, 64); 512];
    assets::validate_assets(&count).unwrap();
    count.push(image(1, 64));
    assert!(assets::validate_assets(&count).is_err());
    assert!(decode(json!({"Samples":[],"Clicks":[],"Keys":[],"Assets":count})).is_err());
}

#[test]
fn stored_png_base64_and_sample_indices() {
    let mut doc = json!({"Samples":[{"Asset":0,"Shape":"custom"}],"Clicks":[],"Keys":[],
        "Assets":[{"Width":1,"Height":1,"HotX":0,"HotY":0,
            "Png":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}]});
    let track = decode(doc.clone()).unwrap();
    let dir = Dir::create();
    save(&dir.path(), &track, 1.).unwrap();
    assert_eq!(load(&dir.path(), 1.).unwrap(), track);
    assert_eq!(
        serde_json::to_value(&track).unwrap()["Assets"],
        doc["Assets"]
    );
    doc["Samples"][0]["Asset"] = 1.into();
    assert!(decode(doc.clone()).is_err());
    doc["Samples"][0]["Asset"] = 0.into();
    doc["Assets"][0]["Png"] = "invalid-base64".into();
    assert!(decode(doc).is_err());
}

#[test]
fn named_records_cannot_be_replaced_with_positional_arrays() {
    for value in [
        json!([[], [], []]),
        json!({"Samples":[[]],"Clicks":[],"Keys":[]}),
        json!({"Samples":[],"Clicks":[],"Keys":[],"Typing":[[]]}),
    ] {
        assert!(decode(value).is_err());
    }
}

#[test]
#[cfg(windows)]
fn locked_destination_keeps_original_and_removes_partial() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Dir::create();
    let before = PointerTrack::default();
    save(&dir.path(), &before, 1.).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(dir.path())
        .unwrap();
    let after = PointerTrack {
        taps: vec![0.1],
        ..Default::default()
    };
    assert!(save(&dir.path(), &after, 1.).is_err());
    drop(lock);
    assert_eq!(load(&dir.path(), 1.).unwrap(), before);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}
