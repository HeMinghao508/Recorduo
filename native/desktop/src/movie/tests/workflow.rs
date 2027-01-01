//! Opt-in capture -> editor -> saved project -> export acceptance.
//! File pickers are replaced with fixed paths in a new disposable directory.
use super::*;
use std::{os::windows::process::CommandExt, process::Command};
#[path = "../../../../crates/capture/src/screen/workflow_probe.rs"]
mod probe;

const RATE: u32 = 60;

fn signals(
    dir: &Path,
    fixture: &Path,
    data: &Value,
    mic: &Path,
    independent: &Path,
) -> (&'static str, Option<u64>) {
    // New fixtures must carry the recorder's own sidecar. Only the old
    // metadata schema permits synthesizing the 2 kHz track after capture.
    let mut cmd = Command::new(dir.join("ffmpeg.exe"));
    cmd.creation_flags(0x08000000)
        .current_dir(dir)
        .env_remove("FFREPORT")
        .args(["-v", "error", "-nostdin", "-n"]);
    let recorded = match (data.get("mic_samples"), data.get("mic_marks")) {
        (None, None) => {
            cmd.args(["-f", "lavfi", "-i",
                r"aevalsrc=0.32*sin(2*PI*2000*t)*(between(t\,0.98\,1.08)+between(t\,4.2\,4.3)):s=48000:d=6"]);
            None
        }
        (Some(samples), Some(marks)) => {
            let count = samples
                .as_u64()
                .filter(|&n| n > 0)
                .expect("invalid mic_samples");
            assert_eq!(marks, &json!([0.98, 4.2]));
            let captured = fixture.join("capture.mic.flac");
            assert!(captured.is_file(), "capture.json requires capture.mic.flac");
            fs::copy(&captured, mic).unwrap();
            cmd.args(["-protocol_whitelist", "file", "-f", "flac", "-i"])
                .arg(mic);
            Some(count)
        }
        _ => panic!("incomplete microphone metadata in capture.json"),
    };
    // The 3 kHz cue remains independent of the recorded clip clock.
    cmd.args([
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.32*sin(2*PI*3000*t):s=48000:d=0.10",
        "-map",
        "0:a",
    ]);
    if recorded.is_some() {
        // Decode the copied sidecar without replacing it. Bound the PCM
        // readback well beyond the six-second synthetic capture.
        cmd.args([
            "-t", "7", "-ar", "48000", "-ac", "1", "-f", "s16le", "pipe:1",
        ]);
    } else {
        cmd.args(["-c:a", "flac"]).arg(mic);
    }
    let out = cmd
        .args(["-map", "1:a", "-c:a", "pcm_s16le"])
        .arg(independent)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if let Some(samples) = recorded {
        assert_eq!(out.stdout.len() as u64, samples.checked_mul(2).unwrap());
        ("capture_worker", Some(samples))
    } else {
        ("legacy_synthetic", None)
    }
}

fn snapshot(host: &Host) -> Snapshot {
    Snapshot::from_editor(host.editor.lock().unwrap().as_ref().unwrap(), true)
}

fn save_cut_and_reopen(host: &Shared, project: &Path, independent: &Path) {
    {
        let mut lock = host.editor.lock().unwrap();
        let editor = lock.as_mut().unwrap();
        let mut doc = editor.history.current().to_document();
        doc["Audio"] = json!([{
            "Path":independent,"Start":2.15,"In":0.,"Out":0.10,"SourceDuration":0.10,
            "Speed":1.0,"Volume":1.0
        }]);
        editor.commit(Model::parse(doc).unwrap());
    }
    for at in [0.70, 1.40] {
        crate::edit(host, "split".into(), 0, at, 0.).unwrap();
    }
    let before = snapshot(host).model;
    assert_eq!(before.timeline.clips().len(), 3);
    let edit = crate::edit(host, "delete".into(), 1, 0., 0.).unwrap();
    let after = snapshot(host).model;
    assert_eq!(after.timeline.clips().len(), 2);
    assert!((after.timeline.duration() - before.timeline.duration() + 0.7).abs() < 1e-6);
    assert!((after.timeline.locate(0.70).1 - 1.40).abs() < 1e-6);
    assert_eq!(after.music[0].start, 2.15);
    assert_eq!(after.music, before.music);
    crate::edit(host, "undo".into(), 0, 0., 0.).unwrap();
    assert!(Arc::ptr_eq(&snapshot(host).model, &before));
    let redo = crate::edit(host, "redo".into(), 0, 0., 0.).unwrap();
    assert!(Arc::ptr_eq(&snapshot(host).model, &after));
    assert_eq!(redo["clips"], edit["clips"]);
    // A stale revision may not replace the project on disk.
    let stale = edit["revision"].as_u64().unwrap();
    let current = redo["revision"].as_u64().unwrap();
    let original = fs::read(project).unwrap();
    assert!(crate::documents::save_document(host, false, stale).is_err());
    assert_eq!(fs::read(project).unwrap(), original);
    crate::documents::auto_save(host, current).unwrap();
    assert!(host.recovery().exists());
    let saved = crate::documents::save_document(host, false, current)
        .unwrap()
        .unwrap();
    assert_eq!(saved["dirty"], false);
    assert!(saved["warning"].is_null());
    assert!(!host.recovery().exists());
    let on_disk: Value = serde_json::from_slice(&fs::read(project).unwrap()).unwrap();
    assert_eq!(on_disk["Source"], "./capture.mp4");
    assert_eq!(on_disk["PointerPath"], "./capture.miopointer");
    assert_eq!(on_disk["Microphone"]["Path"], "./capture.mic.flac");
    assert_eq!(on_disk["Audio"][0]["Path"], "./independent.wav");
    crate::documents::discard_document(host).unwrap();
    assert!(host.editor.lock().unwrap().is_none());
    let reopened = host.install(project.to_owned()).unwrap();
    assert_eq!(reopened["clips"], saved["clips"]);
    assert_eq!(reopened["dirty"], false);
    let restored = snapshot(host);
    assert_eq!(restored.model.to_document(), after.to_document());
    assert_eq!(restored.pointer.samples.len(), 2);
}

fn export(host: &Shared, out: &Path, source: &Path, independent: &Path) -> Value {
    let begin = |path: &Path| {
        let snap = snapshot(host);
        let options = snap
            .options(path.to_owned(), "mp4", 720, RATE, "standard", false)
            .unwrap();
        host.movie.start(host.clone(), snap, options).unwrap();
    };
    let alias = out.with_file_name("alias.mp4");
    fs::hard_link(independent, &alias).unwrap();
    for protected in [source, alias.as_path()] {
        let original = fs::read(protected).unwrap();
        begin(protected);
        let status = wait(host);
        assert_eq!(status["state"], "error", "{status}");
        assert!(
            status["error"].as_str().unwrap().contains("不能覆盖"),
            "{status}"
        );
        assert_eq!(fs::read(protected).unwrap(), original);
    }
    fs::write(out, b"keep previous export").unwrap();
    begin(out);
    let start = Instant::now();
    loop {
        let status = host.movie.status();
        assert_eq!(status["state"], "running", "{status}");
        if status["progress"].as_f64().unwrap() > 0.12 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{status}");
        std::thread::sleep(Duration::from_millis(5));
    }
    crate::movie::export_cancel(host);
    assert_eq!(wait(host)["state"], "cancelled");
    assert_eq!(fs::read(out).unwrap(), b"keep previous export");
    begin(out);
    let result = wait(host);
    assert_eq!(result["state"], "done", "{result}");
    assert_eq!(result["progress"], 1.);
    assert_eq!(result["report"]["has_audio"], true);
    assert!(fs::read_dir(out.parent().unwrap()).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".mio-")
    }));
    result["report"].clone()
}

#[test]
#[ignore = "Generated WGC input only. Run native/desktop/check-workflow.ps1"]
fn capture_edit_save_export_av() {
    let fixture = env("MIO_WORKFLOW_DIR");
    let root = env("MIO_ORACLE_DIR");
    assert!(
        fixture
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("check-workflow-")
    );
    assert_eq!(root.parent(), Some(fixture.as_path()));
    assert!(fs::read_dir(&root).unwrap().next().is_none());
    let dir = env("MIO_FFMPEG_DIR");
    let host = Arc::new(Host {
        home: dir.parent().unwrap().to_owned(),
        data: Some(root.join("profile")),
        videos: Some(root.clone()),
        smoke: true,
        ..Default::default()
    });
    // The application creates its private profile before the editor starts.
    fs::create_dir(host.profile()).unwrap();
    let source = root.join("capture.mp4");
    let project = source.with_extension("recorduo");
    let mic = mio_capture::files::microphone(&source);
    let independent = root.join("independent.wav");
    let output = root.join("edited.mp4");
    fs::copy(fixture.join("capture.mp4"), &source).unwrap();
    let data: Value =
        serde_json::from_slice(&fs::read(fixture.join("capture.json")).unwrap()).unwrap();
    let marks: Vec<f64> = serde_json::from_value(data["marks"].clone()).unwrap();
    assert_eq!(marks.len(), 8);
    let input = probe::read(&dir, &source);
    input.check(&marks, RATE);
    assert!(input.mic.is_empty() && input.independent.is_empty());
    let (mic_source, capture_mic_samples) = signals(&dir, &fixture, &data, &mic, &independent);
    crate::recording::workflow::install(&host, source.clone(), mic.clone());
    save_cut_and_reopen(&host, &project, &independent);
    let assets = [
        source.clone(),
        mic,
        source.with_extension("miopointer"),
        project,
        independent.clone(),
    ];
    let bytes = assets.each_ref().map(|p| fs::read(p).unwrap());
    let report = export(&host, &output, &source, &independent);
    assert_eq!(assets.each_ref().map(|p| fs::read(p).unwrap()), bytes);
    let model = snapshot(&host).model;
    let count = mio_export::frame_count(model.timeline.duration(), RATE);
    assert_eq!(report["frames"], count);
    let info = host.codecs().unwrap().probe(&output).unwrap();
    assert_eq!((info.width, info.height, info.has_audio), (1280, 720, true));
    assert!((info.fps - RATE as f64).abs() < 0.01);
    assert!((info.duration - model.timeline.duration()).abs() < 0.045);
    let result = probe::read(&dir, &output);
    println!("captured {input:?}\nexported {result:?}\n{report}");
    assert_eq!(result.frames as u64, count);
    // Independent of the model's imported duration and the exporter's count.
    // This 60 fps fixture always removes exactly [0.70,1.40) = 42 frames.
    assert_eq!(
        input.frames - result.frames,
        42,
        "unexpected extra or missing tail frame"
    );
    let cut = |v: &[f64]| -> Vec<f64> {
        v.iter()
            .enumerate()
            .filter(|(i, _)| *i != 1)
            .map(|(i, &t)| if i == 0 { t } else { t - 0.7 })
            .collect()
    };
    result.check(&cut(&marks), RATE);
    let mut drift_ms = vec![];
    let mut av_ms = vec![];
    for (((&v, &a), src_v), src_a) in result
        .video
        .iter()
        .zip(&result.audio)
        .zip(cut(&input.video))
        .zip(cut(&input.audio))
    {
        assert!(
            (v - src_v).abs() <= 1. / RATE as f64 + 0.001,
            "video {v} vs {src_v}"
        );
        assert!((a - src_a).abs() <= 0.0101, "audio {a} vs {src_a}");
        drift_ms.push(1000. * ((v - a) - (src_v - src_a)));
        av_ms.push(1000. * (v - a));
    }
    assert_eq!(result.mic.len(), 1);
    assert_eq!(result.independent.len(), 1);
    assert!((result.mic[0] - 3.5).abs() <= 0.0101);
    assert!((result.independent[0] - 2.15).abs() <= 0.0101);
    let refined: Vec<f64> = result
        .video
        .iter()
        .zip(&result.pulse_edges)
        .map(|(v, a)| (v - a) * 1000.)
        .collect();
    let refined_change: Vec<f64> = refined
        .iter()
        .zip(cut(&input.video))
        .zip(cut(&input.pulse_edges))
        .map(|((&delta, video), audio)| delta - (video - audio) * 1000.)
        .collect();
    let measurements = json!({
        "fixture": data, "capture_frames":input.frames, "source_video":input.video,
        "source_audio":input.audio,"export_video":result.video,"export_audio":result.audio,
        "mic_source":mic_source,"capture_mic_samples":capture_mic_samples,
        "mic":result.mic,"independent":result.independent,"export_video_minus_audio_ms":av_ms,
        "change_in_video_minus_audio_ms":drift_ms,"report":report,
        "refined_video_minus_audio_ms":refined,"refined_change_ms":refined_change
    });
    println!("{measurements}");
    fs::write(
        root.join("measurements.json"),
        serde_json::to_vec_pretty(&measurements).unwrap(),
    )
    .unwrap();
}
