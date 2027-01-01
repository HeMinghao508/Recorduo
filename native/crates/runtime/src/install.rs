use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, Write};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
const CHUNK: usize = 128 * 1024;
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub name: &'static str,
    pub bytes: u64,
    pub total: Option<u64>,
    pub verifying: bool,
}
pub(super) struct Response {
    pub status: u32,
    pub length: Option<u64>,
    pub stream: Box<dyn Read>,
}
// Keep individual transfers short even on slow links. Each range is checked
// by WinHTTP before the continuous stream enters the full archive digest.
const SEGMENT: u64 = 8 * 1024 * 1024;
fn segment(package: Package, start: u64, token: &Cancel) -> Result<Response> {
    let cancel = token.clone();
    let end = (start + SEGMENT).min(package.size) - 1;
    let body = mio_request::open_range(
        package.url,
        move || cancel.cancelled(),
        mio_request::Options {
            headers: Duration::from_secs(60),
            idle: Duration::from_secs(90),
            allow_redirects: false,
        },
        start,
        end,
        package.size,
    )
    .map_err(network)?;
    Ok(Response {
        status: body.status,
        length: body.length,
        stream: Box::new(body),
    })
}

struct Parts {
    package: Package,
    token: Cancel,
    part: Box<dyn Read>,
    offset: u64,
    end: u64,
}
impl Read for Parts {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            self.token.check()?;
            let n = self.part.read(buf)?;
            self.offset += n as u64;
            if self.offset > self.end || (n == 0 && self.offset < self.end) {
                return Err(network("组件分段传输不完整"));
            }
            if n != 0 || self.offset == self.package.size {
                return Ok(n);
            }
            let next = segment(self.package, self.offset, &self.token)?;
            if next.status != 206 {
                return Err(network(format!(
                    "{} HTTP {}",
                    self.package.name, next.status
                )));
            }
            self.part = next.stream;
            self.end = (self.offset + SEGMENT).min(self.package.size);
        }
    }
}

pub(super) fn fetch(package: &Package, token: &Cancel) -> Result<Response> {
    let first = segment(*package, 0, token)?;
    if first.status != 206 {
        // An origin may ignore Range. The normal size and digest rules still apply.
        return Ok(first);
    }
    Ok(Response {
        status: 200,
        length: Some(package.size),
        stream: Box::new(Parts {
            package: *package,
            token: token.clone(),
            part: first.stream,
            offset: 0,
            end: SEGMENT.min(package.size),
        }),
    })
}
fn network(e: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::ConnectionAborted, e.to_string())
}
struct NetworkReader(Box<dyn Read>);
impl Read for NetworkReader {
    fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        self.0.read(out).map_err(network)
    }
}
pub(super) fn lock(root: &Path, token: &Cancel) -> Result<File> {
    loop {
        token.check()?;
        match File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(0)
            .open(root.join(".download.lock"))
        {
            Ok(f) => {
                let meta = f.metadata()?;
                if !meta.is_file() || linked(&meta) {
                    return Err(Error::other("无效的组件锁"));
                }
                return Ok(f);
            }
            Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {
                token.delay(Duration::from_millis(250))?
            }
            Err(e) => return Err(e),
        }
    }
}
pub(super) fn copy_verified(
    input: &mut impl Read,
    output: &mut impl Write,
    pin: FilePin,
    token: &Cancel,
    mut report: impl FnMut(u64),
) -> Result<()> {
    let mut buf = vec![0; CHUNK];
    let mut total = 0u64;
    let mut prev = 0u64;
    let mut hash = Sha256::new();
    loop {
        token.check()?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > pin.size {
            return Err(Error::other(format!("{} 大小超限", pin.name())));
        }
        hash.update(&buf[..n]);
        token.check()?;
        output.write_all(&buf[..n])?;
        if total < pin.size && total - prev >= pin.size / 200 {
            prev = total;
            report(total);
        }
    }
    if total != pin.size || format!("{:x}", hash.finalize()) != pin.sha {
        return Err(Error::other(format!("{} 大小或 SHA-256 不符", pin.name())));
    }
    token.check()
}
fn download(
    target: &mut File,
    package: &Package,
    token: &Cancel,
    report: &mut impl FnMut(Progress),
    open: &mut impl FnMut(&Package, &Cancel) -> Result<Response>,
    mut delay: impl FnMut(Duration) -> Result<()>,
) -> Result<()> {
    for attempt in 0..=2 {
        token.check()?;
        target.set_len(0)?;
        target.rewind()?;
        let send = |bytes, total, verifying| Progress {
            name: package.name,
            bytes,
            total,
            verifying,
        };
        report(send(0, Some(package.size), false));
        let result = (|| {
            let response = open(package, token)?;
            if response.status != 200 {
                let message = format!("{} HTTP {}", package.name, response.status);
                return Err(if matches!(response.status, 408 | 429 | 500..=599) {
                    network(message)
                } else {
                    Error::other(message)
                });
            }
            if response.length.is_some_and(|size| size != package.size) {
                return Err(Error::other(format!("{} 长度不符", package.name)));
            }
            if response.length.is_none() {
                report(send(0, None, false));
            }
            copy_verified(
                &mut NetworkReader(response.stream),
                target,
                FilePin {
                    entry: package.name,
                    size: package.size,
                    sha: package.sha,
                },
                token,
                |n| report(send(n, response.length, false)),
            )?;
            target.flush()?;
            report(send(package.size, Some(package.size), true));
            target.rewind()
        })();
        token.check()?;
        match result {
            Err(e) if e.kind() == ErrorKind::ConnectionAborted && attempt < 2 => {
                delay(Duration::from_secs(1 << attempt))?
            }
            other => return other,
        }
    }
    unreachable!()
}
fn unpack(file: &mut File, dir: &Path, package: &Package, token: &Cancel) -> Result<()> {
    let mut zip = zip::ZipArchive::new(file)?;
    for &pin in package.files {
        token.check()?;
        let mut entry = zip.by_name(pin.entry)?;
        if entry.size() != pin.size || !entry.is_file() || entry.is_symlink() {
            return Err(Error::other(format!("{} 压缩包条目无效", pin.name())));
        }
        // Never use a supplied archive path as an output path.
        let mut target = File::create_new(dir.join(pin.name()))?;
        copy_verified(&mut entry, &mut target, pin, token, |_| {})?;
        target.sync_all()?;
    }
    if package.folder == "ffmpeg" {
        let mut source = File::create_new(dir.join("SOURCE.txt"))?;
        write!(
            source,
            "FFmpeg 9.1 essentials by Gyan Doshi. GPLv3, see LICENSE and README.txt.\nUpstream source: https://github.com/FFmpeg/FFmpeg/tree/74e4393595\nPackage: {}\nSHA-256: {}\n",
            package.url, package.sha
        )?;
        source.sync_all()?;
    }
    token.check()
}
struct Stage(PathBuf, Package);
impl Drop for Stage {
    fn drop(&mut self) {
        let Ok(_dir) = safe_open(&self.0, true) else {
            return;
        };
        for name in self
            .1
            .files
            .iter()
            .map(FilePin::name)
            .chain((self.1.folder == "ffmpeg").then_some("SOURCE.txt"))
        {
            let path = self.0.join(name);
            if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !linked(&m)) {
                let _ = fs::remove_file(path);
            }
        }
        drop(_dir);
        let _ = fs::remove_dir(&self.0);
    }
}
fn swap(dir: &Path, dest: &Path, package: &Package, token: &Cancel) -> Result<()> {
    // Serialize cancellation with the renames, including rollback. Check the
    // flag directly because token.check() would lock this same mutex again.
    let gate = token.0.0.lock().unwrap();
    if *gate {
        return Err(Error::new(ErrorKind::Interrupted, "已取消组件准备"));
    }
    match fs::symlink_metadata(dest) {
        Err(e) if e.kind() == ErrorKind::NotFound => return fs::rename(dir, dest),
        Err(e) => return Err(e),
        Ok(m) if !m.is_dir() || linked(&m) => return Err(Error::other("无效的组件目录")),
        _ => (),
    }
    let old = dir.with_added_extension("old");
    fs::rename(dest, &old)?;
    match fs::rename(dir, dest) {
        Ok(()) => {
            drop(gate);
            drop(Stage(old, *package));
            Ok(())
        }
        Err(e) => {
            if let Err(rollback) = fs::rename(&old, dest) {
                return Err(Error::other(format!(
                    "{e}，旧组件仍在 {} ({rollback})",
                    old.display()
                )));
            }
            Err(e)
        }
    }
}
pub(super) fn install(
    root: &Path,
    package: &Package,
    token: &Cancel,
    report: &mut impl FnMut(Progress),
    open: &mut impl FnMut(&Package, &Cancel) -> Result<Response>,
) -> Result<()> {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|e| Error::other(e.to_string()))?;
    let base = root.join(format!(
        ".{}-{:032x}",
        package.folder,
        u128::from_ne_bytes(nonce)
    ));
    let mut archive = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .share_mode(0)
        .open(base.with_added_extension("part"))?;
    download(&mut archive, package, token, report, open, |wait| {
        token.delay(wait)
    })?;
    fs::create_dir(&base)?;
    let stage = Stage(base, *package);
    {
        let _stage = safe_open(&stage.0, true)?;
        unpack(&mut archive, &stage.0, package, token)?;
    }
    swap(&stage.0, &root.join(package.folder), package, token)
}
#[cfg(test)]
mod tests;
