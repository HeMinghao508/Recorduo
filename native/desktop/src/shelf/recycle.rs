//! The shelf can ask the Windows shell to recycle exactly one local project.
//! Never issue a permanent delete, retry with a different verb, or recurse.
use super::*;
use std::os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
};
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::HSTRING,
};

pub(crate) fn eligible(h: &Host, path: &Path) -> bool {
    if !project(path) || store::local(path).is_err() {
        return false;
    }
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    if !meta.is_file() || meta.file_attributes() & 0x410 != 0 {
        return false;
    }
    if path.ancestors().skip(1).any(|p| {
        p.symlink_metadata()
            .map_or(true, |s| s.file_attributes() & 0x400 != 0)
    }) {
        return false;
    }
    h.document_location(path).is_ok_and(|kind| !kind.reserved())
}
// Bind the confirmation to one directory entry and one version of its file.
// Capture attributes only. No project bytes, open handle or preferences lock
// survives while the confirmation window is waiting for the user.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Identity {
    path: PathBuf,
    volume: u64,
    file: [u8; 16],
    length: u64,
    created: i64,
    written: i64,
    changed: i64,
}

fn identify(h: &Host, path: &Path) -> Option<(Identity, File)> {
    if !eligible(h, path) {
        return None;
    }
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
        .open(path).ok()?;
    let mut id = FILE_ID_INFO::default();
    let mut basic = FILE_BASIC_INFO::default();
    let handle = file.as_raw_handle();
    let valid = unsafe {
        GetFileInformationByHandleEx(handle, FileIdInfo, (&raw mut id).cast(), size_of::<FILE_ID_INFO>() as u32) != 0
            && GetFileInformationByHandleEx(handle, FileBasicInfo, (&raw mut basic).cast(), size_of::<FILE_BASIC_INFO>() as u32) != 0
    };
    if !valid || id.FileId.Identifier == [0; 16] || basic.FileAttributes & 0x410 != 0 {
        return None;
    }
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    Some((Identity {
        path: path.to_owned(), volume: id.VolumeSerialNumber, file: id.FileId.Identifier,
        length: meta.len(), created: basic.CreationTime,
        written: basic.LastWriteTime, changed: basic.ChangeTime,
    }, file))
}

pub(crate) fn confirmation(h: &Host, path: &Path) -> Option<Identity> {
    identify(h, path).map(|(id, _)| id)
}

fn verified(h: &Host, path: &Path, expected: &Identity) -> Result<File> {
    identify(h, path).filter(|(id, _)| id == expected).map(|(_, file)| file)
        .ok_or_else(|| "工程已更改或无法核实，请重新选择并确认".into())
}

fn transact(h: &Host, path: &Path, expected: &Identity, send: impl FnOnce(&Path) -> Result<bool>) -> Result<()> {
    let old = path.to_str().ok_or("无效路径")?;
    if !h.prefs()?.entries().iter().any(|s| s == old) {
        return Err("只允许将最近列表中的本地工程移到回收站".into());
    }
    drop(verified(h, path, expected)?);
    if !send(path)? {
        return Err("未移到回收站，保留最近工程".into());
    }
    // The Shell may take time. Never hold the profile lock across COM.
    h.update_prefs(|p| {
        if path.try_exists().map_err(|e| e.to_string())? {
            return Err("未移到回收站，保留最近工程".into());
        }
        p.replace_path(old, None);
        Ok(())
    })
}
fn recycle_shell(h: &Host, path: &Path, expected: &Identity) -> windows::core::Result<bool> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    // A single STA owns the COM items. The operation receives no linked
    // assets or folders. A missing recycle bin or an abort leaves the list intact.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _com = Apartment;
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        let root = HSTRING::from(&path.to_str().unwrap()[..3]);
        SHQueryRecycleBinW(&root, &mut info)?;
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        op.SetOperationFlags(
            FOFX_RECYCLEONDELETE
                | FOFX_ADDUNDORECORD
                | FOF_WANTNUKEWARNING
                | FOF_NO_CONNECTED_ELEMENTS
                | FOF_NO_UI
                | FOFX_EARLYFAILURE,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
        op.DeleteItem(&item, None)?;
        // DeleteItem only queues the operation. Recheck after COM setup and
        // keep writes excluded until the Shell returns.
        let Ok(_guard) = verified(h, path, expected) else { return Ok(false) };
        op.PerformOperations()?;
        Ok(!op.GetAnyOperationsAborted()?.as_bool())
    }
}
pub(super) fn request(h: &Host, path: &Path, expected: Option<&Identity>) -> Result<()> {
    let expected = expected.ok_or("缺少工程文件确认信息")?;
    if h.smoke {
        return Err("自动测试禁止访问回收站".into());
    }
    transact(h, path, expected, |p| {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("project-recycle".into())
                .spawn_scoped(scope, || recycle_shell(h, p, expected).map_err(|e| e.to_string()))
                .map_err(|e| e.to_string())?
                .join()
                .map_err(|_| "回收站不可用")?
        })
    })
}

#[test]
fn only_the_verified_project_leaves_the_shelf() {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
        .join(format!("recycle-{}", std::process::id()));
    fs::create_dir_all(dir.join("Tour")).unwrap();
    let h = Host {
        home: dir.clone(),
        smoke: true,
        ..Default::default()
    };
    let file = dir.join("copy.recorduo");
    let source = dir.join("signal.mp4");
    let sample = dir.join("Tour/示例工程.recorduo");
    fs::create_dir_all(h.profile()).unwrap();
    for p in [&file, &source, &sample, &h.recovery()] {
        fs::write(p, b"generated").unwrap()
    }
    let folder = dir.join("directory.recorduo");
    fs::create_dir(&folder).unwrap();
    for p in [
        &source,
        &sample,
        &h.recovery(),
        &folder,
        &dir.join("missing.recorduo"),
    ] {
        assert!(!eligible(&h, p));
    }
    let link = dir.join("link.recorduo");
    if std::os::windows::fs::symlink_file(&file, &link).is_ok() {
        assert!(!eligible(&h, &link));
    }
    let key = file.to_str().unwrap();
    h.update_prefs(|p| {
        p.remember(key);
        p.pin(key, true);
        Ok(())
    })
    .unwrap();
    assert!(eligible(&h, &file));
    let expected = confirmation(&h, &file).unwrap();
    assert!(request(&h, &file, Some(&expected)).is_err());
    assert!(transact(&h, &file, &expected, |_| Err("offline".into())).is_err());
    assert!(transact(&h, &file, &expected, |_| Ok(false)).is_err());
    assert!(transact(&h, &file, &expected, |_| Ok(true)).is_err());
    assert!(h.prefs().unwrap().pinned.iter().any(|k| k == key));
    assert_eq!(fs::read(&file).unwrap(), b"generated");
    let bin = dir.join("simulated-bin");
    transact(&h, &file, &expected, |f| {
        fs::rename(f, &bin).unwrap();
        Ok(true)
    })
    .unwrap();
    assert!(h.prefs().unwrap().entries().is_empty());
    assert_eq!(fs::read(&bin).unwrap(), b"generated");
    assert_eq!(fs::read(&source).unwrap(), b"generated");
}

#[test]
fn replaced_or_rewritten_project_never_reaches_recycle_after_confirmation() {
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
        .join(format!("recycle-race-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let host = std::sync::Arc::new(Host { home: root.clone(), smoke: true, ..Default::default() });
    let project = root.join("recording.recorduo");
    let old = root.join("original.recorduo");
    let source = root.join("recording.mp4");
    fs::write(&project, b"original").unwrap();
    fs::write(&source, b"stream").unwrap();
    let key = project.to_str().unwrap();
    host.update_prefs(|p| { p.remember(key); p.pin(key, true); Ok(()) }).unwrap();
    let expected = confirmation(&host, &project).unwrap();
    let roundtrip: Identity = serde_json::from_value(json!(&expected)).unwrap();
    assert_eq!(expected, roundtrip);
    let command = json!({"path":project,"action":"recycle"});
    let error = crate::commands::invoke(&host, "shelf_action", command).unwrap_err();
    assert!(error.contains("缺少工程文件确认信息"), "{error}");

    let changed = |stamp: &Identity| {
        assert!(transact(&host, &project, stamp, |_| panic!("unexpected Shell call")).is_err());
        let prefs = host.prefs().unwrap();
        assert!(prefs.entries().iter().any(|p| p == key));
        assert!(prefs.pinned.iter().any(|p| p == key));
        assert_eq!(fs::read(&old).unwrap(), b"original");
        assert_eq!(fs::read(&source).unwrap(), b"stream");
    };
    let modified = project.metadata().unwrap().modified().unwrap();
    let stamp_time = |value| File::options().write(true).open(&project).unwrap().set_modified(value).unwrap();
    // A different file with the same size, extension and last-write time.
    fs::rename(&project, &old).unwrap();
    fs::write(&project, b"replaced").unwrap();
    stamp_time(modified);
    let replacement = confirmation(&host, &project).unwrap();
    assert_eq!((replacement.length, replacement.written), (expected.length, expected.written));
    assert_ne!(replacement.file, expected.file);
    changed(&roundtrip);
    assert_eq!(fs::read(&project).unwrap(), b"replaced");

    // Rewrite the same ordinary file in place without changing its length.
    fs::write(&project, b"modified").unwrap();
    stamp_time(modified + std::time::Duration::from_secs(4));
    let rewritten = confirmation(&host, &project).unwrap();
    assert_eq!((rewritten.file, rewritten.length), (replacement.file, replacement.length));
    changed(&replacement);
    assert_eq!(fs::read(&project).unwrap(), b"modified");

    // Recheck after setup as well, before the queued operation is performed.
    assert!(transact(&host, &project, &rewritten, |path| {
        fs::write(path, b"newer project").unwrap();
        Ok(verified(&host, path, &rewritten).is_ok())
    }).is_err());
    changed(&rewritten);
    assert_eq!(fs::read(&project).unwrap(), b"newer project");
}

#[test]
#[ignore = "Requires a generated parent junction under the isolated fixture. Never invokes the shell."]
fn parent_junction_refuses_before_recycle_and_preserves_pinned_entry() {
    let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let target = root.join("generated");
    let alias = root.join("junction");
    assert_ne!(fs::symlink_metadata(&alias).unwrap().file_attributes() & 0x400, 0);
    assert_eq!(target.canonicalize().unwrap(), alias.canonicalize().unwrap());
    let h = Host { home: root.clone(), smoke: true, ..Default::default() };
    fs::create_dir_all(h.profile()).unwrap();
    let source = target.join("generated.recorduo");
    let media = target.join("generated.mp4");
    let path = alias.join("generated.recorduo");
    let key = path.to_str().unwrap();
    assert!(eligible(&h, &source) && path.is_file());
    h.update_prefs(|p| { p.remember(key); p.pin(key, true); Ok(()) }).unwrap();
    assert!(!eligible(&h, &path));
    assert!(confirmation(&h, &path).is_none());
    let expected = confirmation(&h, &source).unwrap();
    assert!(transact(&h, &path, &expected, |_| panic!("must not call Shell")).is_err());
    let prefs = h.prefs().unwrap();
    assert!(prefs.entries().iter().any(|s| s == key));
    assert!(prefs.pinned.iter().any(|s| s == key));
    assert_eq!(fs::read(source).unwrap(), b"project");
    assert_eq!(fs::read(media).unwrap(), b"media");
    assert_eq!(fs::read_dir(target).unwrap().count(), 2);
}
