//! One pre-fader source in either edited time or original time.
use super::{
    Cancel, Result, Span,
    activity::{Analyzer, Detector, PauseResult, Pauses, Regions},
    check, sample, seconds,
};
use mio_audio::{source_segments, timing_filters};
use mio_core::{
    clock::{Clip, Timeline},
    model::Model,
};
use mio_media::Codecs;
use std::{
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    Edited,
    Source,
}

pub fn source(p: &Model) -> Result<PathBuf> {
    if p.timeline.clips().is_empty() {
        return Err("没有视频片段".into());
    }
    let path = if !p.metadata["Microphone"].is_null() {
        p.metadata["Microphone"]["Path"].as_str()
    } else if p.metadata["HasAudio"].as_bool() == Some(true) {
        p.metadata["Source"].as_str()
    } else {
        None
    }
    .ok_or("没有旁白源")?;
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            || path.as_os_str().as_encoded_bytes()[2..].contains(&b':')
        {
            return Err("需要本地旁白文件".into());
        }
    }
    if !path.is_file() {
        return Err("旁白文件不存在".into());
    }
    Ok(path)
}
fn number(n: f64) -> String {
    format!("{n:.8}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}
fn valid_tail(remaining: u64, frames: u64, clip: Clip, duration: f64) -> Result<()> {
    let mut tolerance = if clip.speed == 1. { 0.002 } else { 0.125 };
    if clip.out >= duration - 0.35 {
        tolerance += 0.35 / clip.speed;
    }
    if remaining > sample(tolerance)? || (remaining == frames && frames > sample(0.125)?) {
        return Err("旁白在视频结束前提前中断".into());
    }
    Ok(())
}
struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Interrupt<'a>(&'a AtomicBool);
impl Drop for Interrupt<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
fn pump(
    mut reader: impl Read,
    mut remaining: u64,
    buffer: &mut [f32; 8192],
    cancel: &Cancel,
    consume: &mut impl FnMut(&[f32]) -> Result<()>,
) -> Result<u64> {
    let mut block = [0u8; 8192 * 4];
    loop {
        let mut n = 0;
        while n < block.len() {
            check(cancel)?;
            match reader.read(&mut block[n..]) {
                Ok(0) => break,
                Ok(got) => n += got,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        check(cancel)?;
        if n == 0 {
            return Ok(remaining);
        }
        if n % 4 != 0 {
            return Err("旁白样点不完整".into());
        }
        let count = remaining.min((n / 4) as u64) as usize;
        for (slot, bytes) in buffer[..count].iter_mut().zip(block[..n].chunks_exact(4)) {
            let x = f32::from_le_bytes(bytes.try_into().unwrap());
            if !x.is_finite() {
                return Err("旁白样点无效".into());
            }
            *slot = x.clamp(-1., 1.);
        }
        if count > 0 {
            consume(&buffer[..count])?;
        }
        remaining -= count as u64;
    }
}
fn decode(
    mut cmd: Command,
    frames: u64,
    buffer: &mut [f32; 8192],
    cancel: &Cancel,
    consume: &mut impl FnMut(&[f32]) -> Result<()>,
) -> Result<u64> {
    let mut owned = Guard(cmd.spawn().map_err(|e| e.to_string())?);
    let stdout = owned.0.stdout.take().ok_or("解码器没有输出")?;
    let stopped = AtomicBool::new(false);
    // The watchdog can break a blocked pipe read. Join it before the buffer
    // or the process guard goes out of scope, including on consumer errors.
    thread::scope(|scope| {
        let worker = thread::Builder::new()
            .spawn_scoped(scope, || -> Result<()> {
                loop {
                    if stopped.load(Ordering::Acquire) || cancel.is_cancelled() {
                        let _ = owned.0.kill();
                        let _ = owned.0.wait();
                        return Err("旁白解码已中断".into());
                    }
                    if let Some(status) = owned.0.try_wait().map_err(|e| e.to_string())? {
                        return if status.success() {
                            Ok(())
                        } else {
                            Err(format!("旁白解码失败 {status}"))
                        };
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            })
            .map_err(|e| e.to_string())?;
        let stop = Interrupt(&stopped);
        let remaining = pump(stdout, frames, buffer, cancel, consume)?;
        worker.join().map_err(|_| "旁白解码监视器异常")??;
        drop(stop);
        check(cancel)?;
        Ok(remaining)
    })
}

pub fn read(
    p: &Model,
    dir: &Path,
    clock: Clock,
    cancel: &Cancel,
    mut consume: impl FnMut(&[f32]) -> Result<()>,
) -> Result<()> {
    check(cancel)?;
    let path = source(p)?;
    let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
    let _lease = Codecs::open(&dir)?;
    let timeline = match clock {
        Clock::Edited => p.timeline.clone(),
        Clock::Source => Timeline::new(
            vec![Clip {
                input: 0.,
                out: p.source_duration,
                speed: 1.,
            }],
            p.source_duration,
        )?,
    };
    let mut buffer = [0f32; 8192];
    for segment in source_segments(&timeline) {
        check(cancel)?;
        let clip = segment.clip;
        let frames = sample(segment.end)? - sample(segment.start)?;
        if frames == 0 {
            continue;
        }
        let mut cmd = Command::new(dir.join("ffmpeg.exe"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.current_dir(&dir)
            .env_remove("FFREPORT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .args([
                "-v",
                "error",
                "-nostdin",
                "-xerror",
                "-ss",
                &number(clip.input),
                "-t",
                &number(clip.out - clip.input),
                "-threads",
                "1",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(&path)
            .args([
                "-vn",
                "-map",
                "0:a:0",
                "-filter_threads",
                "1",
                "-af",
                &timing_filters(clip.speed)?,
                "-t",
                &number(seconds(frames)),
                "-ac",
                "1",
                "-ar",
                "16000",
                "-f",
                "f32le",
                "pipe:1",
            ]);
        let mut remaining = decode(cmd, frames, &mut buffer, cancel, &mut consume)?;
        valid_tail(remaining, frames, clip, p.source_duration)?;
        if remaining > 0 {
            buffer.fill(0.);
        }
        while remaining > 0 {
            check(cancel)?;
            let n = remaining.min(buffer.len() as u64) as usize;
            consume(&buffer[..n])?;
            remaining -= n as u64;
        }
    }
    check(cancel)
}
pub fn analyze_cuts(
    p: &Model,
    dir: &Path,
    detector: impl Detector,
    minimum: f64,
    keep: f64,
    cancel: &Cancel,
    progress: impl FnMut(f64),
) -> Result<PauseResult> {
    let mut pauses = Pauses::new(minimum, keep)?;
    let mut analyzer = Analyzer::new(
        detector,
        sample(p.timeline.duration())?,
        cancel.clone(),
        |p, n| pauses.add(p, n),
        progress,
    );
    read(p, dir, Clock::Edited, cancel, |b| analyzer.feed(b))?;
    analyzer.finish()?;
    Ok(pauses.finish())
}
pub fn analyze_regions(
    p: &Model,
    dir: &Path,
    detector: impl Detector,
    cancel: &Cancel,
    progress: impl FnMut(f64),
) -> Result<Vec<Span>> {
    let mut regions = Regions::default();
    let mut analyzer = Analyzer::new(
        detector,
        sample(p.source_duration)?,
        cancel.clone(),
        |p, n| regions.add(p, n),
        progress,
    );
    read(p, dir, Clock::Source, cancel, |b| analyzer.feed(b))?;
    analyzer.finish()?;
    regions.finish()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tail_and_corruption() {
        for (duration, speed, tolerated) in [
            (3., 1., 32),
            (3., 2., 2000),
            (1.35, 1., 5632),
            (1.35, 2., 4800),
        ] {
            let clip = Clip {
                input: 0.,
                out: 1.,
                speed,
            };
            assert!(valid_tail(tolerated, 10000, clip, duration).is_ok());
            assert!(valid_tail(tolerated + 1, 10000, clip, duration).is_err());
            assert!(valid_tail(2001, 2001, clip, 1.).is_err());
            assert!(valid_tail(2000, 2000, clip, 1.).is_ok());
        }
        let cancel = Cancel::default();
        let mut buffer = [0.; 8192];
        for invalid in [
            &[1u8, 2, 3][..],
            &f32::NAN.to_le_bytes(),
            &f32::INFINITY.to_le_bytes(),
        ] {
            assert!(pump(invalid, 1, &mut buffer, &cancel, &mut |_| Ok(())).is_err());
        }
        assert_eq!(
            pump(&2f32.to_le_bytes()[..], 3, &mut buffer, &cancel, &mut |v| {
                assert_eq!(v, &[1.]);
                Ok(())
            })
            .unwrap(),
            2
        );
    }
}

/// Save only source-clock intervals. Neither weights nor samples are needed
/// when reopening, reordering the timeline or undoing subsequent edits.
pub fn commit_regions(
    history: &mut mio_core::history::History<Model>,
    snapshot: &std::sync::Arc<Model>,
    regions: &[Span],
    cancel: &Cancel,
) -> Result<bool> {
    use serde_json::json;
    use std::sync::Arc;
    check(cancel)?;
    if !Arc::ptr_eq(history.current(), snapshot) {
        return Err("人声分析结果已过期".into());
    }
    if regions.is_empty() {
        return Ok(false);
    }
    if regions.len() > 200_000 {
        return Err("人声区间过多".into());
    }
    let items = regions
        .iter()
        .map(|&(a, b)| json!({"Start":a,"End":b}))
        .collect::<Vec<_>>();
    let mut doc = snapshot.to_document();
    doc["Ducking"] = json!({
        "Enabled":true,"Microphone":!snapshot.metadata["Microphone"].is_null(),
        "ReductionDb":12,"Regions":items,
    });
    let mut next = (**snapshot).clone();
    next.metadata = Model::parse(doc)?.metadata;
    check(cancel)?;
    Ok(history.commit(next, None, std::time::Duration::ZERO))
}
