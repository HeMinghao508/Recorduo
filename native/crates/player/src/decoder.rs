//! Source-time grid, exact integer decimation, and at most one speculative reader.
#[path = "decoder_spans.rs"]
mod decoder_spans;
#[path = "decoder_stream.rs"]
mod decoder_stream;
#[path = "decoder_recent.rs"]
mod recent;
#[path = "decoder_pool.rs"]
mod storage;
use super::{
    Result, Stop,
    child::{Worker, last},
};
use decoder_spans::Spans;
use decoder_stream::Stream;
use mio_core::{clock::Clip, model::Model};
use mio_media::{Codecs, VideoRead};
use recent::Recent;
use std::{
    fs::File,
    io::Read,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::PathBuf,
    process::Stdio,
    ptr::{null, null_mut},
    sync::Arc,
    thread::JoinHandle,
};
use storage::Pool;
use windows_sys::Win32::System::Pipes::CreatePipe;

#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub width: u32,
    pub height: u32,
    pub rate: f64,
    pub total: u64,
    pub recording: bool,
    pub square: bool,
    /// Replacement media loops on the source clock even without a square crop.
    pub repeat: bool,
    pub downscale: bool,
}
impl Grid {
    pub fn source(m: &Model, max_width: u32) -> Result<Self> {
        Self::new(
            m.width,
            m.height,
            max_width,
            m.fps,
            m.source_duration,
            m.metadata["PointerPath"].is_string(),
            false,
        )
    }
    pub fn new(
        w: u32,
        h: u32,
        limit: u32,
        fps: f64,
        duration: f64,
        recording: bool,
        square: bool,
    ) -> Result<Self> {
        if w == 0 || h == 0 || limit == 0 || !duration.is_finite() || duration <= 0. {
            return Err("无效的视频尺寸或时间".into());
        }
        let width = w.min(limit);
        let height = (width as f64 * h as f64 / w as f64)
            .round_ties_even()
            .max(1.) as u32;
        if width > 16384 || height > 16384 || width * height > 67108864 {
            return Err("视频尺寸超限".into());
        }
        let mut rate = if (1.0..=240.0).contains(&fps) {
            fps
        } else {
            30.
        };
        if recording {
            rate = rate.max(30.)
        }
        let total = (duration * rate).round().max(1.) as u64;
        Ok(Self {
            width,
            height,
            rate,
            total,
            recording,
            square,
            repeat: square,
            downscale: width < w,
        })
    }
    pub fn index(self, clip: Clip, source: f64) -> u64 {
        let end = (clip.out * self.rate - 1e-6).ceil() as u64;
        let end = if self.repeat {
            end
        } else {
            end.min(self.total)
        };
        ((source * self.rate + 1e-6).floor() as u64).min(end.saturating_sub(1))
    }
    pub fn stride(self, clip: Clip, target: u32) -> u32 {
        if target == 0 || clip.speed <= 4. {
            return 1;
        }
        let step = self.rate * clip.speed / target as f64;
        if step >= 2. && (step - step.round_ties_even()).abs() < 1e-9 {
            step.round_ties_even() as u32
        } else {
            1
        }
    }
    fn bytes(self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}
pub fn preview_time(m: &Model, t: f64) -> f64 {
    let (index, source) = m.timeline.locate(t);
    let clip = m.timeline.clips()[index];
    if clip.speed <= 4. {
        return t;
    }
    let local = (source - clip.input) / clip.speed;
    t.min(t - local + (local * 60. + 1e-6).floor() / 60. + 1e-9)
}

#[derive(Clone)]
struct Source {
    codecs: Codecs,
    path: PathBuf,
    grid: Grid,
    stop: Stop,
    pool: Arc<Pool>,
    planar: bool,
    spans: Spans,
    scrub: mio_media::RecordingScan,
}
struct Diagnostics(Option<JoinHandle<String>>);
impl Diagnostics {
    fn finish(&mut self) -> String {
        self.0
            .take()
            .and_then(|task| task.join().ok())
            .unwrap_or_default()
    }
}
impl Drop for Diagnostics {
    fn drop(&mut self) {
        self.finish();
    }
}
struct Pipe {
    worker: Worker,
    log: Diagnostics,
    stream: Stream,
    position: u64,
    stride: u32,
    ended: bool,
}
impl Source {
    fn pipe(
        &self,
        index: u64,
        stride: u32,
        extra: Option<&Stop>,
        request: Option<&Stop>,
    ) -> Result<Pipe> {
        let g = self.grid;
        let read = VideoRead {
            width: g.width,
            height: g.height,
            rate: g.rate,
            recording: g.recording,
            downscale: g.downscale,
            square: g.square,
        };
        // The short-lived seek worker can write straight to an inherited
        // pipe. The render thread can cancel the read as soon as it starts,
        // without waiting for a named-pipe connect or its 100 ms exit poll.
        let fast = self.scrub.regular && request.is_some();
        let mut preferred = if fast {
            None
        } else {
            mio_media::VideoPipe::create(g.bytes(), false)
        };
        loop {
            self.stop.check()?;
            if let Some(r) = request {
                r.check()?;
            }
            if let Some(s) = extra {
                s.check()?;
            }
            let private = preferred.take();
            let mut cmd = self.codecs.video_command_format(
                &self.path,
                &read,
                self.spans.original(index),
                stride,
                private.as_ref(),
                self.planar,
                self.spans.gaps(),
                if fast { self.scrub } else { Default::default() },
            )?;
            let anonymous = if private.is_none() {
                let (mut r, mut w) = (null_mut(), null_mut());
                // Only the child's write end is duplicated into its stdout.
                let (stream, writer) = unsafe {
                    if CreatePipe(
                        &mut r,
                        &mut w,
                        null(),
                        g.bytes().clamp(65536, 1048576) as u32,
                    ) == 0
                    {
                        return Err(last());
                    }
                    (File::from_raw_handle(r), OwnedHandle::from_raw_handle(w))
                };
                cmd.stdout(Stdio::from(writer));
                Some(stream)
            } else {
                cmd.stdout(Stdio::null());
                None
            };
            cmd.stdin(Stdio::null()).stderr(Stdio::piped());
            let mut worker = Worker::start(&mut cmd, &self.stop)?;
            drop(cmd);
            if let Some(s) = extra {
                worker.also_cancel_with(s)?;
            }
            let stderr = worker.process.stderr.take().unwrap();
            let log = Diagnostics(Some(
                std::thread::Builder::new()
                    .name("mio-decoder-log".into())
                    .spawn(move || mio_media::diagnostics(stderr))
                    .map_err(|e| e.to_string())?,
            ));
            let stream = if let Some(server) = private {
                let connected = server.connect(worker.process.id(), || {
                    !self.stop.cancelled()
                        && !extra.is_some_and(Stop::cancelled)
                        && !request.is_some_and(Stop::cancelled)
                        && matches!(worker.process.try_wait(), Ok(None))
                });
                match connected {
                    Ok(stream) => stream,
                    Err(_) => {
                        // Destroy this worker before joining the diagnostics
                        // reader. No bytes have crossed an unauthenticated pipe.
                        drop(worker);
                        drop(log);
                        continue;
                    }
                }
            } else {
                anonymous.unwrap()
            };
            return Ok(Pipe {
                worker,
                log,
                stream: Stream::new(stream, self.spans.depth(g)),
                position: index,
                stride,
                ended: false,
            });
        }
    }
}
fn read_frame(mut source: impl Read, buf: &mut [u8]) -> Result<bool> {
    let mut offset = 0;
    while offset < buf.len() {
        match source.read(&mut buf[offset..]) {
            Ok(0) if offset == 0 => return Ok(false),
            Ok(0) => return Err("视频帧不完整".into()),
            Ok(n) => offset += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe && offset == 0 => {
                return Ok(false);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(true)
}
#[derive(Default)]
struct Reader {
    pipe: Option<Pipe>,
    last: Option<Arc<Vec<u8>>>,
    pool: Option<Arc<Pool>>,
    seeks: u64,
}
impl Drop for Reader {
    fn drop(&mut self) {
        if let (Some(pool), Some(last)) = (&self.pool, self.last.take()) {
            pool.retire(last);
        }
    }
}
impl Reader {
    fn needs_seek(&self, grid: Grid, index: u64, stride: u32) -> bool {
        self.pipe.as_ref().is_none_or(|p| {
            let now = p.position.saturating_sub(p.stride as u64);
            let delta = index.saturating_sub(now);
            index < now
                || stride != p.stride
                || delta % u64::from(stride) != 0
                || delta as f64 > (8. * stride as f64).max(grid.rate * 0.5)
        })
    }

    fn fetch(
        &mut self,
        source: &Source,
        index: u64,
        stride: u32,
        extra: Option<&Stop>,
        request: Option<&Stop>,
    ) -> Result<Arc<Vec<u8>>> {
        source.stop.check()?;
        if let Some(r) = request {
            r.check()?;
        }
        self.pool.get_or_insert_with(|| source.pool.clone());
        if self.needs_seek(source.grid, index, stride) {
            self.pipe.take();
            if let Some(last) = self.last.take() {
                source.pool.retire(last);
            }
            self.pipe = Some(source.pipe(index, stride, extra, request)?);
            self.seeks += 1;
        }
        let pipe = self.pipe.as_mut().unwrap();
        if !pipe.ended && pipe.position <= index {
            let _lease = request.map(|r| pipe.worker.during_request(r)).transpose()?;
            let mut pixels = None;
            while pipe.position <= index {
                source.stop.check()?;
                if let Some(r) = request {
                    r.check()?;
                }
                if !pipe.stream.read(&source.pool, &mut pixels)? {
                    pipe.ended = true;
                    let status = pipe.worker.process.wait().map_err(|e| e.to_string())?;
                    if !status.success() {
                        let log = pipe.log.finish();
                        return Err(if log.is_empty() {
                            format!("FFmpeg {status}")
                        } else {
                            log
                        });
                    }
                    break;
                };

                pipe.position = pipe.position.saturating_add(stride as u64);
            }
            if let Some(pixels) = pixels {
                if let Some(old) = self.last.replace(Arc::new(pixels)) {
                    source.pool.retire(old);
                }
            }
        }
        source.stop.check()?;
        if let Some(r) = request {
            r.check()?;
        }
        self.last
            .clone()
            .ok_or_else(|| "无法解码请求的帧".to_string())
    }
}

struct Upcoming {
    key: (usize, u64),
    cancel: Stop,
    handle: JoinHandle<Result<Reader>>,
}
pub struct Decoder {
    recent: Option<Recent>,
    settling: bool,
    regular: Option<mio_media::RecordingScan>,
    model: Arc<Model>,
    source: Source,
    current: Reader,
    output: u32,
    next: Option<Upcoming>,
    retiring: Option<JoinHandle<Result<Reader>>>,
    draining: Option<JoinHandle<()>>,
}
impl Decoder {
    pub fn new(m: Arc<Model>, codecs: Codecs, grid: Grid, output: u32, stop: Stop) -> Result<Self> {
        let path = PathBuf::from(m.metadata["Source"].as_str().ok_or("缺少视频")?);
        Self::open(m, codecs, grid, output, stop, path)
    }
    pub(crate) fn open(
        m: Arc<Model>,
        codecs: Codecs,
        grid: Grid,
        output: u32,
        stop: Stop,
        path: PathBuf,
    ) -> Result<Self> {
        if grid.width == 0
            || grid.height == 0
            || grid.width > 16384
            || grid.height > 16384
            || grid.width * grid.height > 67108864
            || !(1.0..=240.0).contains(&grid.rate)
            || grid.total == 0
        {
            return Err("解码网格无效".into());
        }
        Ok(Self {
            model: m,
            source: Source {
                codecs,
                path,
                grid,
                stop,
                pool: Arc::new(Pool::new(grid.bytes())),
                planar: false,
                spans: Spans::default(),
                scrub: Default::default(),
            },
            recent: None,
            settling: false,
            regular: None,
            current: Reader::default(),
            output,
            next: None,
            retiring: None,
            draining: None,
        })
    }
    // Called once on a fresh, private decoder before either reader can start.
    pub(super) fn prefer_planar(&mut self) -> bool {
        let s = &mut self.source;
        let g = s.grid;
        if g.width % 32 != 0
            || g.height % 4 != 0
            || g.height > 10920
            || g.downscale
            || g.square
            || !cfg!(target_arch = "x86_64")
            || !std::is_x86_feature_detected!("avx2")
            || !s
                .codecs
                .native420(&s.path, g.width, g.height, &s.stop.media())
                .unwrap_or(false)
        {
            return false;
        }
        s.planar = true;
        s.spans = Spans::plan(g, &self.model);
        s.pool = Arc::new(Pool::new(g.bytes() / 8 * 3));
        true
    }
    fn scan(&mut self) -> mio_media::RecordingScan {
        let src = &self.source;
        *self.regular.get_or_insert_with(|| {
            src.codecs
                .scan_recording(&src.path, src.grid.rate, src.grid.total, &src.stop.media())
                .unwrap_or_default()
        })
    }
    pub(crate) fn verified_grid(&mut self) -> bool {
        self.scan().regular
    }
    // A release can establish the grid. Never scan a file on the drag path.
    pub(crate) fn continue_scrub(&self, from: u64, to: u64) -> bool {
        self.regular.is_some_and(|scan| {
            scan.regular && (from == to || (from < to
                && to - from <= self.grid().rate as u64
                && scan.same_gop(from, to)))
        })
    }
    /// Only a previous scrub may establish this proof. Never scan a file for a
    /// redraw, and never identify VFR or looping camera frames by a CFR index.
    pub(crate) fn preview_source_slot(
        &mut self,
        t: f64,
        resident: Option<u64>,
        request: Option<&Stop>,
    ) -> Result<Option<u64>> {
        let g = self.grid();
        if self.output != 0
            || !t.is_finite()
            || !g.recording
            || !g.downscale
            || g.square
            || self.source.planar
            || self.source.spans.continuous()
            || self.recent.is_none()
            || !self.regular.is_some_and(|scan| scan.direct_frames(g.rate))
        {
            return Ok(None);
        }
        let (i, src) = self.model.timeline.locate(t);
        let slot = g.index(self.model.timeline.clips()[i], src);
        if resident == Some(slot) {
            if let Some(r) = request {
                r.check()?;
            }
            self.source.stop.check()?;
            self.retire();
            self.reap_prefetch();
            // Mirror a paused read_at hit, without expanding the cached bytes.
            let pack = self.source.scrub.regular && request.is_some() && !self.settling;
            if let Some(cache) = &mut self.recent {
                cache.observe(slot, pack);
            }
        }
        Ok(Some(slot))
    }
    pub(crate) fn prefer_software_seek(&mut self) -> bool {
        // High 4:4:4 Predictive can use lossless transform bypass even on a
        // yuv420p stream. Avoid an expensive, unusable MF decoder session.
        self.source.grid.recording && self.source.grid.downscale && self.scan().high444
    }
    pub(crate) fn fast_recording(&mut self, active: bool) {
        self.source.scrub = if active && self.source.grid.recording && self.source.grid.downscale {
            self.scan()
        } else {
            Default::default()
        };
    }
    /// Only retire the pipe after a hardware frame was successfully uploaded.
    /// The software decoder can still start again on an unsupported seek.
    pub(super) fn release_cpu_seek(&mut self) {
        self.recent.take();
        self.retire();
        self.reap_prefetch();
        self.retire_seek();
        self.source.pool.trim();
    }
    fn retire_seek(&mut self) {
        if let Some(pipe) = self.current.pipe.take() {
            // Last-frame storage is returned on this thread, before trim.
            // At most one interrupted child waits for OS/process cleanup.
            pipe.worker.interrupt();
            if let Some(last) = self.current.last.take() {
                self.source.pool.retire(last);
            }
            if let Some(thread) = self.draining.take() {
                let _ = thread.join();
            }
            self.draining = std::thread::Builder::new()
                .name("mio-seek-retire".into())
                .spawn(move || drop(pipe))
                .ok();
        }
    }
    pub(crate) fn cache_seeks(&mut self, settling: bool) {
        self.settling = settling;
        self.recent.get_or_insert_with(Recent::default);
    }
    pub fn grid(&self) -> Grid {
        self.source.grid
    }
    pub fn seeks(&self) -> u64 {
        self.current.seeks
    }
    pub fn compatible(&self, m: &Model) -> bool {
        let old = &self.model;
        std::ptr::eq(old.timeline.clips(), m.timeline.clips())
            && old.width == m.width
            && old.height == m.height
            && old.fps == m.fps
            && old.source_duration == m.source_duration
            && old.metadata["Source"] == m.metadata["Source"]
            && old.metadata["PointerPath"] == m.metadata["PointerPath"]
    }
    fn lookahead(&self, key: (usize, u64), mut t: f64) -> Option<(usize, u64)> {
        let clips = self.model.timeline.clips();
        let g = self.source.grid;
        let mut elapsed = 0.;
        for j in key.0..clips.len() {
            let a = clips[j];
            if g.repeat && g.total > 1 {
                let pass = if j == key.0 {
                    key.1
                } else {
                    g.index(a, a.input) / g.total
                };
                let wrap = pass.checked_add(1)?.checked_mul(g.total)?;
                if wrap <= g.index(a, a.out)
                    && elapsed + (wrap as f64 / g.rate - t) / a.speed <= 0.55
                {
                    return Some((j, pass + 1));
                }
            }
            elapsed += (a.out - t) / a.speed;
            if elapsed > 0.55 || j + 1 == clips.len() {
                return None;
            }
            let b = clips[j + 1];
            t = b.input;
            let start = g.index(b, t);
            let end = g.index(a, a.out);
            let stride = g.stride(a, 60);
            let step = (start % g.total) as i64 - (end % g.total) as i64;
            if !(0..=1).contains(&step)
                || stride != g.stride(b, 60)
                || !start
                    .abs_diff(g.index(a, a.input))
                    .is_multiple_of(stride as u64)
            {
                return Some((j + 1, start / g.total));
            }
        }
        None
    }
    fn retire(&mut self) {
        if let Some(old) = self.next.take() {
            old.cancel.cancel();
            self.retiring = Some(old.handle)
        }
    }
    fn reap_prefetch(&mut self) {
        // A completed prefetch can still own a frame and a pipe in the join
        // result. Hardware-only scrubbing may never call read_at again.
        if self.retiring.as_ref().is_some_and(JoinHandle::is_finished) {
            let _ = self.retiring.take().unwrap().join();
        }
    }
    pub fn frame(&mut self, t: f64, playing: bool) -> Result<Arc<Vec<u8>>> {
        self.read_at(t, playing, None)
    }
    pub fn frame_cancellable(
        &mut self,
        t: f64,
        playing: bool,
        request: &Stop,
    ) -> Result<Arc<Vec<u8>>> {
        self.read_at(t, playing, Some(request))
    }
    fn read_at(&mut self, t: f64, playing: bool, request: Option<&Stop>) -> Result<Arc<Vec<u8>>> {
        if let Some(r) = request {
            r.check()?;
        }
        if !t.is_finite() {
            return Err("无效的成片时间".into());
        }
        self.source.stop.check()?;
        let (i, src) = self.model.timeline.locate(t);
        let clip = self.model.timeline.clips()[i];
        let g = self.grid();
        let idx = g.index(clip, src);
        let key = (i, idx / g.total);
        if playing && self.next.as_ref().is_some_and(|n| n.key == key) {
            if let Some(r) = request {
                while !self.next.as_ref().unwrap().handle.is_finished() {
                    if r.cancelled() {
                        self.retire();
                        return Err("已取消".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
            let next = self.next.take().unwrap();
            if let Ok(Ok(prepared)) = next.handle.join() {
                let old = std::mem::replace(&mut self.current, prepared);
                // Interrupt before transferring ownership. Exactly one retired
                // reader may be waiting for OS teardown, never decoding.
                if let Some(pipe) = &old.pipe {
                    pipe.worker.interrupt();
                    if let Some(thread) = self.draining.take() {
                        let _ = thread.join();
                    }
                    self.draining = std::thread::Builder::new()
                        .name("mio-drain".into())
                        .spawn(move || drop(old))
                        .ok();
                }
            }
        }
        let upcoming = if playing && !self.source.spans.continuous() {
            self.lookahead(key, src)
        } else {
            None
        };
        if self.next.as_ref().is_some_and(|n| Some(n.key) != upcoming) {
            self.retire()
        }
        self.reap_prefetch();
        if let Some((j, pass)) = upcoming
            && self.next.is_none()
            && self.retiring.is_none()
        {
            let a = self.model.timeline.clips()[j];
            let at = g.index(a, a.input).max(pass * g.total) % g.total;
            let source = self.source.clone();
            let cancel = Stop::default();
            let extra = cancel.clone();
            if let Ok(handle) = std::thread::Builder::new()
                .name("video-ahead".into())
                .spawn(move || {
                    let mut reader = Reader::default();
                    reader.fetch(&source, at, g.stride(a, 60), Some(&extra), None)?;
                    Ok(reader)
                })
            {
                self.next = Some(Upcoming {
                    key: (j, pass),
                    cancel,
                    handle,
                });
            }
        }
        let pack = self.source.scrub.regular && request.is_some() && !self.settling;
        let mut reverse = false;
        if playing {
            self.recent.take();
        } else if let Some(cache) = &mut self.recent {
            reverse = cache.observe(idx % g.total, pack);
            if let Some(frame) = cache.get(idx % g.total) {
                self.source.stop.check()?;
                if let Some(r) = request {
                    r.check()?;
                }
                return Ok(frame);
            }
        }
        let ordinal = self.source.spans.ordinal(idx % g.total);
        let stride = g.stride(clip, if playing { 60 } else { self.output });
        let mut first = ordinal;
        if self.recent.is_some() && request.is_some() && self.current.needs_seek(g, ordinal, stride)
        {
            self.retire_seek();
            // FFmpeg seeks to a preceding keyframe anyway. On a sustained
            // small rewind, keep a bounded tail of its exact CFR output.
            // Never request extra work for release, playback or large jumps.
            if reverse
                && stride == 1
                && !g.square
                && !self.source.spans.continuous()
                && g.bytes() <= 8 * 1024 * 1024
            {
                let tail = self.recent.as_ref().unwrap().rewind_tail(g.bytes());
                first = ordinal.saturating_sub(tail);
            }
        }
        // Keep the existing view alive while comparing its blocks with the
        // new frame. The cache itself never holds a strong view after return.
        let _prior = pack.then(|| self.current.last.clone());
        let result = (|| {
            for id in first..ordinal {
                let _previous = self.current.last.clone();
                let pixels = self.current.fetch(&self.source, id, 1, None, request)?;
                if let Some(cache) = &mut self.recent {
                    cache.remember_as(id, &pixels, true);
                }
            }
            self.current
                .fetch(&self.source, ordinal, stride, None, request)
        })();
        match result {
            Err(error) => {
                self.current = Reader::default();
                self.source.stop.check()?;
                if let Some(r) = request {
                    r.check()?;
                }
                Err(error)
            }
            Ok(frame) => {
                if !playing && let Some(cache) = &mut self.recent {
                    cache.remember_as(idx % g.total, &frame, pack);
                    self.source.stop.check()?;
                    if let Some(r) = request {
                        r.check()?;
                    }
                }
                if playing
                    && (262144..=33554432).contains(&g.bytes())
                    && let Some(pipe) = &mut self.current.pipe
                    && !pipe.ended
                    && pipe.position < self.source.spans.ordinal(g.total)
                {
                    pipe.stream.prefetch(
                        &self.source.pool,
                        (self.source.spans.ordinal(g.total) - pipe.position)
                            .div_ceil(pipe.stride as u64),
                    )
                }
                Ok(frame)
            }
        }
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        self.source.pool.close();
        self.retire();
        self.current.pipe.take();
        if let Some(handle) = self.draining.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.retiring.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod contracts {
    use super::*;
    #[test]
    fn no_partial_frame_is_published() {
        let mut target = [0; 8];
        let raw = [7; 8];
        assert!(read_frame(&raw[..], &mut target).unwrap());
        assert_eq!(target, raw);
        assert!(!read_frame(&raw[..0], &mut target).unwrap());
        for n in 1..8 {
            assert!(read_frame(&raw[..n], &mut target).is_err());
        }
    }
    #[test]
    fn exact_stride_and_boundaries() {
        let g = Grid::new(720, 720, 160, 30., 1., false, true).unwrap();
        let clip = Clip {
            input: 0.,
            out: 3.,
            speed: 7.9999999999,
        };
        assert_eq!(g.stride(clip, 60), 4);
        assert_eq!(
            g.stride(
                Clip {
                    speed: 7.999,
                    ..clip
                },
                60
            ),
            1
        );
        assert_eq!(g.index(clip, 3.), 89);
        assert_eq!(g.index(clip, 2.) % g.total, 0);
    }
}

#[cfg(test)]
#[path = "decoder_contracts.rs"]
mod prefetch_contracts;

#[cfg(test)]
#[path = "decoder_u055.rs"]
mod u055;
