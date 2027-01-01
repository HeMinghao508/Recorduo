//! whisper.cpp CPU ABI from Whisper.net.Runtime 1.9.1 for Windows x64.
//! The accompanying managed declarations are checked by reference/NativeLayout.cs.
use super::{Cancel, Module, Raw, Result, WHISPER, check};
use crate::{
    models::Selection,
    recognition::{Event, MAX_CHUNK, Options, Recognizer, Token},
};
use std::{
    ffi::{CStr, CString, c_char},
    fs::File,
    mem::MaybeUninit,
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, Prefix},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread,
};

#[repr(C, align(8))]
struct ContextOptions {
    use_gpu: u8,
    reserved: MaybeUninit<[u8; 47]>,
}
#[repr(C, align(8))]
struct Params {
    strategy: i32,
    threads: i32,
    before_print: MaybeUninit<[u8; 16]>,
    special: u8,
    progress: u8,
    results: u8,
    timestamps: u8,
    token_timestamps: u8,
    thresholds: MaybeUninit<[u8; 11]>,
    max_length: i32,
    split_on_word: u8,
    before_language: MaybeUninit<[u8; 59]>,
    language: *const c_char,
    detect_only: u8,
    before_beam: MaybeUninit<[u8; 35]>,
    beam_size: i32,
    patience: f32,
    segment: Option<SegmentCallback>,
    segment_data: Raw,
    percent: Option<ProgressCallback>,
    percent_data: Raw,
    encoder_begin: Raw,
    encoder_data: Raw,
    abort: Option<AbortCallback>,
    abort_data: Raw,
    rest: MaybeUninit<[u8; 80]>,
}
#[repr(C)]
struct NativeToken {
    id: i32,
    tid: i32,
    p: f32,
    plog: f32,
    pt: f32,
    ptsum: f32,
    start: i64,
    end: i64,
    dtw: i64,
    vlen: f32,
}
const _: () = {
    assert!(size_of::<ContextOptions>() == 48);
    assert!(size_of::<Params>() == 304);
    assert!(std::mem::offset_of!(Params, max_length) == 40);
    assert!(std::mem::offset_of!(Params, language) == 104);
    assert!(std::mem::offset_of!(Params, beam_size) == 148);
    assert!(std::mem::offset_of!(Params, segment) == 160);
    assert!(std::mem::offset_of!(Params, percent) == 176);
    assert!(std::mem::offset_of!(Params, abort) == 208);
    assert!(size_of::<NativeToken>() == 56);
};
type SegmentCallback = unsafe extern "C" fn(Raw, Raw, i32, Raw);
type ProgressCallback = unsafe extern "C" fn(Raw, Raw, i32, Raw);
type AbortCallback = unsafe extern "C" fn(Raw) -> bool;
type Release = unsafe extern "C" fn(Raw);
#[derive(Clone, Copy)]
struct Access {
    n_segments: unsafe extern "C" fn(Raw) -> i32,
    start: unsafe extern "C" fn(Raw, i32) -> i64,
    end: unsafe extern "C" fn(Raw, i32) -> i64,
    text: unsafe extern "C" fn(Raw, i32) -> *const c_char,
    n_tokens: unsafe extern "C" fn(Raw, i32) -> i32,
    token_data: unsafe extern "C" fn(Raw, i32, i32) -> NativeToken,
    token_text: unsafe extern "C" fn(Raw, Raw, i32, i32) -> *const c_char,
}
struct Api {
    context: unsafe extern "C" fn() -> ContextOptions,
    defaults: unsafe extern "C" fn(i32) -> Params,
    load: unsafe extern "C" fn(*const c_char, ContextOptions) -> Raw,
    free: Release,
    init_state: unsafe extern "C" fn(Raw) -> Raw,
    free_state: Release,
    full: unsafe extern "C" fn(Raw, Raw, Params, *const f32, i32) -> i32,
    access: Access,
    _dlls: Vec<Module>,
}
impl Api {
    fn open(dir: &Path, cancel: &Cancel) -> Result<Self> {
        let mut dlls = Vec::with_capacity(WHISPER.len());
        for sig in WHISPER {
            dlls.push(Module::open(dir, sig, cancel)?);
        }
        let module = dlls.last().unwrap();
        // SAFETY: names and by-value structures apply only to these fixed
        // library hashes. Release the dependent modules before ggml-base.
        macro_rules! symbol {
            ($name:literal) => {
                unsafe { std::mem::transmute(module.symbol($name)?) }
            };
        }
        let context = symbol!(c"whisper_context_default_params");
        let defaults = symbol!(c"whisper_full_default_params");
        let load = symbol!(c"whisper_init_from_file_with_params_no_state");
        let free = symbol!(c"whisper_free");
        let init_state = symbol!(c"whisper_init_state");
        let free_state = symbol!(c"whisper_free_state");
        let full = symbol!(c"whisper_full_with_state");
        let access = Access {
            n_segments: symbol!(c"whisper_full_n_segments_from_state"),
            start: symbol!(c"whisper_full_get_segment_t0_from_state"),
            end: symbol!(c"whisper_full_get_segment_t1_from_state"),
            text: symbol!(c"whisper_full_get_segment_text_from_state"),
            n_tokens: symbol!(c"whisper_full_n_tokens_from_state"),
            token_data: symbol!(c"whisper_full_get_token_data_from_state"),
            token_text: symbol!(c"whisper_full_get_token_text_from_state"),
        };
        // ggml registers CPU backends and worker TLS globally. Retiring a
        // model must not unload the code while the runtime can still invoke
        // those registrations. Pin exactly the four hash-checked libraries
        // once per process. Model contexts and decode states retain their RAII.
        use windows_sys::Win32::System::LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
            GetModuleHandleExW,
        };
        for dll in &dlls {
            let mut pinned = std::ptr::null_mut();
            // SAFETY Each HMODULE is a valid image base held by dlls.
            let ok = unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                    dll.raw.cast(),
                    &mut pinned,
                )
            };
            if ok == 0 || pinned != dll.raw {
                return Err("Whisper 模块生命周期初始化失败".into());
            }
        }
        dlls.reverse();
        Ok(Self {
            context,
            defaults,
            load,
            free,
            init_state,
            free_state,
            full,
            access,
            _dlls: dlls,
        })
    }
    fn parameters(&self, o: &Options, callback: &Callback) -> Params {
        let mut params = unsafe { (self.defaults)(1) }; // WHISPER_SAMPLING_BEAM_SEARCH
        params.threads = o.threads as i32;
        params.special = 0;
        params.progress = 0;
        params.results = 0;
        params.timestamps = 0;
        params.max_length = o.max_length as i32;
        params.token_timestamps = o.token_timestamps as u8;
        params.split_on_word = o.split_on_word as u8;
        params.beam_size = o.beam_size as i32;
        params.language = match o.language {
            "zh" => c"zh",
            "en" => c"en",
            _ => c"auto",
        }
        .as_ptr();
        params.detect_only = 0;
        let data = (callback as *const Callback).cast_mut().cast();
        params.segment = Some(on_segment);
        params.segment_data = data;
        params.percent = Some(on_progress);
        params.percent_data = data;
        params.abort = Some(on_abort);
        params.abort_data = data;
        params
    }
}
struct Handle {
    raw: Raw,
    release: Release,
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.release)(self.raw) }
    }
}
pub struct Whisper {
    context: Handle,
    api: Api,
}
// SAFETY: CPU-only context. A single scoped worker can hold &mut self, and
// all callbacks and state are drained before that worker releases the borrow.
unsafe impl Send for Whisper {}
impl Whisper {
    /// Never contacts the network. Install an explicitly selected built-in first.
    pub fn open(dir: &Path, home: &Path, selection: &Selection, cancel: &Cancel) -> Result<Self> {
        Self::open_checked(dir, home, selection, cancel)?.ok_or_else(|| match selection {
            Selection::BuiltIn(m) => format!("{} 模型校验失败", m.name()),
            Selection::Local(_) => "本地模型文件不存在".into(),
        })
    }

    /// None means the weights are missing or failed their pinned check.
    /// I/O, runtime, cancellation and decoder errors stay distinct from that state.
    pub fn open_checked(
        dir: &Path,
        home: &Path,
        selection: &Selection,
        cancel: &Cancel,
    ) -> Result<Option<Self>> {
        check(cancel)?;
        let (file, builtin) = match selection {
            Selection::BuiltIn(m) => (m.path(home), Some(*m)),
            Selection::Local(path) => (path.clone(), None),
        };
        let path = std::path::absolute(file).map_err(|e| e.to_string())?;
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            || path.as_os_str().as_encoded_bytes()[2..].contains(&b':')
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("bin"))
        {
            return Err("需要本地 GGML .bin 文件".into());
        }
        // Keep the checked handle open until model construction is complete.
        let lease = match File::options().read(true).share_mode(1).open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                check(cancel)?;
                return Ok(None);
            }
            Err(e) => return Err(e.to_string()),
        };
        if let Some(m) = builtin
            && !m.installed(home, cancel)?
        {
            check(cancel)?;
            return Ok(None);
        }
        let filename =
            CString::new(path.to_str().ok_or("模型路径无效")?).map_err(|e| e.to_string())?;
        let api = Api::open(dir, cancel)?;
        let mut options = unsafe { (api.context)() };
        options.use_gpu = 0;
        check(cancel)?;
        let raw = unsafe { (api.load)(filename.as_ptr(), options) };
        drop(lease);
        if raw.is_null() {
            return Err("无法加载本机语音模型".into());
        }
        let context = Handle {
            raw,
            release: api.free,
        };
        check(cancel)?;
        Ok(Some(Self { context, api }))
    }
    fn run(&mut self, samples: &[f32], options: &Options, callback: Callback<'_>) -> Result<()> {
        check(callback.cancel)?;
        let raw = unsafe { (self.api.init_state)(self.context.raw) };
        if raw.is_null() {
            return Err("无法初始化本机识别状态".into());
        }
        let state = Handle {
            raw,
            release: self.api.free_state,
        };
        let params = self.api.parameters(options, &callback);
        // SAFETY: all pointers are valid through this synchronous call.
        // Neither inputs nor callbacks outlive the scoped decoder worker.
        let code = unsafe {
            (self.api.full)(
                self.context.raw,
                state.raw,
                params,
                samples.as_ptr(),
                samples.len() as i32,
            )
        };
        check(callback.cancel)?;
        if code != 0 || callback.aborted.load(Ordering::Acquire) {
            return Err(format!("本机识别中止 {code}"));
        }
        Ok(())
    }
}
impl Recognizer for Whisper {
    fn process(
        &mut self,
        samples: &[f32],
        options: &Options,
        cancel: &Cancel,
        emit: &mut dyn FnMut(Event) -> Result<()>,
    ) -> Result<()> {
        if samples.is_empty() || samples.len() > MAX_CHUNK {
            return Err("本机识别样点数量无效".into());
        }
        check(cancel)?;
        let (send, receive) = sync_channel(8);
        let callback = Callback {
            send,
            cancel,
            access: self.api.access,
            aborted: AtomicBool::new(false),
        };
        thread::scope(|scope| {
            let worker = thread::Builder::new()
                .spawn_scoped(scope, move || self.run(samples, options, callback))
                .map_err(|e| e.to_string())?;
            // Move receiver inside the scope. On callback failure, dropping
            // it interrupts even a blocked sender before joining the worker.
            for event in receive {
                check(cancel)?;
                emit(event)?;
            }
            worker.join().map_err(|_| "本机识别异常")?
        })
    }
}
struct Callback<'a> {
    send: SyncSender<Event>,
    cancel: &'a Cancel,
    access: Access,
    aborted: AtomicBool,
}
impl Callback<'_> {
    fn stopped(&self) -> bool {
        self.aborted.load(Ordering::Acquire) || self.cancel.is_cancelled()
    }
    fn submit(&self, event: Event) {
        if !self.stopped() && self.send.send(event).is_err() {
            self.aborted.store(true, Ordering::Release);
        }
    }
}
unsafe extern "C" fn on_abort(data: Raw) -> bool {
    unsafe { &*data.cast::<Callback>() }.stopped()
}
unsafe extern "C" fn on_progress(_: Raw, _: Raw, percent: i32, data: Raw) {
    let cb = unsafe { &*data.cast::<Callback>() };
    cb.submit(Event::Percent(percent));
}
unsafe fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}
unsafe extern "C" fn on_segment(ctx: Raw, state: Raw, n: i32, data: Raw) {
    let cb = unsafe { &*data.cast::<Callback>() };
    if cb.stopped() {
        return;
    }
    let api = cb.access;
    // SAFETY: read immutable segment data while whisper owns the callback.
    // No borrowed pointer crosses the channel boundary.
    unsafe {
        let count = (api.n_segments)(state);
        if n < 0 || n > count {
            cb.aborted.store(true, Ordering::Release);
            return;
        }
        for i in count - n..count {
            if cb.stopped() {
                return;
            }
            let mut tokens = Vec::new();
            for j in 0..(api.n_tokens)(state, i) {
                let info = (api.token_data)(state, i, j);
                tokens.push(Token {
                    text: text((api.token_text)(ctx, state, i, j)),
                    start: info.start,
                    end: info.end,
                });
            }
            cb.submit(Event::Segment {
                text: text((api.text)(state, i)),
                start: (api.start)(state, i) as f64 / 100.,
                end: (api.end)(state, i) as f64 / 100.,
                tokens,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires the local pinned whisper.cpp DLLs, never loads a real model"]
    fn native_defaults_and_callback_lifetime() {
        let dir = std::path::PathBuf::from(std::env::var_os("MIO_WHISPER_DIR").unwrap());
        let cancel = Cancel::default();
        let api = Api::open(&dir, &cancel).unwrap();
        let (send, rx) = sync_channel(8);
        let cb = Callback {
            send,
            cancel: &cancel,
            access: api.access,
            aborted: AtomicBool::new(false),
        };
        for language in ["auto", "en", "zh"] {
            let o = Options::new(language).unwrap();
            let p = api.parameters(&o, &cb);
            assert_eq!(p.strategy, 1);
            assert_eq!(p.threads, o.threads as i32);
            assert_eq!(
                (
                    p.max_length,
                    p.beam_size,
                    p.split_on_word,
                    p.token_timestamps
                ),
                (48, 4, 1, 1)
            );
            assert_eq!(
                unsafe { CStr::from_ptr(p.language) }.to_bytes(),
                language.as_bytes()
            );
            unsafe {
                p.percent.unwrap()(
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    25,
                    p.percent_data,
                );
            }
            assert!(matches!(rx.recv(), Ok(Event::Percent(25))));
        }
        let p = api.parameters(&Options::new("zh").unwrap(), &cb);
        cancel.cancel();
        unsafe {
            assert!(p.abort.unwrap()(p.abort_data));
            p.percent.unwrap()(
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                90,
                p.percent_data,
            );
        }
        assert!(rx.try_recv().is_err());
    }
}
