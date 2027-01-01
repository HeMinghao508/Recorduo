//! First-run tools. No discovery via PATH, discovery of user files or implicit
//! downloads. Validation and installation are worker operations.
mod install;
mod pins;
pub use install::Progress;
use pins::{PACKAGES, VERSION};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Error, ErrorKind, Result},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

#[derive(Clone, Copy)]
struct FilePin {
    entry: &'static str,
    size: u64,
    sha: &'static str,
}
impl FilePin {
    fn name(&self) -> &'static str {
        self.entry.rsplit('/').next().unwrap()
    }
}
#[derive(Clone, Copy)]
struct Package {
    name: &'static str,
    folder: &'static str,
    url: &'static str,
    size: u64,
    sha: &'static str,
    files: &'static [FilePin],
}
#[derive(Default, Clone)]
pub struct Cancel(Arc<(Mutex<bool>, Condvar)>);
impl Cancel {
    pub fn cancel(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }
    pub fn cancelled(&self) -> bool {
        *self.0.0.lock().unwrap()
    }
    fn check(&self) -> Result<()> {
        if self.cancelled() {
            Err(Error::new(ErrorKind::Interrupted, "已取消组件准备"))
        } else {
            Ok(())
        }
    }
    fn delay(&self, time: Duration) -> Result<()> {
        let flag = self.0.0.lock().unwrap();
        drop(self.0.1.wait_timeout_while(flag, time, |v| !*v).unwrap());
        self.check()
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    root: PathBuf,
    ffmpeg: PathBuf,
    managed: bool,
}
impl Layout {
    pub fn resolve(home: &Path, local: Option<OsString>, managed: bool) -> Result<Self> {
        Self::resolve_in(home, local, managed, "Recorduo-Rust")
    }
    /// Locate a previously installed component set for offline verification.
    pub fn legacy_cache(home: &Path, local: OsString) -> Result<Self> {
        Self::resolve_in(home, Some(local), true, "MioStudio-Rust")
    }
    fn resolve_in(home: &Path, local: Option<OsString>, managed: bool, folder: &str) -> Result<Self> {
        if !home.is_absolute() {
            return Err(Error::other("程序目录无效"));
        }
        let portable = home.join("portable.flag");
        let data = if portable.try_exists()? && portable.is_file() {
            home.join("UserData")
        } else {
            PathBuf::from(match local {
                Some(v) => v,
                None if !managed => home.as_os_str().to_owned(),
                None => return Err(Error::other("LOCALAPPDATA unavailable")),
            })
            .join(folder)
        };
        let root = data.join("Components").join(VERSION);
        if managed && !root.is_absolute() {
            return Err(Error::other("组件目录无效"));
        }
        let ffmpeg = if managed {
            root.join("ffmpeg")
        } else {
            home.join("ffmpeg")
        };
        Ok(Self {
            root,
            ffmpeg,
            managed,
        })
    }
    pub fn ffmpeg(&self) -> &Path {
        &self.ffmpeg
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn managed(&self) -> bool {
        self.managed
    }
    /// The media reader checks all FFmpeg digests and holds read leases itself.
    /// Pin both directories and verify the graphics component before the UI opens.
    pub fn playback_lease(&self) -> Result<Verified> {
        if !self.managed {
            return Ok(Verified { _files: vec![] });
        }
        let mut files = root_handles(&self.root, false)?;
        files.push(safe_open(&self.ffmpeg, true)?);
        for package in PACKAGES.iter().filter(|p| p.folder != "ffmpeg") {
            files.extend(verify(&self.root, package, &Cancel::default())?);
        }
        Ok(Verified { _files: files })
    }
    /// Verify the complete installation for cache maintenance and repair.
    pub fn verified(&self, token: &Cancel) -> Result<Verified> {
        token.check()?;
        if !self.managed {
            return Ok(Verified { _files: vec![] });
        }
        let mut files = root_handles(&self.root, false)?;
        for package in &PACKAGES {
            files.extend(verify(&self.root, package, token)?);
        }
        Ok(Verified { _files: files })
    }
    /// Runs off the UI thread. A second instance may finish before the lock is obtained.
    pub fn ensure(&self, token: &Cancel, mut report: impl FnMut(Progress)) -> Result<Verified> {
        if let Ok(verified) = self.verified(token) {
            return Ok(verified);
        }
        token.check()?;
        let _root = root_handles(&self.root, true)?;
        let _lock = install::lock(&self.root, token)?;
        for package in &PACKAGES {
            token.check()?;
            if verify(&self.root, package, token).is_ok() {
                continue;
            }
            install::install(&self.root, package, token, &mut report, &mut install::fetch)?;
        }
        self.verified(token)
    }
}
/// Retain the verified files with deny-write/delete sharing until application
/// exit. No native module is loaded by the integrity checks or installer.
pub struct Verified {
    _files: Vec<File>,
}
fn linked(m: &fs::Metadata) -> bool {
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}
fn safe_open(path: &Path, directory: bool) -> Result<File> {
    let mut options = File::options();
    let flags = FILE_FLAG_OPEN_REPARSE_POINT
        | if directory {
            FILE_FLAG_BACKUP_SEMANTICS
        } else {
            0
        };
    options
        .read(true)
        .custom_flags(flags)
        .share_mode(FILE_SHARE_READ | if directory { FILE_SHARE_WRITE } else { 0 });
    let handle = options.open(path)?;
    let meta = handle.metadata()?;
    if linked(&meta)
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(Error::other(format!("无效组件路径 {}", path.display())));
    }
    Ok(handle)
}
fn root_handles(root: &Path, create: bool) -> Result<Vec<File>> {
    let area = root.parent().ok_or_else(|| Error::other("组件目录无效"))?;
    let home = area
        .parent()
        .ok_or_else(|| Error::other("组件根目录无效"))?;
    let mut files = vec![];
    for path in [home, area, root] {
        if create {
            match fs::create_dir(path) {
                Ok(()) => (),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        files.push(safe_open(path, true)?);
    }
    Ok(files)
}
fn verify(root: &Path, package: &Package, token: &Cancel) -> Result<Vec<File>> {
    let dir = root.join(package.folder);
    let mut leases = vec![safe_open(&dir, true)?];
    for entry in fs::read_dir(&dir)? {
        token.check()?;
        let entry = entry?;
        let name = entry.file_name();
        let meta = fs::symlink_metadata(entry.path())?;
        let known = (package.folder == "ffmpeg" && name == "SOURCE.txt")
            || package.files.iter().any(|pin| name == pin.name());
        if !known || linked(&meta) || !meta.is_file() {
            return Err(Error::other("组件目录包含未知文件或链接"));
        }
    }
    for pin in package.files {
        token.check()?;
        let mut file = safe_open(&dir.join(pin.name()), false)?;
        if file.metadata()?.len() != pin.size {
            return Err(Error::other(format!("{} 长度不符", pin.name())));
        }
        install::copy_verified(&mut file, &mut io::sink(), *pin, token, |_| {})?;
        leases.push(file);
    }
    Ok(leases)
}
#[cfg(test)]
mod tests;
