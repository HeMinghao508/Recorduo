//! Camera preview owns the physical stream. A recorder reads snapshots and
//! never keeps a lock while sending pixels to its encoder.
use crate::{
    Cancel, Result,
    device::{self, Device, Kind},
    files::{self, ChildGuard},
};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};
/// Public preview and toolbar buffers remain square. Only the encoder reads
/// the entire camera frame, so a later full-screen layout can use the sides.
pub const EDGE: usize = 720;
pub const BYTES: usize = EDGE * EDGE * 4;
const WIDTH: usize = 1280;
const FRAME_BYTES: usize = WIDTH * EDGE * 4;
const RATE: u64 = 30;
const RELEASE_WAIT: Duration = Duration::from_millis(500);
struct Latest {
    pixels: Vec<u8>,
    sequence: u64,
    arrival: Instant,
    error: Option<String>,
}
struct Shared {
    latest: Mutex<Latest>,
    wake: Condvar,
    cancel: Cancel,
}
pub struct Feed {
    shared: Arc<Shared>,
    retired: Mutex<Option<Receiver<()>>>,
    pub device: Device,
}
struct End<'a>(&'a AtomicBool);
impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
impl Feed {
    pub fn open(dir: &Path, camera: Device) -> Result<Self> {
        let index = device::enumerate(Kind::Camera)?.camera_index(&camera)?;
        let options = [true, false].map(|hd| {
            let mut v = vec![
                "-f".into(),
                "dshow".into(),
                "-rtbufsize".into(),
                "16M".into(),
            ];
            if hd {
                v.extend(["-video_size".into(), format!("{WIDTH}x{EDGE}")]);
            }
            v.extend([
                "-video_device_number".into(),
                index.to_string(),
                "-i".into(),
                format!("video={}", camera.name),
            ]);
            v
        });
        Self::start(dir.to_owned(), camera, options.into())
    }
    fn start(dir: PathBuf, device: Device, sources: Vec<Vec<String>>) -> Result<Self> {
        let lease = mio_media::Codecs::open(&dir)?;
        let shared = Arc::new(Shared {
            latest: Mutex::new(Latest {
                pixels: vec![0; FRAME_BYTES],
                sequence: 0,
                arrival: Instant::now(),
                error: None,
            }),
            wake: Condvar::new(),
            cancel: Cancel::default(),
        });
        let owner = shared.clone();
        let (retire, retired) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("camera-source".into())
            .spawn(move || {
                let mut next = vec![0; FRAME_BYTES];
                let mut message = "摄像头不可用，请检查权限和占用".to_owned();
                for input in sources {
                    if owner.cancel.cancelled() {
                        break;
                    }
                    if let Err(e) = reader(&owner, &dir, &input, &mut next) {
                        message = e;
                    }
                    if owner.latest.lock().unwrap().sequence != 0 {
                        break;
                    }
                }
                // reader() has left its scope and ChildGuard has reaped FFmpeg.
                // The recorder can still hold this feed while the screen file is
                // being repaired. Release both full frames promptly.
                drop(next);
                {
                    let mut latest = owner.latest.lock().unwrap();
                    latest.error = Some(message);
                    latest.pixels = Vec::new();
                    owner.wake.notify_all();
                }
                drop(owner);
                drop(lease);
                let _ = retire.send(());
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { shared, device, retired: Mutex::new(Some(retired)) })
    }
    pub fn wait(&self, token: &Cancel) -> Result<()> {
        let start = Instant::now();
        let mut latest = self.shared.latest.lock().unwrap();
        loop {
            token.check()?;
            self.shared.cancel.check()?;
            if let Some(e) = &latest.error {
                return Err(e.clone());
            }
            if latest.sequence > 0 {
                return Ok(());
            }
            if start.elapsed() >= Duration::from_secs(12) {
                return Err("摄像头首次画面超时".into());
            }
            latest = self
                .shared
                .wake
                .wait_timeout(latest, Duration::from_millis(20))
                .unwrap()
                .0;
        }
    }
    pub fn copy(&self, buf: &mut [u8], version: &mut u64) -> Result<bool> {
        if buf.len() != BYTES {
            return Err("摄像头缓冲尺寸错误".into());
        }
        if let Some(next) = self.full_since(*version, |seq, pixels| {
            copy_preview(pixels, buf);
            seq
        })? {
            *version = next;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    /// Read the same contiguous square as copy(). The live toolbar uses copy()
    /// to write directly into its reusable destination buffer.
    pub fn read_since<T>(
        &self,
        version: u64,
        read: impl FnOnce(u64, &[u8]) -> T,
    ) -> Result<Option<T>> {
        let Some((seq, preview)) = self.full_since(version, |seq, pixels| {
            let mut preview = vec![0; BYTES];
            copy_preview(pixels, &mut preview);
            (seq, preview)
        })? else {
            return Ok(None);
        };
        Ok(Some(read(seq, &preview)))
    }
    /// Copy out while the slot is stable. Keep encoder I/O outside the lock.
    fn full_since<T>(
        &self,
        version: u64,
        read: impl FnOnce(u64, &[u8]) -> T,
    ) -> Result<Option<T>> {
        self.shared.cancel.check()?;
        let mut latest = self.shared.latest.lock().unwrap();
        if latest.sequence != 0 && latest.arrival.elapsed() > Duration::from_secs(4) {
            latest.error.get_or_insert("摄像头画面超时".into());
        }
        if let Some(e) = &latest.error {
            return Err(e.clone());
        }
        if latest.sequence == 0 || version == latest.sequence {
            return Ok(None);
        }
        Ok(Some(read(latest.sequence, &latest.pixels)))
    }
    fn request_close(&self) {
        self.shared.cancel.cancel();
        self.shared.wake.notify_all();
    }
    /// Only called by the device or recording worker, or after the UI loop.
    /// Signal the pipe watchdog first, then wait outside the mutex at most once.
    pub fn close(&self) {
        self.request_close();
        let retired = self.retired.lock().unwrap().take();
        if let Some(done) = retired {
            let _ = done.recv_timeout(RELEASE_WAIT);
        }
    }
    /// Flush the last requested frame before releasing the source. A failed
    /// encoder must also release it while the screen recording is finalized.
    pub fn finish_recording(&self, camera: Option<Camera>) -> Result<Option<serde_json::Value>> {
        let result = camera.map(|encoder| encoder.finish()).transpose();
        self.close();
        result
    }
}
impl Drop for Feed {
    fn drop(&mut self) {
        // A transient preview reference may be the last one on the UI thread.
        self.request_close();
    }
}
fn copy_preview(pixels: &[u8], preview: &mut [u8]) {
    const START: usize = (WIDTH - EDGE) / 2 * 4;
    for (src, dst) in pixels
        .chunks_exact(WIDTH * 4)
        .zip(preview.chunks_exact_mut(EDGE * 4))
    {
        dst.copy_from_slice(&src[START..START + EDGE * 4]);
    }
}
fn reader(owner: &Shared, dir: &Path, input: &[String], next: &mut Vec<u8>) -> Result<()> {
    let mut cmd = files::ffmpeg(dir);
    // A fallback camera may provide only 640x480. Fit the complete source
    // into the encoder frame and center it without changing its aspect.
    let filter = format!(
        "scale={WIDTH}:{EDGE}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bilinear,\
         pad={WIDTH}:{EDGE}:(ow-iw)/2:(oh-ih)/2,setsar=1"
    );
    let mut guard = ChildGuard(
        cmd.args(input)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-filter_threads",
                "2",
                "-vf",
                &filter,
                "-fps_mode",
                "passthrough",
                "-pix_fmt",
                "bgra",
                "-threads",
                "1",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?,
    );
    let mut out = guard.0.stdout.take().ok_or("摄像头管道缺失")?;
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let start = Instant::now();
            loop {
                if done.load(Ordering::Acquire)
                    || owner.cancel.cancelled()
                    || (start.elapsed() >= Duration::from_secs(5)
                        && owner.latest.lock().unwrap().sequence == 0)
                {
                    let _ = guard.0.kill();
                    break;
                }
                if guard.0.try_wait().ok().flatten().is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let _end = End(&done);
        publish(owner, &mut out, next)
    })
}
fn publish(owner: &Shared, out: &mut impl Read, next: &mut Vec<u8>) -> Result<()> {
    while out.read_exact(next).is_ok() {
        owner.cancel.check()?;
        let mut latest = owner.latest.lock().unwrap();
        std::mem::swap(&mut latest.pixels, next);
        latest.sequence += 1;
        latest.arrival = Instant::now();
        owner.wake.notify_all();
    }
    Err("摄像头停止响应，请检查设备权限或占用".into())
}
#[derive(Default)]
struct Clock {
    elapsed: Duration,
    start: Option<Instant>,
    stop: Option<Instant>,
}
impl Clock {
    fn update(&mut self, running: bool) {
        if self.stop.is_some() || self.start.is_some() == running {
            return;
        }
        if let Some(begin) = self.start.take() {
            self.elapsed += begin.elapsed();
        } else {
            self.start = Some(Instant::now());
        }
    }
    fn time(&self) -> f64 {
        (self.elapsed + self.start.map_or(Duration::ZERO, |v| v.elapsed())).as_secs_f64()
    }
}
#[derive(Default)]
struct Recording {
    clock: Mutex<Clock>,
    wake: Condvar,
    cancel: Cancel,
}
impl Recording {
    // Pair the cancellation flag with the clock mutex. While paused, the encoder
    // may wait indefinitely after checking the flag, so a bare notify can be lost.
    fn cancel(&self) {
        let _clock = self.clock.lock().unwrap();
        self.cancel.cancel();
        self.wake.notify_all();
    }
}
pub struct Camera {
    owner: Arc<Recording>,
    result: Receiver<Result<serde_json::Value>>,
}
impl Camera {
    pub fn start(
        dir: &Path,
        feed: Arc<Feed>,
        video: &Path,
        placement: serde_json::Value,
    ) -> Result<Self> {
        let path = files::camera(video);
        files::local(&path)?;
        if path.try_exists().map_err(|e| e.to_string())? {
            return Err("摄像头文件已存在".into());
        }
        let owner = Arc::new(Recording::default());
        let shared = owner.clone();
        let (send, result) = mpsc::sync_channel(1);
        let dir = dir.to_path_buf();
        thread::Builder::new().name("camera-record".into()).spawn(move||{
            let encoded=encode(&shared,&feed,&dir,&path).map(|frames|serde_json::json!({
                "Path":path,"Duration":frames as f64/RATE as f64,"Keys":[{"Time":0.,"Placement":placement}]
            }));
            drop(feed);
            drop(shared);
            let _=send.send(encoded);
        }).map_err(|e|e.to_string())?;
        Ok(Self { owner, result })
    }
    pub fn running(&self, active: bool) {
        self.owner.clock.lock().unwrap().update(active);
        self.owner.wake.notify_all();
    }
    pub fn finish(&self) -> Result<serde_json::Value> {
        {
            let mut clock = self.owner.clock.lock().unwrap();
            clock.update(false);
            clock.stop.get_or_insert_with(Instant::now);
            self.owner.wake.notify_all();
        }
        match self.result.recv_timeout(Duration::from_secs(6)) {
            Ok(result) => result,
            Err(_) => {
                self.cancel_and_wait();
                Err("摄像头收尾超时".into())
            }
        }
    }
    /// For a recording worker aborting after startup, including a paused
    /// encoder. Wake it and interrupt a blocked write before waiting.
    pub fn cancel_and_wait(&self) {
        self.cancel();
        let _ = self.result.recv_timeout(RELEASE_WAIT);
    }
    pub fn cancel(&self) {
        self.owner.cancel();
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        self.cancel();
    }
}
fn encode(owner: &Recording, feed: &Feed, dir: &Path, path: &Path) -> Result<u64> {
    let _lease = mio_media::Codecs::open(dir)?;
    let mut cmd = files::ffmpeg(dir);
    let mut child = ChildGuard(
        cmd.args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-video_size",
            &format!("{WIDTH}x{EDGE}"),
            "-framerate",
            "30",
            "-i",
            "pipe:0",
            "-an",
            "-filter_threads",
            "1",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-preset",
            "superfast",
            "-tune",
            "zerolatency",
            "-crf",
            "18",
            "-g",
            "30",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+frag_keyframe+empty_moov+default_base_moof",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?,
    );
    let mut pipe = child.0.stdin.take().ok_or("摄像头编码管道缺失")?;
    let mut data = vec![0; FRAME_BYTES];
    let mut version = 0;
    let mut frame = 0u64;
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let watch = scope.spawn(|| -> Result<()> {
            loop {
                if stopped.load(Ordering::Acquire)
                    || owner.cancel.cancelled()
                    || owner
                        .clock
                        .lock()
                        .unwrap()
                        .stop
                        .is_some_and(|v| v.elapsed() >= Duration::from_secs(5))
                {
                    owner.cancel();
                    let _ = child.0.kill();
                    return Err("摄像头编码已取消".into());
                }
                if let Some(status) = child.0.try_wait().map_err(|e| e.to_string())? {
                    if status.success() {
                        return Ok(());
                    }
                    owner.cancel();
                    return Err(format!("摄像头编码失败 {status}"));
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let stop = End(&stopped);
        loop {
            let mut clock = owner.clock.lock().unwrap();
            owner.cancel.check()?;
            let until = frame as f64 / RATE as f64 - clock.time();
            if clock.stop.is_some() && until >= 0. {
                break;
            }
            if clock.stop.is_none() && (clock.start.is_none() || until > 0.) {
                if clock.start.is_none() {
                    clock = owner.wake.wait(clock).unwrap();
                } else {
                    clock = owner
                        .wake
                        .wait_timeout(
                            clock,
                            Duration::from_millis((until * 1000.).ceil().max(1.) as u64),
                        )
                        .unwrap()
                        .0;
                }
                drop(clock);
                continue;
            }
            drop(clock);
            if let Some(seq) = feed.full_since(version, |seq, pixels| {
                data.copy_from_slice(pixels);
                seq
            })? {
                version = seq;
            }
            if version == 0 {
                return Err("摄像头无首帧".into());
            }
            pipe.write_all(&data).map_err(|e| e.to_string())?;
            frame += 1;
        }
        drop(pipe);
        watch.join().map_err(|_| "摄像头监视线程异常")??;
        drop(stop);
        if frame == 0 {
            return Err("摄像头无录制帧".into());
        }
        Ok(frame)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn test_feed() -> Arc<Feed> {
        Arc::new(Feed {
            retired: Mutex::new(None),
            shared: Arc::new(Shared {
                latest: Mutex::new(Latest {
                    pixels: vec![0; FRAME_BYTES],
                    sequence: 0,
                    arrival: Instant::now(),
                    error: None,
                }),
                wake: Condvar::new(),
                cancel: Cancel::default(),
            }),
            device: Device {
                name: "Fixture".into(),
                id: "test".into(),
            },
        })
    }
    #[test]
    fn partial_publication_unchanged_stale_and_cancelled() {
        let feed = test_feed();
        let mut next = vec![0; FRAME_BYTES];
        let mut scratch = vec![0; BYTES];
        let mut version = 0;
        let mut data = vec![3; FRAME_BYTES];
        for row in data.chunks_exact_mut(WIDTH * 4) {
            row[..280 * 4].fill(1);
            row[(WIDTH - 280) * 4..].fill(2);
        }
        data.extend(vec![4; FRAME_BYTES - 1]);
        assert!(publish(&feed.shared, &mut data.as_slice(), &mut next).is_err());
        assert!(feed.copy(&mut scratch, &mut version).unwrap());
        assert_eq!(version, 1);
        assert!(scratch.iter().all(|&x| x == 3));
        assert_eq!(
            feed.read_since(0, |_, pixels| pixels == scratch.as_slice()).unwrap(),
            Some(true)
        );
        assert_eq!(
            feed.full_since(0, |_, pixels| pixels == &data[..FRAME_BYTES]).unwrap(),
            Some(true)
        );
        assert!(!feed.copy(&mut scratch, &mut version).unwrap());
        feed.shared.latest.lock().unwrap().arrival -= Duration::from_millis(4001);
        assert!(
            feed.copy(&mut scratch, &mut version)
                .unwrap_err()
                .contains("超时")
        );
        feed.close();
        assert!(publish(&feed.shared, &mut data.as_slice(), &mut next).is_err());
        assert_eq!(feed.shared.latest.lock().unwrap().sequence, 1);
    }
    #[test]
    fn encoder_zero_frame_preview_closed_and_paused_cancellation() {
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let device = Device {
            name: "Fixture".into(),
            id: "test".into(),
        };
        let denied = Feed::start(dir.clone(), device, vec![]).unwrap();
        assert!(
            denied
                .wait(&Cancel::default())
                .unwrap_err()
                .contains("权限")
        );
        for mode in 0..4 {
            let feed = test_feed();
            let path = std::env::temp_dir().join(format!("camera-{}.mp4", uuid::Uuid::new_v4()));
            let recorder =
                Camera::start(&dir, feed.clone(), &path, serde_json::Value::Null).unwrap();
            match mode {
                0 => assert!(recorder.finish().unwrap_err().contains("无录制帧")),
                1 => {
                    recorder.running(true);
                    thread::sleep(Duration::from_millis(20));
                    assert!(recorder.finish().unwrap_err().contains("无首帧"));
                }
                2 => {
                    feed.close();
                    recorder.running(true);
                    thread::sleep(Duration::from_millis(25));
                    assert!(recorder.finish().is_err());
                }
                _ => {
                    thread::sleep(Duration::from_millis(80));
                    recorder.cancel();
                    assert!(
                        recorder
                            .result
                            .recv_timeout(Duration::from_secs(2))
                            .unwrap()
                            .is_err()
                    );
                    assert!(!feed.shared.cancel.cancelled());
                }
            }
            let file = files::camera(&path);
            if file.exists() {
                std::fs::remove_file(file).unwrap();
            }
        }
    }
    #[test]
    fn retained_take_reaps_camera_reader_on_success_failure_pause_and_early_close() {
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        for mode in ["finish", "empty", "abort", "preview"] {
            // A deliberately slow pipe leaves the reader blocked between frames.
            // Keep the feed alive, like a recorder waiting for the screen mux.
            let source = ["-re", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=2:d=30"]
                .into_iter()
                .map(String::from)
                .collect();
            let device = Device { name: "Synthetic".into(), id: "test".into() };
            let feed = Arc::new(Feed::start(dir.clone(), device, vec![source]).unwrap());
            feed.wait(&Cancel::default()).unwrap();
            assert!(feed.read_since(0, |_, _| ()).unwrap().is_some());

            let video = std::env::temp_dir().join(format!("camera-close-{}.mp4", uuid::Uuid::new_v4()));
            let output = files::camera(&video);
            if mode == "preview" {
                feed.close();
            } else {
                let rec = Camera::start(&dir, feed.clone(), &video, serde_json::Value::Null).unwrap();
                let encoder = Arc::downgrade(&rec.owner);
                if mode == "empty" {
                    assert!(feed.finish_recording(Some(rec)).is_err());
                } else {
                    rec.running(true);
                    thread::sleep(Duration::from_millis(110));
                    rec.running(false);
                    assert!(feed.read_since(0, |_, _| ()).unwrap().is_some());
                    if mode == "abort" {
                        rec.cancel_and_wait();
                        drop(rec);
                        feed.close();
                    } else {
                        rec.running(true);
                        let saved = feed.finish_recording(Some(rec)).unwrap().unwrap();
                        assert!(saved["Duration"].as_f64().unwrap() > 0.);
                        assert!(output.metadata().unwrap().len() > 0);
                    }
                }
                assert!(encoder.upgrade().is_none(), "{mode}: encoder retained");
            }
            // Cancellation alone would also make wait() return an error. Check
            // the reader's ownership and both frame buffers independently.
            assert!(feed.shared.cancel.cancelled());
            assert_eq!(Arc::strong_count(&feed.shared), 1, "{mode}: reader retained");
            assert!(feed.shared.latest.lock().unwrap().pixels.is_empty());
            feed.close();
            if output.exists() {
                std::fs::remove_file(output).unwrap();
            }
        }
    }
    #[test]
    fn failed_first_probe_paused_camera_and_fragmented_output() {
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let input = vec![
            vec![
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                "invalid_filter".into(),
            ],
            ["-re", "-f", "lavfi", "-i", "testsrc2=s=800x600:r=15:d=10"]
                .into_iter()
                .map(String::from)
                .collect(),
        ];
        let feed = Arc::new(
            Feed::start(
                dir.clone(),
                Device {
                    name: "Fixture".into(),
                    id: "test".into(),
                },
                input,
            )
            .unwrap(),
        );
        feed.wait(&Cancel::default()).unwrap();
        let path = std::env::temp_dir().join(format!("camera-{}.mp4", uuid::Uuid::new_v4()));
        let p = serde_json::json!({"X":0.8,"Y":0.8,"Size":0.25});
        let rec = Camera::start(&dir, feed.clone(), &path, p.clone()).unwrap();
        rec.running(true);
        thread::sleep(Duration::from_millis(235));
        rec.running(false);
        let first = rec.owner.clock.lock().unwrap().time();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(rec.owner.clock.lock().unwrap().time(), first);
        rec.running(true);
        thread::sleep(Duration::from_millis(167));
        rec.running(false);
        let end = rec.owner.clock.lock().unwrap().time();
        let doc = rec.finish().unwrap();
        assert_eq!(doc["Duration"], (30. * end).ceil() / 30.);
        assert_eq!(doc["Keys"][0]["Placement"], p);
        let file = files::camera(&path);
        let info = mio_media::Codecs::open(&dir).unwrap().probe(&file).unwrap();
        assert_eq!((info.width, info.height, info.has_audio), (1280, 720, false));
        assert!((info.fps - 30.).abs() < 1e-6);
        assert!(
            std::fs::read(&file)
                .unwrap()
                .windows(4)
                .any(|b| b == b"moof")
        );
        assert!(Camera::start(&dir, feed.clone(), &path, p).is_err());
        std::fs::remove_file(file).unwrap();
        feed.close();
        assert!(feed.wait(&Cancel::default()).is_err());
    }
}
