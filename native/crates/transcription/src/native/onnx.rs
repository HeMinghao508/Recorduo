//! ONNX Runtime 1.32.0 CPU. Prefix offsets are verified by
//! reference/NativeLayout.cs against the accompanying managed ABI.
use super::{Cancel, Module, ORT, Raw, Result, check};
use crate::{
    Span,
    activity::{Detector, PauseResult},
    models::SILERO,
    narration,
};
use mio_core::model::Model;
use std::{
    ffi::{CStr, c_char},
    path::Path,
    ptr::{null, null_mut},
};

type Release = unsafe extern "system" fn(Raw);
#[repr(C)]
struct ApiBase {
    get_api: unsafe extern "system" fn(u32) -> *const usize,
    get_version: unsafe extern "system" fn() -> *const c_char,
}
struct Value {
    raw: Raw,
    release: Release,
}
impl Drop for Value {
    fn drop(&mut self) {
        unsafe {
            (self.release)(self.raw);
        }
    }
}
struct Api {
    table: *const usize,
    _module: Module,
}
// SAFETY: indices are byte offsets in the stable x64 C ABI. We request v20,
// only use the prefix common to that version, and require the exact DLL hash.
macro_rules! entry {
    ($api:expr,$offset:expr,$sig:ty) => {{ unsafe { std::mem::transmute::<usize, $sig>(*($api).table.add($offset / 8)) } }};
}
impl Api {
    fn open(dir: &Path, cancel: &Cancel) -> Result<Self> {
        let module = Module::open(dir, ORT, cancel)?;
        let get: unsafe extern "system" fn() -> *const ApiBase =
            unsafe { std::mem::transmute(module.symbol(c"OrtGetApiBase")?) };
        let base = unsafe { get().as_ref() }.ok_or("无法读取 ONNX API")?;
        let table = unsafe { (base.get_api)(20) };
        if table.is_null() {
            return Err("不支持 ONNX Runtime v20 接口".into());
        }
        Ok(Self {
            table,
            _module: module,
        })
    }
    fn status(&self, raw: Raw) -> Result<()> {
        if raw.is_null() {
            return Ok(());
        }
        let message = entry!(self, 16, unsafe extern "system" fn(Raw) -> *const c_char);
        let text = unsafe { CStr::from_ptr(message(raw)) }
            .to_string_lossy()
            .into_owned();
        let release = entry!(self, 744, Release);
        unsafe { release(raw) };
        Err(text)
    }
    fn create(&self, release: Release, f: impl FnOnce(*mut Raw) -> Raw) -> Result<Value> {
        let mut raw = null_mut();
        self.status(f(&mut raw))?;
        if raw.is_null() {
            return Err("ONNX Runtime 返回空句柄".into());
        }
        Ok(Value { raw, release })
    }
}
pub struct Silero {
    // Session and run-owned objects must be released before environment and DLL.
    session: Value,
    run: Value,
    memory: Value,
    _env: Value,
    api: Api,
}
/// Keep the exact verified bytes until the worker is ready to open ONNX.
pub struct VerifiedSilero(Vec<u8>);
impl Silero {
    /// Probe locally. A missing or corrupt cache requires a user decision.
    pub fn cached(home: &Path, cancel: &Cancel) -> Result<Option<VerifiedSilero>> {
        match SILERO.checked_bytes(home, cancel) {
            Ok(data) => Ok(Some(VerifiedSilero(data))),
            Err(_) => {
                check(cancel)?;
                Ok(None)
            }
        }
    }
    /// Open only an installed, rehashed Silero buffer.
    pub fn open(dir: &Path, home: &Path, cancel: &Cancel) -> Result<Self> {
        let data = SILERO.checked_bytes(home, cancel)?;
        Self::from_verified_bytes(dir, &data, cancel)
    }
    fn from_verified_bytes(dir: &Path, data: &[u8], cancel: &Cancel) -> Result<Self> {
        let api = Api::open(dir, cancel)?;
        type New = unsafe extern "system" fn(*mut Raw) -> Raw;
        type Threads = unsafe extern "system" fn(Raw, i32) -> Raw;
        let create_env = entry!(
            api,
            24,
            unsafe extern "system" fn(i32, *const c_char, *mut Raw) -> Raw
        );
        let disable = entry!(api, 48, unsafe extern "system" fn(Raw) -> Raw);
        let options = entry!(api, 80, New);
        let intra = entry!(api, 192, Threads);
        let inter = entry!(api, 200, Threads);
        let make = entry!(
            api,
            64,
            unsafe extern "system" fn(Raw, *const u8, usize, Raw, *mut Raw) -> Raw
        );
        let create_run = entry!(api, 312, New);
        let create_memory = entry!(
            api,
            552,
            unsafe extern "system" fn(i32, i32, *mut Raw) -> Raw
        );
        let env = api.create(entry!(api, 736, Release), |out| unsafe {
            create_env(3, c"Recorduo".as_ptr(), out)
        })?;
        api.status(unsafe { disable(env.raw) })?;
        let opts = api.create(entry!(api, 800, Release), |out| unsafe { options(out) })?;
        api.status(unsafe { intra(opts.raw, 1) })?;
        api.status(unsafe { inter(opts.raw, 1) })?;
        check(cancel)?;
        let session = api.create(entry!(api, 760, Release), |out| unsafe {
            make(env.raw, data.as_ptr(), data.len(), opts.raw, out)
        })?;
        let run = api.create(entry!(api, 776, Release), |out| unsafe { create_run(out) })?;
        let memory = api.create(entry!(api, 752, Release), |out| unsafe {
            create_memory(1, 0, out)
        })?;
        check(cancel)?;
        drop(opts);
        Ok(Self {
            session,
            run,
            memory,
            _env: env,
            api,
        })
    }
}
impl Detector for Silero {
    fn evaluate(
        &mut self,
        input: &[f32; 576],
        state: &[f32; 256],
        next: &mut [f32; 256],
    ) -> Result<f32> {
        let mut rate = 16000i64;
        let mut score = 0f32;
        let mut samples = *input;
        let mut current = *state;
        let tensor = entry!(
            self.api,
            392,
            unsafe extern "system" fn(Raw, Raw, usize, *const i64, usize, i32, *mut Raw) -> Raw
        );
        let release = entry!(self.api, 768, Release);
        let wrap = |data: Raw, bytes: usize, shape: &[i64], kind: i32| {
            self.api.create(release, |out| unsafe {
                tensor(
                    self.memory.raw,
                    data,
                    bytes,
                    if shape.is_empty() {
                        null()
                    } else {
                        shape.as_ptr()
                    },
                    shape.len(),
                    kind,
                    out,
                )
            })
        };
        // Prebound output buffers, including stateN. All five OrtValues are
        // dropped before the borrowed storage can move or be read again.
        {
            let pcm = wrap(samples.as_mut_ptr().cast(), 576 * 4, &[1, 576], 1)?;
            let recurrent = wrap(current.as_mut_ptr().cast(), 256 * 4, &[2, 1, 128], 1)?;
            let sr = wrap((&raw mut rate).cast(), 8, &[], 7)?;
            let probability = wrap((&raw mut score).cast(), 4, &[1, 1], 1)?;
            let update = wrap(next.as_mut_ptr().cast(), 256 * 4, &[2, 1, 128], 1)?;
            let mut outputs = [probability.raw, update.raw];
            let run = entry!(
                self.api,
                72,
                unsafe extern "system" fn(
                    Raw,
                    Raw,
                    *const *const c_char,
                    *const Raw,
                    usize,
                    *const *const c_char,
                    usize,
                    *mut Raw,
                ) -> Raw
            );
            self.api.status(unsafe {
                run(
                    self.session.raw,
                    self.run.raw,
                    [c"input".as_ptr(), c"state".as_ptr(), c"sr".as_ptr()].as_ptr(),
                    [pcm.raw, recurrent.raw, sr.raw].as_ptr(),
                    3,
                    [c"output".as_ptr(), c"stateN".as_ptr()].as_ptr(),
                    2,
                    outputs.as_mut_ptr(),
                )
            })?;
        }
        Ok(score)
    }
}
pub enum Task {
    Pauses { minimum: f64, keep: f64 },
    Ducking,
}
pub enum Analysis {
    Pauses(PauseResult),
    Regions(Vec<Span>),
}
/// User-initiated only. The only network operation here requests the pinned
/// Silero URL when the verified cache is missing. Inference is entirely local.
pub fn analyze(
    task: Task,
    p: &Model,
    native: &Path,
    home: &Path,
    ffmpeg: &Path,
    cancel: &Cancel,
    mut report: impl FnMut(f64),
) -> Result<Analysis> {
    check(cancel)?;
    narration::source(p)?;
    if let Task::Pauses { minimum, keep } = task {
        crate::activity::Pauses::new(minimum, keep)?;
    }
    SILERO.ensure(home, cancel, |v| report(v * 0.1))?;
    VerifiedSilero(SILERO.checked_bytes(home, cancel)?)
        .analyze(task, p, native, ffmpeg, cancel, report)
}
impl VerifiedSilero {
    /// Consume the verified model without reopening its path or downloading.
    pub fn analyze(
        self,
        task: Task,
        p: &Model,
        native: &Path,
        ffmpeg: &Path,
        cancel: &Cancel,
        mut report: impl FnMut(f64),
    ) -> Result<Analysis> {
        check(cancel)?;
        let detector = Silero::from_verified_bytes(native, &self.0, cancel)?;
        drop(self);
        let progress = |v| report(0.1 + 0.9 * v);
        let result = match task {
            Task::Pauses { minimum, keep } => Analysis::Pauses(narration::analyze_cuts(
                p, ffmpeg, detector, minimum, keep, cancel, progress,
            )?),
            Task::Ducking => Analysis::Regions(narration::analyze_regions(
                p, ffmpeg, detector, cancel, progress,
            )?),
        };
        check(cancel)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Minimal generated ONNX test graph, opset 15, no learned weights.
    // output = ReduceMean(input), stateN = Identity(state).
    fn var(mut n: usize) -> Vec<u8> {
        let mut b = vec![];
        while n >= 128 {
            b.push((n & 127) as u8 | 128);
            n >>= 7;
        }
        b.push(n as u8);
        b
    }
    fn bytes(id: u8, data: impl AsRef<[u8]>) -> Vec<u8> {
        let data = data.as_ref();
        let mut b = vec![id * 8 + 2];
        b.extend(var(data.len()));
        b.extend(data);
        b
    }
    fn number(id: u8, n: usize) -> Vec<u8> {
        let mut b = vec![id * 8];
        b.extend(var(n));
        b
    }
    fn value(name: &str, kind: usize, dims: &[usize]) -> Vec<u8> {
        let shape = dims
            .iter()
            .flat_map(|&d| bytes(1, number(1, d)))
            .collect::<Vec<_>>();
        let tensor = [number(1, kind), bytes(2, shape)].concat();
        [bytes(1, name), bytes(2, bytes(1, tensor))].concat()
    }
    fn graph() -> Vec<u8> {
        let op = |input: &str, out: &str, name: &str| {
            bytes(1, [bytes(1, input), bytes(2, out), bytes(4, name)].concat())
        };
        let graph = [
            op("input", "output", "ReduceMean"),
            op("state", "stateN", "Identity"),
            bytes(2, "Synthetic"),
            bytes(11, value("input", 1, &[1, 576])),
            bytes(11, value("state", 1, &[2, 1, 128])),
            bytes(11, value("sr", 7, &[])),
            bytes(12, value("output", 1, &[1, 1])),
            bytes(12, value("stateN", 1, &[2, 1, 128])),
        ]
        .concat();
        [number(1, 8), bytes(7, graph), bytes(8, number(2, 15))].concat()
    }
    #[test]
    #[ignore = "requires the local pinned ONNX Runtime DLL only, no downloaded weights"]
    fn real_cpu_session() {
        let dir = std::path::PathBuf::from(std::env::var_os("MIO_ORT_DIR").unwrap());
        let cancel = Cancel::default();
        let mut detector = Silero::from_verified_bytes(&dir, &graph(), &cancel).unwrap();
        let mut next = [0.; 256];
        for i in 0..129 {
            let state = [i as f32; 256];
            let x = i as f32 / 128.;
            assert_eq!(detector.evaluate(&[x; 576], &state, &mut next).unwrap(), x);
            assert_eq!(next, state);
        }
    }
}
