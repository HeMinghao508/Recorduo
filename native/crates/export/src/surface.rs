//! Direct GPU video keeps the original audio pipeline. FFmpeg only remuxes
//! the two encoded streams, preserving the MPEG-TS PTS/DTS and AAC priming.
use super::*;
use std::fs::File;

#[derive(Debug, Serialize, Default)]
pub struct Transport {
    pub decode: String,
    pub reason: Option<String>,
    pub surfaces: u64,
    pub upload_bytes: u64,
    pub inset_upload_bytes: u64,
    pub readback_bytes: u64,
    pub encoder_slots: usize,
    pub encoder_texture_bytes: u64,
    pub peak_local_bytes: u64,
    pub quality: u8,
}

pub fn export_surface<P, B>(
    model: &Model,
    pointer: &PointerTrack,
    ffmpeg_dir: &Path,
    options: &ExportOptions,
    cancel: &Cancel,
    progress: P,
    encode: B,
) -> Result<ExportReport>
where
    P: FnMut(f64) -> Result<()>,
    B: FnOnce(File, u64, &mut dyn FnMut(u64) -> Result<()>) -> Result<Transport>,
{
    export_surface_with_stages(
        model,
        pointer,
        ffmpeg_dir,
        options,
        cancel,
        progress,
        |_| {},
        encode,
    )
}

pub fn export_surface_with_stages<P, B>(
    model: &Model,
    pointer: &PointerTrack,
    ffmpeg_dir: &Path,
    options: &ExportOptions,
    cancel: &Cancel,
    progress: P,
    mut stage: impl FnMut(ExportStage),
    encode: B,
) -> Result<ExportReport>
where
    P: FnMut(f64) -> Result<()>,
    B: FnOnce(File, u64, &mut dyn FnMut(u64) -> Result<()>) -> Result<Transport>,
{
    if options.validate(model.timeline.duration())? || !options.hardware {
        return Err("显存直连仅适用于启用硬件编码的 MP4".into());
    }
    let mut work = Prepared::new(
        model, pointer, ffmpeg_dir, options, cancel, progress, &mut stage,
    )?;
    let video = work.destination.stage("ts")?;
    let frames = work.frames;
    cancel.check()?;
    let input = video.writer()?;
    let begin = Instant::now();
    work.timing.prepare_ms = work.start.elapsed().as_secs_f64() * 1000. - work.timing.mix_ms;
    let mut submitted = 0;
    let transport = encode(input, frames, &mut |n| {
        cancel.check()?;
        if n != submitted + 1 || n > frames {
            return Err("显存直连导出时序中断".into());
        }
        if n == 1 {
            stage(ExportStage::Rendering("h264_nvenc_d3d11"));
        }
        if n == frames {
            stage(ExportStage::Finalizing);
        }
        submitted = n;
        work.progress
            .update(work.offset + (0.98 - work.offset) * n as f64 / frames as f64)
    })?;
    work.timing.compose_ms = begin.elapsed().as_secs_f64() * 1000.;
    cancel.check()?;
    if submitted != frames {
        return Err("硬件编码帧数不符".into());
    }
    let finish = Instant::now();
    let mut cmd = process::command(&work.job.dir);
    cmd.args(["-y", "-protocol_whitelist", "file", "-f", "mpegts", "-i"])
        .arg(video.path());
    if let Some(audio) = &work.audio {
        cmd.args(["-protocol_whitelist", "file", "-i"])
            .arg(audio.path())
            .args(["-map", "0:v:0", "-map", "1:a:0", "-c:a", "copy"]);
    } else {
        cmd.args(["-map", "0:v:0", "-an"]);
    }
    cmd.args(["-c:v", "copy", "-movflags", "+faststart", "-f", "mp4"])
        .arg(work.movie.path());
    Encoder::spawn(&mut cmd, false, cancel)?.finish(cancel, None)?;
    work.timing.encoder_finish_ms = finish.elapsed().as_secs_f64() * 1000.;
    work.commit("h264_nvenc_d3d11".into(), Some(transport))
}
