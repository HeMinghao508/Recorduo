//! Windows x64 direct native bindings. No .NET or process-global search path
//! is required. Supply the trusted directory containing the pinned DLLs.
mod onnx;
mod whisper;
use super::{Cancel, Result, check};
pub use onnx::{Analysis, Silero, Task, analyze};
use sha2::{Digest, Sha256};
use std::{
    ffi::{CStr, OsString, c_void},
    fs::File,
    io::Read,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    ptr::null_mut,
};
pub use whisper::Whisper;
use windows_sys::Win32::{
    Foundation::{
        ERROR_DLL_NOT_FOUND, ERROR_MOD_NOT_FOUND, ERROR_PROC_NOT_FOUND, FreeLibrary, GetLastError,
    },
    System::LibraryLoader::*,
};

type Raw = *mut c_void;
type Signature = (&'static str, &'static str);
const ORT: Signature = (
    "onnxruntime.dll",
    "348c3d29d6995eee37e3451825eaddb7ea7400be3afda6ca2286b12bc775f042",
);
const WHISPER: [Signature; 4] = [
    (
        "ggml-base-whisper.dll",
        "e6c362421b6d5a5c1b52341f88d3d72764de29f05141748cc3faad2f6348063f",
    ),
    (
        "ggml-cpu-whisper.dll",
        "480a23afc6deea301c5cda66cf462fa2f2eb7ff9bca63b8f4f933a0e8dc5d4dd",
    ),
    (
        "ggml-whisper.dll",
        "2e0ac238c2bc178a5c1f09b3bde2421904b191bce1cc1c13dc64309ca3b9cb36",
    ),
    (
        "whisper.dll",
        "07ec2fac4946005ba7380f2c2e9ccfa3ad23007592d074aa698ed5df6bfb4938",
    ),
];
struct Module {
    raw: Raw,
    _file: File,
}
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.raw);
        }
    }
}
impl Module {
    fn open(dir: &Path, (name, hash): Signature, token: &Cancel) -> Result<Self> {
        check(token)?;
        let path = dir.join(name).canonicalize().map_err(|e| e.to_string())?;
        let mut file = File::options()
            .read(true)
            .share_mode(1)
            .open(&path)
            .map_err(|e| e.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() > 128 * 1024 * 1024 {
            return Err(format!("{name} 文件过大"));
        }
        let mut block = vec![0; 128 * 1024];
        let mut h = Sha256::new();
        loop {
            check(token)?;
            let n = file.read(&mut block).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            h.update(&block[..n]);
        }
        if format!("{:x}", h.finalize()) != hash {
            return Err(format!("{name} 版本或校验值有误"));
        }
        let short: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: a loaded module with this basename must be the same path.
        // Only the absolute verified DLL and System32 imports are searched.
        let current = unsafe { GetModuleHandleW(short.as_ptr()) };
        if !current.is_null() && module_path(current)? != path {
            return Err(format!("{name} 已从其他目录加载"));
        }
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let raw =
            unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if raw.is_null() {
            // The speech DLL itself is pinned. A missing import may be an older VC runtime.
            let code = unsafe { GetLastError() };
            if matches!(
                code,
                ERROR_MOD_NOT_FOUND | ERROR_PROC_NOT_FOUND | ERROR_DLL_NOT_FOUND
            ) {
                let url = "https://aka.ms/vc14/vc_redist.x64.exe";
                return Err(format!(
                    "{name} 依赖加载失败（{code}）。请安装或修复微软 Visual C++ x64 运行库后重试。\n{url}|\
                     {name} dependency failed to load ({code}). Install or repair Microsoft Visual C++ x64 and retry.\n{url}"
                ));
            }
            let error = std::io::Error::from_raw_os_error(code as i32);
            return Err(format!("{name} 加载失败 {error}"));
        }
        let loaded = Self { raw, _file: file };
        if module_path(raw)? != path {
            return Err(format!("{name} 加载路径有误"));
        }
        Ok(loaded)
    }
    fn symbol(&self, symbol: &CStr) -> Result<*const c_void> {
        // SAFETY: the caller retains this module for the symbol's lifetime.
        unsafe { GetProcAddress(self.raw, symbol.as_ptr().cast()) }
            .map(|f| f as *const c_void)
            .ok_or_else(|| format!("缺少原生入口 {symbol:?}"))
    }
}
fn module_path(module: Raw) -> Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("无法验证动态库路径".into());
    }
    PathBuf::from(OsString::from_wide(&buf[..n]))
        .canonicalize()
        .map_err(|e| e.to_string())
}
