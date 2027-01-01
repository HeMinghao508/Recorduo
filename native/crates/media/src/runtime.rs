use super::Codecs;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

const FILES: [(&str, u64, &str); 4] = [
    (
        "ffmpeg.exe",
        110_590_976,
        "ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07",
    ),
    (
        "ffprobe.exe",
        110_374_912,
        "df0199f606faa88e9ad192732a7c3987acfb647663534c297772e17730611a08",
    ),
    (
        "LICENSE",
        35_147,
        "8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903",
    ),
    (
        "README.txt",
        43_002,
        "693a04eb542211fceb84169b073578311c0fed751d716ff90806e0818c71e780",
    ),
];

pub(super) struct Runtime {
    pub(super) dir: PathBuf,
    // Hold read-only sharing leases on the exact bytes we verified.
    _leases: Vec<File>,
}

#[cfg(windows)]
fn ensure_local(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let bytes = path.as_os_str().as_encoded_bytes();
    if bytes.len() <= 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
        || bytes[3..].iter().any(|&b| b == b':' || b == 0)
    {
        return Err("Expected a local absolute path".into());
    }
    let mut root = [0_u16; 4];
    for (to, from) in root.iter_mut().zip(path.as_os_str().encode_wide().take(3)) {
        *to = from;
    }
    // SAFETY: root contains a validated, NUL-terminated drive root.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3) {
        return Err("Local fixed or removable drive required".into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn ensure_local(path: &Path) -> Result<(), String> {
    path.is_absolute()
        .then_some(())
        .ok_or_else(|| "Expected a local absolute path".into())
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    // Reject network paths and device namespaces before an operation can
    // access the filesystem. Use ordinary drive paths in FFmpeg arguments.
    #[cfg(windows)]
    let path = {
        use std::path::{Component, Prefix};
        if matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_)))
        {
            let text = path.to_str().ok_or("Invalid local filename")?;
            Path::new(text.strip_prefix(r"\\?\").ok_or("Invalid local path")?)
        } else {
            path
        }
    };
    #[cfg(windows)]
    if path.as_os_str().as_encoded_bytes().starts_with(br"\\")
        || path.as_os_str().as_encoded_bytes().starts_with(b"//")
    {
        return Err("Local paths only".into());
    }
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    ensure_local(&path)?;
    Ok(path)
}

pub(super) fn media_file(path: &Path) -> Result<PathBuf, String> {
    let path = absolute(path)?;
    let resolved = fs::canonicalize(&path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let resolved = {
        use std::path::{Component, Prefix};
        if !matches!(resolved.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_)))
        {
            return Err("Local media files only".into());
        }
        let text = resolved.to_str().ok_or("Invalid media filename")?;
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
    };
    ensure_local(&resolved)?;
    if !resolved.is_file() {
        return Err("Expected a regular media file".into());
    }
    Ok(resolved)
}

fn members(dir: &Path) -> Result<(), String> {
    if let Some(parent) = dir.parent()
        && linked(&fs::symlink_metadata(parent).map_err(|e| e.to_string())?)
    {
        return Err("Invalid runtime cache directory".into());
    }
    let meta = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if !meta.is_dir() || linked(&meta) {
        return Err("Invalid codec directory".into());
    }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if linked(&meta)
            || !meta.is_file()
            || !(name == "SOURCE.txt" || FILES.iter().any(|(expected, _, _)| name == *expected))
        {
            return Err("Unrecognized file or link in codec directory".into());
        }
    }
    Ok(())
}

impl Codecs {
    /// The host supplies its own trusted component directory, never a project
    /// field. Verify FFmpeg 9.1 essentials against the reference package pins.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let dir = absolute(dir)?;
        members(&dir)?;
        let mut leases = Vec::with_capacity(FILES.len());
        let mut buffer = vec![0_u8; 128 * 1024];
        for (name, bytes, digest) in FILES {
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::{
                    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                };
                options
                    .share_mode(FILE_SHARE_READ)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            let mut file = options
                .open(dir.join(name))
                .map_err(|e| format!("{name}: {e}"))?;
            let meta = file.metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() || linked(&meta) || meta.len() != bytes {
                return Err(format!("Invalid {name} size or type"));
            }
            let mut hasher = Sha256::new();
            loop {
                let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
            }
            if format!("{:x}", hasher.finalize()) != digest {
                return Err(format!("Invalid {name} SHA-256"));
            }
            leases.push(file);
        }
        Ok(Self(Arc::new(Runtime {
            dir,
            _leases: leases,
        })))
    }

    /// The desktop runtime pairs ffmpeg/ and SceneCompat/ in the same release.
    /// The application directory still owns wallpapers and UI resources.
    pub fn component_root(&self) -> &Path {
        self.0.dir.parent().unwrap_or(&self.0.dir)
    }

    /// Recheck the installation directory before each launch. Keep this
    /// verified lease alive while using the command.
    pub fn ffmpeg_command(&self) -> Result<std::process::Command, String> {
        self.command(false)
    }

    pub(super) fn command(&self, probe: bool) -> Result<std::process::Command, String> {
        members(&self.0.dir)?;
        let mut cmd = std::process::Command::new(self.0.dir.join(if probe {
            "ffprobe.exe"
        } else {
            "ffmpeg.exe"
        }));
        cmd.current_dir(&self.0.dir)
            .args(["-v", "error"])
            .env_remove("FFREPORT");
        if !probe {
            cmd.arg("-nostdin");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        Ok(cmd)
    }
}
