//! Local stills: premultiply before interpolation and honor EXIF orientation
//! before any user-controlled webcam mirror. The returned frame owns its data.
use super::{Result, Stop};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        Graphics::Imaging::*,
        Storage::FileSystem::GetDriveTypeW,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
            StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToUInt16},
        },
    },
    core::{PCWSTR, w},
};
pub(super) fn local(path: &Path) -> Result<PathBuf> {
    fn ensure(path: &Path) -> Result<()> {
        let raw = path.to_str().ok_or("无效的文件路径")?;
        let s = raw.strip_prefix(r"\\?\").unwrap_or(raw).as_bytes();
        if !path.is_absolute()
            || s.len() < 4
            || !s[0].is_ascii_alphabetic()
            || s[1] != b':'
            || s[2..].contains(&b':')
        {
            return Err("摄像头替换素材必须为本地文件".into());
        }
        let root = [s[0] as u16, 58, 92, 0];
        // SAFETY: a NUL-terminated ordinary drive root.
        if !matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3) {
            return Err("需要本地磁盘".into());
        }
        Ok(())
    }
    ensure(path)?;
    let full = path.canonicalize().map_err(|e| e.to_string())?;
    ensure(&full)?;
    if !full.is_file() {
        return Err("替换素材必须为文件".into());
    }
    Ok(full)
}

pub(super) fn read(
    path: &Path,
    limit: u32,
    square: bool,
    stop: &Stop,
    request: &Stop,
) -> Result<((u32, u32), Vec<u8>)> {
    const MAX: u64 = 64 * 1024 * 1024;
    stop.check()?;
    request.check()?;
    let file = File::open(local(path)?).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX {
        return Err("摄像头图像超过 64 MiB".into());
    }
    let mut encoded = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut encoded)
        .map_err(|e| e.to_string())?;
    if encoded.is_empty() || encoded.len() as u64 > MAX {
        return Err("摄像头替换图像长度无效".into());
    }
    stop.check()?;
    request.check()?;
    let (data, width, height, orientation) = decode(&encoded).map_err(|e| e.to_string())?;
    drop(encoded);
    raster(
        &data,
        (width, height),
        limit,
        orientation,
        square,
        stop,
        request,
    )
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    // SAFETY: all metadata variants originate in WIC and are cleared on
    // every iteration, including unsupported or malformed metadata tags.
    unsafe {
        let Ok(reader) = frame.GetMetadataQueryReader() else {
            return 1;
        };
        for key in [
            w!("/app1/ifd/{ushort=274}"),
            w!("/ifd/{ushort=274}"),
            w!("/eXIf/ifd/{ushort=274}"),
        ] {
            let mut variant = PROPVARIANT::default();
            let result = reader
                .GetMetadataByName(key, &mut variant)
                .and_then(|_| PropVariantToUInt16(&variant));
            let _ = PropVariantClear(&mut variant);
            if let Ok(direction @ 1..=8) = result {
                return direction;
            }
        }
    }
    1
}
fn decode(data: &[u8]) -> windows::core::Result<(Vec<u8>, u32, u32, u16)> {
    // SAFETY: the apartment outlives all COM values, the borrowed memory
    // outlives the synchronous decoder, and all pixel sizes are bounded.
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
        if w == 0 || h == 0 || w as u64 * h as u64 > 40_000_000 {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "摄像头图像尺寸无效",
            ));
        }
        let direction = orientation(&frame);
        let convert = factory.CreateFormatConverter()?;
        convert.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0; (w * h * 4) as usize];
        convert.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok((pixels, w, h, direction))
    }
}

fn raster(
    input: &[u8],
    (width, height): (u32, u32),
    limit: u32,
    orientation: u16,
    square: bool,
    stop: &Stop,
    request: &Stop,
) -> Result<((u32, u32), Vec<u8>)> {
    let side = width.min(height);
    let (sw, sh) = if square {
        (side, side)
    } else {
        (width, height)
    };
    let (nx, ny) = super::fit(sw, sh, limit);
    let (nx, ny) = (nx as usize, ny as usize);
    let (out_w, out_h) = if (5..=8).contains(&orientation) {
        (ny, nx)
    } else {
        (nx, ny)
    };
    let mut pixels = vec![0; out_w * out_h * 4];
    // Match the reference rasterizer: invert its float coverage matrix,
    // step horizontally from the first sample, and use 4-bit bilinear weights.
    let transform = |len: u32, span: u32, count: usize| {
        let scale = count as f32 / span as f32;
        let inverse = 1. / scale;
        ((len - span) as f32 * 0.5 * scale * inverse, inverse)
    };
    let (left, dx) = transform(width, sw, nx);
    let (top, dy) = transform(height, sh, ny);
    let axis = |t: f64, len: u32| {
        let t = (t - 0.5).clamp(0., (len - 1) as f64);
        let a = t.floor() as usize;
        (a, (a + 1).min(len as usize - 1), (t.fract() * 16.) as u32)
    };
    let first = (left + dx * 0.5) as f64;
    let xs: Vec<_> = (0..nx)
        .map(|x| axis(first + x as f64 * dx as f64, width))
        .collect();
    let ys: Vec<_> = (0..ny)
        .map(|y| axis((top + (y as f32 + 0.5) * dy) as f64, height))
        .collect();
    let w = width as usize;
    for y in 0..out_h {
        stop.check()?;
        request.check()?;
        for x in 0..out_w {
            let (sx, sy) = match orientation {
                2 => (nx - 1 - x, y),
                3 => (nx - 1 - x, ny - 1 - y),
                4 => (x, ny - 1 - y),
                5 => (y, x),
                6 => (y, ny - 1 - x),
                7 => (nx - 1 - y, ny - 1 - x),
                8 => (nx - 1 - y, x),
                _ => (x, y),
            };
            let (a, b, dx) = xs[sx];
            let (c, d, dy) = ys[sy];
            for channel in 0..4 {
                let sample = |x: usize, y: usize| input[4 * (x + y * w) + channel] as u32;
                let above = sample(a, c) * (16 - dx) + sample(b, c) * dx;
                let below = sample(a, d) * (16 - dx) + sample(b, d) * dx;
                pixels[4 * (x + y * out_w) + channel] =
                    ((above * (16 - dy) + below * dy) >> 8) as u8;
            }
        }
    }
    Ok(((out_w as u32, out_h as u32), pixels))
}

#[test]
fn clip_webcam_orientation_respects_rectangular_axes_and_legacy_crop() {
    let pixels: Vec<_> = (1..=8u8).flat_map(|n| [n, 0, 0, 255]).collect();
    let stop = Stop::default();
    let draw = |orientation, square| {
        let (dims, frame) = raster(&pixels, (4, 2), 32, orientation, square, &stop, &stop).unwrap();
        (
            dims,
            frame.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>(),
        )
    };
    assert_eq!(draw(1, true), ((2, 2), vec![2, 3, 6, 7]));
    assert_eq!(draw(1, false), ((4, 2), (1..=8).collect::<Vec<u8>>()));
    assert_eq!(draw(6, false), ((2, 4), vec![5, 1, 6, 2, 7, 3, 8, 4]));
    assert_eq!(draw(8, false), ((2, 4), vec![4, 8, 3, 7, 2, 6, 1, 5]));
}
