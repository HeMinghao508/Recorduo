//! Pin and verify each built-in. Selection and verification never open sockets.
//! Invoke ensure() only for an explicit install or an approved speech job.
use super::{Cancel, Result, check};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const CHUNK: usize = 128 * 1024;
const IDLE: Duration = Duration::from_secs(120);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Builtin {
    name: &'static str,
    url: &'static str,
    bytes: u64,
    sha256: &'static str,
}
// Shared pinned-model installer. The graphics backend extracts numeric
// weights only. No downloaded text is passed to the shader compiler.
pub const UPSCALE_X2: Builtin = Builtin {
    name: "Anime4K CNN x2 S",
    url: "https://raw.githubusercontent.com/bloc97/Anime4K/28535a4aff3deb55707a36c2f2d05009e0cb7fb3/glsl/Upscale/Anime4K_Upscale_CNN_x2_S.glsl",
    bytes: 18_638,
    sha256: "4c53ec2e287908f7ee7bcb266b0170421626d663576468b7d7dafc62962649a4",
};
pub const SILERO: Builtin = Builtin {
    name: "Silero VAD",
    url: "https://raw.githubusercontent.com/snakers4/silero-vad/63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01/src/silero_vad/data/silero_vad_16k_op15.onnx",
    bytes: 1_250_932,
    sha256: "59892301a48e373121ff29ef512598b4e5ff7ebba1a461e05d490fb3c21b354b",
};
pub const TINY: Builtin = Builtin {
    name: "Tiny",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.bin",
    bytes: 77_691_713,
    sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
};
pub const SMALL: Builtin = Builtin {
    name: "Small",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small.bin",
    bytes: 487_601_967,
    sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
};
#[derive(Debug, PartialEq, Eq)]
pub enum Selection {
    BuiltIn(Builtin),
    Local(PathBuf),
}
pub fn select(home: &Path, chosen: &str) -> Result<Selection> {
    if chosen.trim().is_empty() {
        return Ok(Selection::BuiltIn(TINY));
    }
    for model in [TINY, SMALL] {
        if model.path(home).to_string_lossy().to_uppercase() == chosen.to_uppercase() {
            return Ok(Selection::BuiltIn(model));
        }
    }
    let path = PathBuf::from(chosen);
    if path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("bin"))
    {
        Ok(Selection::Local(path))
    } else {
        Err("请使用本地 GGML .bin 文件".into())
    }
}
struct Partial(PathBuf);
impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn open(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    options.read(true).open(path)
}
impl Builtin {
    pub fn name(self) -> &'static str {
        self.name
    }
    pub fn bytes(self) -> u64 {
        self.bytes
    }
    pub fn size(self) -> String {
        let mib = self.bytes as f64 / 1048576.;
        if mib < 10. {
            format!("{mib:.1} MiB")
        } else {
            format!("{mib:.0} MiB")
        }
    }
    pub fn path(self, home: &Path) -> PathBuf {
        home.join("Models")
            .join(self.url.rsplit('/').next().unwrap())
    }
    pub fn installed(self, home: &Path, cancel: &Cancel) -> Result<bool> {
        check(cancel)?;
        let mut file = match open(&self.path(home)) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.to_string()),
        };
        if file.metadata().map_err(|e| e.to_string())?.len() != self.bytes {
            return Ok(false);
        }
        let mut hash = Sha256::new();
        let mut buffer = vec![0u8; CHUNK];
        loop {
            check(cancel)?;
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        check(cancel)?;
        Ok(format!("{:x}", hash.finalize()) == self.sha256)
    }
    pub fn checked_bytes(self, home: &Path, cancel: &Cancel) -> Result<Vec<u8>> {
        check(cancel)?;
        let mut file = open(&self.path(home)).map_err(|e| e.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() != self.bytes {
            return Err(format!("{} 模型大小异常", self.name));
        }
        let mut data = vec![0; self.bytes as usize];
        let mut hash = Sha256::new();
        for block in data.chunks_mut(CHUNK) {
            check(cancel)?;
            file.read_exact(block).map_err(|e| e.to_string())?;
            hash.update(block);
        }
        check(cancel)?;
        if format!("{:x}", hash.finalize()) != self.sha256 {
            return Err(format!("{} 模型校验失败", self.name));
        }
        Ok(data)
    }
    fn receive<R: Read>(
        self,
        home: &Path,
        cancel: &Cancel,
        mut progress: impl FnMut(f64),
        idle: Duration,
        connect: impl FnOnce() -> Result<R>,
    ) -> Result<()> {
        if self.installed(home, cancel)? {
            return Ok(());
        }
        let path = self.path(home);
        let folder = path.parent().unwrap();
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        let tmp = path.with_added_extension(format!("{}.part", uuid::Uuid::new_v4().simple()));
        let mut options = File::options();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let file = options
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        let partial = Partial(tmp);
        // Declared after the cleanup guard so Windows closes the handle before unlinking.
        let mut output = file;
        let mut last = Instant::now();
        // A cancelled WinHTTP wait can also report an interrupted connection.
        // Let the owning speech job's token determine the result shown in the UI.
        let connection = connect();
        check(cancel)?;
        let mut reader = connection?;
        let mut hash = Sha256::new();
        let (mut total, mut reported) = (0u64, 0u64);
        let mut buffer = vec![0u8; CHUNK];
        loop {
            check(cancel)?;
            if last.elapsed() > idle {
                return Err(format!("{} 下载超时", self.name));
            }
            let read = reader.read(&mut buffer);
            check(cancel)?;
            let n = read.map_err(|e| e.to_string())?;
            if last.elapsed() > idle {
                return Err(format!("{} 下载超时", self.name));
            }
            if n == 0 {
                break;
            }
            last = Instant::now();
            total += n as u64;
            if total > self.bytes {
                return Err(format!("{} 模型大小超限", self.name));
            }
            hash.update(&buffer[..n]);
            output.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
            let percent = 99 * total / self.bytes;
            if percent > reported {
                reported = percent;
                progress(percent as f64 / 100.);
            }
        }
        if total != self.bytes || format!("{:x}", hash.finalize()) != self.sha256 {
            return Err(format!("{} 模型校验失败", self.name));
        }
        output.sync_all().map_err(|e| e.to_string())?;
        drop(output);
        check(cancel)?;
        fs::rename(&partial.0, path).map_err(|e| e.to_string())?;
        progress(1.);
        Ok(())
    }
    /// Blocking. Always run on a worker, never on the editor thread.
    #[cfg(windows)]
    pub fn ensure(self, home: &Path, cancel: &Cancel, progress: impl FnMut(f64)) -> Result<()> {
        self.receive(home, cancel, progress, IDLE, || {
            http::open(self.url, cancel)
        })
    }
}
#[cfg(windows)]
#[path = "http.rs"]
mod http;
#[cfg(test)]
#[path = "model_loopback.rs"]
mod loopback;
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn cancelled_connect_and_cancelled_read_return_speech_cancellation() {
        struct InFlight<'a>(&'a Cancel);
        impl Read for InFlight<'_> {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                self.0.cancel();
                Err(std::io::Error::other("已取消下载"))
            }
        }
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut errors = Vec::new();
        for headers in [true, false] {
            let cancel = Cancel::default();
            let result = TINY.receive(
                &home,
                &cancel,
                |_| panic!("unexpected progress"),
                IDLE,
                || {
                    if headers {
                        cancel.cancel();
                        Err("组件下载连接中断".to_string())
                    } else {
                        Ok(InFlight(&cancel))
                    }
                },
            );
            errors.push(result.unwrap_err());
            assert_eq!(fs::read_dir(home.join("Models")).unwrap().count(), 0);
        }
        fs::remove_dir(home.join("Models")).unwrap();
        fs::remove_dir(home).unwrap();
        assert_eq!(errors, ["语音任务已取消", "语音任务已取消"]);
    }

    #[test]
    fn disconnect_after_first_block_preserves_cache_and_retry_starts_cleanly() {
        struct Disconnected;
        impl Read for Disconnected {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    ErrorKind::ConnectionReset,
                    "offline test reset",
                ))
            }
        }
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let data = vec![0x71u8; CHUNK * 2];
        let model = Builtin {
            bytes: data.len() as u64,
            sha256: Box::leak(format!("{:x}", Sha256::digest(&data)).into_boxed_str()),
            ..TINY
        };
        let path = model.path(&home);
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        fs::write(&path, b"previous").unwrap();
        let token = Cancel::default();
        for _ in 0..2 {
            let mut seen = vec![];
            let failed = model.receive(
                &home,
                &token,
                |n| seen.push(n),
                IDLE,
                || Ok(Cursor::new(&data[..CHUNK]).chain(Disconnected)),
            );
            assert!(failed.unwrap_err().contains("offline test reset"));
            assert_eq!(seen, vec![0.49]);
            assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
            assert_eq!(fs::read(&path).unwrap(), b"previous");
        }
        let mut seen = vec![];
        model
            .receive(
                &home,
                &token,
                |n| seen.push(n),
                IDLE,
                || Ok(Cursor::new(&data)),
            )
            .unwrap();
        assert_eq!(seen, vec![0.49, 0.99, 1.]);
        assert_eq!(model.checked_bytes(&home, &token).unwrap(), data);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(home).unwrap();
    }

    #[test]
    fn offline_cache_pins_atomic_commit_and_cleanup() {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let token = Cancel::default();
        assert_eq!(TINY.size(), "74 MiB");
        assert_eq!(SMALL.size(), "465 MiB");
        assert_eq!(SILERO.size(), "1.2 MiB");
        assert_eq!(select(&home, "  ").unwrap(), Selection::BuiltIn(TINY));
        assert_eq!(
            select(&home, &SMALL.path(&home).to_string_lossy().to_uppercase()).unwrap(),
            Selection::BuiltIn(SMALL)
        );
        assert!(matches!(
            select(&home, "model.BIN"),
            Ok(Selection::Local(_))
        ));
        assert!(select(&home, "weights.onnx").is_err());
        assert!(!home.exists());
        for m in [TINY, SMALL, SILERO] {
            assert!(!m.installed(&home, &token).unwrap());
        }
        // Reuse the installer with a small in-memory fixture, never a model.
        let bytes = vec![0x47; CHUNK * 3 + 5];
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let fake = Builtin {
            bytes: bytes.len() as u64,
            sha256: Box::leak(hash.into_boxed_str()),
            ..SILERO
        };
        let path = fake.path(&home);
        let folder = path.parent().unwrap();
        fs::create_dir_all(folder).unwrap();
        fs::write(&path, b"previous").unwrap();
        let preserved = || {
            assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
            assert_eq!(fs::read(&path).unwrap(), b"previous");
        };
        for data in [
            vec![0; bytes.len()],
            vec![0; bytes.len() + 1],
            vec![0; bytes.len() - 1],
        ] {
            assert!(
                fake.receive(
                    &home,
                    &token,
                    |x| assert!(x < 1.),
                    IDLE,
                    || Ok(Cursor::new(data))
                )
                .is_err()
            );
            preserved();
        }
        let interrupted = Cancel::default();
        assert!(
            fake.receive(
                &home,
                &interrupted,
                |_| interrupted.cancel(),
                IDLE,
                || Ok(Cursor::new(&bytes))
            )
            .is_err()
        );
        preserved();
        assert!(
            fake.receive(
                &home,
                &token,
                |_| panic!(),
                Duration::from_millis(1),
                || {
                    std::thread::sleep(Duration::from_millis(5));
                    Ok(Cursor::new(&bytes))
                }
            )
            .is_err()
        );
        preserved();
        let mut log = vec![];
        fake.receive(
            &home,
            &token,
            |x| log.push(x),
            IDLE,
            || Ok(Cursor::new(&bytes)),
        )
        .unwrap();
        assert_eq!(log, vec![0.32, 0.65, 0.98, 0.99, 1.]);
        assert!(fake.installed(&home, &token).unwrap());
        fake.receive::<Cursor<Vec<u8>>>(
            &home,
            &token,
            |_| panic!(),
            IDLE,
            || panic!("network on cache hit"),
        )
        .unwrap();
        assert_eq!(fake.checked_bytes(&home, &token).unwrap(), bytes);
        fs::write(&path, vec![0; bytes.len()]).unwrap();
        assert!(!fake.installed(&home, &token).unwrap());
        assert!(fake.checked_bytes(&home, &token).is_err());
        fs::remove_file(path.clone()).unwrap();
        fs::remove_dir(folder).unwrap();
        fs::remove_dir(home).unwrap();
    }
}
