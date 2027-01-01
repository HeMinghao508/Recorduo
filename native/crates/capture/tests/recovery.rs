use mio_capture::{Cancel, files::*};
use mio_media::Codecs;
use std::{
    env,
    fs::{self, File},
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

fn fixture() -> PathBuf {
    let dir = env::temp_dir().join(format!("capture-{}", Uuid::new_v4().simple()));
    fs::create_dir(&dir).unwrap();
    dir
}
#[test]
fn fragment_remux_truncation_and_preservation() {
    let folder = fixture();
    let dir = PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    let codecs = Codecs::open(&dir).unwrap();
    for audio in [true, false] {
        let path = folder.join(format!("模拟 中断 {audio}.mp4"));
        let mut cmd = Command::new(dir.join("ffmpeg.exe"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.current_dir(&dir).env_remove("FFREPORT").args([
            "-v",
            "error",
            "-nostdin",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=160x90:r=30:d=4",
        ]);
        if audio {
            cmd.args([
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=4",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
            ]);
        }
        assert!(
            cmd.args([
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-g",
                "15",
                "-bf",
                "0",
                "-threads",
                "1",
                "-movflags",
                "frag_keyframe+empty_moov+default_base_moof"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success()
        );
        let full = fs::read(&path).unwrap();
        let raw = full
            .windows(4)
            .enumerate()
            .filter_map(|(i, x)| (x == b"moof").then_some(i))
            .collect::<Vec<_>>();
        assert!(raw.len() >= 6);
        let interrupted = &full[..raw[6] - 4];
        fs::write(&path, interrupted).unwrap();
        let hash = || {
            let mut cmd = Command::new(dir.join("ffmpeg.exe"));
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let output = cmd
                .current_dir(&dir)
                .env_remove("FFREPORT")
                .args([
                    "-v",
                    "error",
                    "-nostdin",
                    "-protocol_whitelist",
                    "file",
                    "-i",
                ])
                .arg(&path)
                .args([
                    "-map",
                    "0:v:0",
                    "-frames:v",
                    "33",
                    "-c:v",
                    "copy",
                    "-f",
                    "streamhash",
                    "-hash",
                    "sha256",
                    "pipe:1",
                ])
                .output()
                .unwrap();
            assert!(output.status.success() && output.stdout.len() > 64);
            output.stdout
        };
        let before = hash();
        let cancel = Cancel::default();
        cancel.cancel();
        assert!(recover(&dir, &path, "中止", 1.45, &cancel).is_err());
        assert!(fs::read(&path).unwrap() == interrupted);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let locked = File::options()
                .read(true)
                .share_mode(1)
                .open(&path)
                .unwrap();
            let error = recover(&dir, &path, "替换受限", 1.45, &Cancel::default())
                .err()
                .unwrap();
            assert!(error.contains("替换受限") && error.contains(&*path.to_string_lossy()));
            drop(locked);
            assert!(fs::read(&path).unwrap() == interrupted);
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        }
        let info = recover(
            &dir,
            &path,
            "驱动超时",
            if audio { 1.45 } else { 0. },
            &Cancel::default(),
        )
        .unwrap();
        assert_eq!(info.has_audio, audio);
        assert!(
            (info.duration - if audio { 1.45 } else { 3. }).abs() < 0.08,
            "{}",
            info.duration
        );
        assert_eq!(hash(), before);
        assert!(codecs.frame_png(&path, 0.5).is_ok());
        fs::write(&path, &full[..raw[0] - 4]).unwrap();
        let error = recover(&dir, &path, "无完整分片", 1., &Cancel::default())
            .err()
            .unwrap();
        assert!(error.contains("无完整分片") && error.contains(&*path.to_string_lossy()));
        assert!(fs::read(&path).unwrap() == full[..raw[0] - 4]);
        fs::remove_file(&path).unwrap();
    }
    assert!(fs::read_dir(&folder).unwrap().next().is_none());
    fs::remove_dir(folder).unwrap();
}
#[test]
fn mic_collision_unconfirmed_take_and_lock_delay() {
    let folder = fixture();
    let path = folder.join("clip.mp4");
    let take = Uuid::new_v4();
    let other = Uuid::new_v4();
    let staged = stage(&path, take);
    let prior = microphone(&path);
    assert_eq!(
        staged.file_name().unwrap(),
        format!(".mio-{}.flac", take.simple()).as_str()
    );
    fs::write(&prior, b"prior").unwrap();
    assert!(validate_output(&path, true).is_err());
    assert!(validate_output(&path, false).is_ok());
    fs::write(&staged, b"new").unwrap();
    assert_eq!(finalize_microphone(&path, take, true).unwrap(), staged);
    assert_eq!(fs::read(&prior).unwrap(), b"prior");
    fs::write(stage(&path, other), b"not flushed").unwrap();
    assert!(finalize_microphone(&path, other, false).is_err());
    assert!(!stage(&path, other).exists());
    assert!(staged.exists());
    fs::remove_file(&prior).unwrap();
    assert_eq!(finalize_microphone(&path, take, true).unwrap(), prior);
    assert!(!staged.exists());
    fs::write(&path, b"file").unwrap();
    assert!(validate_output(&path, false).is_err());
    let busy = File::open(&path).unwrap();
    let unlock = thread::spawn(move || {
        thread::sleep(Duration::from_millis(102));
        drop(busy);
    });
    let start = Instant::now();
    wait_for_file(&path, &Cancel::default()).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(100));
    unlock.join().unwrap();
    let busy = File::open(&path).unwrap();
    let cancel = Cancel::default();
    let other = cancel.clone();
    thread::scope(|s| {
        s.spawn(move || {
            thread::sleep(Duration::from_millis(15));
            other.cancel();
        });
        assert!(wait_for_file(&path, &cancel).is_err());
    });
    drop(busy);
    fs::remove_file(path).unwrap();
    fs::remove_file(prior).unwrap();
    fs::remove_dir(folder).unwrap();
}
