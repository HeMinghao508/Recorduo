//! Asynchronous, snapshot-based desktop playback. Only the producer owns the
//! FFmpeg input pipes. The waveOut worker owns all device handles and buffers.
#[cfg(windows)]
mod output;
mod ring;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod timing;

use mio_audio::{
    AudioRuntime, Cancel, MixMode, Mixer, Stereo,
    playback::{Monitor, PlaybackClock},
};
use mio_core::model::Model;
use mio_pointer::PointerTrack;
use ring::{Reader, Ring};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

type Result<T> = std::result::Result<T, String>;
const BLOCK: usize = 1920;
const DEVICE_BUFFERS: usize = 3;
const CAPACITY: usize = DEVICE_BUFFERS * 2;
// Use PlaybackClock's 100 ns ticks. Allow the full device queue to drain
// before counting a cold-start or steady-state clock timeout.
const QUEUE_TICKS: i64 = (BLOCK * DEVICE_BUFFERS) as i64 * 10_000_000 / mio_audio::RATE;

struct Shared {
    clock: Mutex<PlaybackClock>,
    opened: Instant,
    cancel: Cancel,
    ring: Ring,
    stopping: AtomicBool,
    peak: AtomicU32,
    gain: AtomicU32,
    error: Mutex<Option<String>>,
}
impl Shared {
    fn new(start: f64, end: f64, volume: f32) -> Self {
        Self {
            clock: Mutex::new(PlaybackClock::new(start, end, 0)),
            opened: Instant::now(),
            cancel: Cancel::default(),
            ring: Ring::new(),
            stopping: AtomicBool::new(false),
            peak: AtomicU32::new(0),
            gain: AtomicU32::new(volume.clamp(0., 1.).to_bits()),
            error: Mutex::new(None),
        }
    }
    fn now(&self) -> i64 {
        (self.opened.elapsed().as_nanos() / 100) as i64
    }
    fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Acquire))
    }
    fn stopped(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }
    fn interrupt(&self) {
        self.ring.stop();
        self.cancel.cancel();
    }
    fn unavailable(&self) {
        self.clock.lock().unwrap().unavailable();
        self.peak.store(0, Ordering::Release);
    }
}
pub struct Playback {
    state: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}
impl Playback {
    #[cfg(windows)]
    pub fn start(
        runtime: AudioRuntime,
        model: Arc<Model>,
        pointer: Arc<PointerTrack>,
        time: f64,
        volume: f32,
    ) -> Result<Self> {
        Self::spawn(runtime, model, pointer, time, volume, output::WaveOut::open)
    }
    fn spawn<D: Device>(
        runtime: AudioRuntime,
        model: Arc<Model>,
        pointer: Arc<PointerTrack>,
        time: f64,
        volume: f32,
        open: impl FnOnce() -> Result<D> + Send + 'static,
    ) -> Result<Self> {
        let end = model.timeline.duration();
        if !time.is_finite() || !volume.is_finite() {
            return Err("播放时间或音量无效".into());
        }
        let start = time.clamp(0., end);
        let state = Arc::new(Shared::new(start, end, volume));
        let audio = state.clone();
        let worker = thread::Builder::new()
            .name("mio-playback".into())
            .spawn(move || {
                let result = (|| {
                    let mix = Mixer::new(
                        &runtime,
                        &model,
                        &pointer,
                        start,
                        MixMode::Playback,
                        audio.cancel.clone(),
                    )?;
                    if !mix.has_audio() || audio.stopped() {
                        return Ok(());
                    }
                    listen(&audio, mix, open)
                })();
                audio.unavailable();
                if let Err(error) = result
                    && !audio.stopped()
                {
                    *audio.error.lock().unwrap() = Some(error);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            state,
            worker: Some(worker),
        })
    }
    pub fn time(&self) -> Option<f64> {
        if self.state.stopped() {
            return None;
        }
        self.state.clock.lock().unwrap().time(self.state.now())
    }
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.state.peak.load(Ordering::Acquire)) * self.state.gain()
    }
    pub fn error(&self) -> Option<String> {
        self.state.error.lock().unwrap().clone()
    }
    pub fn set_gain(&self, volume: f32) {
        if volume.is_finite() {
            self.state
                .gain
                .store(volume.clamp(0., 1.).to_bits(), Ordering::Release);
        }
    }
    pub fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.state.stopping.store(true, Ordering::Release);
            self.state.interrupt();
            if worker.join().is_err() {
                *self.state.error.lock().unwrap() = Some("音频播放线程异常".into());
            }
            self.state.unavailable();
        }
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Device remains on its owner thread, including the stop/reset path.
trait Device {
    fn available(&mut self, slot: usize) -> Result<bool>;
    fn position(&mut self) -> Option<u32>;
    fn submit(&mut self, slot: usize, samples: &[Stereo]) -> Result<()>;
    fn wait(&mut self) -> Result<()>;
}

struct Interrupt<'a>(&'a Shared);
impl Drop for Interrupt<'_> {
    fn drop(&mut self) {
        self.0.interrupt();
    }
}

fn listen<D: Device>(
    shared: &Shared,
    mut mix: Mixer,
    open: impl FnOnce() -> Result<D>,
) -> Result<()> {
    thread::scope(|scope| {
        let producer = thread::Builder::new()
            .name("mio-audio-preroll".into())
            .spawn_scoped(scope, move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    shared.ring.produce(|data| {
                        let n = mix.read(data)?;
                        Ok((n, mix.peak()))
                    })
                }))
                .unwrap_or_else(|_| Err("音频解码线程异常".into()));
                shared.ring.finish(result);
            })
            .map_err(|e| e.to_string())?;
        // On an endpoint error, interrupt pipe reads before resetting the
        // device. Declaration order also preserves this on unwinding.
        let mut device = None;
        let guard = Interrupt(shared);
        let result = (|| {
            if !shared.ring.prime()? || shared.stopped() {
                return Ok(());
            }
            play(shared, device.insert(open()?), || shared.now())
        })();
        drop(guard);
        drop(device);
        producer.join().map_err(|_| "音频预读线程异常")?;
        result
    })
}

fn play(shared: &Shared, device: &mut impl Device, now: impl Fn() -> i64) -> Result<()> {
    let mut reader = Reader::new(&shared.ring);
    let mut monitor = Monitor::new(shared.gain());
    let mut frames = vec![[0.; 2]; BLOCK];
    let mut eof = false;
    let mut slot = 0;
    let mut queued = 0;
    let mut clock = true;
    let mut first_return = true;
    let mut waiting_since = None;
    while !shared.stopped() {
        if queued == DEVICE_BUFFERS || eof {
            if queued == 0 {
                break;
            }
            let oldest = (slot + DEVICE_BUFFERS - queued) % DEVICE_BUFFERS;
            if !device.available(oldest)? {
                if shared.stopped() {
                    break;
                }
                // Count only continuous failure to return this same header.
                // Decoder priming, open and refill times are outside the wait.
                let at = now();
                let since = *waiting_since.get_or_insert(at);
                let grace = if first_return { 20_000_000 } else { 3_500_000 };
                if at.saturating_sub(since) > QUEUE_TICKS + grace {
                    return Err("音频设备未按时归还播放缓冲区".into());
                }
                device.wait()?;
                continue;
            }
            waiting_since = None;
            first_return = false;
            queued -= 1;
            if eof {
                continue;
            }
        }
        let n = reader.read(&mut frames)?;
        if n == 0 {
            eof = true;
            continue;
        }
        if shared.stopped() {
            break;
        }
        // No driver call may hold the clock used by the video thread.
        let reading = clock.then(|| (device.position(), now()));
        monitor.set_gain(shared.gain());
        monitor.apply(&mut frames[..n]);
        if shared.stopped() {
            break;
        }
        device.submit(slot, &frames[..n])?;
        if let Some((position, stamp)) = reading {
            if let Some(pos) = position {
                // A slow first write must not run the picture ahead of PCM.
                let stamp = if first_return && queued == 0 { now() } else { stamp };
                shared.clock.lock().unwrap().observe(pos, stamp);
            } else {
                shared.clock.lock().unwrap().unavailable();
                clock = false;
            }
        }
        shared.peak.store(reader.peak().to_bits(), Ordering::Release);
        slot = (slot + 1) % DEVICE_BUFFERS;
        queued += 1;
    }
    Ok(())
}
