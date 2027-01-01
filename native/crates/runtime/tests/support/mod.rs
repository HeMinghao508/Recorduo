//! Shared only by the two opt-in HTTPS integration tests.
use std::{env, fs, os::windows::fs::MetadataExt, path::PathBuf};

pub const OPT_IN: &str = "MIO_PINNED_HTTPS_TEST";

pub fn root() -> PathBuf {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    let local = project.join(".local");
    let work = local.join("native-app");
    let root = PathBuf::from(
        env::var_os("MIO_ORACLE_DIR").expect("Provide a new isolated check directory"),
    );
    assert_eq!(root.parent(), Some(work.as_path()));
    let name = root.file_name().unwrap().to_str().unwrap();
    assert!(
        name.len() > 6
            && name.starts_with("check-")
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    );
    for folder in [&local, &work, &root] {
        let info = fs::symlink_metadata(folder).unwrap();
        assert!(
            info.is_dir() && info.file_attributes() & 0x400 == 0,
            "No directory links"
        );
    }
    assert_eq!(
        root.canonicalize().unwrap().parent().unwrap(),
        work.canonicalize().unwrap()
    );
    root
}

pub fn fresh(kind: &str) -> PathBuf {
    assert_eq!(
        env::var(OPT_IN).as_deref(),
        Ok(kind),
        "Explicit HTTPS opt-in required"
    );
    let root = root();
    assert!(
        fs::read_dir(&root).unwrap().next().is_none(),
        "Use a new, empty check directory"
    );
    let home = root.join(kind);
    fs::create_dir(&home).unwrap();
    home
}
