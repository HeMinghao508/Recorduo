//! The only command-line input is the worker switch. The worker accepts a
//! request from the same binary through private parent-owned pipes.
use super::{
    Result,
    protocol::{self, Command, Request, Stage, Status},
};
use std::{
    io,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::Duration,
};
pub struct Control {
    rx: Receiver<Result<Command>>,
    // Keep COM ownership on the capture thread, but don't let Stop on a
    // disconnected driver delay Finalize, FLAC publication or terminal IPC.
    #[cfg(windows)]
    loopback: std::cell::RefCell<Option<crate::wasapi::Stream>>,
}
impl Control {
    #[cfg(windows)]
    pub(crate) fn retain_loopback(
        &self,
        stream: crate::wasapi::Stream,
    ) -> std::cell::RefMut<'_, crate::wasapi::Stream> {
        let mut slot = self.loopback.borrow_mut();
        *slot = Some(stream);
        std::cell::RefMut::map(slot, |s| s.as_mut().unwrap())
    }
    pub fn next(&self, timeout: Duration) -> Result<Option<Command>> {
        match self.rx.recv_timeout(timeout) {
            Ok(v) => v.map(Some),
            Err(RecvTimeoutError::Disconnected) => Err("录制控制管道已关闭".into()),
            Err(RecvTimeoutError::Timeout) => Ok(None),
        }
    }
    pub fn send(&self, status: Status) -> Result<()> {
        status.write(&mut io::stdout().lock())
    }
    pub fn stage(&self, stage: Stage) -> Result<()> {
        self.send(Status::Stage(stage))
    }
}
#[cfg(windows)]
fn parent(pid: Option<u32>) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
        System::{
            Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId},
            Threading::{
                GetCurrentProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, TerminateProcess,
                WaitForSingleObject,
            },
        },
    };
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE] {
        let handle = unsafe { GetStdHandle(id) };
        if unsafe { GetFileType(handle) } != FILE_TYPE_PIPE {
            return Err("必须重定向录制控制管道".into());
        }
        if let Some(parent) = pid {
            let mut server = 0;
            let mut client = 0;
            unsafe {
                GetNamedPipeServerProcessId(handle, &mut server);
                GetNamedPipeClientProcessId(handle, &mut client);
            }
            if (server != parent && client != parent) || parent == std::process::id() {
                return Err("录制控制管道归属无效".into());
            }
        }
    }
    let Some(id) = pid else {
        return Ok(());
    };
    struct Process(isize);
    impl Drop for Process {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0 as _);
            }
        }
    }
    impl Process {
        fn watch(self) {
            if unsafe { WaitForSingleObject(self.0 as _, INFINITE) } == WAIT_OBJECT_0 {
                // Only this dedicated child can be terminated here.
                unsafe {
                    TerminateProcess(GetCurrentProcess(), 2);
                }
            }
        }
    }
    let raw = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            id,
        )
    };
    if raw.is_null() {
        return Err("父进程已退出".into());
    }
    let process = Process(raw as isize);
    let mut exe = vec![0u16; 32768];
    let mut n = exe.len() as u32;
    if unsafe { WaitForSingleObject(raw, 0) } != WAIT_TIMEOUT
        || unsafe { QueryFullProcessImageNameW(raw, 0, exe.as_mut_ptr(), &mut n) } == 0
    {
        return Err("无法确认录制父进程".into());
    }
    use std::os::windows::ffi::OsStringExt;
    let expected = std::env::current_exe()
        .and_then(|x| x.canonicalize())
        .map_err(|e| e.to_string())?;
    let actual = std::path::PathBuf::from(std::ffi::OsString::from_wide(&exe[..n as usize]))
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if expected != actual {
        return Err("录制子进程与编辑器版本不符".into());
    }
    thread::Builder::new()
        .name("capture-parent".into())
        .spawn(move || process.watch())
        .map_err(|e| e.to_string())?;
    Ok(())
}
/// Call only on the dedicated --capture-session path, before launching UI.
pub fn run(capture: impl FnOnce(Request, &Control) -> Result<()>) -> i32 {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(protocol::SWITCH))
        || parent(None).is_err()
    {
        return 2;
    }
    // Keep the driver alive until either terminal message has been sent.
    let mut owner = None;
    let result = (|| {
        let request = protocol::line(&mut io::stdin().lock())?.ok_or("录制请求为空")?;
        let request: Request = serde_json::from_str(&request).map_err(|e| e.to_string())?;
        request.validate()?;
        parent(Some(request.parent))?;
        let (tx, rx) = mpsc::sync_channel(4);
        thread::Builder::new()
            .name("capture-command".into())
            .spawn(move || {
                let mut input = io::stdin().lock();
                loop {
                    let cmd = match protocol::line(&mut input) {
                        Ok(Some(line)) => match Command::parse(&line) {
                            Some(v) => v,
                            None => continue,
                        },
                        Ok(None) => break,
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            break;
                        }
                    };
                    if tx.send(Ok(cmd)).is_err() || cmd == Command::Stop {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let ctl = owner.insert(Control {
            rx,
            #[cfg(windows)]
            loopback: Default::default(),
        });
        capture(request, ctl)?;
        ctl.stage(Stage::Done)
    })();
    match result {
        Ok(()) => 0,
        Err(msg) => {
            let _ = Status::Error(msg).write(&mut io::stdout().lock());
            1
        }
    }
}
