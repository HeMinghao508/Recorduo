//! End-to-end WGC, pause logic, H.264 and AAC. Only the window created below
//! can reach Capture::open. No desktop enumeration, hooks, or audio endpoints.
use super::*;
use crate::{
    Result,
    protocol::{Command, Stage},
    screen::record::{Commands, Packets, main_loop},
    wasapi::now,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    sync::mpsc,
};

#[path = "workflow_probe.rs"]
mod probe;

const DARK: u32 = 0xff0000; // COLORREF blue
const FLASH: u32 = 0x00ff00;
const PAUSED: u32 = 0x0000ff;
const FPS: u32 = 60;
const MARKS_MS: [i64; 4] = [310, 1010, 1710, 2410];
const ACTIVE_MS: i64 = 2900;
const PAUSE_MS: i64 = 650;
const MIC_MARKS: [i64; 2] = [47_040, 201_600];
const MIC_LEN: i64 = 4800;

fn mic_pulse(i: i64) -> i16 {
    (0.32 * i16::MAX as f64 * (std::f64::consts::TAU * i as f64 / 24.).sin()) as i16
}

fn check_mic(dir: &std::path::Path, path: &std::path::Path, samples: i64) {
    let decoded = crate::files::ffmpeg(dir)
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(path)
        .args([
            "-map", "0:a", "-f", "s16le", "-ac", "1", "-ar", "48000", "pipe:1",
        ])
        .stdout(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert_eq!(decoded.stdout.len() as i64, samples * 2);
    for (i, bytes) in decoded.stdout.chunks_exact(2).enumerate() {
        let expected = MIC_MARKS
            .iter()
            .map(|t| i as i64 - t)
            .find(|n| (0..MIC_LEN).contains(n))
            .map_or(0, mic_pulse);
        assert_eq!(bytes, expected.to_le_bytes(), "mic sample {i}");
    }
    println!("verified {samples} mic samples, pause pulse excluded");
}

// Give the original loopback queue a real QPC timestamp and two matching
// channels. Never derive audio from a decoded frame or a video frame number.
struct Tone {
    arrivals: mpsc::Receiver<i64>,
    stereo: Vec<i16>,
}
impl Packets for Tone {
    fn packet(&mut self) -> Result<Option<(i64, &[i16])>> {
        Ok(self
            .arrivals
            .try_recv()
            .ok()
            .map(|t| (t, self.stereo.as_slice())))
    }
}
struct Scenario {
    target: Fixture,
    emit: mpsc::SyncSender<i64>,
    mic: mpsc::SyncSender<i64>,
    sent: Cell<usize>,
    stage: Cell<Stage>,
    since: Cell<i64>,
    elapsed: Cell<i64>,
    pause: Cell<i64>,
    marks: RefCell<Vec<i64>>,
    interval: Cell<(i64, i64)>,
    paint_edges: RefCell<Vec<[i64; 2]>>,
    samples: RefCell<Vec<[i64; 5]>>,
    color: Cell<u32>,
    x: Cell<i32>,
}
impl Scenario {
    fn paint(&self, color: u32) {
        if self.color.replace(color) != color {
            self.target.paint(color);
        }
    }
}
impl Commands for Scenario {
    fn active_interval(&self, wall: i64, elapsed: i64) {
        self.interval.set((wall, elapsed));
    }
    fn observed(&self, poll: u64, slot: u64, qpc: i64, arrival: i64, skipped: u32) {
        self.samples
            .borrow_mut()
            .push([poll as i64, slot as i64, qpc, arrival, skipped as i64]);
    }
    fn stage(&self, stage: Stage) -> Result<()> {
        let at = now();
        let interval = at - self.since.replace(at);
        match (self.stage.replace(stage), stage) {
            (Stage::Startup, Stage::Recording) => {}
            (Stage::Recording, Stage::Paused) => {
                self.elapsed.set(interval);
                self.paint(PAUSED);
                self.emit.try_send(at).unwrap(); // Must not survive the pause.
            }
            (Stage::Paused, Stage::Recording) => {
                self.pause.set(interval);
                self.paint(DARK);
            }
            (Stage::Recording, Stage::Finalizing) => {
                self.elapsed.set(self.elapsed.get() + interval)
            }
            s => panic!("unexpected transition {s:?}"),
        }
        Ok(())
    }
    fn next(&self, timeout: Duration) -> Result<Option<Command>> {
        // Pump only paints. No input or cursor sampling, even for this window.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, self.target.0, WM_PAINT, WM_PAINT, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
        thread::sleep(timeout);
        let at = now();
        let ms = (at - self.since.get()) / 48;
        if self.stage.get() == Stage::Paused {
            if ms >= 250 && self.sent.get() == 1 {
                // A complete additional packet received inside the pause.
                self.mic.try_send(self.since.get() + MIC_LEN).unwrap();
                self.sent.set(2);
            }
            return Ok((ms >= PAUSE_MS).then_some(Command::Resume));
        }
        if self.stage.get() != Stage::Recording {
            return Ok(None);
        }
        let (start, elapsed) = self.interval.get();
        let sent = self.sent.get();
        // Deliver each block only once its last sample has elapsed.
        if matches!(sent, 0 | 2) {
            let first = start + MIC_MARKS[sent / 2] - elapsed;
            if at >= first + MIC_LEN {
                self.mic.try_send(first).unwrap();
                self.sent.set(sent + 1);
            }
        }
        if ms >= ACTIVE_MS {
            return Ok(Some(if self.pause.get() == 0 {
                Command::Pause
            } else {
                Command::Stop
            }));
        }
        let flash = MARKS_MS
            .iter()
            .any(|&start| (start..start + 120).contains(&ms));
        let rising = flash && self.color.get() != FLASH;
        if rising {
            self.marks
                .borrow_mut()
                .push(self.elapsed.get() + at - self.since.get());
            self.emit.try_send(at).unwrap();
        }
        self.paint(if flash { FLASH } else { DARK });
        if rising {
            let (start, elapsed) = self.interval.get();
            self.paint_edges
                .borrow_mut()
                .push([elapsed + at - start, elapsed + now() - start]);
        }
        let x = 80 + (ms / 45) as i32;
        if self.x.replace(x) != x {
            assert_ne!(
                unsafe {
                    SetWindowPos(
                        self.target.0,
                        null_mut(),
                        x,
                        120,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                    )
                },
                0
            );
        }
        Ok(None)
    }
}

#[test]
#[ignore = "Opt-in, generated HWND only. Use native/desktop/check-workflow.ps1"]
fn capture_workflow_pause_av() {
    let root = PathBuf::from(std::env::var_os("MIO_WORKFLOW_DIR").unwrap());
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("check-workflow-")
    );
    assert!(fs::read_dir(&root).unwrap().next().is_none());
    let path = root.join("capture.mp4");
    crate::files::validate_output(&path, false).unwrap();
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let codecs = mio_media::Codecs::open(&dir).unwrap();
    let _runtime = Runtime::init().unwrap();
    let gpu = Gpu::create().unwrap();
    let (emit, arrivals) = mpsc::sync_channel(2);
    let mic_path = crate::files::microphone(&path);
    let (mic, send) = crate::microphone::tests::pulse_source(
        dir.clone(),
        mic_path.clone(),
        (0..MIC_LEN).map(mic_pulse).collect(),
    );
    let scenario = Scenario {
        target: Fixture::new(
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            80,
            120,
            320,
            180,
            DARK,
        ),
        emit,
        mic: send,
        sent: Cell::new(0),
        stage: Cell::new(Stage::Startup),
        since: Cell::new(now()),
        elapsed: Cell::new(0),
        pause: Cell::new(0),
        marks: RefCell::new(Vec::new()),
        interval: Cell::new((0, 0)),
        paint_edges: RefCell::new(Vec::with_capacity(8)),
        samples: RefCell::new(Vec::with_capacity(380)),
        color: Cell::new(DARK),
        x: Cell::new(80),
    };
    let mut capture = Capture::open(&gpu, &scenario.target.source(), FPS).unwrap();
    assert!(!capture.session.IsCursorCaptureEnabled().unwrap());
    // Diagnostic only. The output clock, pulse times, process, sample queue,
    // capture surface and encoder settings are identical in both runs.
    let configured = capture.session.MinUpdateInterval().ok().map(|d| d.Duration);
    if std::env::var_os("MIO_WORKFLOW_UNTHROTTLED").is_some() {
        assert_eq!(configured, Some(0));
        capture
            .session
            .SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 0 })
            .unwrap();
        assert_eq!(capture.session.MinUpdateInterval().unwrap().Duration, 0);
    }
    let requested = capture.session.MinUpdateInterval().ok().map(|d| d.Duration);
    println!("WGC minimum interval (100 ns) configured={configured:?} requested={requested:?}");
    assert_eq!((capture.width, capture.height), (320, 180));
    let mut sink = Sink::new(&gpu, &path, 320, 180, FPS, true).unwrap();
    let tone = Tone {
        arrivals,
        stereo: (0..4800)
            .flat_map(|i| {
                let value = (13000. * (std::f64::consts::TAU * i as f64 / 48.).sin()) as i16;
                [value, value]
            })
            .collect(),
    };
    main_loop(
        FPS,
        &scenario,
        &gpu,
        &mut capture,
        &mut sink,
        Some(tone),
        Some(&mic),
    )
    .unwrap();
    drop(capture);
    let (start, elapsed) = scenario.interval.get();
    let samples = elapsed + mic.stop_edge().unwrap() - start;
    assert!(mic.finish().unwrap().is_none());
    assert_eq!(scenario.sent.get(), 3);
    sink.finish().unwrap();
    check_mic(&dir, &mic_path, samples);
    assert_eq!(scenario.stage.get(), Stage::Finalizing);
    let pause = scenario.pause.get() as f64 / 48000.;
    let duration = scenario.elapsed.get() as f64 / 48000.;
    let marks: Vec<f64> = scenario
        .marks
        .borrow()
        .iter()
        .map(|&t| t as f64 / 48000.)
        .collect();
    let paints = scenario.paint_edges.take();
    let records = scenario.samples.take();
    drop(scenario);
    assert_eq!(marks.len(), 8);
    assert!(pause >= 0.65 && duration >= 5.8 && duration <= 6.0);
    let info = codecs.probe(&path).unwrap();
    assert_eq!((info.width, info.height, info.has_audio), (320, 180, true));
    assert!((info.duration - duration).abs() < 0.085, "{info:?}");
    let seen = probe::read(&dir, &path);
    println!("active={duration:.4}s pause={pause:.4}s triggers={marks:?} seen={seen:?}");
    assert_eq!(seen.frames as i64, (samples * FPS as i64 + 47_999) / 48_000);
    seen.check(&marks, FPS);
    assert!(seen.mic.is_empty() && seen.independent.is_empty());
    assert_eq!(paints.len(), marks.len());
    let mut edges = Vec::new();
    for (i, &index) in seen.video_index.iter().enumerate() {
        let [trigger, paint] = paints[i];
        let [poll, slot, qpc, arrival, skipped] = records
            .iter()
            .rev()
            .find(|r| r[1] <= index as i64)
            .copied()
            .unwrap();
        assert_eq!(slot, index as i64, "changed frame must start a new texture");
        let video = seen.video[i] * 1000.;
        let audio = seen.pulse_edges[i] * 1000.;
        let ms = |t: i64| t as f64 / 48.;
        let edge = serde_json::json!({"index":index,"poll":poll,"skipped":skipped,"trigger_ms":ms(trigger),
            "paint_ms":ms(paint-trigger),"wgc_minus_trigger_ms":ms(qpc-trigger),
            "arrival_minus_wgc_ms":ms(arrival-qpc),"pts_minus_wgc_ms":video-ms(qpc),
            "audio_minus_trigger_ms":audio-ms(trigger),"video_minus_audio_ms":video-audio});
        println!("flash {i}: {edge}");
        edges.push(edge);
    }
    let trace = serde_json::json!({"ticks_per_second":48000,"configured_100ns":configured,"requested_100ns":requested,"fields":["poll","slot","wgc","arrival","skipped"],
        "samples":records,"paint_edges":paints,"edges":edges});
    fs::write(
        root.join("timing.json"),
        serde_json::to_vec_pretty(&trace).unwrap(),
    )
    .unwrap();
    let metadata = serde_json::json!({"active":duration, "pause":pause, "marks":marks,
        "mic_samples":samples, "mic_marks":MIC_MARKS.map(|i| i as f64 / 48000.)});
    fs::write(
        root.join("capture.json"),
        serde_json::to_vec_pretty(&metadata).unwrap(),
    )
    .unwrap();
}
