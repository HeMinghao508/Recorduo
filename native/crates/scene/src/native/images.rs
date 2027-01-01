//! Decode one bounded, caller-selected background before GPU composition.
use mio_gpu::{Bgra, FrameSize};
use std::{fs::File, io::Read, path::Path};
use windows::{
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        Graphics::Imaging::*,
        Storage::FileSystem::GetDriveTypeW,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::PCWSTR,
};

pub const WALLPAPERS: [(&str, &str, &str); 1] = [("Midnight", "夜幕", "Midnight")];
// Resolve old names only while presenting the scene. Never rewrite the saved project.
pub fn wallpaper_key(key: Option<&str>) -> &'static str {
    WALLPAPERS
        .iter()
        .find(|item| Some(item.0) == key)
        .unwrap_or(&WALLPAPERS[0])
        .0
}

pub(super) fn background(
    look: &super::Look,
    frame: mio_gpu::Rect,
    size: FrameSize,
    dir: &Path,
) -> Option<std::path::PathBuf> {
    if look.radius <= 0.
        && frame == mio_gpu::Rect::from_xywh(0., 0., size.width() as f32, size.height() as f32)
    {
        return None;
    }
    match look.background.as_str() {
        "wallpaper" => Some(dir.join(format!("{}.jpg", wallpaper_key(look.wallpaper.as_deref())))),
        "image" => look.image_path.as_deref().map(std::path::PathBuf::from),
        _ => None,
    }
}
pub(super) struct Picture {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}
impl Picture {
    pub(super) fn bgra(&self) -> Bgra<'_> {
        Bgra {
            width: self.width as usize,
            height: self.height as usize,
            pitch: self.width as usize * 4,
            pixels: &self.bytes,
        }
    }
}
fn local(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let bytes = raw.as_bytes();
    if !path.is_absolute()
        || bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2..].contains(&b':')
    {
        return false;
    }
    let root = [bytes[0] as u16, 58, 92, 0];
    matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3)
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    const MAX: u64 = 64 * 1024 * 1024;
    if !local(path) {
        return Err("背景路径不是本地绝对路径".into());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX {
        return Err("背景图超过 64 MiB".into());
    }
    let mut data = vec![];
    file.take(MAX + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.is_empty() || data.len() as u64 > MAX {
        return Err("无效的背景图长度".into());
    }
    Ok(data)
}
pub(super) fn decode(path: &Path, size: FrameSize) -> Result<Picture, String> {
    let data = read(path)?;
    let bounds = [size.width() as u32, size.height() as u32];
    match mio_skia::decode_bgra(&data, bounds) {
        Ok((width, height, bytes)) => Ok(Picture {
            width,
            height,
            bytes,
        }),
        // Only ask WIC for bitmap or WebP variants unsupported by the
        // native codec. Keep the same length, pixel and D3D limits.
        Err(_)
            if data.starts_with(b"BM")
                || data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") =>
        {
            decode_bytes(&data, size, None).map_err(|e| e.to_string())
        }
        Err(reason) => Err(reason),
    }
}

fn decode_bytes(
    data: &[u8],
    size: FrameSize,
    declared: Option<(usize, usize)>,
) -> windows::core::Result<Picture> {
    // SAFETY: WIC is used synchronously within this one apartment. The input
    // stays alive through decoder destruction. Byte counts are checked before
    // CopyPixels and the apartment guard outlives all local COM handles.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _guard = if hr == RPC_E_CHANGED_MODE {
            None
        } else {
            hr.ok()?;
            Some(Apartment)
        };
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(data)?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0
            || h == 0
            || w as u64 * h as u64 > 40_000_000
            || declared.is_some_and(|d| d != (w as usize, h as usize))
        {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "无效的背景尺寸",
            ));
        }
        let cover = (size.width() as f32 / w as f32).max(size.height() as f32 / h as f32);
        let step = (cover * 8.).ceil().min(8.) as u32;
        let width = (w * step).div_ceil(8);
        let height = (h * step).div_ceil(8);
        if width > 16384 || height > 16384 {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "背景超出 D3D11 尺寸",
            ));
        }
        let convert = factory.CreateFormatConverter()?;
        convert.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut bytes = vec![0; (width * height * 4) as usize];
        if (width, height) == (w, h) {
            convert.CopyPixels(std::ptr::null(), width * 4, &mut bytes)?;
        } else {
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&convert, width, height, WICBitmapInterpolationModeFant)?;
            scaler.CopyPixels(std::ptr::null(), width * 4, &mut bytes)?;
        }
        Ok(Picture {
            width,
            height,
            bytes,
        })
    }
}
pub(super) fn decode_cursor(png: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let image = decode_bytes(png, FrameSize::new(512, 512).ok()?, Some((width, height))).ok()?;
    ((image.width as usize, image.height as usize) == (width, height)).then_some(image.bytes)
}

/// Decode a bounded local background on the inspector's cover-fit scale.
/// Return original aspect ratio with tightly packed, premultiplied BGRA
/// pixels. The caller chooses the final crop and display color conversion.
pub fn thumbnail(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    // Use exactly the preview/export decode path, including alpha,
    // orientation, WebP support and reduction step.
    let picture = decode(path, FrameSize::new(144, 88).map_err(|e| e.to_string())?)?;
    Ok((picture.width, picture.height, picture.bytes))
}
