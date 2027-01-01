//! The explicit NVENC option never silently changes codecs. Non-DXGI input
//! can still be uploaded to the exact same composition/encoder device.
use super::*;
use mio_export::Transport;
use mio_nvenc::Encoder;
use std::fs::File;

pub(super) fn validate(o: &ExportOptions) -> Result<(), String> {
    if !o.hardware
        || !o
            .path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("mp4"))
        || o.width % 32 != 0
        || o.height % 4 != 0
        || o.height < 16
        || !mio_export::prefetch(o.width, o.height)
    {
        return Err("所选格式或尺寸不支持 NVIDIA 显存直连".into());
    }
    Ok(())
}
pub(super) fn measure(engine: &Engine) -> Transport {
    let mut report = Transport {
        decode: engine.decode_path().to_owned(),
        reason: engine.transfer_reason().map(str::to_owned),
        surfaces: engine.decoded_surfaces(),
        ..Default::default()
    };
    if let Some(scene) = engine.native_scene() {
        let tr = scene.gpu().transfers();
        report.upload_bytes = tr.frame_upload_bytes.saturating_sub(tr.inset_upload_bytes);
        report.inset_upload_bytes = tr.inset_upload_bytes;
        report.readback_bytes = tr.readback_bytes;
    } else {
        report.decode.push_str(" · CPU");
    }
    report
}
pub(super) fn encode(
    engine: &mut Engine,
    o: &ExportOptions,
    file: File,
    frames: u64,
    tick: &mut dyn FnMut(u64) -> Result<(), String>,
) -> Result<Transport, String> {
    let quality = match o.quality {
        0 => 27,
        2 => 16,
        _ => 21,
    };
    let first = engine.export_surface(0)?;
    let mut enc = Encoder::open(file, first, o.width, o.height, o.fps, quality)
        .map_err(|e| format!("无法启用显存直连，请检查 NVIDIA 驱动或关闭直连后重试。{e}"))?;
    enc.push(first).map_err(|e| e.to_string())?;
    tick(1)?;
    for i in 1..frames {
        let surface = engine.export_surface(i)?;
        enc.push(surface).map_err(|e| e.to_string())?;
        tick(i + 1)?;
    }
    let stats = enc.finish().map_err(|e| e.to_string())?;
    if u64::from(stats.frames) != frames {
        return Err("NVENC 帧数不符".into());
    }
    let mut report = measure(engine);
    report.encoder_slots = stats.peak_slots;
    report.encoder_texture_bytes = stats.texture_bytes;
    report.peak_local_bytes = stats.peak_local_bytes;
    report.quality = quality;
    Ok(report)
}
