//! Opt-in real-device tests, using only short test patterns and a generated tone.
use super::*;
use std::process::Command;

fn tool(name: &str) -> Command {
    let mut cmd = Command::new(env("MIO_FFMPEG_DIR").join(name));
    cmd.env_remove("FFREPORT").args(["-v", "error"]);
    cmd
}
fn synthetic(h: &Host, dir: &Path, size: &str) -> Editor {
    let path = dir.join(format!("surface-source-{size}.mp4"));
    let output = tool("ffmpeg.exe")
        .args([
            "-nostdin",
            "-n",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=s={size}:r=60:d=2"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=987:sample_rate=48000:duration=2",
            "-c:v",
            "libx264",
            "-qp",
            "16",
            "-bf",
            "2",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Editor::open(&path, &h.codecs().unwrap()).unwrap()
}
fn inspect_timing(path: &Path, fps: u32, count: u64, width: u32, height: u32) {
    let output=tool("ffprobe.exe").args(["-protocol_whitelist","file","-show_streams","-show_frames","-show_entries","stream=codec_type,codec_name,start_time,width,height,color_space,color_primaries,color_transfer,pix_fmt,avg_frame_rate,duration,sample_rate,nb_frames:frame=media_type,pts_time","-of","json"]).arg(path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: Value = serde_json::from_slice(&output.stdout).unwrap();
    let streams = data["streams"].as_array().unwrap();
    assert_eq!(streams.len(), 2, "{data}");
    let v = &streams[0];
    let a = &streams[1];
    assert_eq!(v["codec_name"], "h264");
    assert_eq!(v["pix_fmt"], "yuv420p");
    assert_eq!(v["width"], width);
    assert_eq!(v["height"], height);
    assert_eq!(v["avg_frame_rate"], format!("{fps}/1"), "{v}");
    assert_eq!(v["nb_frames"], count.to_string());
    for field in ["color_space", "color_primaries", "color_transfer"] {
        assert_eq!(v[field], "bt709");
    }
    assert_eq!(a["codec_name"], "aac");
    assert_eq!(a["sample_rate"], "48000");
    for s in streams {
        assert_eq!(s["start_time"], "0.000000");
        let duration = s["duration"].as_str().unwrap().parse::<f64>().unwrap();
        assert!((duration - count as f64 / fps as f64).abs() < 0.001, "{s}");
    }
    let mut n = 0;
    for frame in data["frames"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["media_type"] == "video")
    {
        let pts = frame["pts_time"].as_str().unwrap().parse::<f64>().unwrap();
        assert!(
            (pts - n as f64 / fps as f64).abs() < 0.000001,
            "frame {n} at {pts}"
        );
        n += 1;
    }
    assert_eq!(n, count);
}

fn inspect(path: &Path, fps: u32, count: u64, width: u32, height: u32) -> Vec<u8> {
    inspect_timing(path, fps, count, width, height);
    let audio = tool("ffmpeg.exe")
        .args(["-nostdin", "-protocol_whitelist", "file", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-c:a", "copy", "-f", "adts", "pipe:1"])
        .output()
        .unwrap();
    assert!(
        audio.status.success() && audio.stdout.len() > 10000,
        "AAC packet extraction for {width}x{height} @ {fps}: {}, {} bytes, {}",
        audio.status, audio.stdout.len(), String::from_utf8_lossy(&audio.stderr)
    );
    audio.stdout
}

#[test]
#[ignore = "Requires local NVIDIA NVENC and DXGI hardware decoder"]
fn direct_audio_timing_cancel_retry() {
    let (h, _, dir) = fixture();
    let e = synthetic(&h, &dir, "1280x720");
    let snap = || {
        let mut s = Snapshot::from_editor(&e, true);
        s.nvenc = true;
        s
    };
    let dest = dir.join("resident.mp4");
    fs::write(&dest, b"previous").unwrap();
    let o = snap()
        .options(dest.clone(), "mp4", 1080, 60, "standard", true)
        .unwrap();
    h.movie.start(h.clone(), snap(), o.clone()).unwrap();
    let start = Instant::now();
    while h.movie.status()["progress"].as_f64().unwrap() <= 0.1 {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            h.movie.status()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let stop = Instant::now();
    h.movie.cancel(false);
    assert_eq!(wait(&h)["state"], "cancelled");
    assert!(stop.elapsed() < Duration::from_secs(5));
    assert_eq!(fs::read(&dest).unwrap(), b"previous");
    println!("NVENC cancellation {:?}", stop.elapsed());
    let mut bad = o.clone();
    bad.width = 1918;
    h.movie.start(h.clone(), snap(), bad).unwrap();
    assert_eq!(wait(&h)["state"], "error");
    assert_eq!(fs::read(&dest).unwrap(), b"previous");
    let mut expected = None;
    for (direct, fps, quality, cq) in [
        (false, 30, "standard", 0),
        (true, 60, "standard", 21),
        (true, 24, "small", 27),
        (true, 25, "high", 16),
        (true, 30, "standard", 21),
        (true, 50, "standard", 21),
    ] {
        let mut s = snap();
        s.nvenc = direct;
        let o = s
            .options(dest.clone(), "mp4", 720, fps, quality, direct)
            .unwrap();
        h.movie.start(h.clone(), s, o.clone()).unwrap();
        let status = wait(&h);
        let r = &status["report"];
        println!("Direct={direct}, {fps} fps, {r}");
        assert_eq!(status["state"], "done", "{status}");
        assert_eq!(r["has_audio"], true);
        assert_eq!(r["frames"], 2 * fps);
        let t = &r["transport"];
        if direct {
            assert_eq!(r["codec"], "h264_nvenc_d3d11");
            assert_eq!(t["decode"], "DXGI NV12");
            assert_eq!(t["upload_bytes"], 0);
            assert_eq!(t["readback_bytes"], 0);
            assert_eq!(t["quality"], cq);
            let slots = t["encoder_slots"].as_u64().unwrap();
            assert!((1..=32).contains(&slots));
            assert_eq!(t["encoder_texture_bytes"], slots * 1280 * 720 * 3 / 2);
        } else {
            assert_eq!(r["codec"], "libx264");
            assert!(t["readback_bytes"].as_u64().unwrap() > 0);
        }
        let audio = inspect(&dest, fps, 2 * fps as u64, o.width, o.height);
        if quality == "standard" {
            if let Some(reference) = &expected {
                assert!(reference == &audio, "AAC packets changed");
            } else {
                expected = Some(audio);
            }
        }
    }
    assert!(fs::read_dir(&dir).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".mio-")
    }));
}

#[test]
#[ignore = "Requires local NVIDIA NVENC and DXGI hardware decoder"]
fn direct_uhd_audio() {
    let (h, _, dir) = fixture();
    let e = synthetic(&h, &dir, "3840x2160");
    let mut s = Snapshot::from_editor(&e, true);
    s.nvenc = true;
    let path = dir.join("resident-uhd.mp4");
    let o = s
        .options(path.clone(), "mp4", 2160, 60, "high", true)
        .unwrap();
    h.movie.start(h.clone(), s, o).unwrap();
    let status = wait(&h);
    assert_eq!(status["state"], "done", "{status}");
    let r = &status["report"];
    let t = &r["transport"];
    println!("4K 60 CQ16 {r}");
    assert_eq!(t["decode"], "DXGI NV12");
    assert_eq!(t["surfaces"], 120);
    assert_eq!(t["readback_bytes"], 0);
    assert_eq!(t["upload_bytes"], 0);
    assert_eq!(t["quality"], 16);
    assert!(t["encoder_slots"].as_u64().unwrap() <= 32);
    inspect(&path, 60, 120, 3840, 2160);
}

#[test]
#[ignore = "Isolated software MP4 format acceptance with a generated audio/video source"]
fn mp4_software_each_rate_size_quality_and_burn_with_audio_pts() {
    let (h, _, dir) = fixture();
    let mut e = synthetic(&h, &dir, "320x180");
    let source = e.history.current().clone();
    for (fps, edge, width, height, quality, burn) in [
        (24,720,1280,720,"standard",true),
        (25,1080,1080,1920,"small",false),
        (30,1440,1440,1440,"high",true),
        (50,720,1800,720,"small",false),
        (60,2160,3840,2160,"standard",true),
    ] {
        let seconds = 3. / fps as f64;
        let mut doc = source.remove_ranges(&[(seconds,source.timeline.duration())],0.).unwrap().0.to_document();
        doc["Scene"]["Aspect"] = json!(width as f64 / height as f64);
        e.commit(Model::parse(doc).unwrap());
        e.change_caption(-1,0.,seconds.min(e.history.current().timeline.duration()),"subtitle".into()).unwrap();
        let original=e.history.current().clone();
        let snap=Snapshot::from_editor(&e,burn);
        assert_eq!(snap.model.visual[1].is_empty(),!burn);
        let path=dir.join(format!("matrix-{fps}-{edge}.mp4"));
        let options=snap.options(path.clone(),"mp4",edge,fps,quality,false).unwrap();
        assert_eq!((options.width,options.height),(width,height));
        h.movie.start(h.clone(),snap,options).unwrap();
        let state=wait(&h);
        assert_eq!(state["state"],"done","{state}");
        assert_eq!(state["report"]["frames"],3);
        assert_eq!(state["report"]["has_audio"],true);
        inspect_timing(&path,fps,3,width,height);
        println!("mp4 {width}x{height} {fps}fps {quality} burn={burn} 3 frames, H264/AAC 48000 Hz");
        assert!(Arc::ptr_eq(e.history.current(),&original));
    }
}
