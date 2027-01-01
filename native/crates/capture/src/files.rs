//! Per-take destinations and remux-only repair, never overwriting a previous take.
use super::{Cancel, Result};
use mio_media::{Codecs, MediaInfo};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub fn local(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err("需要本地绝对路径".into());
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            || path.as_os_str().as_encoded_bytes()[2..].contains(&b':')
        {
            return Err("不支持网络路径或备用数据流".into());
        }
    }
    Ok(())
}
pub fn stage(video: &Path, take: Uuid) -> PathBuf {
    video.with_file_name(format!(".mio-{}.flac", take.simple()))
}
pub fn microphone(video: &Path) -> PathBuf {
    video.with_extension("mic.flac")
}
pub fn camera(video: &Path) -> PathBuf {
    video.with_extension("camera.mp4")
}
pub fn validate_output(video: &Path, mic: bool) -> Result<()> {
    local(video)?;
    if !video
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("mp4"))
    {
        return Err("录制文件须为 MP4".into());
    }
    if video.try_exists().map_err(|e| e.to_string())? {
        return Err("录制文件已存在".into());
    }
    if mic && microphone(video).try_exists().map_err(|e| e.to_string())? {
        return Err("麦克风文件已存在".into());
    }
    Ok(())
}
fn retryable(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(32 | 33))
}
pub fn wait_for_file(path: &Path, token: &Cancel) -> Result<()> {
    let start = Instant::now();
    loop {
        token.check()?;
        let mut opts = File::options();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0);
        }
        match opts.read(true).open(path) {
            Ok(_) => return Ok(()),
            Err(e) if retryable(&e) && start.elapsed() < Duration::from_secs(4) => {
                token.delay(Duration::from_millis(80))?
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}
pub fn finalize_microphone(video: &Path, take: Uuid, encoded: bool) -> Result<PathBuf> {
    let temp = stage(video, take);
    if !encoded || !temp.is_file() {
        discard_microphone(video, take)?;
        return Err("麦克风录制未完成".into());
    }
    let path = microphone(video);
    // On Windows ordinary rename can replace an existing file. Use MoveFileW
    // to guarantee no overwrite even if the final name appeared during capture.
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileW;
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if unsafe { MoveFileW(wide(&temp).as_ptr(), wide(&path).as_ptr()) } != 0 {
            return Ok(path);
        }
    }
    #[cfg(not(windows))]
    if fs::hard_link(&temp, &path).is_ok() {
        let _ = fs::remove_file(temp);
        return Ok(path);
    }
    Ok(temp)
}
pub fn discard_microphone(video: &Path, take: Uuid) -> Result<()> {
    let temp = stage(video, take);
    for i in 0..=30 {
        match fs::remove_file(&temp) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if retryable(&e) && i < 30 => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
    unreachable!()
}
pub(crate) fn ffmpeg(dir: &Path) -> Command {
    let mut cmd = Command::new(dir.join("ffmpeg.exe"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(dir)
        .env_remove("FFREPORT")
        .args(["-v", "error", "-nostdin", "-n"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
pub(crate) struct ChildGuard(pub Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}
impl ChildGuard {
    fn wait(&mut self, cancel: &Cancel, start: Instant, limit: Duration) -> Result<ExitStatus> {
        loop {
            cancel.check()?;
            if let Some(status) = self.0.try_wait().map_err(|e| e.to_string())? {
                return Ok(status);
            }
            if start.elapsed() >= limit {
                return Err("修复超时".into());
            }
            cancel.delay(Duration::from_millis(10))?;
        }
    }
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub fn recover(
    dir: &Path,
    path: &Path,
    reason: &str,
    stop_time: f64,
    token: &Cancel,
) -> Result<MediaInfo> {
    let fix = || -> Result<MediaInfo> {
        token.check()?;
        local(path)?;
        if !path.is_file() || !stop_time.is_finite() || stop_time < 0. {
            return Err("无效的修复输入".into());
        }
        let start = Instant::now();
        let limit = Duration::from_secs(120);
        let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
        let codecs = Codecs::open(&dir)?;
        let tmp = path.with_added_extension(format!("{}.mp4", Uuid::new_v4().simple()));
        if tmp.try_exists().map_err(|e| e.to_string())? {
            return Err("临时文件已存在".into());
        }
        let mut cmd = ffmpeg(&dir);
        cmd.args([
            "-fflags",
            "+discardcorrupt",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(path)
        .args(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"]);
        if stop_time > 0. {
            cmd.arg("-t").arg(format!("{stop_time:.8}"));
        }
        let child = cmd.arg(&tmp).spawn().map_err(|e| e.to_string())?;
        let temp = Temp(tmp);
        let mut guard = ChildGuard(child);
        if !guard.wait(token, start, limit)?.success() {
            return Err("分片修复失败".into());
        }
        token.check()?;
        let duration = limit.saturating_sub(start.elapsed());
        let media = std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let watchdog = scope.spawn(move || {
                if rx.recv_timeout(duration).is_err() {
                    token.0.probe.cancel();
                }
            });
            let result = codecs.probe_cancellable(&temp.0, &token.0.probe);
            let _ = tx.send(());
            let _ = watchdog.join();
            result
        })?;
        if media.width == 0 || media.height == 0 || media.duration <= 0. {
            return Err("没有可恢复的视频分片".into());
        }
        if start.elapsed() >= limit {
            return Err("修复超时".into());
        }
        // Linearize publication with Cancel::cancel. Probing and cleanup
        // stay outside this gate so disposal only waits for the rename.
        let _commit = token.0.lock.lock().unwrap();
        token.check()?;
        fs::rename(&temp.0, path).map_err(|e| e.to_string())?;
        Ok(media)
    };
    fix().map_err(|e| format!("{reason} {e} ({})", path.display()))
}
