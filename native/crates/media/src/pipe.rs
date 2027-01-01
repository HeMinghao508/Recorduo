//! A single-user, single-session raw-video channel. Create before spawning
//! the codec. Never transfer data until the exact child PID has been checked.
use std::{
    fs::File,
    io::{self, Error, ErrorKind},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    },
    Security::*,
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND,
    },
    System::{
        Com::CoCreateGuid,
        IO::CancelSynchronousIo,
        Pipes::*,
        Threading::{GetCurrentProcess, OpenProcessToken, WaitForSingleObject},
    },
};

pub struct VideoPipe {
    file: File,
    name: String,
}
fn ensure(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
fn current_user(name: &str, capacity: u32, write: bool) -> io::Result<File> {
    let name = name.encode_utf16().chain([0]).collect::<Vec<_>>();
    // SAFETY: token SID, ACL and descriptor are aligned and remain live through
    // CreateNamedPipeW, which copies the descriptor. A missing ACL is an error,
    // never a reason to create a channel with weaker permissions.
    unsafe {
        let mut token = null_mut();
        ensure(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        let mut user = [0usize; 64];
        let mut actual = 0;
        ensure(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut actual,
        ))?;
        let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut storage = [0usize; 64];
        let acl = storage.as_mut_ptr().cast::<ACL>();
        ensure(InitializeAcl(
            acl,
            size_of_val(&storage) as u32,
            ACL_REVISION,
        ))?;
        ensure(AddAccessAllowedAce(
            acl,
            ACL_REVISION,
            GENERIC_READ | GENERIC_WRITE,
            sid,
        ))?;
        let mut desc = SECURITY_DESCRIPTOR::default();
        let ptr = (&raw mut desc).cast();
        ensure(InitializeSecurityDescriptor(ptr, 1))?;
        ensure(SetSecurityDescriptorDacl(ptr, 1, acl, 0))?;
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: ptr,
            bInheritHandle: 0,
        };
        let direction = if write {
            PIPE_ACCESS_OUTBOUND
        } else {
            PIPE_ACCESS_INBOUND
        };
        let h = CreateNamedPipeW(
            name.as_ptr(),
            direction | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS | PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            1,
            if write { capacity } else { 0 },
            if write { 0 } else { capacity },
            0,
            &attrs,
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error());
        }
        Ok(File::from_raw_handle(h))
    }
}
impl VideoPipe {
    pub fn create(bytes: usize, write: bool) -> Option<Self> {
        if bytes < 256 * 1024 {
            return None;
        }
        let mut guid = windows_sys::core::GUID::default();
        if unsafe { CoCreateGuid(&mut guid) } < 0 {
            return None;
        }
        let name = format!(
            r"\\.\pipe\Recorduo.{:08x}{:04x}{:04x}{:016x}",
            guid.data1,
            guid.data2,
            guid.data3,
            u64::from_be_bytes(guid.data4)
        );
        let file = current_user(&name, (bytes / 2).min(1 << 20) as u32, write).ok()?;
        Some(Self { file, name })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn connect(self, pid: u32, mut active: impl FnMut() -> bool) -> io::Result<File> {
        let start = Instant::now();
        let file = self.file;
        let task = std::thread::Builder::new()
            .name("mio-pipe-connect".into())
            .spawn(move || {
                // A synchronous handle allows direct, allocation-free File reads
                // into stable Vec storage. Only connection uses a helper thread.
                if unsafe { ConnectNamedPipe(file.as_raw_handle(), null_mut()) } == 0 {
                    let error = Error::last_os_error();
                    if error.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
                        return Err(error);
                    }
                }
                let mut actual = 0;
                ensure(unsafe { GetNamedPipeClientProcessId(file.as_raw_handle(), &mut actual) })?;
                if pid != actual {
                    return Err(Error::new(
                        ErrorKind::PermissionDenied,
                        "视频管道进程不匹配",
                    ));
                }
                Ok(file)
            })?;
        struct Pending(Option<std::thread::JoinHandle<io::Result<File>>>);
        impl Drop for Pending {
            fn drop(&mut self) {
                let Some(task) = self.0.take() else {
                    return;
                };
                // A cancellation just before the helper enters the blocking
                // call may find no pending I/O. Repeat until its join is safe.
                while !task.is_finished() {
                    unsafe {
                        CancelSynchronousIo(task.as_raw_handle());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                let _ = task.join();
            }
        }
        let mut pending = Pending(Some(task));
        let task = pending.0.as_ref().unwrap();
        while !task.is_finished() {
            let remaining = Duration::from_secs(15).saturating_sub(start.elapsed());
            if remaining.is_zero() || !active() {
                return Err(Error::new(ErrorKind::Interrupted, "视频管道已取消"));
            }
            // Wait returns immediately on a successful connection. Probe the
            // process at 100 ms intervals if it exits without opening the pipe.
            let status = unsafe {
                WaitForSingleObject(
                    task.as_raw_handle(),
                    remaining.as_millis().clamp(1, 100) as u32,
                )
            };
            if status != WAIT_TIMEOUT && status != 0 {
                return Err(Error::last_os_error());
            }
        }
        pending
            .0
            .take()
            .unwrap()
            .join()
            .map_err(|_| Error::other("视频管道连接失败"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    fn frame(dir: &std::path::Path) -> Command {
        let mut c = Command::new(dir.join("ffmpeg.exe"));
        c.current_dir(dir)
            .env_remove("FFREPORT")
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .args(["-v", "error", "-y", "-nostdin"]);
        c
    }
    #[test]
    fn exact_raw_transfer_pid_fence_and_disconnect() {
        let dir = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let _lease = crate::Codecs::open(&dir).unwrap();
        let bytes = 512 * 512 * 4;
        assert!(VideoPipe::create(256 * 1024 - 1, false).is_none());
        for (read, wrong) in [(true, true), (true, false), (false, false)] {
            let server = VideoPipe::create(bytes, !read).expect("named pipe");
            let mut cmd = frame(&dir);
            let name = server.name();
            if read {
                cmd.args([
                    "-f",
                    "lavfi",
                    "-i",
                    "color=red:s=512x512:r=1:d=1",
                    "-filter_threads",
                    "1",
                    "-pix_fmt",
                    "bgra",
                    "-f",
                    "rawvideo",
                    name,
                ]);
            } else {
                cmd.args([
                    "-f",
                    "rawvideo",
                    "-video_size",
                    "512x512",
                    "-pixel_format",
                    "bgra",
                    "-i",
                    name,
                    "-c",
                    "copy",
                    "-f",
                    "hash",
                    "-hash",
                    "sha256",
                    "pipe:1",
                ])
                .stdout(Stdio::piped());
            }
            let mut child = cmd.spawn().unwrap();
            let pid = if wrong {
                std::process::id()
            } else {
                child.id()
            };
            let result = server.connect(pid, || child.try_wait().unwrap().is_none());
            if wrong {
                assert_eq!(result.unwrap_err().kind(), ErrorKind::PermissionDenied);
                let _ = child.kill();
                let _ = child.wait();
                continue;
            }
            let mut stream = result.unwrap();
            let mut data = vec![129; bytes];
            if read {
                stream.read_exact(&mut data).unwrap();
                assert!(
                    data.chunks_exact(4)
                        .all(|v| v[0] < 3 && v[1] < 3 && v[2] >= 251 && v[3] == 255)
                );
            } else {
                stream.write_all(&data).unwrap();
            }
            drop(stream);
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            if !read {
                use sha2::{Digest, Sha256};
                assert_eq!(
                    String::from_utf8(out.stdout).unwrap().trim(),
                    format!("SHA256={:x}", Sha256::digest(&data))
                );
            }
        }
        for stopped in [false, true] {
            let server = VideoPipe::create(bytes, false).unwrap();
            let mut child = frame(&dir).arg("-invalid-option").spawn().unwrap();
            let started = Instant::now();
            assert!(
                server
                    .connect(child.id(), || !stopped
                        && child.try_wait().unwrap().is_none())
                    .is_err()
            );
            assert!(started.elapsed() < Duration::from_secs(2));
            let _ = child.wait();
        }
    }
}
