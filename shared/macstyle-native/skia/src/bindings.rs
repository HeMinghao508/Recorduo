//! A small, version-pinned part of the x64 SkiaSharp 3.119.4 C ABI.
//! Only the distribution's native DLL is loaded; no managed runtime.
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE},
        System::LibraryLoader::*,
    },
    core::{PCSTR, PCWSTR},
};
pub(super) type Ptr = *mut c_void;
use super::Result;
pub const FILE_SHA256: &str = "7DEC3BA900AB353491E6446F0083739924C6F8DD668832E2F09D38EBFFDBBE1C";
static HOME: OnceLock<PathBuf> = OnceLock::new();
static API: OnceLock<Api> = OnceLock::new();
static LOAD: Mutex<()> = Mutex::new(());

#[repr(C)]
pub(super) struct Info {
    pub space: Ptr,
    pub width: i32,
    pub height: i32,
    pub color: i32,
    pub alpha: i32,
}

/// Select the absolute directory containing the SceneCompat subdirectory.
/// Call once, before first use. By default the executable directory is used.
/// The pinned DLL is verified and loaded lazily on the first drawing request.
pub fn set_home(home: &Path) -> Result<()> {
    if !home.is_absolute() {
        return Err("Skia 应用目录必须是绝对路径".into());
    }
    let path = home.canonicalize().map_err(|e| e.to_string())?;
    if HOME.get_or_init(|| path.clone()) != &path {
        return Err("Skia 已绑定其他应用目录".into());
    }
    Ok(())
}

struct Library(usize, File);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(HMODULE(self.0 as Ptr));
        }
    }
}
fn open(home: &Path) -> Result<Library> {
    let dir = home.join("SceneCompat");
    let _guard = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(&dir)
        .map_err(|e| e.to_string())?;
    if dir.canonicalize().map_err(|e| e.to_string())? != dir {
        return Err("Skia 模块目录禁止重定向".into());
    }
    let expected = dir.join("libSkiaSharp.dll");
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&expected)
        .map_err(|e| e.to_string())?;
    if expected.canonicalize().map_err(|e| e.to_string())? != expected
        || file.metadata().map_err(|e| e.to_string())?.len() != 11628896
    {
        return Err("Skia 模块路径或大小无效".into());
    }
    let mut sha = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    if format!("{:X}", sha.finalize()) != FILE_SHA256 {
        return Err("Skia 模块校验失败".into());
    }
    let name: Vec<u16> = expected.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: full path, null-terminated and locked against writes/deletes.
    // Dependencies of this pinned build are resolved from System32 only.
    let h = unsafe { LoadLibraryExW(PCWSTR(name.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map_err(|e| e.to_string())?;
    let result = Library(h.0 as usize, file);
    let mut name = vec![0u16; 32768];
    let len = unsafe { GetModuleFileNameW(Some(h), &mut name) } as usize;
    if len == 0 || len >= name.len() {
        return Err("无法核对已加载 Skia 模块".into());
    }
    use std::os::windows::ffi::OsStringExt;
    let found = PathBuf::from(std::ffi::OsString::from_wide(&name[..len]));
    if found.canonicalize().map_err(|e| e.to_string())? != expected {
        return Err("加载的 Skia 路径不匹配".into());
    }
    Ok(result)
}

macro_rules! symbols{
    ($($name:ident ($($arg:ty),*)$( -> $ret:ty)? ; )*)=>{
        pub(super) struct Api{
            _library:Library,
            $(pub $name:unsafe extern "C" fn($($arg),*)$( -> $ret)?,)*
        }
        impl Api {
            fn new(lib:Library)->Result<Self>{
                let dll=HMODULE(lib.0 as Ptr);
                let _lock=&lib.1;
                Ok(Self{
                    $($name:{
                        let key=concat!("sk_",stringify!($name),"\0");
                        // SAFETY: exported function signature matches the pinned DLL,
                        // checked against SkiaApi's P/Invoke declarations.
                        let f=unsafe{GetProcAddress(dll,PCSTR(key.as_ptr()))}.ok_or_else(||format!("Skia 缺少 {}",stringify!($name)))?;
                        unsafe{std::mem::transmute::<unsafe extern "system" fn()->isize,unsafe extern "C" fn($($arg),*)$( -> $ret)?>(f)}
                    },)*
                    _library:lib
                })
            }
        }
    }
}
symbols! {
    canvas_new_from_raster(*const Info,Ptr,usize,Ptr)->Ptr;
    canvas_destroy(Ptr);
    canvas_draw_path(Ptr,Ptr,Ptr);
    path_new()->Ptr;
    path_parse_svg_string(Ptr,*const u8)->u8;
    path_delete(Ptr);
    path_move_to(Ptr,f32,f32);
    path_line_to(Ptr,f32,f32);
    path_cubic_to(Ptr,f32,f32,f32,f32,f32,f32);
    path_close(Ptr);
    path_contains(Ptr,f32,f32)->u8;
    path_add_circle(Ptr,f32,f32,f32,i32);
    canvas_clip_path_with_operation(Ptr,Ptr,i32,u8);
    image_new_raster_copy(*const Info,*const u8,usize)->Ptr;
    image_unref(Ptr);
    paint_set_color4f(Ptr,*const [f32;4],Ptr);
    paint_set_blendmode(Ptr,i32);
    canvas_draw_image_rect(Ptr,Ptr,*const [f32;4],*const [f32;4],*const [u32;6],Ptr);
    canvas_draw_line(Ptr,f32,f32,f32,f32,Ptr);
    paint_set_stroke_cap(Ptr,i32);
    paint_set_stroke_join(Ptr,i32);
    path_add_oval(Ptr,*const [f32;4],i32);
    path_set_filltype(Ptr,i32);
    canvas_translate(Ptr,f32,f32);
    canvas_scale(Ptr,f32,f32);
    canvas_clip_rect_with_operation(Ptr,*const [f32;4],i32,u8);
    canvas_draw_round_rect(Ptr,*const [f32;4],f32,f32,Ptr);
    canvas_draw_circle(Ptr,f32,f32,f32,Ptr);
    canvas_draw_simple_text(Ptr,*const u8,usize,i32,f32,f32,Ptr,Ptr);
    canvas_save(Ptr)->i32;
    canvas_restore_to_count(Ptr,i32);
    fontmgr_ref_default()->Ptr;
    fontmgr_match_family_style(Ptr,*const u8,Ptr)->Ptr;
    fontmgr_match_family_style_character(Ptr,*const u8,Ptr,Ptr,i32,i32)->Ptr;
    fontmgr_unref(Ptr);
    fontstyle_new(i32,i32,i32)->Ptr;
    fontstyle_delete(Ptr);
    typeface_unref(Ptr);
    font_new_with_values(Ptr,f32,f32,f32)->Ptr;
    font_delete(Ptr);
    font_set_hinting(Ptr,i32);
    font_set_linear_metrics(Ptr,u8);
    font_set_subpixel(Ptr,u8);
    font_set_size(Ptr,f32);
    font_measure_text(Ptr,*const u8,usize,i32,Ptr,Ptr)->f32;
    font_break_text(Ptr,*const u8,usize,i32,f32,*mut f32,Ptr)->usize;
    font_get_metrics(Ptr,*mut [f32;16])->f32;
    canvas_save_layer(Ptr,Ptr,Ptr)->i32;
    imagefilter_new_drop_shadow(f32,f32,f32,f32,u32,Ptr,Ptr)->Ptr;
    imagefilter_new_blur(f32,f32,i32,Ptr,Ptr)->Ptr;
    imagefilter_unref(Ptr);
    paint_set_imagefilter(Ptr,Ptr);
    paint_new()->Ptr;
    paint_delete(Ptr);
    paint_set_antialias(Ptr,u8);
    paint_set_color(Ptr,u32);
    paint_set_style(Ptr,i32);
    paint_set_stroke_width(Ptr,f32);
    paint_set_maskfilter(Ptr,Ptr);
    maskfilter_new_blur(i32,f32)->Ptr;
    maskfilter_unref(Ptr);
    bitmap_new()->Ptr;
    bitmap_destructor(Ptr);
    bitmap_try_alloc_pixels(Ptr,*const Info,usize)->u8;
    bitmap_set_immutable(Ptr);
    bitmap_extract_alpha(Ptr,Ptr,Ptr,*mut [i32;2])->u8;
    canvas_new_from_bitmap(Ptr)->Ptr;
    canvas_clear(Ptr,u32);
    canvas_draw_image(Ptr,Ptr,f32,f32,*const [u32;6],Ptr);
    canvas_draw_oval(Ptr,*const [f32;4],Ptr);
    canvas_rotate_radians(Ptr,f32);
    path_add_rect(Ptr,*const [f32;4],i32);
    path_effect_create_dash(*const f32,i32,f32)->Ptr;
    path_effect_unref(Ptr);
    paint_set_path_effect(Ptr,Ptr);
    image_new_from_bitmap(Ptr)->Ptr;
    image_get_width(Ptr)->i32;
    image_get_height(Ptr)->i32;
    data_new_with_copy(*const u8,usize)->Ptr;
    data_unref(Ptr);
    codec_new_from_data(Ptr)->Ptr;
    codec_get_scaled_dimensions(Ptr,f32,*mut [i32;2]);
    codec_get_pixels(Ptr,*const Info,*mut u8,usize,Ptr)->i32;
    codec_destroy(Ptr);
}

pub(super) fn api() -> Result<&'static Api> {
    if let Some(v) = API.get() {
        return Ok(v);
    }
    let _guard = LOAD.lock().map_err(|_| "Skia 加载中断")?;
    if let Some(v) = API.get() {
        return Ok(v);
    }
    if HOME.get().is_none() {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        set_home(exe.parent().ok_or("无效程序目录")?)?;
    }
    let lib = Api::new(open(HOME.get().unwrap())?)?;
    Ok(API.get_or_init(|| lib))
}
