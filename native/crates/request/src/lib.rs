//! WinHTTP asynchronous requests. The caller blocks only in short, cancellable
//! waits. A request keeps its read buffer until WinHTTP's final close notification.
use std::{
    io::Read,
    time::{Duration, Instant},
};
const CHUNK: usize = 128 * 1024;
type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Copy)]
pub struct Options {
    pub headers: Duration,
    pub idle: Duration,
    pub allow_redirects: bool,
}
fn check(cancel: &impl Fn() -> bool) -> Result<()> {
    if cancel() {
        Err("已取消下载".into())
    } else {
        Ok(())
    }
}
use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
};
use windows_sys::Win32::Networking::WinHttp::*;

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
impl Handle {
    fn take(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error().to_string())
        } else {
            Ok(Self(raw))
        }
    }
}
fn ensure(ok: i32) -> Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error().to_string())
    } else {
        Ok(())
    }
}
struct Pending {
    tx: SyncSender<(u32, u32)>,
    // WinHTTP may write to this allocation between read start and READ_COMPLETE.
    // The monitor never dereferences it while the operation is outstanding.
    block: Mutex<Box<[u8]>>,
}
const SENT: u32 = WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE;
const HEADERS: u32 = WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE;
const DATA: u32 = WINHTTP_CALLBACK_STATUS_READ_COMPLETE;
const FAILED: u32 = WINHTTP_CALLBACK_STATUS_REQUEST_ERROR;
const CLOSED: u32 = WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING;
unsafe extern "system" fn completed(
    _: *mut c_void,
    ctx: usize,
    status: u32,
    _: *mut c_void,
    length: u32,
) {
    if ctx == 0 {
        return;
    }
    let ptr = ctx as *const Pending;
    // SAFETY: Arc::into_raw holds one reference for WinHTTP until CLOSED, its
    // documented final callback, even if the reader was already cancelled.
    if status == CLOSED {
        unsafe {
            drop(Arc::from_raw(ptr));
        }
    } else if matches!(status, SENT | HEADERS | DATA | FAILED) {
        let _ = unsafe { &*ptr }.tx.try_send((status, length));
    }
}
fn wait(
    rx: &Receiver<(u32, u32)>,
    expected: u32,
    start: Instant,
    token: &impl Fn() -> bool,
    limit: Duration,
) -> Result<usize> {
    loop {
        check(token)?;
        if start.elapsed() >= limit {
            return Err("组件下载超时".into());
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok((status, n)) if status == expected => return Ok(n as usize),
            Err(RecvTimeoutError::Timeout) => continue,
            _ => return Err("组件下载连接中断".into()),
        }
    }
}
pub struct Body<F> {
    pub status: u32,
    pub length: Option<u64>,
    options: Options,
    failed: bool,
    request: Handle,
    _server: Handle,
    _session: Handle,
    pending: Arc<Pending>,
    rx: Receiver<(u32, u32)>,
    cancel: F,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn open<F: Fn() -> bool>(url: &str, cancel: F, options: Options) -> Result<Body<F>> {
    request(url, cancel, options, None)
}

/// Request one inclusive byte range from a fixed, versioned archive.
pub fn open_range<F: Fn() -> bool>(
    url: &str,
    cancel: F,
    options: Options,
    start: u64,
    end: u64,
    size: u64,
) -> Result<Body<F>> {
    if start > end || end >= size {
        return Err("无效的下载范围".into());
    }
    request(url, cancel, options, Some((start, end, size)))
}

fn request<F: Fn() -> bool>(
    url: &str,
    cancel: F,
    options: Options,
    range: Option<(u64, u64, u64)>,
) -> Result<Body<F>> {
    let (host, path) = url
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
        .ok_or("无效的内置组件位置")?;
    check(&cancel)?;
    let started = Instant::now();
    // SAFETY: pointer arguments to setup calls are copied by WinHTTP.
    // Request owns one additional Pending reference after callback setup.
    unsafe {
        let session = Handle::take(WinHttpOpen(
            wide("Recorduo").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            WINHTTP_FLAG_ASYNC,
        ))?;
        let ms = options.headers.as_millis() as i32;
        ensure(WinHttpSetTimeouts(
            session.0,
            ms,
            ms,
            ms,
            options.idle.as_millis() as i32,
        ))?;
        let server = Handle::take(WinHttpConnect(
            session.0,
            wide(host).as_ptr(),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::take(WinHttpOpenRequest(
            server.0,
            wide("GET").as_ptr(),
            wide(&format!("/{path}")).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let features = WINHTTP_DISABLE_COOKIES
            | if options.allow_redirects {
                0
            } else {
                WINHTTP_DISABLE_REDIRECTS
            };
        ensure(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const features).cast(),
            size_of::<u32>() as u32,
        ))?;
        if let Some((start, end, _)) = range {
            let header = wide(&format!("Range: bytes={start}-{end}\r\n"));
            ensure(WinHttpAddRequestHeaders(
                request.0,
                header.as_ptr(),
                (header.len() - 1) as u32,
                WINHTTP_ADDREQ_FLAG_ADD,
            ))?;
        }
        let (tx, rx) = mpsc::sync_channel(4);
        let pending = Arc::new(Pending {
            tx,
            block: Mutex::new(vec![0; CHUNK].into_boxed_slice()),
        });
        let ctx = Arc::as_ptr(&pending) as usize;
        ensure(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_CONTEXT_VALUE,
            (&raw const ctx).cast(),
            size_of::<usize>() as u32,
        ))?;
        let previous = WinHttpSetStatusCallback(
            request.0,
            Some(completed),
            SENT | HEADERS | DATA | FAILED | CLOSED,
            0,
        );
        if previous.is_some_and(|f| f as usize == usize::MAX) {
            return Err(io::Error::last_os_error().to_string());
        }
        let owned = Arc::into_raw(pending.clone()) as usize;
        check(&cancel)?;
        ensure(WinHttpSendRequest(
            request.0,
            null(),
            0,
            null(),
            0,
            0,
            owned,
        ))?;
        wait(&rx, SENT, started, &cancel, options.headers)?;
        ensure(WinHttpReceiveResponse(request.0, null_mut()))?;
        wait(&rx, HEADERS, started, &cancel, options.headers)?;
        let mut status = 0u32;
        let mut len = 4u32;
        ensure(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut len,
            null_mut(),
        ))?;
        let mut value = [0u16; 32];
        let mut bytes = size_of_val(&value) as u32;
        let length = if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            null(),
            value.as_mut_ptr().cast(),
            &mut bytes,
            null_mut(),
        ) == 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_WINHTTP_HEADER_NOT_FOUND as i32) {
                return Err(error.to_string());
            }
            None
        } else {
            let text =
                String::from_utf16(&value[..(bytes as usize / 2)]).map_err(|e| e.to_string())?;
            Some(
                text.trim_end_matches('\0')
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "组件下载长度无效")?,
            )
        };
        if let Some((start, end, size)) = range
            && status == 206
        {
            let mut value = [0u16; 96];
            let mut bytes = size_of_val(&value) as u32;
            ensure(WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_CONTENT_RANGE,
                null(),
                value.as_mut_ptr().cast(),
                &mut bytes,
                null_mut(),
            ))?;
            let text =
                String::from_utf16(&value[..bytes as usize / 2]).map_err(|e| e.to_string())?;
            if text.trim_end_matches('\0') != format!("bytes {start}-{end}/{size}")
                || length.is_some_and(|n| n != end - start + 1)
            {
                return Err("服务器返回的下载范围不符".into());
            }
        }
        Ok(Body {
            status,
            length,
            options,
            failed: false,
            request,
            _server: server,
            _session: session,
            pending,
            rx,
            cancel,
        })
    }
}
impl<F: Fn() -> bool> Read for Body<F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.failed {
            return Err(io::Error::other("下载已中止"));
        }
        self.failed = true;
        check(&self.cancel).map_err(io::Error::other)?;
        let count = buf.len().min(CHUNK);
        let mut block = self
            .pending
            .block
            .lock()
            .map_err(|_| io::Error::other("下载缓冲不可用"))?;
        let start = Instant::now();
        // SAFETY: the buffer is exclusively locked. Even a cancelled operation
        // retains the backing allocation until the CLOSED callback. The caller
        // drops this reader on the first failure and never retries a failed read.
        if unsafe {
            WinHttpReadData(
                self.request.0,
                block.as_mut_ptr().cast(),
                count as u32,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let n = wait(&self.rx, DATA, start, &self.cancel, self.options.idle)
            .map_err(io::Error::other)?;
        if n > count {
            return Err(io::Error::other("组件传输长度异常"));
        }
        buf[..n].copy_from_slice(&block[..n]);
        self.failed = false;
        Ok(n)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_close_and_cancel_while_reading() {
        let (tx, rx) = mpsc::sync_channel(4);
        let pending = Arc::new(Pending {
            tx,
            block: Mutex::new(vec![0; CHUNK].into_boxed_slice()),
        });
        let weak = Arc::downgrade(&pending);
        let raw = Arc::into_raw(pending.clone()) as usize;
        use std::sync::atomic::{AtomicBool, Ordering};
        const IDLE: Duration = Duration::from_secs(90);
        let flag = Arc::new(AtomicBool::default());
        let token = || flag.load(Ordering::Acquire);
        for code in [SENT, HEADERS, DATA] {
            unsafe {
                completed(null_mut(), raw, code, null_mut(), 700);
            }
            assert_eq!(wait(&rx, code, Instant::now(), &token, IDLE).unwrap(), 700);
        }
        assert!(wait(&rx, DATA, Instant::now() - IDLE, &token, IDLE).is_err());
        let other = flag.clone();
        let task = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            other.store(true, Ordering::Release);
        });
        let start = Instant::now();
        assert!(wait(&rx, DATA, start, &token, IDLE).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
        task.join().unwrap();
        drop(rx);
        drop(pending);
        assert!(weak.upgrade().is_some());
        unsafe {
            completed(null_mut(), raw, FAILED, null_mut(), 0);
            completed(null_mut(), raw, CLOSED, null_mut(), 0);
        }
        assert!(weak.upgrade().is_none());
    }
}
