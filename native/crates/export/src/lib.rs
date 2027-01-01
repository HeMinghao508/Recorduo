//! Blocking exports from an immutable snapshot. Run on a dedicated worker.
//! The frame factory is called once per encoder attempt on the current thread.
mod encoder;
mod pipeline;
mod process;
mod stage;
mod surface;
pub use surface::{Transport, export_surface, export_surface_with_stages};

use encoder::{Failure, Session};
use mio_audio::{AudioRuntime, MixMode, Mixer, f32le};
use mio_core::model::Model;
use mio_pointer::PointerTrack;
pub use process::Cancel;
use process::Encoder;
use serde::Serialize;
use stage::{Destination, Stage};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub path: PathBuf,
    pub project_path: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: i32,
    pub hardware: bool,
}
/// Stage boundaries come from the active encoder attempt. They are independent
/// of the throttled fraction, which stays monotone across a hardware retry.
#[derive(Clone, Copy, Debug)]
pub enum ExportStage {
    Audio,
    EncoderSetup,
    Rendering(&'static str),
    Finalizing,
}

#[derive(Debug, Serialize)]
pub struct ExportReport {
    pub codec: String,
    pub frames: u64,
    pub has_audio: bool,
    pub timing: ExportTiming,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<Transport>,
}

#[derive(Debug, Serialize, Default)]
pub struct ExportTiming {
    pub mix_ms: f64,
    pub prepare_ms: f64,
    pub compose_ms: f64,
    pub writer_wait_ms: f64,
    pub encoder_finish_ms: f64,
    pub commit_ms: f64,
}
pub fn prefetch(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) <= 8_388_608
}
pub fn frame_count(duration: f64, fps: u32) -> u64 {
    ((duration * fps as f64 - 1e-7).ceil() as u64).max(1)
}

struct Progress<P> {
    emit: P,
    last: f64,
    clock: Instant,
    throttle: bool,
}
impl<P: FnMut(f64) -> Result<()>> Progress<P> {
    fn new(mut emit: P, throttle: bool) -> Result<Self> {
        emit(0.)?;
        Ok(Self {
            emit,
            last: 0.,
            clock: Instant::now(),
            throttle,
        })
    }
    fn update(&mut self, value: f64) -> Result<()> {
        if value > self.last
            && value < 1.
            && (!self.throttle || self.clock.elapsed() >= Duration::from_millis(75))
        {
            (self.emit)(value)?;
            self.last = value;
            self.clock = Instant::now();
        }
        Ok(())
    }
    fn committed(mut self) {
        // Completion is a notification after the irreversible atomic rename.
        // A disconnected observer cannot turn a committed export into a failure.
        let _ = (self.emit)(1.);
    }
}

struct Job<'a> {
    model: &'a Model,
    pointer: &'a PointerTrack,
    dir: PathBuf,
    cancel: &'a Cancel,
    runtime: AudioRuntime,
}
impl<'a> Job<'a> {
    fn new(
        model: &'a Model,
        pointer: &'a PointerTrack,
        dir: &Path,
        cancel: &'a Cancel,
    ) -> Result<Self> {
        cancel.check()?;
        let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
        let runtime = AudioRuntime::open(&dir)?;
        cancel.check()?;
        Ok(Self {
            model,
            pointer,
            dir,
            cancel,
            runtime,
        })
    }
    fn mix(
        &self,
        file: &Path,
        speech: bool,
        on_audio: impl FnOnce(),
        mut progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<bool> {
        let mode = if speech {
            MixMode::Speech
        } else {
            MixMode::Export
        };
        let mut mix = Mixer::new(
            &self.runtime,
            self.model,
            self.pointer,
            0.,
            mode,
            self.cancel.audio(),
        )?;
        if !mix.has_audio() {
            return Ok(false);
        }
        on_audio();
        let mut cmd = process::command(&self.dir);
        cmd.args([
            "-y", "-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "pipe:0",
        ]);
        if speech {
            cmd.args([
                "-ar",
                "16000",
                "-ac",
                "1",
                "-c:a",
                "pcm_s16le",
                "-rf64",
                "auto",
            ]);
        } else {
            cmd.args(["-c:a", "aac", "-b:a", "192k"]);
        }
        let mut encoder = Encoder::spawn(cmd.arg(file), true, self.cancel)?;
        let mut pipe = encoder.input();
        let mut block = vec![[0.; 2]; 8192];
        let mut bytes = Vec::with_capacity(65536);
        let duration = self.model.timeline.duration();
        loop {
            self.cancel.check()?;
            let n = mix.read(&mut block)?;
            if n == 0 {
                break;
            }
            f32le(&block[..n], &mut bytes);
            pipe.write_all(&bytes)
                .map_err(|e| self.cancel.error(e.to_string()))?;
            if mix.position() < duration {
                progress(mix.position() / duration)?;
            }
        }
        drop(pipe);
        encoder.finish(self.cancel, None)?;
        progress(1.)?;
        self.cancel.check()?;
        Ok(true)
    }
}

impl ExportOptions {
    fn validate(&self, duration: f64) -> Result<bool> {
        let extension = self
            .path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let gif = extension.eq_ignore_ascii_case("gif");
        if !gif && !extension.eq_ignore_ascii_case("mp4") {
            return Err("请选择 MP4 或 GIF".into());
        }
        if !(2..=8192).contains(&self.width)
            || !(2..=8192).contains(&self.height)
            || (!gif && (self.width % 2 != 0 || self.height % 2 != 0))
            || !(1..=240).contains(&self.fps)
            || !duration.is_finite()
            || duration <= 0.
        {
            return Err("导出画幅、帧率或时长无效".into());
        }
        Ok(gif)
    }
}

/// Audio, destination protection and final atomic replacement are shared by
/// FFmpeg's BGRA input and the opt-in device-resident video path.
struct Prepared<'a, P> {
    job: Job<'a>,
    destination: Destination,
    movie: Stage,
    audio: Option<Stage>,
    frames: u64,
    gif: bool,
    progress: Progress<P>,
    offset: f64,
    start: Instant,
    timing: ExportTiming,
}
impl<'a, P: FnMut(f64) -> Result<()>> Prepared<'a, P> {
    fn new(
        model: &'a Model,
        pointer: &'a PointerTrack,
        ffmpeg_dir: &Path,
        options: &ExportOptions,
        cancel: &'a Cancel,
        progress: P,
        stage: &mut impl FnMut(ExportStage),
    ) -> Result<Self> {
        cancel.check()?;
        let duration = model.timeline.duration();
        let start = Instant::now();
        let mut timing = ExportTiming::default();
        let gif = options.validate(duration)?;
        let destination = Destination::new(model, &options.path, options.project_path.as_deref())?;
        let mut progress = Progress::new(progress, true)?;
        let job = Job::new(model, pointer, ffmpeg_dir, cancel)?;
        let audio = if gif {
            None
        } else {
            let audio = destination.stage("m4a")?;
            let has = job.mix(
                audio.path(),
                false,
                || stage(ExportStage::Audio),
                |f| progress.update(f * 0.08),
            )?;
            has.then_some(audio)
        };
        timing.mix_ms = start.elapsed().as_secs_f64() * 1000.;
        stage(ExportStage::EncoderSetup);
        let offset = if audio.is_some() { 0.08 } else { 0. };
        let movie = destination.stage(if gif { "gif" } else { "mp4" })?;
        let frames = frame_count(duration, options.fps);

        Ok(Self {
            job,
            destination,
            movie,
            audio,
            frames,
            gif,
            progress,
            offset,
            start,
            timing,
        })
    }
    fn commit(self, codec: String, transport: Option<Transport>) -> Result<ExportReport> {
        let Self {
            job,
            destination,
            mut movie,
            audio,
            frames,
            progress,
            mut timing,
            ..
        } = self;
        let cancel = job.cancel;
        let save = Instant::now();
        movie.commit(&destination, cancel)?;
        timing.commit_ms = save.elapsed().as_secs_f64() * 1000.;
        progress.committed();
        Ok(ExportReport {
            timing,
            codec,
            transport,
            frames,
            has_audio: audio.is_some(),
        })
    }
}
/// Render frame i at exactly i/fps. The callback must fill the complete opaque
/// tightly packed BGRA surface. Dropping a renderer must stop any reader it owns.
pub fn export<P, B, F>(
    model: &Model,
    pointer: &PointerTrack,
    ffmpeg_dir: &Path,
    options: &ExportOptions,
    cancel: &Cancel,
    progress: P,
    factory: B,
) -> Result<ExportReport>
where
    P: FnMut(f64) -> Result<()>,
    B: FnMut() -> Result<F>,
    F: FnMut(u64, f64, &mut [u8]) -> Result<()>,
{
    export_with_stages(
        model,
        pointer,
        ffmpeg_dir,
        options,
        cancel,
        progress,
        |_| {},
        factory,
    )
}

pub fn export_with_stages<P, B, F>(
    model: &Model,
    pointer: &PointerTrack,
    ffmpeg_dir: &Path,
    options: &ExportOptions,
    cancel: &Cancel,
    progress: P,
    mut stage: impl FnMut(ExportStage),
    mut factory: B,
) -> Result<ExportReport>
where
    P: FnMut(f64) -> Result<()>,
    B: FnMut() -> Result<F>,
    F: FnMut(u64, f64, &mut [u8]) -> Result<()>,
{
    let mut work = Prepared::new(
        model, pointer, ffmpeg_dir, options, cancel, progress, &mut stage,
    )?;
    let (frames, gif, start, offset) = (work.frames, work.gif, work.start, work.offset);
    let Prepared {
        job,
        audio,
        movie,
        timing,
        progress,
        ..
    } = &mut work;
    let session = Session::from(options);
    let codec = encoder::run(
        session,
        options.hardware && !gif,
        gif,
        cancel,
        |codec| encoder::probe(&job.dir, session, codec, cancel),
        |codec| {
            cancel.check().map_err(Failure::Caller)?;
            let mut encoder = Encoder::video(
                session.width as usize * session.height as usize * 4,
                cancel,
                |input| {
                    encoder::video(
                        &job.dir,
                        session,
                        codec,
                        movie.path(),
                        audio.as_ref().map(Stage::path),
                        input,
                    )
                },
            )
            .map_err(Failure::Codec)?;
            let mut renderer = factory().map_err(Failure::Caller)?;
            stage(ExportStage::Rendering(codec.name()));
            timing.prepare_ms = start.elapsed().as_secs_f64() * 1000. - timing.mix_ms;
            timing.compose_ms = 0.;
            let stream = Instant::now();
            pipeline::run(
                &mut encoder,
                cancel,
                session,
                frames,
                |i, t, out| {
                    let begin = Instant::now();
                    let result = renderer(i, t, out);
                    timing.compose_ms += begin.elapsed().as_secs_f64() * 1000.;
                    result
                },
                |f| progress.update(offset + (0.995 - offset) * f),
            )?;
            timing.writer_wait_ms = stream.elapsed().as_secs_f64() * 1000. - timing.compose_ms;
            drop(renderer);
            stage(ExportStage::Finalizing);
            let finish = Instant::now();
            let result = encoder.finish(cancel, None).map_err(Failure::Codec);
            timing.encoder_finish_ms = finish.elapsed().as_secs_f64() * 1000.;
            result
        },
    )?;

    work.commit(codec.name().into(), None)
}

/// Render the mono 16 kHz recognition mix. Simulated UI sounds are excluded.
pub fn mix_wave(
    model: &Model,
    pointer: &PointerTrack,
    ffmpeg_dir: &Path,
    path: &Path,
    project_path: Option<&Path>,
    cancel: &Cancel,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<()> {
    cancel.check()?;
    let destination = Destination::new(model, path, project_path)?;
    let mut progress = Progress::new(progress, false)?;
    let job = Job::new(model, pointer, ffmpeg_dir, cancel)?;
    let mut file = destination.stage("wav")?;
    if !job.mix(file.path(), true, || {}, |value| progress.update(value))? {
        return Err("没有可听轨道".into());
    }
    file.commit(&destination, cancel)?;
    progress.committed();
    Ok(())
}
