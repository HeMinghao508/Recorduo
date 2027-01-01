use super::{
    Gpu, Runtime,
    sink::Sink,
    wgc::{Capture, FramePolicy},
};
use crate::{
    Result,
    device::Kind,
    files,
    microphone::Microphone,
    protocol::{Command, Request, Stage, Status},
    source::SystemDesktop,
    wasapi::{Stream, now},
    worker::Control,
};
use std::{
    collections::VecDeque,
    path::Path,
    time::{Duration, Instant},
};

/// Align loopback packet timestamps with the very same active intervals as
/// screen frames. Do not let the recorder idle or truncate when Windows sends
/// no packets during silence. Keep 100 ms of look-ahead for late packets.
#[derive(Default)]
struct Queue {
    // All offsets are stereo frames, never interleaved sample indices.
    base: i64,
    offset: i64,
    written: i64,
    data: VecDeque<i16>,
    // Sticky across pause and resume. The AAC track still owns its clock.
    disconnected: bool,
}
const LOOPBACK_HOLD: i64 = 4800;
const LOOPBACK_BLOCK: i64 = 960;
impl Queue {
    fn begin(&mut self, active: i64, wall: i64) {
        self.base = wall;
        self.offset = active;
        self.data.clear();
        self.written = active;
    }
    fn packet(&mut self, first: i64, pcm: &[i16]) -> Result<()> {
        let at = self.offset + first - self.base;
        let next = self.written + self.data.len() as i64 / 2;
        let missing = at - next;
        if missing > 96_000 {
            return Err("回环音频时间戳不连续".into());
        }
        let skip = if missing < 0 {
            (-missing as usize * 2).min(pcm.len())
        } else {
            0
        };
        if missing > 0 {
            self.data.resize(self.data.len() + missing as usize * 2, 0);
        }
        if self.data.len() + pcm.len() - skip > 48000 * 6 {
            return Err("回环音频积压过多".into());
        }
        self.data.extend(&pcm[skip..]);
        Ok(())
    }
    // A transport poll is typically 2 ms. Submit 20 ms blocks during live
    // recording to avoid a Media Foundation sample and buffer per poll.
    fn live(&mut self, at: i64, emit: impl FnMut(&[i16]) -> Result<()>) -> Result<()> {
        let blocks = (at - LOOPBACK_HOLD - self.written) / LOOPBACK_BLOCK;
        if blocks > 0 {
            self.flush(self.written + blocks * LOOPBACK_BLOCK, emit)?;
        }
        Ok(())
    }
    fn pending(&self, end: i64, wall: i64) -> bool {
        let deadline = self.base + (end - self.offset) + LOOPBACK_HOLD;
        !self.disconnected && wall < deadline && self.written + ((self.data.len() / 2) as i64) < end
    }
    fn flush(&mut self, end: i64, mut emit: impl FnMut(&[i16]) -> Result<()>) -> Result<()> {
        let mut chunk = [0i16; 4096];
        while self.written < end {
            let count = (end - self.written).min(2048) as usize;
            let samples = count * 2;
            let take = samples.min(self.data.len());
            let (a, b) = self.data.as_slices();
            let split = take.min(a.len());
            chunk[..split].copy_from_slice(&a[..split]);
            chunk[split..take].copy_from_slice(&b[..take - split]);
            chunk[take..samples].fill(0);
            emit(&chunk[..samples])?;
            self.data.drain(..take);
            self.written += count as i64;
        }
        Ok(())
    }
}
// Keep a single recording loop for live and generated inputs. The production
// worker still resolves and validates the source before this boundary.
pub(super) trait Packets {
    fn packet(&mut self) -> Result<Option<(i64, &[i16])>>;
}
impl Packets for std::cell::RefMut<'_, Stream> {
    fn packet(&mut self) -> Result<Option<(i64, &[i16])>> {
        Stream::packet(self)
    }
}
pub(super) trait Commands {
    #[cfg(test)]
    fn active_interval(&self, _wall: i64, _elapsed: i64) {}
    #[cfg(test)]
    fn observed(&self, _poll: u64, _slot: u64, _qpc: i64, _arrival: i64, _skipped: u32) {}
    fn next(&self, timeout: Duration) -> Result<Option<Command>>;
    fn stage(&self, stage: Stage) -> Result<()>;
    fn warning(&self, status: Status) -> Result<()> {
        Err(format!("Unexpected recording warning: {status:?}"))
    }
}
impl Commands for Control {
    fn next(&self, timeout: Duration) -> Result<Option<Command>> {
        Control::next(self, timeout)
    }
    fn stage(&self, stage: Stage) -> Result<()> {
        Control::stage(self, stage)
    }
    fn warning(&self, status: Status) -> Result<()> {
        self.send(status)
    }
}
fn drain(
    input: &mut impl Packets,
    queue: &mut Queue,
    active: bool,
    on_disconnect: impl FnOnce(String) -> Result<()>,
) -> Result<()> {
    if queue.disconnected {
        return Ok(());
    }
    for _ in 0..128 {
        let (first, pcm) = match input.packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => {
                // Only endpoint read errors can fall back to silence. Queue
                // invariants, encoder errors and broken IPC stay fatal.
                queue.disconnected = true;
                return on_disconnect(e);
            }
        };
        if active {
            queue.packet(first, pcm)?;
        }
    }
    Ok(())
}
// WGC completion time can trail the actual sample by several refreshes.
// Retain the last texture and at most one incoming texture while the encoder
// catches up. The live replacement window remains one or two CFR slots.
const LIVE_BATCH: u64 = 4;
// WGC can deliver a surface ahead of its compositor timestamp. Allow up
// to one 30 Hz refresh, but never advance the writer using that timestamp.
const PRESENT_LEAD: i64 = 48_000 / 30;
struct Cadence<T> {
    latest: T,
    incoming: Option<(u64, T)>,
    latest_qpc: i64,
    previous: Option<(i64, u64)>,
    fps: u32,
    polled: u64,
    written: u64,
    #[cfg(test)]
    latest_slot: u64,
}
impl<T> Cadence<T> {
    fn new(latest: T, fps: u32) -> Self {
        Self {
            latest,
            incoming: None,
            latest_qpc: -1,
            previous: None,
            fps,
            polled: 0,
            written: 0,
            #[cfg(test)]
            latest_slot: 0,
        }
    }
    fn slot(&self, at: i64) -> u64 {
        let scaled = at as i128 * self.fps as i128;
        // A near-periodic source can straddle successive half-slot cuts.
        // Prefer the adjacent slot only for consecutive single-frame steps.
        // Bound the phase against absolute QPC so drift and real gaps remain.
        if self.fps >= 60 && let Some((previous, slot)) = self.previous {
            let period = (at - previous) as i128 * self.fps as i128;
            let next = slot + 1;
            if (28_000..=68_000).contains(&period)
                && (next as i128 * 48_000 - scaled).abs() <= 42_000
            {
                return next;
            }
        }
        ((scaled + 24_000) / 48_000) as u64
    }
    fn sample_time(&mut self, start: i64, elapsed: i64, wall: i64, qpc: i64) -> Option<i64> {
        // A paused lease can arrive even after the first valid resumed texture.
        if qpc < start || qpc > wall.saturating_add(PRESENT_LEAD) || qpc <= self.latest_qpc {
            return None;
        }
        self.latest_qpc = qpc;
        let at = elapsed + (qpc - start);
        if let Some((_, prev)) = self.previous && self.slot(at) <= prev {
            // A faster source has already supplied this output slot. Observe
            // its actual spacing but avoid another full texture allocation.
            self.previous = Some((at, prev));
            return None;
        }
        Some(at)
    }
    #[cfg(test)]
    fn sample(
        &mut self,
        start: i64,
        elapsed: i64,
        wall: i64,
        qpc: i64,
        frame: T,
    ) -> Option<(i64, T)> {
        self.sample_time(start, elapsed, wall, qpc).map(|at| (at, frame))
    }
    fn emit_to(&mut self, end: u64, mut emit: impl FnMut(&T) -> Result<()>) -> Result<()> {
        while self.written < end {
            emit(&self.latest)?;
            self.written += 1;
        }
        Ok(())
    }
    fn due(&self, active: i64) -> Result<u64> {
        // Only the transport clock determines the horizon, never a WGC lease.
        // Match the loopback discontinuity bound. A suspend or a stalled
        // encoder must not turn finalization into hours of synthetic frames.
        let n = (active.max(0) as u128 * self.fps as u128 / 48_000) as u64 + 1;
        if n.saturating_sub(self.polled) > 2 * self.fps as u64 + 1 {
            return Err("录制时钟不连续或视频编码积压超过两秒".into());
        }
        Ok(n)
    }
    fn write_slots(
        &mut self,
        end: u64,
        hold: u64,
        mut emit: impl FnMut(&T) -> Result<()>,
    ) -> Result<()> {
        if let Some((slot, _)) = &self.incoming {
            let slot = *slot;
            self.emit_to(slot.min(end), &mut emit)?;
            if slot <= end {
                self.latest = self.incoming.take().unwrap().1;
            }
        }
        // Slot zero is submitted immediately, even with a live hold.
        let retain = hold.min(end.saturating_sub(1));
        self.emit_to(end - retain, emit)?;
        self.polled = end;
        Ok(())
    }
    fn advance(
        &mut self,
        active: i64,
        sample: Option<(i64, T)>,
        emit: impl FnMut(&T) -> Result<()>,
    ) -> Result<bool> {
        let due = self.due(active)?;
        if let Some((at, texture)) =
            sample.filter(|(t, _)| (0..=active.saturating_add(PRESENT_LEAD)).contains(t))
        {
            debug_assert!(self.incoming.is_none());
            let slot = self.slot(at);
            self.previous = Some((at, slot));
            #[cfg(test)]
            {
                self.latest_slot = self.written.max(slot);
            }
            self.incoming = Some((slot, texture));
        }
        let mut end = due.min(self.polled + LIVE_BATCH);
        // Other real frames may still be waiting in the WGC pool. Do not
        // fill over their slots before the next chronological dequeue.
        if let Some((slot, _)) = self.incoming.as_ref() {
            end = end.min(self.polled.max(slot + 1));
        }
        let hold = if self.fps > 30 { 2 } else { 1 };
        self.write_slots(end, hold, emit)?;
        Ok(end < due)
    }
    fn finish_interval(&mut self, active: i64, emit: impl FnMut(&T) -> Result<()>) -> Result<()> {
        // Frame starts belong to [0, active). At an exact boundary, exclude
        // the endpoint. Using cumulative time avoids rounding at every resume.
        let exact = (active.max(0) as u128 * self.fps as u128).is_multiple_of(48_000);
        let end = self.due(active)? - u64::from(exact);
        self.write_slots(end.max(self.written), 0, emit)?;
        self.previous = None;
        self.incoming = None;
        Ok(())
    }
}
pub(super) fn main_loop(
    fps: u32,
    ctl: &impl Commands,
    gpu: &Gpu,
    capture: &mut Capture,
    sink: &mut Sink,
    mut speakers: Option<impl Packets>,
    mic: Option<&Microphone>,
) -> Result<()> {
    let err = |e: windows::core::Error| e.to_string();
    capture.start().map_err(err)?;
    let startup = Instant::now();
    let latest = loop {
        if let Some(tex) = capture.latest(gpu).map_err(err)? {
            break tex;
        }
        if startup.elapsed() >= Duration::from_secs(11) {
            return Err("未收到首个屏幕帧".into());
        }
        if let Some(Command::Stop) = ctl.next(Duration::from_millis(2))? {
            return Err("录制已取消".into());
        }
    };
    let mut queue = Queue::default();
    if let Some(input) = &mut speakers {
        drain(input, &mut queue, false, Err)?;
    }
    let edge = |running| mic.map_or_else(|| Ok(now()), |m| m.running_edge(running));
    let mut start = edge(true)?;
    let mut elapsed = 0i64;
    let mut active = true;
    queue.begin(0, start);
    #[cfg(test)]
    ctl.active_interval(start, 0);
    ctl.stage(Stage::Recording)?;
    let speaker_error = |e| ctl.warning(Status::SpeakersError(e));
    let mut mic_warned = false;
    let mut video = Cadence::new(latest, fps);
    let write_frame =
        |sink: &mut Sink, frame: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D| {
            sink.frame(frame).map_err(err)
        };
    let outcome = loop {
        if !mic_warned && mic.is_some_and(Microphone::interrupted) {
            ctl.warning(Status::MicError("麦克风录制中断".into()))?;
            mic_warned = true;
        }
        let wall = now();
        let at = elapsed + if active { (wall - start).max(0) } else { 0 };
        let due = active && video.polled < video.due(at)?;
        if let Some(input) = &mut speakers {
            // The last packet of an active interval can arrive just after
            // Pause. Keep polling commands while that packet is in flight.
            let keep = active || queue.written < elapsed;
            drain(input, &mut queue, keep, speaker_error)?;
            if active {
                queue.live(at, |data| sink.pcm(data).map_err(err))?;
            } else if queue.written < elapsed && !queue.pending(elapsed, wall) {
                queue.flush(elapsed, |data| sink.pcm(data).map_err(err))?;
            }
        }
        let mut catching_up = false;
        // Poll between CFR ticks too. A single 60 Hz interval may contain
        // two actual presentations or none, even for a steady 60 Hz source.
        let sample = if active && video.polled != 0 && video.incoming.is_none() {
            let mut choose = |qpc| video.sample_time(start, elapsed, now(), qpc);
            match capture.poll(gpu, FramePolicy::Ordered(&mut choose)) {
                Ok(frame) => frame,
                Err(e) => break Err(err(e)),
            }
        } else {
            None
        };
        if due || sample.is_some() {
            let arrival = elapsed + (now() - start).max(0);
            #[cfg(test)]
            let observed = sample.as_ref().map(|(t, _)| (*t, arrival));
            let dequeued = sample.is_some();
            catching_up = video.advance(arrival, sample, |frame| write_frame(sink, frame))?
                || dequeued;
            #[cfg(test)]
            if let Some((t, arrival)) = observed {
                ctl.observed(
                    video.due(arrival)? - 1,
                    video.latest_slot,
                    t,
                    arrival,
                    capture.skipped,
                );
            }
        } else if !active {
            // Keep the pre-pause frame until a post-resume sample is available.
            if let Err(e) = capture.poll(gpu, FramePolicy::Paused) {
                break Err(err(e));
            }
        }
        let wait = if catching_up {
            // Poll commands between small write batches without delaying recovery.
            Duration::ZERO
        } else if active {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(20)
        };
        let Some(command) = ctl.next(wait)? else {
            continue;
        };
        match command {
            Command::Pause if active => {
                elapsed += (edge(false)? - start).max(0);
                active = false;
                ctl.stage(Stage::Paused)?;
                video.finish_interval(elapsed, |frame| write_frame(sink, frame))?;
            }
            Command::Resume if !active => {
                if let Some(input) = &mut speakers {
                    let keep = queue.written < elapsed;
                    drain(input, &mut queue, keep, speaker_error)?;
                    queue.flush(elapsed, |data| sink.pcm(data).map_err(err))?;
                }
                start = edge(true)?;
                active = true;
                queue.begin(elapsed, start);
                #[cfg(test)]
                ctl.active_interval(start, elapsed);
                ctl.stage(Stage::Recording)?;
            }
            Command::Stop => break Ok(()),
            _ => {}
        }
    };
    // Closing the captured window still leaves valid PCM in the 100 ms
    // lookahead queue. Freeze all clocks together and flush before reporting
    // the error so recovery retains both tracks through the last frame.
    let end = mic.map_or_else(|| Ok(now()), Microphone::stop_edge)?;
    if active {
        elapsed += (end - start).max(0);
    }
    ctl.stage(Stage::Finalizing)?;
    video.finish_interval(elapsed, |frame| write_frame(sink, frame))?;
    if let Some(input) = &mut speakers {
        while queue.written < elapsed {
            drain(input, &mut queue, true, speaker_error)?;
            if !queue.pending(elapsed, now()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        queue.flush(elapsed, |data| sink.pcm(data).map_err(err))?;
    }
    outcome
}
#[cfg(feature = "generated-audio")]
pub(super) mod generated;

/// Only called by the verified worker process, never in a device-free test.
pub fn record(req: Request, ctl: &Control, ffmpeg: &Path) -> Result<()> {
    record_with(req, ctl, |req| {
        let speakers = req
            .speakers
            .as_deref()
            .map(|id| Stream::open(Kind::Speakers, id).map(|stream| ctl.retain_loopback(stream)))
            .transpose()?;
        let mic = req
            .microphone
            .clone()
            .map(|id| Microphone::start(ffmpeg.to_owned(), id, files::stage(&req.path, req.take)))
            .transpose()?;
        Ok((speakers, mic))
    })
}

// Display, region and window share clocks, sink and publication. Validate
// the selected source before opening any audio devices.
fn record_with<P: Packets>(
    req: Request,
    ctl: &Control,
    open: impl FnOnce(&Request) -> Result<(Option<P>, Option<Microphone>)>,
) -> Result<()> {
    let _rt = Runtime::init().map_err(|e| e.to_string())?;
    let target = req.resolve(&SystemDesktop)?;
    let gpu = Gpu::create().map_err(|e| e.to_string())?;
    let mut capture = Capture::open(&gpu, &target, req.fps).map_err(|e| e.to_string())?;
    let (speakers, mic) = open(&req)?;
    if let Some(m) = &mic {
        m.wait_ready()?;
    }
    let mut sink = Sink::new(
        &gpu,
        &req.path,
        capture.width,
        capture.height,
        req.fps,
        speakers.is_some(),
    )
    .map_err(|e| e.to_string())?;
    let result = main_loop(
        req.fps,
        ctl,
        &gpu,
        &mut capture,
        &mut sink,
        speakers,
        mic.as_ref(),
    );
    if let Some(m) = &mic {
        let _ = m.stop();
    }
    drop(capture);
    let saved = sink.finish().map_err(|e| e.to_string());
    if let Some(m) = mic {
        match m.finish() {
            Ok(warning) => {
                ctl.send(Status::MicSaved)?;
                if let Some(msg) = warning {
                    ctl.send(Status::MicError(msg))?;
                }
            }
            Err(e) => ctl.send(Status::MicError(e))?,
        }
    }
    result?;
    saved
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_qpc_replaces_pending_slots_and_stops_at_pause() {
        for fps in [24, 30, 60, 120] {
            let step = 48_000 / fps as i64;
            let mut c = Cadence::new(0, fps);
            let mut result = vec![];
            let mut write = |&v: &i32| {
                result.push(v);
                Ok(())
            };
            for i in 0..10 {
                let sample = match i {
                    3 => Some((2 * step, 1)),
                    7 => Some((7 * step, 2)),
                    _ => None,
                };
                c.advance(i * step, sample, &mut write).unwrap();
                assert!(c.polled - c.written <= 2);
            }
            c.finish_interval(10 * step, &mut write).unwrap();
            c.finish_interval(10 * step, &mut write).unwrap();
            c.advance(10 * step, Some((9 * step, 3)), &mut write)
                .unwrap();
            c.finish_interval(11 * step, &mut write).unwrap();
            assert_eq!(result, [0, 0, 1, 1, 1, 1, 1, 2, 2, 2, 3]);
        }
        let mut video = Cadence::new(0, 60);
        let mut out = vec![];
        for i in 0..7 {
            let frame = if i == 4 { Some((1600, 1)) } else { None };
            video
                .advance(i * 800, frame, |&v| {
                    out.push(v);
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(out, [0, 0, 1, 1, 1]);
    }
    #[test]
    fn capture_qpc_preserves_ordered_bursts_across_half_frame_jitter() {
        let mut c = Cadence::new(0i64, 60);
        let mut out = Vec::new();
        let mut emit = |&id: &i64| {
            out.push(id);
            Ok(())
        };
        c.advance(0, None, &mut emit).unwrap();
        // A 60 Hz source on a 180 Hz compositor. Two samples can cross
        // opposite sides of a rounding boundary and arrive in the same poll.
        for start in (1..=600).step_by(3) {
            let wall = (start + 3) * 800;
            for id in start..start + 3 {
                let jitter = match id % 31 {
                    9 => -267,
                    21 => 267,
                    _ if id % 2 == 0 => 1,
                    _ => -1,
                };
                let qpc = id * 800 + 400 + jitter;
                let sample = c.sample(0, 0, wall, qpc, id);
                assert!(sample.is_some());
                c.advance(wall, sample, &mut emit).unwrap();
                assert_eq!(c.latest_slot, id as u64);
                assert!((c.latest_slot as i64 * 800 - qpc).abs() <= 700);
            }
            c.advance(wall, None, &mut emit).unwrap();
        }
        c.finish_interval(601 * 800, &mut emit).unwrap();
        assert_eq!(out, (0..=600).collect::<Vec<_>>());
    }

    #[test]
    fn capture_qpc_filters_high_refresh_before_copy_and_preserves_real_gaps() {
        let mut c = Cadence::new(0i64, 60);
        let mut out = Vec::new();
        let mut emit = |&id: &i64| {
            out.push(id);
            Ok(())
        };
        c.advance(0, None, &mut emit).unwrap();
        let mut copies = 0;
        for id in 1..=90 {
            let qpc = 800 + ((id - 1) * 800 + 1) / 3;
            if let Some(at) = c.sample_time(0, 0, qpc, qpc) {
                copies += 1;
                c.advance(qpc, Some((at, id)), &mut emit).unwrap();
            }
        }
        assert_eq!(copies, 31);
        let later = c.sample(0, 0, 41 * 800, 41 * 800, 99);
        c.advance(41 * 800, later, &mut emit).unwrap();
        assert_eq!(c.latest_slot, 41);
        c.finish_interval(42 * 800, &mut emit).unwrap();
        assert_eq!(out.len(), 42);
        assert!(out[..32].windows(2).all(|w| w[0] < w[1]));
        assert_eq!(&out[31..41], &[90; 10]);
        assert_eq!(out[41], 99);
    }

    #[test]
    fn capture_qpc_rounds_subframe_edges_without_a_fixed_phase_shift() {
        // A new texture arrives within one frame of its WGC timestamp.
        // Exercise every fractional position of that frame on the 48 kHz clock.
        for fps in [24, 30, 60, 120] {
            let step = 48_000 / fps as i64;
            for behind in 0..=step {
                let sample = 7 * step - behind;
                let mut video = Cadence::new(false, fps);
                let mut output = Vec::with_capacity(8);
                let mut write = |&value: &bool| {
                    output.push(value);
                    Ok(())
                };
                for poll in 0..8 {
                    video
                        .advance(
                            poll * step,
                            (poll == 7).then_some((sample, true)),
                            &mut write,
                        )
                        .unwrap();
                }
                video.finish_interval(8 * step, &mut write).unwrap();
                let slot = output.iter().position(|&value| value).unwrap();
                assert_eq!(output.len(), 8);
                assert_eq!(slot, video.latest_slot as usize);
                assert!(output[slot..].iter().all(|&value| value));
                let error = slot as i64 * step - sample;
                assert!((-step / 2 < error) && (error <= step / 2));
            }
        }
    }
    #[test]
    fn long_clock_video_and_stereo_reject_reordered_and_paused_samples() {
        const DAY: i64 = 86_400 * 48_000;
        // Seed the counters directly. This exercises long-running absolute
        // arithmetic, including a CFR slot beyond u32 at 120 Hz.
        let elapsed = 500 * DAY;
        let start = 600 * DAY;
        for fps in [24, 29, 30, 59, 60, 120] {
            let mut video = Cadence::new(0, fps);
            let base = elapsed as u64 * fps as u64 / 48_000;
            video.polled = base;
            video.written = base;
            let tick = |i: i64| (i * 48_000 + fps as i64 / 2) / fps as i64;
            let mut out = vec![];
            let mut emit = |&v: &i64| {
                out.push(v);
                Ok(())
            };
            for i in 0..12 {
                let resume = if i < 6 { start } else { start + DAY + tick(6) };
                let active = if i < 6 { elapsed } else { elapsed + tick(6) };
                let qpc = resume + tick(i) - (active - elapsed);
                let wall = qpc + 1;
                let sample = video.sample(resume, active, wall, qpc, i);
                assert_eq!(sample, Some((elapsed + tick(i), i)));
                assert!(video.sample(resume, active, wall, resume - 1, -1).is_none());
                assert!(video.sample(resume, active, wall, qpc, -2).is_none());
                assert!(video.sample(resume, active, wall, qpc - 1, -3).is_none());
                video
                    .advance(elapsed + tick(i) + 1, sample, &mut emit)
                    .unwrap();
                assert_eq!(video.latest_slot, base + i as u64);
                if i == 5 {
                    video
                        .finish_interval(elapsed + 6 * 48_000 / fps as i64, &mut emit)
                        .unwrap();
                }
            }
            video
                .finish_interval(elapsed + 12 * 48_000 / fps as i64, &mut emit)
                .unwrap();
            assert_eq!(out, (0..12).collect::<Vec<_>>());
        }
        let mut audio = Queue::default();
        let mut out = vec![];
        audio.begin(elapsed, start);
        audio.packet(start, &[1, -1, 2, -2]).unwrap();
        audio.packet(start + 4, &[3, -3]).unwrap();
        audio.packet(start + 1, &[9, -9]).unwrap();
        audio
            .flush(elapsed + 5, |pcm| {
                out.extend_from_slice(pcm);
                Ok(())
            })
            .unwrap();
        audio.begin(elapsed + 5, start + DAY);
        audio.packet(start + DAY - 1, &[8, -8, 4, -4]).unwrap();
        audio
            .flush(elapsed + 6, |pcm| {
                out.extend_from_slice(pcm);
                Ok(())
            })
            .unwrap();
        assert_eq!(out, [1, -1, 2, -2, 0, 0, 0, 0, 3, -3, 4, -4]);
    }

    #[test]
    fn cfr_writer_lag_keeps_capture_time_and_fills_pause_and_stop_tails() {
        let mut c = Cadence::new(0, 60);
        let mut out = vec![];
        let mut write = |&v: &i32| {
            out.push(v);
            Ok(())
        };
        c.advance(0, None, &mut write).unwrap();
        c.advance(800, None, &mut write).unwrap();
        // The next poll arrives at active slot 8 after an encoder stall. The
        // new image was captured at 7, not 2. Pause at the end of slot 9.
        assert!(c.advance(8 * 800, Some((7 * 800, 1)), &mut write).unwrap());
        assert_eq!(c.polled, 2 + LIVE_BATCH);
        assert_eq!(c.incoming, Some((7, 1)));
        c.finish_interval(10 * 800, &mut write).unwrap();
        assert_eq!(c.written, 10);
        assert!(c.incoming.is_none());
        // Stop 2.25 frames after resuming. The paused duration adds no slots.
        c.advance(10 * 800, Some((10 * 800, 2)), &mut write)
            .unwrap();
        c.finish_interval(12 * 800 + 200, &mut write).unwrap();
        assert_eq!(out, [0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn wgc_early_surface_preserves_flash_with_no_extra_cfr_slots() {
        // Real WGC trace had a 2.0625 ms presentation lead (99 samples).
        let mut c = Cadence::new(0, 60);
        let mut out = vec![];
        let mut write = |&v: &i32| {
            out.push(v);
            Ok(())
        };
        c.advance(0, None, &mut write).unwrap();
        let qpc = 800 + 99;
        let early = c.sample(0, 0, 800, qpc, 1);
        assert_eq!(early, Some((qpc, 1)));
        assert_eq!(c.sample(0, 0, 801, qpc, 2), None);
        c.advance(800, early, &mut write).unwrap();
        let next = c.sample(0, 0, 1600, 1600 + PRESENT_LEAD, 3);
        c.advance(1600, next, &mut write).unwrap();
        c.finish_interval(2400, &mut write).unwrap();
        assert_eq!(out, [0, 1, 1]);
    }

    #[test]
    fn cfr_writer_lag_bounds_each_batch_and_rejects_future_or_excessive_jumps() {
        let mut c = Cadence::new(0, 60);
        let mut out = vec![];
        let mut write = |&v: &i32| {
            out.push(v);
            Ok(())
        };
        c.advance(0, None, &mut write).unwrap();
        assert!(c.sample(100, 0, 900, i64::MAX, 99).is_none());
        let sample = c.sample(100, 0, 100 + 18 * 800, 100 + 15 * 800, 1);
        assert_eq!(sample, Some((15 * 800, 1)));
        let mut more = c.advance(18 * 800, sample, &mut write).unwrap();
        let mut batches = 1;
        while more {
            let before = c.written;
            more = c.advance(18 * 800, None, &mut write).unwrap();
            assert!(c.written - before <= LIVE_BATCH + 2);
            assert!(c.polled - c.written <= 2);
            batches += 1;
            assert!(batches <= 5);
        }
        assert_eq!(batches, 5);
        assert!(c.incoming.is_none());
        c.finish_interval(19 * 800, &mut write).unwrap();
        assert!(c.advance(i64::MAX, None, &mut write).is_err());
        assert!(c.finish_interval(i64::MAX, &mut write).is_err());
        assert_eq!(c.written, 19);
        assert_eq!(out[..15], [0; 15]);
        assert_eq!(out[15..], [1; 4]);
    }

    #[test]
    fn cfr_writer_lag_half_open_fractional_tails_never_accumulate_rounding() {
        for fps in [24, 29, 30, 59, 60, 120] {
            let mut c = Cadence::new(0, fps);
            let mut count = 0;
            for active in (1..=96_000i64).step_by(97).chain([96_000]) {
                c.finish_interval(active, |_| {
                    count += 1;
                    Ok(())
                })
                .unwrap();
                let expected = (active as u64 * fps as u64).div_ceil(48_000);
                assert_eq!(count, expected);
                assert_eq!((c.polled, c.written), (expected, expected));
            }
            assert_eq!(count, 2 * fps as u64);
        }
    }

    #[test]
    fn loopback_disconnect_keeps_buffer_and_clock_across_pause_with_one_warning() {
        struct Unplug(usize);
        impl Packets for Unplug {
            fn packet(&mut self) -> Result<Option<(i64, &[i16])>> {
                self.0 += 1;
                match self.0 {
                    1 => Ok(None),
                    2 => Ok(Some((100_000, &[7, -7, 8, -8]))),
                    3 => Err("endpoint invalidated".into()),
                    _ => panic!("retried disconnected input"),
                }
            }
        }
        let mut input = Unplug(0);
        let mut q = Queue::default();
        drain(&mut input, &mut q, false, Err).unwrap();
        q.begin(0, 100_000);
        let mut warnings = vec![];
        let mut notify = |e| {
            warnings.push(Status::SpeakersError(e));
            Ok(())
        };
        drain(&mut input, &mut q, true, &mut notify).unwrap();
        assert!(!q.pending(3000, 103_000));
        let mut out = vec![];
        let mut emit = |pcm: &[i16]| {
            out.extend_from_slice(pcm);
            Ok(())
        };
        q.live(LOOPBACK_HOLD + LOOPBACK_BLOCK, &mut emit).unwrap();
        assert_eq!(q.written, LOOPBACK_BLOCK);
        q.flush(6000, &mut emit).unwrap();
        drain(&mut input, &mut q, false, &mut notify).unwrap();
        q.begin(6000, 580_000);
        drain(&mut input, &mut q, true, &mut notify).unwrap();
        assert!(!q.pending(6032, 580_032));
        q.flush(6032, &mut emit).unwrap();
        assert_eq!(q.written, 6032);
        assert_eq!(out.len(), 6032 * 2);
        assert_eq!(out[..4], [7, -7, 8, -8]);
        assert!(out[4..].iter().all(|&x| x == 0));
        assert_eq!(warnings, [Status::SpeakersError("endpoint invalidated".into())]);
        assert_eq!(input.0, 3);
    }

    #[test]
    fn loopback_startup_queue_ipc_and_sink_failures_stay_fatal() {
        struct Source(Option<i64>);
        impl Packets for Source {
            fn packet(&mut self) -> Result<Option<(i64, &[i16])>> {
                match self.0.take() {
                    Some(t) => Ok(Some((t, &[7, -7]))),
                    None => Err("device".into()),
                }
            }
        }
        let mut startup = Queue::default();
        assert_eq!(drain(&mut Source(None), &mut startup, false, Err).unwrap_err(), "device");
        let mut q = Queue::default();
        q.begin(0, 1000);
        let bad_clock = drain(&mut Source(Some(97_001)), &mut q, true, |_| panic!());
        assert_eq!(bad_clock.unwrap_err(), "回环音频时间戳不连续");
        assert!(!q.disconnected);
        let ipc = drain(&mut Source(Some(1000)), &mut q, true, |_| Err("ipc".into()));
        assert_eq!(ipc.unwrap_err(), "ipc");
        assert!(q.disconnected);
        let write = q.flush(20, |_| Err("disk".into()));
        assert_eq!(write.unwrap_err(), "disk");
        assert_eq!(q.written, 0);
        assert_eq!(q.data.len(), 2);
    }

    #[test]
    fn loopback_batches_live_pcm_waits_for_boundary_packet_and_cuts_pause() {
        let mut q = Queue::default();
        let mut out = vec![];
        let mut calls = 0;
        let mut emit = |pcm: &[i16]| {
            calls += 1;
            out.extend_from_slice(pcm);
            Ok(())
        };
        q.begin(0, 100_000);
        let signal: Vec<i16> = (0..48_000).flat_map(|i| [i as i16, !i as i16]).collect();
        for i in 0..500 {
            q.packet(
                100_000 + i * 96,
                &signal[i as usize * 192..(i as usize + 1) * 192],
            )
            .unwrap();
            q.live((i + 1) * 96, &mut emit).unwrap();
        }
        assert_eq!(q.written, 43_200);
        let pause = 48_003;
        assert!(q.pending(pause, 148_006));
        q.packet(148_000, &[12, -12, 13, -13, 14, -14, 99, 99])
            .unwrap();
        assert!(!q.pending(pause, 148_007));
        q.flush(pause, &mut emit).unwrap();
        q.begin(pause, 220_000);
        assert!(q.pending(pause + 2, 220_002));
        assert!(!q.pending(pause + 2, 220_002 + LOOPBACK_HOLD));
        q.flush(pause + 2, &mut emit).unwrap();
        assert_eq!(calls, 45 + 3 + 1);
        assert_eq!(&out[..signal.len()], &signal);
        assert_eq!(
            &out[signal.len()..],
            &[12, -12, 13, -13, 14, -14, 0, 0, 0, 0]
        );
    }

    #[test]
    fn gaps_overlap_pause_and_resume() {
        let mut q = Queue::default();
        let mut out = vec![];
        let mut emit = |x: &[i16]| {
            out.extend_from_slice(x);
            Ok(())
        };
        q.begin(0, 1000);
        q.packet(998, &[9, 9, 9, 9, 1, 2, 3, 4]).unwrap();
        q.packet(1001, &[8, 8, 5, 6]).unwrap();
        q.packet(1004, &[7, 8, 9, 9]).unwrap();
        q.flush(5, &mut emit).unwrap();
        q.begin(5, 12345);
        q.packet(12345, &[10, 11]).unwrap();
        q.flush(8, &mut emit).unwrap();
        assert_eq!(out, [1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 10, 11, 0, 0, 0, 0]);
    }
}
