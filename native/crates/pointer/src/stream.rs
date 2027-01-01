use super::PointerTrack;
use flate2::{Compression, read::MultiGzDecoder, write::GzEncoder};
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const BASE: u64 = 32 * 1024 * 1024;
const MAX: u64 = (i64::MAX / 2) as u64;
const BYTES_PER_SECOND: u64 = 500 * 512;

pub fn budget(source_duration: f64) -> Result<u64, String> {
    if source_duration <= 0. || !source_duration.is_finite() {
        return Err("指针轨道源时长无效".into());
    }
    Ok(BASE
        .saturating_add((source_duration.ceil() as u64).saturating_mul(BYTES_PER_SECOND))
        .min(MAX))
}

fn limit_error() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "指针轨道超出源时长允许的数据量")
}

/// Count actual inflated bytes across all GZip members. Checking the footer's
/// 32-bit ISIZE alone would miss wraparound and concatenation.
struct Checked<R> {
    inner: R,
    remaining: u64,
    depth: u8,
    quoted: bool,
    escaped: bool,
}
impl<R: Read> Read for Checked<R> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let take = dst.len().min((self.remaining + 1) as usize);
        let len = self.inner.read(&mut dst[..take])?;
        if len as u64 > self.remaining {
            return Err(limit_error());
        }
        self.remaining -= len as u64;
        // Match the .NET depth bound even for ignored extension properties.
        for &byte in &dst[..len] {
            if self.escaped {
                self.escaped = false;
                continue;
            }
            match byte {
                b'\\' if self.quoted => self.escaped = true,
                b'"' => self.quoted = !self.quoted,
                b'[' | b'{' if !self.quoted => {
                    self.depth += 1;
                    if self.depth > 16 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "指针数据嵌套过深",
                        ));
                    }
                }
                b']' | b'}' if !self.quoted => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
        Ok(len)
    }
}

pub(super) fn decode(input: impl Read, source_duration: f64) -> Result<PointerTrack, String> {
    let stream = Checked {
        inner: MultiGzDecoder::new(input),
        remaining: budget(source_duration)?,
        depth: 0,
        quoted: false,
        escaped: false,
    };
    // Reading to JSON EOF verifies all trailing data and every gzip footer.
    // Report offset only: a malformed value may contain private key labels.
    let super::Object(track): super::Object<PointerTrack> =
        serde_json::from_reader(BufReader::with_capacity(64 * 1024, stream)).map_err(|e| {
            format!(
                "指针轨道格式、压缩流或数据量无效（第 {} 行，第 {} 列）",
                e.line(),
                e.column()
            )
        })?;
    // The asset sequence is validated incrementally by the track reader.
    track.validate_events()?;
    Ok(track)
}

pub fn load(path: &Path, source_duration: f64) -> Result<PointerTrack, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("需要指针轨道文件".into());
    }
    decode(file, source_duration)
}

struct Counted<W> {
    inner: W,
    remaining: u64,
}
impl<W: Write> Write for Counted<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() as u64 > self.remaining {
            return Err(limit_error());
        }
        let n = self.inner.write(data)?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn write_file(file: &mut File, track: &PointerTrack, remaining: u64) -> io::Result<()> {
    let gzip = GzEncoder::new(file, Compression::fast());
    let mut output = BufWriter::with_capacity(
        64 * 1024,
        Counted {
            inner: gzip,
            remaining,
        },
    );
    serde_json::to_writer(&mut output, track)?;
    output.flush()?;
    let writer = output.into_inner().map_err(|e| e.into_error())?;
    writer.inner.finish()?.sync_all()
}

/// Save a new snapshot via a same-directory temporary file. Never open the
/// target for truncation, even when validation or serialization fails.
pub fn save(path: &Path, track: &PointerTrack, source_duration: f64) -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let limit = budget(source_duration)?;
    track.validate()?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("miopointer"))
    {
        return Err("请选择 .miopointer 文件".into());
    }
    let root = path.parent().ok_or("指针文件目录无效")?;
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let tag = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let tmp = root.join(format!(
        ".mio-{}-{tag}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = File::create_new(&tmp).map_err(|e| e.to_string())?;
    let result = write_file(&mut file, track, limit);
    drop(file);
    if let Err(e) = result.and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}
