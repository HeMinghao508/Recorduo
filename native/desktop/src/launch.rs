//! Resolve data and session identity before any profile read or UI task.

use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    os::windows::{fs::OpenOptionsExt, io::{FromRawHandle, OwnedHandle}},
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, SYSTEMTIME},
    Storage::FileSystem::{FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT},
    System::{SystemInformation::GetLocalTime, Threading::CreateMutexW},
    UI::{Shell::SetCurrentProcessExplicitAppUserModelID, WindowsAndMessaging::*},
};
const BASE: &str = "com.recorduo.app.rust.desktop";
pub struct Launch {
    pub profile: PathBuf,
    pub videos: Option<PathBuf>,
    pub smoke: bool,
    pub incoming: Option<PathBuf>,
    pub id: String,
}
fn app_id(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().to_uppercase().as_bytes());
    let prefix = u64::from_be_bytes(digest[..8].try_into().unwrap());
    format!("{BASE}.{prefix:016X}")
}
impl Launch {
    pub fn resolve(home: &Path, args: &[OsString], roaming: Option<OsString>) -> io::Result<Self> {
        let smoke = args.len() == 1 && args[0] == "--smoke";
        let switch = args
            .first()
            .is_some_and(|a| a.eq_ignore_ascii_case("--portable"));
        let package =
            home.join("portable.flag").try_exists()? && home.join("portable.flag").is_file();
        let profile = if smoke {
            home.join("smoke")
        } else if package || switch {
            home.join("UserData")
        } else {
            let base = PathBuf::from(roaming.ok_or_else(|| io::Error::other("APPDATA unavailable"))?);
            let current = base.join("Recorduo-Desktop");
            let previous = base.join("MioStudio-Desktop");
            // Keep existing sessions, recovery data and preferences in place.
            if !current.try_exists()? && previous.is_dir() { previous } else { current }
        };
        if !profile.is_absolute() {
            return Err(io::Error::other("Invalid profile directory"));
        }
        let id = if smoke || package || switch {
            app_id(&profile)
        } else {
            BASE.to_string()
        };
        Ok(Self {
            id,
            smoke,
            videos: (package && !smoke).then(|| profile.join("Videos")),
            incoming: super::documents::startup(args.iter().cloned()),
            profile,
        })
    }
    pub fn prepare(&self) -> io::Result<()> {
        fs::create_dir_all(&self.profile)?;
        let mut token = [0u8; 8];
        getrandom::fill(&mut token).map_err(|e| io::Error::other(e.to_string()))?;
        let probe = self
            .profile
            .join(format!(".write-{:016x}", u64::from_le_bytes(token)));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(probe)?;
        Ok(())
    }
    pub fn identify(&self) {
        // SAFETY The string is terminated and valid for the duration of the call.
        let result = unsafe { SetCurrentProcessExplicitAppUserModelID(wide(&self.id).as_ptr()) };
        self.shell_result(result);
    }
    fn shell_result(&self, result: i32) {
        if result < 0 {
            log(
                &self.profile,
                &format!("AppUserModelID HRESULT {result:#010x}"),
            )
        }
    }
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
pub struct Session {
    _handle: OwnedHandle,
}
impl Session {
    // A project is published by atomic replacement, so lock the destination
    // name rather than the file handle that would become stale on first save.
    pub fn project(path: &Path) -> Result<Option<Self>, String> {
        let canonical = match path.canonicalize() {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let parent = path.parent().ok_or("没有工程目录")?;
                parent.canonicalize().map_err(|e| e.to_string())?
                    .join(path.file_name().ok_or("工程名称无效")?)
            }
            Err(e) => return Err(e.to_string()),
        };
        Self::enter(&format!("{}.project", app_id(&canonical))).map_err(|e| e.to_string())
    }

    // Slot zero also respects a running pre-multiwindow build. A process
    // exit releases its slot even if the editor crashes.
    pub fn window(id: &str, smoke: bool) -> io::Result<Option<(u32, Self)>> {
        if let Some(first) = Self::enter(id)? {
            return Ok(Some((0, first)));
        }
        if smoke { return Ok(None); }
        for slot in 1..=u32::MAX {
            if let Some(lease) = Self::enter(&format!("{id}.window.{slot}"))? {
                return Ok(Some((slot, lease)));
            }
        }
        Err(io::Error::other("No available window slot"))
    }

    pub fn enter(id: &str) -> io::Result<Option<Self>> {
        // The shell uses the new AppUserModelID, but the profile lock is a
        // shared protocol with older builds that may still be running.
        let lock_id = id.replacen(BASE, "com.miostudio.app.rust.desktop", 1);
        let name = wide(&format!("Local\\{lock_id}"));
        // SAFETY A named handle is kept for the event loop. No thread owns the
        // mutex, so a panic or an early return only needs to close its own handle.
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            let code = GetLastError();
            if handle.is_null() {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
            let guard = Self { _handle: OwnedHandle::from_raw_handle(handle) };
            if code == ERROR_ALREADY_EXISTS {
                return Ok(None);
            }
            Ok(Some(guard))
        }
    }
}
pub fn new_window() -> io::Result<()> {
    let mut command = std::process::Command::new(std::env::current_exe()?);
    if std::env::args_os().nth(1).is_some_and(|arg| arg.eq_ignore_ascii_case("--portable")) {
        command.arg("--portable");
    }
    command.spawn().map(|_| ())
}
// The panic hook has already logged location and thread. Surface the cause
// to the user and, in particular, release the busy state of a failed job.
pub(crate) fn guard<T>(operation:impl FnOnce()->Result<T,String>)->Result<T,String>{
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation)).unwrap_or_else(|payload|{
        let msg=payload.downcast_ref::<String>().map(String::as_str)
            .or_else(||payload.downcast_ref::<&str>().copied())
            .unwrap_or("内部错误 · Internal error");
        Err(msg.chars().take(2048).collect())
    })
}

pub fn message(text: &str) {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide("Recorduo").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
pub fn log(profile: &Path, error: &str) {
    static LOCK: Mutex<()> = Mutex::new(());
    let Ok(_lock) = LOCK.lock() else { return };
    let _ = try_log(profile, error);
}
// Logging is best effort: preserve the active document on failure and keep
// untrusted UI text from manufacturing a second, timestamped log entry.
fn ui_message(scope: Option<&str>, message: &str) -> String {
    let name: String = scope
        .unwrap_or("ui")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(48)
        .collect();
    let body: String = message
        .chars()
        .take(4096)
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    format!("[{}] {body}", if name.is_empty() { "ui" } else { &name })
}
pub(crate) fn report_error(
    state: &crate::Shared,
    message: String,
    scope: Option<String>,
) {
    let line = ui_message(scope.as_deref(), &message);
    log(&state.profile(), &line);
}
fn try_log(profile: &Path, error: &str) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let path = profile.join("errors.log");
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(1)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION,GetFileInformationByHandle};
    let mut info=BY_HANDLE_FILE_INFORMATION::default();
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || unsafe{GetFileInformationByHandle(file.as_raw_handle(),&mut info)}==0 || info.nNumberOfLinks!=1 {
        return Ok(());
    }
    use std::io::{Seek, SeekFrom};
    if meta.len() > 500_000 {
        file.set_len(0)?;
    } else {
        file.seek(SeekFrom::End(0))?;
    }
    let mut t = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut t);
    }
    writeln!(
        file,
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03} {error}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

#[cfg(test)]
mod tests{
    use super::*;
    use windows_sys::Win32::{
        Security::{SECURITY_ATTRIBUTES,Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW,SDDL_REVISION_1}},
        Foundation::{ERROR_ACCESS_DENIED,LocalFree},Storage::FileSystem::CreateDirectoryW
    };
    fn directory(id:&str)->PathBuf{
        let p=PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join(format!("{id}-{}",std::process::id()));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn portable_profile_on_ntfs_without_create_rights_is_rejected_before_startup(){
        let home=directory("acl");
        let app=Launch::resolve(&home,&["--portable".into()],None).unwrap();
        // Only this new, empty fixture denies FILE_ADD_FILE. Nothing in an
        // existing user's directory, account or inherited ACL is modified.
        unsafe{
            let mut descriptor=std::ptr::null_mut();
            let dacl=wide("D:P(D;;0x2;;;WD)(A;;FA;;;OW)(A;;FA;;;SY)");
            assert_ne!(ConvertStringSecurityDescriptorToSecurityDescriptorW(dacl.as_ptr(),SDDL_REVISION_1,
                &mut descriptor,std::ptr::null_mut()),0);
            let attrs=SECURITY_ATTRIBUTES{nLength:std::mem::size_of::<SECURITY_ATTRIBUTES>()as u32,
                lpSecurityDescriptor:descriptor,bInheritHandle:0};
            let created=CreateDirectoryW(wide(app.profile.to_str().unwrap()).as_ptr(),&attrs);
            let err=io::Error::last_os_error();
            LocalFree(descriptor);
            assert_ne!(created,0,"{err}")
        }
        assert_eq!(app.prepare().unwrap_err().raw_os_error(),Some(ERROR_ACCESS_DENIED as i32));
        assert!(fs::read_dir(&app.profile).unwrap().next().is_none());
        fs::remove_dir(&app.profile).unwrap();
    }
    #[test]
    fn optional_shell_failure_rotation_panic_cause_and_alias_protection(){
        let home=directory("log");
        let app=Launch::resolve(&home,&["--portable".into()],None).unwrap();
        app.prepare().unwrap();
        let p=app.profile.join("errors.log");
        app.shell_result(0);assert!(!p.exists());
        app.shell_result(0x80004005u32 as i32);
        assert!(fs::read_to_string(&p).unwrap().contains("0x80004005"));
        assert!(Session::enter(&app.id).unwrap().is_some());
        let label=ui_message(Some("dialog<>!\n"),"first\nsecond \u{2028}");
        assert_eq!(label,"[dialog] first second  ");
        fs::write(&p,vec![b'x';500_000]).unwrap();
        try_log(&app.profile,"suffix").unwrap();
        assert!(p.metadata().unwrap().len()>500_000);
        try_log(&app.profile,"rotated").unwrap();
        let message=fs::read_to_string(&p).unwrap();
        assert!(message.len()<128&&message.contains("rotated")&&!message.contains("suffix"));
        let other=app.profile.join("other");
        fs::hard_link(&p,&other).unwrap();
        log(&app.profile,"never append through a hard link");
        assert_eq!(fs::read_to_string(other).unwrap(),message);
        let failed:Result<(),String>=guard(||panic!("failed to open fixture"));
        assert_eq!(failed.unwrap_err(),"failed to open fixture");
        assert_eq!(guard(||Ok(42)),Ok(42));
    }
}
