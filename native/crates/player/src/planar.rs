//! Lossless fallback for an already decoded frame after device loss.
pub(super) fn convert(src: &[u8], w: usize, h: usize) -> super::Result<Vec<u8>> {
    if w == 0
        || h == 0
        || w > 16384
        || h > 16384
        || w % 2 != 0
        || h % 2 != 0
        || src.len() != w * h * 3 / 2
    {
        return Err("无效的 YUV 平面".into());
    }
    let (luma, chroma) = src.split_at(w * h);
    let (u, v) = chroma.split_at(w * h / 4);
    let mut dst = vec![0; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let j = y / 2 * (w / 2) + x / 2;
            let l = ((luma[i] as i32 - 16) * 9539) >> 13;
            let u = u[j] as i32 - 128;
            let v = v[j] as i32 - 128;
            let add = |bias: i32| (l + bias).clamp(0, 255) as u8;
            dst[i * 4..i * 4 + 4].copy_from_slice(&[
                add((u * 16525) >> 13),
                add(((u * -3209) >> 13) + ((v * -6660) >> 13)),
                add((v * 13075) >> 13),
                255,
            ]);
        }
    }
    Ok(dst)
}
