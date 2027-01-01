//! Verify both command routes with a real in-process Shell folder view.
//! SHOpenFolderAndSelectItems cannot target a specific view and might reuse
//! a user's Explorer window. Substitute only that last API call in tests.
use super::{Pidl, TEST_REVEAL};
use crate::shell::native_tests::{isolated_window, private_desktop};
use serde_json::{Value, json};
use std::{
    ffi::OsString, fs,
    os::windows::{ffi::{OsStrExt, OsStringExt}, fs::MetadataExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        System::{Com::{CLSCTX_INPROC_SERVER, CoCreateInstance}, Ole::{OleInitialize, OleUninitialize}},
        UI::Shell as sh,
    },
    core::Interface,
};
use windows_sys::Win32::{
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    UI::{
        Shell::{Common::ITEMIDLIST, GPFIDL_DEFAULT, ILClone, ILCreateFromPathW, ILFindLastID,
            ILFree, ILIsParent, ILRemoveLastID, SHGetPathFromIDListEx},
        WindowsAndMessaging::{DispatchMessageW, GetWindowThreadProcessId, IsChild, MSG, PM_REMOVE,
            PeekMessageW, TranslateMessage},
    },
};

struct Browser(sh::IExplorerBrowser);
impl Drop for Browser {
    fn drop(&mut self) {
        unsafe { let _ = self.0.Destroy(); }
    }
}
struct List(*mut ITEMIDLIST);
impl Drop for List {
    fn drop(&mut self) { unsafe { ILFree(self.0) } }
}

fn pidl_path(pidl: Pidl) -> PathBuf {
    let mut buf = [0u16; 1024];
    assert_ne!(unsafe {
        SHGetPathFromIDListEx(pidl, buf.as_mut_ptr(), buf.len() as u32, GPFIDL_DEFAULT)
    }, 0);
    let end = buf.iter().position(|&v| v == 0).unwrap();
    PathBuf::from(OsString::from_wide(&buf[..end]))
}

// Dispatch only messages on the private desktop's dedicated STA thread.
#[track_caller]
fn await_view<T>(stage: &str, mut read: impl FnMut() -> windows::core::Result<(Option<T>, String)>) -> T {
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut last = String::new();
    loop {
        unsafe {
            let mut msg = MSG::default();
            for _ in 0..64 {
                if PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 0 { break }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let (ready, status) = read().unwrap_or_else(|e| (None, format!("{:?}", e.code())));
        if status != last {
            eprintln!("Private Shell view {stage}: {status}");
            last = status;
        }
        if let Some(result) = ready { return result }
        assert!(Instant::now() < deadline, "private Shell view timed out during {stage}: {last}");
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn select_generated(hwnd: HWND, pidl: Pidl, expected: &Path, sibling: &Path) {
    assert!(!pidl.is_null());
    assert_eq!(pidl_path(pidl), expected);
    assert_eq!(expected.parent(), sibling.parent());
    unsafe {
        let parent = List(ILClone(pidl));
        assert!(!parent.0.is_null());
        assert_ne!(ILRemoveLastID(parent.0), 0);
        assert_eq!(pidl_path(parent.0), expected.parent().unwrap());
        let other = sibling.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let neighbor = List(ILCreateFromPathW(other.as_ptr()));
        assert!(!neighbor.0.is_null());

        let browser: sh::IExplorerBrowser =
            CoCreateInstance(&sh::ExplorerBrowser, None, CLSCTX_INPROC_SERVER).unwrap();
        let bounds = RECT { left: 0, top: 0, right: 550, bottom: 330 };
        let settings = sh::FOLDERSETTINGS {
            ViewMode: sh::FVM_LIST.0 as u32,
            // FWF_NOICONS can suppress enumeration, not just icon drawing.
            fFlags: (sh::FWF_NOWEBVIEW | sh::FWF_NOBROWSERVIEWSTATE | sh::FWF_SHOWSELALWAYS
                | sh::FWF_NOSUBFOLDERS | sh::FWF_SINGLESEL | sh::FWF_NOGROUPING).0 as u32,
        };
        browser.Initialize(hwnd, &bounds, Some(&settings)).unwrap();
        let browser = Browser(browser);
        browser.0.SetOptions(sh::EBO_NAVIGATEONCE | sh::EBO_NOPERSISTVIEWSTATE
            | sh::EBO_NOTRAVELLOG | sh::EBO_NOBORDER).unwrap();
        browser.0.BrowseToIDList(parent.0.cast(), sh::SBSP_ABSOLUTE | sh::SBSP_SAMEBROWSER
            | sh::SBSP_PLAYNOSOUND | sh::SBSP_CREATENOHISTORY | sh::SBSP_WRITENOHISTORY).unwrap();
        let (view, folder) = await_view("navigation", || {
            let view = browser.0.GetCurrentView::<sh::IShellView>()?;
            let folder = view.cast::<sh::IFolderView2>()?;
            let count = folder.ItemCount(sh::SVGIO_ALLVIEW)?;
            Ok(((count == 4).then_some((view, folder)), format!("{count} items")))
        });
        let child = view.GetWindow().unwrap().0;
        let mut owner = 0;
        GetWindowThreadProcessId(child, &mut owner);
        assert_eq!(owner, std::process::id());
        assert_ne!(IsChild(hwnd.0, child), 0);

        // First select the very similar sibling. A stale selection cannot pass.
        for (id, file) in [(neighbor.0 as Pidl, sibling), (pidl, expected)] {
            assert_ne!(ILIsParent(parent.0, id, 1), 0);
            view.SelectItem(ILFindLastID(id).cast(), (sh::SVSI_SELECT.0 | sh::SVSI_DESELECTOTHERS.0
                | sh::SVSI_ENSUREVISIBLE.0 | sh::SVSI_FOCUSED.0) as u32).unwrap();
            let selected = await_view("selection", || {
                let items = folder.GetSelection(false)?;
                let count = items.GetCount()?;
                if count != 1 { return Ok((None, format!("{count} selected"))) }
                let item = items.GetItemAt(0)?;
                let path = crate::picker::path_from_shell(item.GetDisplayName(sh::SIGDN_FILESYSPATH)?);
                assert_eq!(path.parent(), expected.parent());
                let status = format!("1 selected: {:?}", path.file_name().unwrap());
                Ok(((path == file).then_some(path), status))
            });
            assert!(same_file::is_same_file(&selected, file).unwrap());
            eprintln!("Private Shell view selected exactly one file: {:?}", file.file_name().unwrap());
        }
    }
}

fn fresh_directory() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap()
        .join(".local/native-app");
    let base = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    crate::store::local(&base).unwrap();
    assert_eq!(base.parent(), Some(root.as_path()));
    assert!(base.file_name().unwrap().to_str().unwrap().starts_with("check-"));
    for dir in base.ancestors() {
        let attrs = fs::symlink_metadata(dir).unwrap().file_attributes();
        assert_eq!(attrs & FILE_ATTRIBUTE_REPARSE_POINT, 0);
    }
    let mut nonce = [0; 8];
    getrandom::fill(&mut nonce).unwrap();
    let dir = base.join(format!("定位 # {:016x}", u64::from_le_bytes(nonce)));
    fs::create_dir(&dir).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    dir
}

#[test]
#[ignore = "Generated files in an in-process Shell view on a private Win32 desktop"]
fn private_recent_and_export_select_exact_generated_files_in_local_shell_view() {
    private_desktop(|| {
        let dir = fresh_directory();
        unsafe { OleInitialize(None).unwrap() }
        isolated_window(|hwnd, ui| {
            let host = &ui.host;
            let project = dir.join("工程 片段 #1.recorduo");
            let export = dir.join("导出 片段 #1.mp4");
            let project_other = dir.join("工程 片段 #10.recorduo");
            let export_other = dir.join("导出 片段 #10.mp4");
            for file in [&project, &export, &project_other, &export_other] {
                fs::write(file, b"synthetic file for shell selection").unwrap();
            }
            host.update_prefs(|p| { p.remember(project.to_str().unwrap()); Ok(()) }).unwrap();
            {
                let mut job = host.movie.job.lock().unwrap();
                job.state = "done";
                job.result = Some(export.clone());
            }
            let recent = json!({"action":"reveal","path":project});
            for (cmd, args, expected, sibling) in [
                ("shelf_action", recent.clone(), project.clone(), project_other),
                ("reveal_export", Value::Null, export.clone(), export_other),
            ] {
                TEST_REVEAL.set(Some(Box::new(move |pidl, count, children, flags| {
                    assert_eq!((count, flags), (0, 0));
                    assert!(children.is_null());
                    select_generated(HWND(hwnd), pidl, &expected, &sibling);
                    0
                })));
                crate::commands::invoke(host, cmd, args).unwrap();
                assert!(TEST_REVEAL.take().is_none());
            }
            // No hook armed. Neither a vanished file nor a directory at the
            // old path may reach the Shell boundary on either command route.
            for file in [&project, &export] {
                fs::rename(file, file.with_extension("moved")).unwrap();
            }
            for replaced in [false, true] {
                if replaced {
                    fs::create_dir(&project).unwrap();
                    fs::create_dir(&export).unwrap();
                }
                assert_eq!(crate::commands::invoke(host, "shelf_action", recent.clone()).unwrap_err(),
                    "找不到要定位的文件");
                assert_eq!(crate::commands::invoke(host, "reveal_export", Value::Null).unwrap_err(),
                    "找不到已导出的文件");
            }
        });
        unsafe { OleUninitialize() }
    });
}
