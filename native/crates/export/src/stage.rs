//! Use a file on the destination volume. No existing output is opened for
//! writing or unlinked before the atomic replace succeeds.
use super::{Cancel, Model, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn absolute(path: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    let path = {
        let s = path.to_str().ok_or("无效文件名")?;
        let path = s.strip_prefix(r"\\?\").unwrap_or(s);
        if path.starts_with(r"\\") || path.starts_with("//") {
            return Err("需要本地导出目录".into());
        }
        Path::new(path)
    };
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let bytes = path.as_os_str().as_encoded_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || bytes[2] != b'\\'
            || bytes[3..].contains(&b':')
        {
            return Err("需要有效的本地文件名".into());
        }
        let root = [bytes[0] as u16, 58, 92, 0];
        // SAFETY: root is a three-character drive root terminated by a NUL.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3) {
            return Err("需要本地磁盘".into());
        }
    }
    Ok(path)
}
fn key(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(windows)]
    return path.trim_end_matches([' ', '.']).to_uppercase();
    #[cfg(not(windows))]
    path.into_owned()
}
#[cfg(windows)]
fn id(file: &File) -> std::io::Result<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut result = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed handle is valid for this call; result is writable.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut result) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((
        result.dwVolumeSerialNumber,
        result.nFileIndexHigh,
        result.nFileIndexLow,
    ))
}
#[cfg(unix)]
fn id(file: &File) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok((m.dev(), m.ino()))
}

pub(super) struct Destination {
    path: PathBuf,
    protected: Vec<PathBuf>,
}
impl Destination {
    pub(super) fn new(model: &Model, path: &Path, project: Option<&Path>) -> Result<Self> {
        let path = absolute(path)?;
        let folder = path.parent().ok_or("缺少导出目录")?;
        let parent = absolute(&fs::canonicalize(folder).map_err(|e| e.to_string())?)?;
        let path = parent.join(path.file_name().ok_or("缺少导出文件名")?);
        let project = project.map(absolute).transpose()?;
        let root = project.as_deref().and_then(Path::parent);
        let v = model.metadata.as_ref();
        let mut protected = vec![];
        for field in [
            &v["Source"],
            &v["Microphone"]["Path"],
            &v["Webcam"]["Path"],
            &v["Webcam"]["Replacement"]["Path"],
            &v["PointerPath"],
            &v["Scene"]["ImagePath"],
        ]
        .into_iter()
        .chain(model.music.iter().map(|m| &m.detail["Path"]))
        {
            if let Some(s) = field.as_str().filter(|p| !p.is_empty()) {
                let p = Path::new(s);
                let resolved = if let Some(folder) = root.filter(|_| p.is_relative()) {
                    folder.join(p)
                } else {
                    p.to_owned()
                };
                protected.push(absolute(&resolved)?);
            }
        }
        protected.extend(project);
        protected.sort_unstable();
        protected.dedup();
        let dest = Self { path, protected };
        dest.check()?;
        Ok(dest)
    }
    fn check(&self) -> Result<()> {
        let name = key(&self.path);
        let collision = "导出目标不能覆盖工程、录制或引用的素材";
        let existing = match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.is_file() => Some(
                File::open(&self.path)
                    .and_then(|f| id(&f))
                    .map_err(|e| e.to_string())?,
            ),
            Ok(_) => return Err("目标必须为普通文件".into()),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        for file in &self.protected {
            if key(file) == name {
                return Err(collision.into());
            }
            if let Some(target) = existing {
                match File::open(file).and_then(|f| id(&f)) {
                    Ok(asset) if asset == target => return Err(collision.into()),
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.to_string()),
                    _ => {}
                }
            }
        }
        Ok(())
    }
    pub(super) fn stage(&self, extension: &str) -> Result<Stage> {
        let name = format!(".mio-{}.{}", Uuid::new_v4().simple(), extension);
        let path = self.path.with_file_name(name);
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
            opts.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
        }
        let file = opts.open(&path).map_err(|e| e.to_string())?;
        Ok(Stage {
            path,
            file: Some(file),
            committed: false,
        })
    }
}
pub(super) struct Stage {
    path: PathBuf,
    file: Option<File>,
    committed: bool,
}
impl Stage {
    pub(super) fn writer(&self) -> Result<File> {
        self.file
            .as_ref()
            .ok_or("已关闭的导出暂存文件")?
            .try_clone()
            .map_err(|e| e.to_string())
    }
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
    pub(super) fn commit(&mut self, dest: &Destination, cancel: &Cancel) -> Result<()> {
        cancel.check()?;
        let file = self.file.take().unwrap();
        if file.metadata().map_err(|e| e.to_string())?.len() == 0 {
            return Err("编码器未输出数据".into());
        }
        file.sync_all().map_err(|e| e.to_string())?;
        dest.check()?;
        drop(file);
        cancel.commit(|| fs::rename(&self.path, &dest.path).map_err(|e| e.to_string()))?;
        self.committed = true;
        Ok(())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}
