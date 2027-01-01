//! Simulation-only tests. Do not open a real endpoint.
use super::*;
use serde_json::json;
use std::{
    env, fs,
    path::PathBuf,
    process::Command,
    sync::{OnceLock, atomic::AtomicUsize},
    time::Duration,
};

#[derive(Clone)]
struct Fixture {
    rt: AudioRuntime,
    p: Arc<Model>,
    ptr: Arc<PointerTrack>,
}
fn fixture() -> Fixture {
    static INPUT: OnceLock<Fixture> = OnceLock::new();
    INPUT
        .get_or_init(|| {
            let dir = PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
            let rt = AudioRuntime::open(&dir).unwrap();
            let folder = env::temp_dir().join(format!(
                "listener-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&folder).unwrap();
            let path = folder.join("signal.flac");
            let mut cmd = Command::new(dir.join("ffmpeg.exe"));
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            assert!(
                cmd.current_dir(dir)
                    .env_remove("FFREPORT")
                    .args([
                        "-nostdin",
                        "-n",
                        "-v",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        "sine=duration=4:sample_rate=48000:frequency=440"
                    ])
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            let p = Model::parse(json!({
                "Source":path,"Width":320,"Height":180,"Fps":30,"SourceDuration":4,
                "HasAudio":true,"SystemAudio":true,"Volume":0.6,
                "Clips":[{"In":0.04,"Out":0.71},{"In":1.8,"Out":3.045,"Speed":1.5}],
                "Audio":[{"Path":path,"Start":0.18,"In":0.42,"Out":1.18,"Volume":0.8},
                  {"Path":path,"Start":0.31,"In":2,"Out":2.63,"Volume":0.4}],
                "Microphone":{"Path":path,"Volume":1.5,"Voice":{"Enabled":true,"Strength":0.85}},
                "Sounds":{"Keyboard":true}
            }))
            .unwrap();
            let ptr = PointerTrack {
                taps: vec![0.52, 1.9, 2.3],
                ..Default::default()
            };
            Fixture {
                rt,
                p: Arc::new(p),
                ptr: Arc::new(ptr),
            }
        })
        .clone()
}
fn render(f: &Fixture, at: f64) -> Vec<Stereo> {
    let mut mix = Mixer::new(&f.rt, &f.p, &f.ptr, at, MixMode::Export, Cancel::default()).unwrap();
    let mut all = vec![];
    let mut part = vec![[0.; 2]; 8192];
    loop {
        let n = mix.read(&mut part).unwrap();
        if n == 0 {
            return all;
        }
        all.extend_from_slice(&part[..n]);
    }
}
fn queued(f: &Fixture, at: f64, size: usize) -> Vec<Stereo> {
    let token = Cancel::default();
    let mut mix = Mixer::new(&f.rt, &f.p, &f.ptr, at, MixMode::Playback, token.clone()).unwrap();
    let ring = Ring::new();
    thread::scope(|workers| {
        workers.spawn(|| {
            let result = ring.produce(|data| {
                let n = mix.read(data)?;
                Ok((n, mix.peak()))
            });
            ring.finish(result);
        });
        assert!(ring.prime().unwrap());
        let mut reader = Reader::new(&ring);
        let mut all = vec![];
        let mut block = vec![[0.; 2]; size];
        loop {
            let n = reader.read(&mut block).unwrap();
            if n == 0 {
                break;
            }
            all.extend_from_slice(&block[..n]);
        }
        assert_eq!(reader.read(&mut block).unwrap(), 0);
        all
    })
}

#[test]
fn callback_sizes_seek_and_short_tail() {
    let mut f = fixture();
    for (start, n) in [
        (0., BLOCK),
        (0.513, 389),
        (0., 8192),
        (f.p.timeline.duration() - 0.012, BLOCK),
    ] {
        let expected = render(&f, start);
        let actual = queued(&f, start, n);
        if start > 1. {
            assert_eq!(actual.len(), 576);
        }
        assert!(actual == expected);
        println!(
            "callback {n}, seek {start}, {} identical bytes",
            actual.len() * 8
        );
    }
    let mut v = f.p.to_document();
    v["Clips"] = json!(vec![json!({"In":0.1,"Out":0.18}); 9]);
    v["Audio"] = json!([]);
    f.p = Arc::new(Model::parse(v).unwrap());
    assert!(queued(&f, 0., 48000) == render(&f, 0.));
}

#[test]
fn ring_capacity_partial_read_cancel_and_failure() {
    let state = Shared::new(0., 3., 1.);
    let ring = &state.ring;
    let count = AtomicUsize::new(0);
    thread::scope(|workers| {
        workers.spawn(|| {
            let result = ring.produce(|data| {
                let i = count.fetch_add(1, Ordering::AcqRel) + 1;
                data.fill([i as f32; 2]);
                Ok((BLOCK, i as f32))
            });
            ring.finish(result);
        });
        let _guard = Interrupt(&state);
        assert!(ring.prime().unwrap());
        let deadline = Instant::now() + Duration::from_secs(2);
        while count.load(Ordering::Acquire) < 6 && Instant::now() < deadline {
            thread::yield_now();
        }
        assert_eq!(count.load(Ordering::Acquire), 6);
        let mut reader = Reader::new(ring);
        let mut data = [[0.; 2]; 389];
        assert_eq!(reader.read(&mut data).unwrap(), 389);
        assert_eq!(reader.peak(), 1.);
        assert_eq!(data, [[1.; 2]; 389]);
        assert_eq!(count.load(Ordering::Acquire), 6);
        ring.stop();
        assert_eq!(reader.read(&mut data).unwrap(), 0);
    });
    let r = Ring::new();
    r.finish(Err("decoder".into()));
    assert_eq!(r.prime().unwrap_err(), "decoder");
    assert_eq!(Reader::new(&r).read(&mut [[0.; 2]]).unwrap_err(), "decoder");
}

#[derive(Clone, Default)]
struct Sim {
    output: Arc<Mutex<Vec<Stereo>>>,
    occupied: [bool; 3],
    stalled: bool,
    fail: bool,
}
impl Device for Sim {
    fn available(&mut self, i: usize) -> Result<bool> {
        assert!(self.occupied[i]);
        if self.stalled {
            return Ok(false);
        }
        self.occupied[i] = false;
        Ok(true)
    }
    fn position(&mut self) -> Option<u32> {
        Some((self.output.lock().unwrap().len().saturating_sub(BLOCK * 2) * 8) as u32)
    }
    fn submit(&mut self, i: usize, data: &[Stereo]) -> Result<()> {
        assert!(!self.occupied[i]);
        self.occupied[i] = true;
        if self.fail {
            return Err("device failure".into());
        }
        self.output.lock().unwrap().extend_from_slice(data);
        Ok(())
    }
    fn wait(&mut self) -> Result<()> {
        thread::sleep(Duration::from_millis(1));
        Ok(())
    }
}
fn until(done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !done() {
        assert!(Instant::now() < deadline, "simulation timed out");
        thread::sleep(Duration::from_millis(1));
    }
}
fn join(play: &mut Playback) {
    until(|| play.worker.as_ref().unwrap().is_finished());
    play.stop();
}
#[test]
fn callback_matches_export_and_ends_cleanly() {
    fn assert_send<T: Send>() {}
    assert_send::<Playback>();
    let f = fixture();
    let expected = render(&f, 0.);
    let sim = Sim::default();
    let result = sim.output.clone();
    let mut play = Playback::spawn(f.rt, f.p, f.ptr, 0., 1., || Ok(sim)).unwrap();
    join(&mut play);
    play.stop();
    assert!(play.time().is_none());
    assert_eq!(play.peak(), 0.);
    assert_eq!(play.error(), None);
    assert!(*result.lock().unwrap() == expected);
}
#[test]
fn stop_stalled_device_and_change_gain() {
    let f = fixture();
    let sim = Sim {
        stalled: true,
        ..Default::default()
    };
    let data = sim.output.clone();
    let mut play = Playback::spawn(f.rt, f.p, f.ptr, 0., 1., || Ok(sim)).unwrap();
    until(|| data.lock().unwrap().len() == 3 * BLOCK);
    assert!(play.time().is_some());
    let peak = play.peak();
    assert!(peak > 0.);
    play.set_gain(0.5);
    assert_eq!(play.peak(), peak * 0.5);
    play.set_gain(-0.1);
    assert_eq!(play.peak(), 0.);
    let start = Instant::now();
    play.stop();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(data.lock().unwrap().len(), 3 * BLOCK);
    assert!(play.error().is_none());
}
#[test]
fn error_forwarding_and_empty_snapshot() {
    let f = fixture();
    let mut fail = Playback::spawn(f.rt.clone(), f.p.clone(), f.ptr.clone(), 0., 1., || {
        Ok(Sim {
            fail: true,
            ..Default::default()
        })
    })
    .unwrap();
    join(&mut fail);
    assert_eq!(fail.error().as_deref(), Some("device failure"));
    let mut doc = f.p.to_document();
    doc["SourceMuted"] = true.into();
    doc["Microphone"] = json!(null);
    doc["Audio"] = json!([]);
    doc["Sounds"] = json!({});
    let p = Arc::new(Model::parse(doc.clone()).unwrap());
    let mut silent = Playback::spawn(f.rt.clone(), p, f.ptr.clone(), 0., 1., || -> Result<Sim> {
        panic!("silent playback must not open output")
    })
    .unwrap();
    join(&mut silent);
    assert!(silent.error().is_none());
    assert!(silent.time().is_none());
    doc["SourceMuted"] = false.into();
    doc["Source"] = json!(env::temp_dir().join("missing-synthetic-signal.wav"));
    let p = Arc::new(Model::parse(doc).unwrap());
    let mut bad = Playback::spawn(f.rt, p, f.ptr, 0., 1., || Ok(Sim::default())).unwrap();
    join(&mut bad);
    assert!(bad.error().is_some());
}

#[test]
fn no_device_and_repeated_stop_are_distinct() {
    let f = fixture();
    let mut unavailable = Playback::spawn(
        f.rt.clone(),
        f.p.clone(),
        f.ptr.clone(),
        0.,
        1.,
        || -> Result<Sim> { Err("no endpoint".into()) },
    )
    .unwrap();
    join(&mut unavailable);
    assert_eq!(unavailable.error().as_deref(), Some("no endpoint"));
    for pass in 0..24 {
        let mut p = Playback::spawn(f.rt.clone(), f.p.clone(), f.ptr.clone(), 0., 1., || {
            Ok(Sim {
                stalled: true,
                ..Default::default()
            })
        })
        .unwrap();
        if pass % 3 == 1 {
            thread::sleep(Duration::from_millis(2));
        }
        if pass % 3 == 2 {
            until(|| p.peak() > 0.);
        }
        let state = Arc::downgrade(&p.state);
        p.stop();
        p.stop();
        assert!(p.worker.is_none() && p.error().is_none() && p.time().is_none());
        drop(p);
        assert!(state.upgrade().is_none());
    }
}

#[test]
fn stop_before_prime_and_while_waiting_for_a_slow_decoder() {
    use std::sync::mpsc::sync_channel;
    for available in [0, 1, 2, 3, 6] {
        let state = Shared::new(0., 60., 1.);
        let (have, queued) = sync_channel(1);
        let (ack, allow) = sync_channel(1);
        thread::scope(|scope| {
            let ring = &state.ring;
            let producer = scope.spawn(move || {
                let mut next = 0;
                let result = ring.produce(|block| {
                    if next == available {
                        have.send(()).unwrap();
                        allow.recv_timeout(Duration::from_secs(2)).unwrap();
                    }
                    next += 1;
                    block.fill([1.; 2]);
                    Ok((BLOCK, 1.))
                });
                ring.finish(result);
            });
            let worker = scope.spawn(|| {
                if !ring.prime().unwrap() {
                    return 0;
                }
                let mut reader = Reader::new(ring);
                let mut output = vec![[0.; 2]; BLOCK * 8];
                reader.read(&mut output).unwrap()
            });
            queued.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(!worker.is_finished());
            state.interrupt();
            let emitted = worker.join().unwrap();
            assert_eq!(emitted, 0);
            ack.send(()).unwrap();
            producer.join().unwrap();
            assert!(!ring.prime().unwrap());
            assert_eq!(Reader::new(ring).read(&mut [[0.; 2]]).unwrap(), 0);
        });
    }
}
