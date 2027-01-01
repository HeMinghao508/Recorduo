//! The parent names the unique stage. Only the worker opens the device.
//! Flush status is published before stopping a possibly disconnected driver.
use super::{
    Cancel, Result,
    device::Kind,
    files::{self, ChildGuard},
    protocol::MIC_READY,
    wasapi::{MAX_PACKET_AGE, Stream, now},
};
use mio_audio::microphone::MicrophoneTimeline;
use std::{
    collections::VecDeque,
    io::Write,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Default)]
struct Clock {
    active: bool,
    changes: VecDeque<(i64, bool)>,
    end: Option<(i64, Instant)>,
}
impl Clock {
    fn transition(&mut self, active: bool, at: i64) -> Result<()> {
        if self.end.is_some() || self.active == active {
            return Ok(());
        }
        if self.changes.len() >= 1024 {
            return Err("麦克风状态队列已满".into());
        }
        self.active = active;
        self.changes.push_back((at, active));
        Ok(())
    }
    fn stop(&mut self, at: i64) -> Result<()> {
        if self.end.is_none() {
            self.transition(false, at)?;
            self.end = Some((at, Instant::now()));
        }
        Ok(())
    }
}
#[derive(Default)]
struct Shared {
    state: Mutex<Clock>,
    interrupted: AtomicBool,
    cancel: Cancel,
}
pub struct Microphone {
    shared: Arc<Shared>,
    ready: Receiver<Result<()>>,
    encoded: Receiver<Result<Option<String>>>,
}
impl Microphone {
    pub fn start(dir: PathBuf, id: String, path: PathBuf) -> Result<Self> {
        Self::launch(dir, path, move || Stream::open(Kind::Microphone, &id), now)
    }
    pub(crate) fn launch<D: Packets + 'static>(
        dir: PathBuf,
        path: PathBuf,
        open: impl FnOnce() -> Result<D> + Send + 'static,
        clock: fn() -> i64,
    ) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (ready_tx, ready) = mpsc::sync_channel(1);
        let (result_tx, encoded) = mpsc::sync_channel(1);
        let owner = shared.clone();
        thread::Builder::new()
            .name("capture-microphone".into())
            .spawn(move || {
                let result = (|| {
                    owner.cancel.check()?;
                    let _lease = mio_media::Codecs::open(&dir)?;
                    let mut device = open()?;
                    let encoded = encode(&owner, &dir, &path, &mut device, &ready_tx, clock);
                    if let Err(e) = &encoded {
                        owner.interrupted.store(true, Ordering::Release);
                        let _ = ready_tx.try_send(Err(e.clone()));
                    }
                    let _ = result_tx.send(encoded);
                    drop(device);
                    Ok::<(), String>(())
                })();
                if let Err(e) = result {
                    let _ = ready_tx.try_send(Err(e.clone()));
                    let _ = result_tx.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            ready,
            encoded,
        })
    }
    // Polling the HUD must not consume the encoded sidecar result.
    pub(crate) fn interrupted(&self) -> bool {
        self.shared.interrupted.load(Ordering::Acquire)
    }
    pub fn wait_ready(&self) -> Result<()> {
        self.ready
            .recv_timeout(MIC_READY)
            .map_err(|_| "麦克风启动超时")?
    }
    // Take the timestamp while holding the packet gate. The screen and
    // loopback tracks use exactly this same sample for every transport edge.
    pub(crate) fn running_edge(&self, active: bool) -> Result<i64> {
        let mut gate = self.shared.state.lock().unwrap();
        let at = now();
        // A disconnected reader has already sealed the partial sidecar.
        // Continue stamping video/loopback without queuing unconsumable edges.
        if !self.interrupted() {
            gate.transition(active, at)?;
        }
        Ok(at)
    }
    pub(crate) fn stop_edge(&self) -> Result<i64> {
        let mut gate = self.shared.state.lock().unwrap();
        if self.interrupted() {
            gate.active = false;
            gate.changes.clear();
        }
        gate.stop(now())?;
        Ok(gate.end.unwrap().0)
    }
    pub fn running(&self, active: bool) -> Result<()> {
        self.running_edge(active).map(|_| ())
    }
    pub fn stop(&self) -> Result<()> {
        self.stop_edge().map(|_| ())
    }
    pub fn finish(&self) -> Result<Option<String>> {
        self.stop()?;
        let elapsed = self.shared.state.lock().unwrap().end.unwrap().1.elapsed();
        let remaining = Duration::from_secs(5).saturating_sub(elapsed);
        self.encoded
            .recv_timeout(remaining)
            .map_err(|_| "麦克风收尾超时")?
    }
}
impl Drop for Microphone {
    fn drop(&mut self) {
        self.shared.cancel.cancel();
    }
}
pub(crate) trait Packets {
    fn get(&mut self) -> Result<Option<(i64, &[i16])>>;
    fn get_with_discontinuity(&mut self) -> Result<Option<(i64, &[i16], bool)>> {
        Ok(self.get()?.map(|(t, pcm)| (t, pcm, false)))
    }
}
impl Packets for Stream {
    fn get(&mut self) -> Result<Option<(i64, &[i16])>> {
        self.packet()
    }
    fn get_with_discontinuity(&mut self) -> Result<Option<(i64, &[i16], bool)>> {
        self.packet_with_discontinuity()
    }
}
fn transitions(owner: &Shared, timeline: &mut MicrophoneTimeline) -> Result<Option<i64>> {
    let mut gate = owner.state.lock().unwrap();
    while let Some((t, active)) = gate.changes.pop_front() {
        timeline.transition(t, active).map_err(|e| e.to_string())?;
    }
    Ok(gate.end.map(|v| v.0))
}

// Without callbacks a muted endpoint can leave hours of silence to encode
// during the four-second shutdown window. Advance only beyond WASAPI's
// oldest admissible sample. The timeline pads active spans and skips pauses.
fn silence(
    owner: &Shared,
    timeline: &mut MicrophoneTimeline,
    pipe: &mut impl Write,
    next: &mut i64,
    wall: i64,
) -> Result<()> {
    let through = wall - MAX_PACKET_AGE;
    if through - *next >= 960 {
        transitions(owner, timeline)?;
        timeline
            .write(pipe, through - 1, &[0])
            .map_err(|e| e.to_string())?;
        *next = through;
    }
    Ok(())
}

fn read(
    owner: &Shared,
    device: &mut impl Packets,
    pipe: &mut impl Write,
    clock: fn() -> i64,
) -> Result<Option<String>> {
    let mut timeline = MicrophoneTimeline::default();
    let mut next = 0;
    let mut discontinuity = false;
    let mut late_packets = 0;
    let end = loop {
        owner.cancel.check()?;
        let end = transitions(owner, &mut timeline)?;
        if let Some(end) = end && next >= end {
            break end;
        }
        // Once the grace period ends don't wait for new callbacks. A thread
        // stall can still leave final packets in the endpoint's existing queue.
        let overdue = end.filter(|at| clock() - at > mio_audio::RATE / 8);
        if let Some(end) = overdue && late_packets >= 256 {
            break end;
        }
        match device.get_with_discontinuity() {
            Ok(Some((first, pcm, lost))) => {
                if overdue.is_some() {
                    late_packets += 1;
                }
                // Include any pause/stop acknowledged while GetBuffer was in flight.
                transitions(owner, &mut timeline)?;
                let until = first.checked_add(pcm.len() as i64).ok_or("无效的音频包")?;
                discontinuity |= lost;
                if until > next {
                    // Compare consecutive packet edges, never the accumulated
                    // offset from the FLAC writer. Slow drift stays on the soft
                    // splice path even after it has accumulated a millisecond.
                    let jump = next > 0 && first.abs_diff(next) > (mio_audio::RATE / 1000) as u64;
                    timeline
                        .write_packet(pipe, first, pcm, discontinuity || jump)
                        .map_err(|e| e.to_string())?;
                    discontinuity = false;
                    next = until;
                }
            }
            Ok(None) => {
                if let Some(end) = overdue {
                    break end;
                }
                silence(owner, &mut timeline, pipe, &mut next, clock())?;
                owner.cancel.delay(Duration::from_millis(5))?;
            }
            Err(e) => {
                owner.interrupted.store(true, Ordering::Release);
                if timeline.written() == 0 {
                    return Err(e);
                }
                timeline.finish_packet(pipe).map_err(|e| e.to_string())?;
                return Ok(Some(e));
            }
        }
    };
    timeline.write(pipe, end, &[]).map_err(|e| e.to_string())?;
    if timeline.written() == 0 {
        return Err("麦克风未录到样点".into());
    }
    Ok(None)
}
fn encode(
    owner: &Shared,
    dir: &std::path::Path,
    path: &std::path::Path,
    device: &mut impl Packets,
    ready: &SyncSender<Result<()>>,
    clock: fn() -> i64,
) -> Result<Option<String>> {
    files::local(path)?;
    let mut cmd = files::ffmpeg(dir);
    let mut child = ChildGuard(
        cmd.args([
            "-f",
            "s16le",
            "-ar",
            "48000",
            "-ac",
            "1",
            "-i",
            "pipe:0",
            "-c:a",
            "flac",
            "-compression_level",
            "3",
            "-threads",
            "1",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?,
    );
    let mut stdin = child.0.stdin.take().ok_or("麦克风编码器部署失败")?;
    let stopped = AtomicBool::new(false);
    struct Break<'a>(&'a AtomicBool);
    impl Drop for Break<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    thread::scope(|s| {
        let guard = s.spawn(|| -> Result<()> {
            loop {
                let timeout = owner
                    .state
                    .lock()
                    .unwrap()
                    .end
                    .is_some_and(|v| v.1.elapsed() >= Duration::from_secs(4));
                if timeout || owner.cancel.cancelled() || stopped.load(Ordering::Acquire) {
                    owner.cancel.cancel();
                    let _ = child.0.kill();
                    return Err("麦克风编码已取消".into());
                }
                if let Some(status) = child.0.try_wait().map_err(|e| e.to_string())? {
                    return if status.success() {
                        Ok(())
                    } else {
                        owner.cancel.cancel();
                        Err(format!("麦克风编码失败 {status}"))
                    };
                }
                thread::sleep(Duration::from_millis(5));
            }
        });
        let stop = Break(&stopped);
        ready.send(Ok(())).map_err(|_| "录制已结束")?;
        let warning = read(owner, device, &mut stdin, clock)?;
        drop(stdin);
        guard.join().map_err(|_| "麦克风编码器监视线程异常")??;
        drop(stop);
        Ok(warning)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn pulse_source(
        dir: PathBuf,
        path: PathBuf,
        pcm: Vec<i16>,
    ) -> (Microphone, SyncSender<i64>) {
        struct Pulses {
            arrivals: Receiver<i64>,
            pcm: Vec<i16>,
        }
        impl Packets for Pulses {
            fn get(&mut self) -> Result<Option<(i64, &[i16])>> {
                Ok(self
                    .arrivals
                    .try_recv()
                    .ok()
                    .map(|t| (t, self.pcm.as_slice())))
            }
        }
        let (send, arrivals) = mpsc::sync_channel(4);
        let mic = Microphone::launch(dir, path, move || Ok(Pulses { arrivals, pcm }), now).unwrap();
        mic.wait_ready().unwrap();
        (mic, send)
    }

    struct Mock {
        packets: VecDeque<(i64, Vec<i16>)>,
        current: Vec<i16>,
        offline: bool,
    }
    impl Packets for Mock {
        fn get(&mut self) -> Result<Option<(i64, &[i16])>> {
            if let Some((start, p)) = self.packets.pop_front() {
                self.current = p;
                Ok(Some((start, &self.current)))
            } else if self.offline {
                Err("模拟设备移除".into())
            } else {
                Ok(None)
            }
        }
    }
    pub(crate) fn encode_tone(
        dir: &std::path::Path,
        path: &std::path::Path,
        frequency: f64,
        n: usize,
    ) {
        let samples = (0..n)
            .map(|i| (4000. * (std::f64::consts::TAU * frequency * i as f64 / 48000.).sin()) as i16)
            .collect();
        let mut mock = Mock {
            packets: [(0, samples)].into(),
            current: vec![],
            offline: false,
        };
        let owner = Shared::default();
        let mut clock = owner.state.lock().unwrap();
        clock.transition(true, 0).unwrap();
        clock.stop(n as i64).unwrap();
        drop(clock);
        let (tx, _rx) = mpsc::sync_channel(1);
        assert!(
            encode(&owner, dir, path, &mut mock, &tx, || 0)
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn long_clock_muted_mic_drains_before_stop_and_skips_pauses() {
        let owner = Shared::default();
        let mut timeline = MicrophoneTimeline::default();
        let mut next = 0;
        let mut out = vec![];
        let base = 170 * 86_400 * mio_audio::RATE;
        owner.state.lock().unwrap().transition(true, base).unwrap();
        // Simulate no callbacks. The writer stays within a bounded tail even
        // if the first hardware packet is several minutes late.
        for i in 1..=120 {
            let now = base + i * mio_audio::RATE + MAX_PACKET_AGE;
            silence(&owner, &mut timeline, &mut out, &mut next, now).unwrap();
            assert_eq!(timeline.written(), i * mio_audio::RATE);
        }
        assert!(out.iter().all(|&x| x == 0));
        let saved = out.len();
        timeline.write(&mut out, next, &[1234; 64]).unwrap();
        next += 64;
        owner.state.lock().unwrap().transition(false, next).unwrap();
        // More transitions than the queue capacity, with no real-time sleeps.
        let mut wall = next;
        for _ in 0..1100 {
            wall += 3_600 * mio_audio::RATE;
            {
                let mut gate = owner.state.lock().unwrap();
                gate.transition(true, wall).unwrap();
                gate.transition(false, wall + 97).unwrap();
            }
            silence(
                &owner,
                &mut timeline,
                &mut out,
                &mut next,
                wall + 97 + MAX_PACKET_AGE,
            )
            .unwrap();
        }
        assert_eq!(out.len(), saved + 2 * (64 + 1100 * 97));
        assert_eq!(out[saved..saved + 128], 1234i16.to_le_bytes().repeat(64));
        assert!(out[saved + 128..].iter().all(|&x| x == 0));
    }

    #[test]
    fn long_clock_mic_rejects_replayed_short_packets_across_resume() {
        let shared = Shared::default();
        let first = 70 * 86_400 * mio_audio::RATE;
        let restart = first + 86_400 * mio_audio::RATE;
        {
            let mut clock = shared.state.lock().unwrap();
            clock.transition(true, first).unwrap();
            clock.transition(false, first + 96).unwrap();
            clock.transition(true, restart).unwrap();
            clock.stop(restart + 192).unwrap();
        }
        let mut device = Mock {
            packets: [
                (first, vec![1; 96]),
                (restart, vec![2; 96]),
                (first, vec![9; 96]),
                (restart, vec![8; 96]),
                (restart + 96, vec![3; 96]),
            ]
            .into(),
            current: vec![],
            offline: false,
        };
        let mut out = vec![];
        assert!(
            read(&shared, &mut device, &mut out, || 0)
                .unwrap()
                .is_none()
        );
        let expected = [1i16, 2, 3].map(|v| v.to_le_bytes().repeat(96)).concat();
        assert_eq!(out, expected);
    }

    #[test]
    fn driver_stall_cutoff_and_flushed_before_teardown() {
        struct Blocked {
            tx: SyncSender<()>,
            rx: Receiver<()>,
            done: SyncSender<()>,
        }
        impl Packets for Blocked {
            fn get(&mut self) -> Result<Option<(i64, &[i16])>> {
                self.tx.send(()).unwrap();
                self.rx.recv().unwrap();
                Ok(Some((0, &[42; 4800])))
            }
        }
        impl Drop for Blocked {
            fn drop(&mut self) {
                let _ = self.tx.send(());
                let _ = self.rx.recv();
                let _ = self.done.send(());
            }
        }
        for stall in [false, true] {
            let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
            let path =
                std::env::temp_dir().join(format!("mic-stall-{}.flac", uuid::Uuid::new_v4()));
            let (event, events) = mpsc::sync_channel(2);
            let (release, locked) = mpsc::sync_channel(2);
            let (done, closed) = mpsc::sync_channel(1);
            let mic = Microphone::launch(
                dir,
                path.clone(),
                move || {
                    Ok(Blocked {
                        tx: event,
                        rx: locked,
                        done,
                    })
                },
                || 0,
            )
            .unwrap();
            mic.wait_ready().unwrap();
            events.recv_timeout(Duration::from_secs(2)).unwrap();
            let mut clock = mic.shared.state.lock().unwrap();
            clock.transition(true, 0).unwrap();
            clock.stop(4800).unwrap();
            drop(clock);
            if stall {
                let start = Instant::now();
                assert!(mic.finish().unwrap_err().contains("超时"));
                assert!((4..=6).contains(&start.elapsed().as_secs()));
                assert!(mic.shared.cancel.cancelled());
            }
            release.send(()).unwrap();
            events.recv_timeout(Duration::from_secs(2)).unwrap();
            if !stall {
                assert!(mic.finish().unwrap().is_none());
                assert!(std::fs::read(&path).unwrap().starts_with(b"fLaC"));
                assert!(closed.try_recv().is_err());
            }
            release.send(()).unwrap();
            closed.recv_timeout(Duration::from_secs(1)).unwrap();
            if path.exists() {
                std::fs::remove_file(path).unwrap();
            }
        }
    }
    fn decode_flac(dir: &std::path::Path, path: &std::path::Path) -> Vec<u8> {
        let actual = files::ffmpeg(dir)
            .args(["-protocol_whitelist", "file", "-i"])
            .arg(path)
            .args(["-f", "s16le", "pipe:1"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        assert!(actual.status.success());
        actual.stdout
    }

    #[test]
    fn discontinuous_short_packets_and_late_stop_roundtrip_exact_flac() {
        struct Marked {
            mock: Mock,
            flags: VecDeque<bool>,
        }
        impl Packets for Marked {
            fn get(&mut self) -> Result<Option<(i64, &[i16])>> {
                self.mock.get()
            }
            fn get_with_discontinuity(&mut self) -> Result<Option<(i64, &[i16], bool)>> {
                let lost = self.flags.pop_front().unwrap();
                Ok(self.get()?.map(|(t, pcm)| (t, pcm, lost)))
            }
        }
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let _lease = mio_media::Codecs::open(&dir).unwrap();
        let path = std::env::temp_dir().join(format!("mic-{}.flac", uuid::Uuid::new_v4()));
        const T: i64 = 170 * 86_400 * mio_audio::RATE;
        const R: i64 = T + 1200;
        let shared = Shared::default();
        {
            let mut clock = shared.state.lock().unwrap();
            clock.transition(true, T).unwrap();
            clock.transition(false, T + 864).unwrap();
            clock.transition(true, R).unwrap();
            clock.stop(R + 525).unwrap();
        }
        let mut device = Marked {
            mock: Mock {
                packets: [
                    (T, vec![1; 480]),
                    (T + 384, [vec![99; 96], vec![2; 384]].concat()),
                    (T + 864, vec![99; 336]),
                    (R, vec![3; 96]),
                    // Lost 96 samples, then a replay bearing a discontinuity.
                    // Its flag still applies to the next non-replayed packet.
                    (R + 192, vec![4; 96]),
                    (R + 192, vec![99; 96]),
                    (R + 296, vec![5; 96]),
                    (R + 384, [vec![99; 8], vec![6; 88]].concat()),
                    (R + 480, [vec![7; 45], vec![99; 51]].concat()),
                ].into(),
                current: vec![],
                offline: false,
            },
            flags: [false, false, false, false, false, true, false, true, false].into(),
        };
        let (tx, _rx) = mpsc::sync_channel(1);
        // The consumer resumes after the polling grace period, but the
        // device already contains the last syllable. Drain without waiting.
        assert!(encode(&shared, &dir, &path, &mut device, &tx, || R + 7000).unwrap().is_none());
        let actual = decode_flac(&dir, &path);
        std::fs::remove_file(&path).unwrap();
        let expected: Vec<_> = [
            (1i16, 480), (2, 384), (3, 96), (0, 96), (4, 96),
            (0, 8), (5, 96), (6, 88), (7, 45),
        ].into_iter().flat_map(|(sample, count)| sample.to_le_bytes().repeat(count)).collect();
        assert_eq!(actual.len(), (864 + 525) * 2);
        assert_eq!(actual, expected);
    }

    #[test]
    fn expired_stop_cannot_spin_on_repeating_device_packets() {
        struct Repeating(usize);
        impl Packets for Repeating {
            fn get(&mut self) -> Result<Option<(i64, &[i16])>> {
                self.0 += 1;
                assert!(self.0 <= 256);
                Ok(Some((0, &[11; 96])))
            }
        }
        let shared = Shared::default();
        shared.state.lock().unwrap().transition(true, 0).unwrap();
        shared.state.lock().unwrap().stop(192).unwrap();
        let mut device = Repeating(0);
        let mut pcm = vec![];
        assert!(read(&shared, &mut device, &mut pcm, || 7000).unwrap().is_none());
        assert_eq!(pcm, [11i16.to_le_bytes().repeat(96), vec![0; 192]].concat());
    }

    #[test]
    fn simulated_timestamped_flac_exact_and_partial_disconnect() {
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let _lease = mio_media::Codecs::open(&dir).unwrap();
        let samples: Vec<i16> = (0..48000).map(|i| ((i % 3000) - 1500) as i16).collect();
        for lost in [false, true] {
            let shared = Shared::default();
            let mut clock = shared.state.lock().unwrap();
            clock.transition(true, 100).unwrap();
            clock.transition(false, 12100).unwrap();
            clock.transition(true, 16100).unwrap();
            if !lost {
                clock.stop(40000).unwrap();
            }
            drop(clock);
            let mut mock = Mock {
                packets: samples
                    .chunks(480)
                    .enumerate()
                    .map(|(i, p)| (i as i64 * 480, p.to_vec()))
                    .collect(),
                current: vec![],
                offline: lost,
            };
            let path =
                std::env::temp_dir().join(format!("mic-{}.flac", uuid::Uuid::new_v4().simple()));
            let (tx, _rx) = mpsc::sync_channel(1);
            let warning = encode(&shared, &dir, &path, &mut mock, &tx, || 0).unwrap();
            assert_eq!(warning.is_some(), lost);
            let mic = Microphone {
                shared: Arc::new(shared),
                ready: mpsc::sync_channel(1).1,
                encoded: mpsc::sync_channel(1).1,
            };
            assert_eq!(mic.interrupted(), lost);
            if lost {
                for edge in 0..2048 {
                    mic.running(edge % 2 == 1).unwrap();
                }
                assert!(mic.shared.state.lock().unwrap().changes.is_empty());
                assert_eq!(mic.stop_edge().unwrap(), mic.stop_edge().unwrap());
            }
            let actual = decode_flac(&dir, &path);
            let expected = samples[100..12100]
                .iter()
                .chain(samples[16100..if lost { 48000 } else { 40000 }].iter())
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>();
            assert!(actual == expected);
            std::fs::remove_file(&path).unwrap();
        }
        let shared = Shared::default();
        shared.state.lock().unwrap().stop(0).unwrap();
        let mut empty = Mock {
            packets: VecDeque::new(),
            current: vec![],
            offline: false,
        };
        assert!(read(&shared, &mut empty, &mut vec![], || 6001).is_err());
    }
}
