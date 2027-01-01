//! End-to-end parent/child protocol through real redirected handles. Nothing
//! here enumerates or opens a user device or window.
use mio_capture::{
    Result,
    protocol::{Command, Request, SWITCH, Stage, Status},
    session::{Companions, Recorder},
    source::Source,
    worker,
};
use mio_pointer::PointerTrack;
use std::{
    env, fs,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
struct Fake(Mutex<Vec<bool>>);
impl Companions for Fake {
    fn begin(&self, _: &Request) -> Result<()> {
        Ok(())
    }
    fn running(&self, v: bool) {
        self.0.lock().unwrap().push(v);
    }
    fn finish_pointer(&self) -> Result<PointerTrack> {
        Ok(PointerTrack::default())
    }
    fn finish_camera(&self) -> Result<Option<serde_json::Value>> {
        Err("模拟摄像头断开".into())
    }
    fn dispose(&self) {}
}
fn capture(req: Request, ctl: &worker::Control) -> Result<()> {
    if req.fps == 1 {
        return Err("模拟启动失败".into());
    }
    if req.fps == 4 {
        thread::sleep(Duration::from_secs(50));
        return Err("无首帧时应已终止".into());
    }
    if req.fps == 6 {
        use std::os::windows::fs::OpenOptionsExt;
        let _held = fs::File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(req.path)
            .map_err(|e| e.to_string())?;
        ctl.stage(Stage::Recording)?;
        // A child stalled in a driver call cannot poll the control pipe.
        // Only the dedicated parent watcher can end this worker promptly.
        thread::sleep(Duration::from_secs(12));
        return Err("失去父进程后仍占用文件".into());
    }
    ctl.stage(Stage::Recording)?;
    ctl.stage(Stage::Recording)?;
    if req.fps == 2 {
        thread::sleep(Duration::from_millis(50));
        return Err("模拟工作进程异常".into());
    }
    if req.fps == 5 {
        std::process::exit(11)
    }
    loop {
        match ctl.next(Duration::from_secs(6))? {
            Some(Command::Pause) => {
                if req.fps == 3 {
                    continue;
                }
                thread::sleep(Duration::from_millis(80));
                ctl.stage(Stage::Paused)?;
            }
            Some(Command::Resume) => ctl.stage(Stage::Recording)?,
            Some(Command::Stop) => break,
            None => return Err("未收到模拟命令".into()),
        }
    }
    ctl.stage(Stage::Finalizing)?;
    if req.fps == 3 {
        let dir = std::path::PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_media::Codecs::open(&dir)?;
        let mut cmd = std::process::Command::new(dir.join("ffmpeg.exe"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let generated = cmd
            .current_dir(dir)
            .env_remove("FFREPORT")
            .args([
                "-nostdin",
                "-n",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=160x90:r=30:d=1",
                "-c:v",
                "libx264",
                "-g",
                "15",
                "-threads",
                "1",
                "-movflags",
                "frag_keyframe+empty_moov+default_base_moof",
            ])
            .arg(&req.path)
            .status()
            .map_err(|e| e.to_string())?;
        assert!(generated.success());
        thread::sleep(Duration::from_secs(50));
        return Err("卡住时应已终止".into());
    }
    let file = fs::File::options()
        .write(true)
        .create_new(true)
        .open(req.path)
        .map_err(|e| e.to_string())?;
    drop(file);
    ctl.send(Status::MicError("模拟麦克风断开".into()))
}
fn main() -> Result<()> {
    if env::args().nth(1).as_deref() == Some(SWITCH) {
        std::process::exit(worker::run(capture));
    }
    let dir = env::temp_dir().join(uuid::Uuid::new_v4().simple().to_string());
    fs::create_dir(&dir).unwrap();
    let path = dir.join("录制 session.mp4");
    let src = Source::Display {
        monitor: 1,
        device: "虚拟桌面".into(),
        screen: Default::default(),
    };
    let ffmpeg = std::path::PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    if env::args().nth(1).as_deref() == Some("--fixture-parent") {
        let video = std::path::PathBuf::from(env::args_os().nth(2).unwrap());
        let controller = Recorder::new(ffmpeg);
        controller.start(
            Request::new(&src, &video, 6, None, None)?,
            Arc::new(Fake(Default::default())),
        )?;
        assert!(fs::File::open(&video).is_err());
        fs::remove_dir(dir).unwrap();
        // Intentionally skip Drop on this isolated fixture parent.
        std::process::exit(0);
    }
    {
        use std::os::windows::process::CommandExt;
        let orphan = dir.join("orphan.mp4");
        let status = std::process::Command::new(env::current_exe().unwrap())
            .creation_flags(0x08000000)
            .arg("--fixture-parent")
            .arg(&orphan)
            .status()
            .unwrap();
        assert!(status.success() && orphan.exists());
        let timer = Instant::now();
        mio_capture::files::wait_for_file(&orphan, &mio_capture::Cancel::default())?;
        assert!(timer.elapsed() < Duration::from_secs(4));
        fs::remove_file(orphan).unwrap();
        println!("PASS parent exit interrupts orphaned synthetic capture");
    }
    let cases: &[u32] = if env::args().any(|x| x == "--watchdogs") {
        &[4, 3, 1, 2, 5, 60]
    } else {
        &[1, 2, 5, 60]
    };
    for &fps in cases {
        let recorder = Recorder::new(ffmpeg.clone());
        let side = Arc::new(Fake(Default::default()));
        let request = Request::new(&src, &path, fps, None, None)?;
        let now = Instant::now();
        let result = recorder.start(request, side.clone());
        if fps == 4 {
            assert_eq!(result.unwrap_err(), "录制启动超时");
            assert!((20..26).contains(&now.elapsed().as_secs()));
            assert!(!path.exists());
            continue;
        }
        if fps == 1 {
            assert_eq!(result.unwrap_err(), "模拟启动失败");
            continue;
        }
        result?;
        if fps == 2 || fps == 5 {
            for _ in 0..200 {
                if recorder.status().error.is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                recorder.status().error.as_deref(),
                Some(if fps == 2 {
                    "模拟工作进程异常"
                } else {
                    "录制进程意外退出"
                })
            );
            continue;
        }
        if fps == 3 {
            let time = Instant::now();
            assert!(!recorder.pause(true));
            assert!((3..6).contains(&time.elapsed().as_secs()));
            let time = Instant::now();
            let recording = recorder.stop()?;
            assert!((8..16).contains(&time.elapsed().as_secs()));
            assert!(
                recording
                    .recovery_reason
                    .as_deref()
                    .unwrap_or_default()
                    .contains("finalizing")
            );
            let info = mio_media::Codecs::open(&ffmpeg)?.probe(&path)?;
            assert!((info.duration - 1.).abs() < 0.1);
            fs::remove_file(&path).unwrap();
            continue;
        }
        assert_eq!(recorder.status().stage, Stage::Recording);
        thread::scope(|scope| {
            let first = scope.spawn(|| recorder.pause(true));
            thread::sleep(Duration::from_millis(15));
            let second = scope.spawn(|| recorder.pause(true));
            assert!(!recorder.pause(false));
            assert!(first.join().unwrap() && second.join().unwrap());
        });
        let elapsed = recorder.status().elapsed;
        thread::sleep(Duration::from_millis(25));
        assert_eq!(elapsed, recorder.status().elapsed);
        assert!(recorder.pause(true) && recorder.pause(false) && recorder.pause(false));
        let recording = thread::scope(|s| {
            let pending = s.spawn(|| recorder.pause(true));
            thread::sleep(Duration::from_millis(15));
            let stop = s.spawn(|| recorder.stop().unwrap());
            let result = recorder.stop().unwrap();
            assert!(!pending.join().unwrap());
            assert!(Arc::ptr_eq(&stop.join().unwrap(), &result));
            result
        });
        assert_eq!(
            recording.microphone_error.as_deref(),
            Some("模拟麦克风断开")
        );
        assert_eq!(recording.camera_error.as_deref(), Some("模拟摄像头断开"));
        assert_eq!(recorder.status().stage, Stage::Done);
        assert_eq!(*side.0.lock().unwrap(), [true, false, true, false]);
        recorder.dispose();
        recorder.dispose();
    }
    fs::remove_file(&path).unwrap();
    fs::remove_dir(&dir).unwrap();
    println!(
        "PASS private UTF-8 pipes, bounded controls, duplicate pause, stop in flight, child failures"
    );
    Ok(())
}
