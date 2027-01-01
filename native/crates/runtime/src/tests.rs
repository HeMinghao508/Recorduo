use super::*;
pub(super) struct Temp(pub PathBuf);
pub(super) fn temp() -> Temp {
    let path = std::env::temp_dir().join(format!("mio-component-{:x}", getrandom::u64().unwrap()));
    fs::create_dir(&path).unwrap();
    Temp(path)
}
impl Drop for Temp {
    fn drop(&mut self) {
        let tmp = std::env::temp_dir().canonicalize().unwrap();
        let resolved = self.0.canonicalize().unwrap();
        assert!(
            resolved.parent() == Some(tmp.as_path())
                && resolved
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("mio-component-")
        );
        // Only the uniquely created, isolated fixture. No recursion into junctions.
        fs::remove_dir_all(&self.0).unwrap();
    }
}
#[test]
fn locations_use_marker_and_keep_project_data_out() {
    let temp = temp();
    let root = &temp.0;
    let local = root.join("local");
    let a = Layout::resolve(root, Some(local.clone().into_os_string()), true).unwrap();
    assert_eq!(
        a.root(),
        local.join("Recorduo-Rust/Components").join(VERSION)
    );
    assert_eq!(a.ffmpeg(), a.root().join("ffmpeg"));
    let old = Layout::legacy_cache(root, local.into_os_string()).unwrap();
    assert_eq!(
        old.root(),
        root.join("local/MioStudio-Rust/Components").join(VERSION)
    );
    assert!(old.managed() && !old.root().exists());
    assert!(Layout::resolve(root, None, true).is_err());
    let dev = Layout::resolve(root, None, false).unwrap();
    assert_eq!(dev.ffmpeg(), root.join("ffmpeg"));
    fs::write(root.join("portable.flag"), []).unwrap();
    let b = Layout::resolve(root, None, true).unwrap();
    assert_eq!(b.root(), root.join("UserData/Components").join(VERSION));
    assert_eq!(
        Layout::legacy_cache(root, root.join("local").into_os_string()).unwrap(),
        b
    );
    assert!(b.verified(&Cancel::default()).is_err());
    assert!(!root.join("UserData").exists());
}
#[test]
fn compare_all_archive_and_member_pins_with_release() {
    let manifest = include_str!("../../../../packaging/runtime.json");
    for p in PACKAGES {
        assert!(manifest.contains(p.url) && manifest.contains(p.sha));
        assert!(manifest.contains(&format!("\"bytes\": {}", p.size)));
        for f in p.files {
            assert!(
                manifest.contains(f.entry) && manifest.contains(f.sha),
                "{}",
                f.name()
            );
            assert!(manifest.contains(&format!("\"bytes\": {}", f.size)));
        }
    }
    assert_eq!(PACKAGES[0].files.len(), 4);
    assert_eq!(PACKAGES[1].files.len(), 1);
}
#[test]
#[ignore = "Downloads the two pinned upstream packages into a disposable portable profile"]
fn first_run_upstream_and_offline_reopen() {
    let folder = temp();
    File::create_new(folder.0.join("portable.flag")).unwrap();
    let layout = Layout::resolve(&folder.0, None, true).unwrap();
    let token = Cancel::default();
    assert!(layout.verified(&token).is_err());
    assert!(!layout.root().exists());
    let mut seen = Vec::new();
    let lease = layout
        .ensure(&token, |step| {
            if step.verifying {
                seen.push(step.name);
            }
        })
        .unwrap();
    assert_eq!(seen, ["FFmpeg", "SkiaSharp"]);
    drop(lease);
    layout
        .ensure(&token, |_| panic!("warm cache must stay offline"))
        .unwrap();
}

#[test]
fn real_pinned_files_offline_and_byte_tamper() {
    let folder = temp();
    File::create_new(folder.0.join("portable.flag")).unwrap();
    let layout = Layout::resolve(&folder.0, None, true).unwrap();
    let root = layout.root();
    let token = Cancel::default();
    let bin = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    for p in PACKAGES {
        let src = bin.parent().unwrap().join(p.folder);
        let dst = root.join(p.folder);
        fs::create_dir_all(&dst).unwrap();
        for f in p.files {
            fs::copy(src.join(f.name()), dst.join(f.name())).unwrap();
        }
    }
    fs::write(layout.ffmpeg().join("SOURCE.txt"), b"source").unwrap();
    let lease = layout
        .ensure(&token, |_| {
            panic!("must not access network or installation")
        })
        .unwrap();
    let dll = root.join("SceneCompat/libSkiaSharp.dll");
    assert!(File::options().write(true).open(&dll).is_err());
    drop(lease);
    // Simulate another instance completing the installation while this one
    // waits for the lock. Any attempted installation fails at its first
    // progress event, before the network transport can be opened.
    let waiting = root.join("waiting.dll");
    fs::rename(&dll, &waiting).unwrap();
    let lock = install::lock(root, &token).unwrap();
    std::thread::scope(|s| {
        let held = s.spawn(|| layout.ensure(&token, |_| panic!("must revalidate after lock")));
        std::thread::sleep(Duration::from_millis(300));
        fs::rename(&waiting, &dll).unwrap();
        drop(lock);
        drop(held.join().unwrap().unwrap());
    });
    let unknown = root.join("SceneCompat/extra.dll");
    fs::write(&unknown, b"unexpected").unwrap();
    assert!(verify(root, &PACKAGES[1], &token).is_err());
    fs::remove_file(&unknown).unwrap();
    fs::create_dir(&unknown).unwrap();
    assert!(verify(root, &PACKAGES[1], &token).is_err());
    fs::remove_dir(&unknown).unwrap();
    let lock = File::options().read(true).share_mode(0).open(&dll).unwrap();
    assert!(verify(root, &PACKAGES[1], &token).is_err());
    drop(lock);
    let mut data = fs::read(&dll).unwrap();
    data[5] ^= 1;
    fs::write(&dll, data).unwrap();
    assert!(verify(root, &PACKAGES[1], &token).is_err());
    assert!(layout.playback_lease().is_err());
    fs::remove_file(&dll).unwrap();
    assert!(verify(root, &PACKAGES[1], &token).is_err());
}
