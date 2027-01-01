//! First frame of a bounded encoded background, at the same native
//! reduction step as BackgroundImageCache. Resampling at presentation
//! remains a separate GPU operation.
use super::*;
struct Decoder(&'static Api, Ptr);
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { (self.0.codec_destroy)(self.1) }
    }
}

#[repr(C)]
struct Options {
    initialized: i32,
    subset: Ptr,
    frame: i32,
    prior: i32,
}
impl Decoder {
    fn dimensions(&self, factor: f32) -> Result<[u32; 2]> {
        let mut size = [0i32; 2];
        // SAFETY: x64 SKSizeI is two consecutive 32-bit integers.
        unsafe {
            (self.0.codec_get_scaled_dimensions)(self.1, factor, &mut size);
        }
        if size[0] <= 0 || size[1] <= 0 || i64::from(size[0]) * i64::from(size[1]) > 40_000_000 {
            return Err("无效的背景图像尺寸".into());
        }
        Ok(size.map(|v| v as u32))
    }
}

pub fn decode_bgra(encoded: &[u8], bounds: [u32; 2]) -> Result<(u32, u32, Vec<u8>)> {
    if encoded.is_empty() || encoded.len() > 64 * 1024 * 1024 || bounds.contains(&0) {
        return Err("无效的图片长度或目标尺寸".into());
    }
    let a = api()?;
    // SAFETY: data_new_with_copy owns its bytes. The codec holds its own
    // reference and gets destroyed on every early return.
    let decoder = unsafe {
        let data = check((a.data_new_with_copy)(encoded.as_ptr(), encoded.len()))?;
        let codec = (a.codec_new_from_data)(data);
        (a.data_unref)(data);
        Decoder(a, check(codec)?)
    };
    let [w, h] = decoder.dimensions(1.)?;
    let cover = (bounds[0] as f32 / w as f32).max(bounds[1] as f32 / h as f32);
    let factor = ((cover * 8.).ceil() / 8.).min(1.);
    let [w, h] = decoder.dimensions(factor)?;
    if w > 16384 || h > 16384 {
        return Err("图片尺寸超出 D3D11 上限".into());
    }
    let info = Info {
        space: null_mut(),
        width: w as i32,
        height: h as i32,
        color: 6,
        alpha: 2,
    };
    let mut options = Options {
        initialized: 1,
        subset: null_mut(),
        frame: 0,
        prior: -1,
    };
    let mut pixels = vec![0u8; w as usize * h as usize * 4];
    // SAFETY: dimensions have been checked before construction. Options
    // mirrors SKCodecOptionsInternal in the pinned x64 ABI, with no subset.
    let status = unsafe {
        (a.codec_get_pixels)(
            decoder.1,
            &info,
            pixels.as_mut_ptr(),
            w as usize * 4,
            std::ptr::from_mut(&mut options).cast(),
        )
    };
    if status != 0 {
        return Err(format!("背景图片解码失败 ({status})"));
    }
    Ok((w, h, pixels))
}
