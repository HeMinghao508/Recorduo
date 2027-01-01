use super::*;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
fn env(name: &str) -> PathBuf {
    std::env::var_os(name).unwrap().into()
}
fn fixture() -> (Shared, Editor, PathBuf) {
    let home = env("MIO_FFMPEG_DIR").parent().unwrap().to_owned();
    let h = Arc::new(Host {
        home,
        smoke: true,
        ..Host::default()
    });
    let editor = Editor::open(
        &env("MIO_TOUR_DIR").join("示例工程.recorduo"),
        &h.codecs().unwrap(),
    )
    .unwrap();
    let out = env("MIO_ORACLE_DIR").join(format!("movie-{}", std::process::id()));
    fs::create_dir_all(&out).unwrap();
    (h, editor, out)
}
fn wait(h: &Host) -> Value {
    let start = Instant::now();
    let mut previous = 0.;
    let mut elapsed = 0;
    loop {
        let status = h.movie.status();
        let f = status["progress"].as_f64().unwrap();
        assert!(f >= previous && f <= 1.);
        let ms = status["elapsedMs"].as_u64().unwrap();
        assert!(ms >= elapsed);
        elapsed = ms;
        if status["state"] != "running" {
            h.movie.join();
            assert_eq!(status["stage"], status["state"]);
            assert_eq!(h.movie.status()["elapsedMs"], elapsed);
            return status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "job stalled: {status}"
        );
        previous = f;
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn movie_export_status_tracks_encoder_retry_cancellation_and_elapsed_time() {
    let mut options = ExportOptions {
        path: "output.mp4".into(),
        project_path: None,
        width: 1920,
        height: 1080,
        fps: 60,
        quality: 2,
        hardware: true,
    };
    let mut job = Job::begin(&options);
    job.started = Some(Instant::now() - Duration::from_secs(3));
    let start = job.status();
    assert_eq!(start["stage"], "preparing");
    assert_eq!(start["quality"], "high");
    assert!(start["encoder"].is_null());
    assert!(start["elapsedMs"].as_u64().unwrap() >= 3000);
    job.update_stage(ExportStage::Audio);
    assert_eq!(job.status()["stage"], "audio");
    job.update_stage(ExportStage::EncoderSetup);
    assert_eq!(job.status()["stage"], "encoding");
    job.update_stage(ExportStage::Rendering("h264_nvenc"));
    assert_eq!(job.status()["encoder"], "h264_nvenc");
    job.progress = 0.33;
    job.update_stage(ExportStage::Rendering("libx264"));
    assert_eq!(job.status()["progress"], 0.33);
    assert_eq!(job.status()["encoder"], "libx264");
    job.update_stage(ExportStage::Finalizing);
    assert_eq!(job.status()["stage"], "finalizing");
    job.cancel.cancel();
    assert_eq!(job.status()["stage"], "cancelling");
    job.finish("cancelled");
    assert!(job.started.is_none());
    assert_eq!(job.status()["stage"], "cancelled");
    assert_eq!(job.status()["elapsedMs"], job.elapsed.as_millis() as u64);
    options.path = "output.GIF".into();
    let retry = Job::begin(&options).status();
    assert_eq!(retry["format"], "gif");
    assert!(retry["quality"].is_null() && retry["encoder"].is_null());
    assert_eq!(retry["progress"], 0.);
}

#[test]
fn movie_full_pipeline() {
    let (h, mut editor, dir) = fixture();
    let original = editor.history.current();
    let model = original
        .remove_ranges(&[(0.318, original.timeline.duration())], 0.)
        .unwrap()
        .0;
    let wav = dir.join("tone.wav");
    let mut bytes = Vec::new();
    let n = 24_000u32 * 2;
    bytes.extend(b"RIFF");
    bytes.extend((36 + n).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend([1, 0, 1, 0]);
    bytes.extend(48_000u32.to_le_bytes());
    bytes.extend(96_000u32.to_le_bytes());
    bytes.extend([2, 0, 16, 0]);
    bytes.extend(b"data");
    bytes.extend(n.to_le_bytes());
    for i in 0..n / 2 {
        bytes.extend(
            ((12000. * (i as f64 * 440. * std::f64::consts::TAU / 48000.).sin()) as i16)
                .to_le_bytes(),
        )
    }
    fs::write(&wav, bytes).unwrap();
    let mut doc = model.to_document();
    doc["Audio"] = json!([{"Path":wav,"Start":0.0,"In":0.0,"Out":0.318,"Speed":1.0,"Volume":1.0}]);
    editor.commit(Model::parse(doc).unwrap());
    editor
        .change_caption(-1, 0., 0.30, "预览与导出".into())
        .unwrap();
    let before = editor.history.current().clone();
    assert_eq!(before.visual[1].len(), 1);
    assert!(!Snapshot::from_editor(&editor, true).model.visual[1].is_empty());
    assert!(Snapshot::from_editor(&editor, false).model.visual[1].is_empty());
    for (format, rate, edge, burn) in [("mp4", 24, 720, true), ("gif", 15, 360, false)] {
        let s = Snapshot::from_editor(&editor, burn);
        let dest = dir.join(format!("integrated.{format}"));
        fs::write(&dest, b"previous").unwrap();
        let o = s
            .options(dest.clone(), format, edge, rate, "standard", false)
            .unwrap();
        assert_eq!(o.height, edge);
        let count = mio_export::frame_count(s.model.timeline.duration(), rate);
        assert_eq!(count, if burn { 8 } else { 5 });
        h.movie.start(h.clone(), s, o.clone()).unwrap();
        let status = wait(&h);
        println!("{format} integrated {status}");
        assert_eq!(status["state"], "done", "{status}");
        assert_eq!(status["progress"], 1.);
        assert_eq!(status["report"]["frames"], count);
        assert_eq!(status["report"]["has_audio"], burn);
        assert_eq!(status["width"], o.width);
        assert_eq!(status["height"], o.height);
        assert_eq!(status["fps"], rate);
        assert_eq!(status["format"], format);
        assert_eq!(status["encoder"], status["report"]["codec"]);
        assert_eq!(status["quality"].is_null(), format == "gif");
        let p = h.codecs().unwrap().probe(&dest).unwrap();
        assert_eq!((p.width, p.height, p.has_audio), (o.width, o.height, burn));
        assert!((p.duration - count as f64 / rate as f64).abs() < 0.085);
    }
    assert!(Arc::ptr_eq(&before, editor.history.current()));
}
#[test]
#[ignore = "requires verified local MIO_SR_FIXTURE and Tour media"]
fn sr_movie_export_uses_enhancement_before_the_encoder() {
    let (mut h, editor, dir) = fixture();
    Arc::get_mut(&mut h).unwrap().data = Some(dir.clone());
    let path = mio_transcription::models::UPSCALE_X2.path(&dir);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::copy(env("MIO_SR_FIXTURE"), path).unwrap();
    let mut snapshot = Snapshot::from_editor(&editor, false);
    let mut m = snapshot.model.remove_ranges(&[(0.15, snapshot.model.timeline.duration())], 0.).unwrap().0;
    let settings = Arc::make_mut(&mut m.metadata);
    settings["VideoSR"] = true.into();
    settings["CursorSR"] = true.into();
    settings["PreferRTX"] = false.into();
    settings["Scene"]["Padding"] = 0.into();
    snapshot.model = Arc::new(m);
    let file = dir.join("sr-export.mp4");
    let options = snapshot.options(file.clone(), "mp4", 2160, 24, "standard", false).unwrap();
    let report = snapshot.render(&h, &options, &Cancel::default()).unwrap();
    assert_eq!(mio_gpu::sr::engine(), "generic");
    assert!(report.frames > 0);
    let info = h.codecs().unwrap().probe(&file).unwrap();
    assert_eq!((info.width,info.height),(options.width,options.height));
}

#[test]
fn movie_cancel_and_retry() {
    let (h, editor, dir) = fixture();
    let s = Snapshot::from_editor(&editor, true);
    let dest = dir.join("cancel.mp4");
    fs::write(&dest, b"kept").unwrap();
    let o = s
        .options(dest.clone(), "mp4", 720, 60, "standard", false)
        .unwrap();
    h.movie.start(h.clone(), s, o.clone()).unwrap();
    assert!(
        h.movie
            .start(h.clone(), Snapshot::from_editor(&editor, true), o.clone())
            .is_err()
    );
    let start = Instant::now();
    while h.movie.job.lock().unwrap().renderer.is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "{}",
            h.movie.status()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let stop = Instant::now();
    h.movie.cancel(false);
    assert_eq!(wait(&h)["state"], "cancelled");
    assert!(stop.elapsed() < Duration::from_secs(5));
    assert_eq!(fs::read(&dest).unwrap(), b"kept");
    let mut s = Snapshot::from_editor(&editor, true);
    Arc::make_mut(&mut s.model).width = 0;
    h.movie.start(h.clone(), s, o).unwrap();
    let status = wait(&h);
    assert_eq!(status["state"], "error", "{status}");
    assert_eq!(fs::read(&dest).unwrap(), b"kept");
    let s = Snapshot::from_editor(&editor, true);
    assert!(
        s.options(Path::new("bad.gif").into(), "mp4", 720, 60, "small", false)
            .is_err()
    );
}
#[test]
fn native_movie_high_speed() {
    let (h, e, dir) = fixture();
    let video = Path::new(e.history.current().metadata["Source"].as_str().unwrap());
    let mut imported = Editor::open(video, &h.codecs().unwrap()).unwrap();
    imported.edit("speed", 0, 0., 20.).unwrap();
    let s = Snapshot::from_editor(&imported, true);
    let o = s
        .options(dir.join("native.mp4"), "mp4", 720, 30, "high", false)
        .unwrap();
    let target = Output::Movie {
        width: o.width,
        height: o.height,
        fps: o.fps,
        read_ahead: Some(3),
    };
    let (spec, grid) = target.spec(&s.model).unwrap();
    assert_eq!(
        (grid.width, grid.height, spec.camera_edge),
        (2560, 1600, 720)
    );
    let mut a = Engine::new(
        &h.home,
        s.model.clone(),
        &s.pointer,
        h.codecs().unwrap(),
        target,
        Stop::default(),
    )
    .unwrap();
    let mut raw = vec![0; spec.bytes()];
    for i in 0..3 {
        a.export(i, i as f64 / 30., &mut raw).unwrap();
        assert_eq!(a.backend(), "D3D11 / HLSL");
        assert!(raw.iter().any(|b| *b != 0));
    }
    drop(a);
    let count = mio_export::frame_count(s.model.timeline.duration(), 30);
    h.movie.start(h.clone(), s, o).unwrap();
    let result = wait(&h);
    assert_eq!(result["state"], "done", "{result}");
    assert_eq!(result["report"]["frames"], count);
    println!("GPU movie {count} frames");
}

mod speech;

/// All original Tour clips and action sounds. Never overwrite its files.
#[test]
#[ignore = "Local end-to-end Tour verification with AAC reference"]
fn tour_asset_rendering() {
    let (host, editor, dir) = fixture();
    let home = env("MIO_TOUR_DIR");
    let saved = dir.join("tour-copy.recorduo");
    let original = fs::read(home.join("示例工程.recorduo")).unwrap();
    let snap = Snapshot::from_editor(&editor, true);
    let m = &snap.model;
    assert_eq!(m.timeline.clips().len(), 4);
    assert_eq!(m.visual.each_ref().map(|v| v.len()), [3, 1, 5]);
    assert!(snap.pointer.clicks.len() > 0);
    crate::store::save(m, &saved, false).unwrap();
    let copy = Editor::open(&saved, &host.codecs().unwrap()).unwrap();
    assert_eq!(
        copy.history.current().timeline.duration(),
        m.timeline.duration()
    );
    let options = snap
        .options(dir.join("Tour.mp4"), "mp4", 1080, 60, "high", false)
        .unwrap();
    let report = snap.render(&host, &options, &Cancel::default()).unwrap();
    assert_eq!(
        report.frames,
        mio_export::frame_count(m.timeline.duration(), 60)
    );
    assert!(report.has_audio);
    let info = host.codecs().unwrap().probe(&options.path).unwrap();
    assert_eq!(
        (info.width, info.height, info.fps, info.has_audio),
        (options.width, options.height, 60., true)
    );
    assert!((info.duration - m.timeline.duration()).abs() < 1. / 60. + 0.002);
    assert_eq!(fs::read(home.join("示例工程.recorduo")).unwrap(), original);
    let pcm = std::process::Command::new(host.ffmpeg_dir().join("ffmpeg.exe"))
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(&options.path)
        .args([
            "-map", "0:a:0", "-ar", "48000", "-ac", "2", "-f", "f32le", "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(pcm.status.success());
    let mut expected = vec![[0f32; 2]; (m.timeline.duration() * 48000.).round() as usize];
    let sounds: mio_audio::Sounds = serde_json::from_value(m.metadata["Sounds"].clone()).unwrap();
    assert!(sounds.mouse && !sounds.keyboard);
    let mut track = mio_audio::ActionTrack::new(&m.timeline, &snap.pointer, &sounds, 0).unwrap();
    track.mix(&mut expected, 0);
    let n = expected.len();
    assert!((pcm.stdout.len() / 8).abs_diff(n) < 1025);
    let mut dot = 0.;
    let mut a = 0.;
    let mut b = 0.;
    for (x, y) in expected.iter().zip(pcm.stdout.chunks_exact(8)) {
        let l = x[0] as f64;
        let r = f32::from_le_bytes(y[..4].try_into().unwrap()) as f64;
        a += l * l;
        b += r * r;
        dot += l * r;
    }
    let corr = dot / (a * b).sqrt();
    println!(
        "Tour {:?}, {:?}, {} clicks, {} reference sample pairs, AAC zero-lag correlation {}",
        report,
        info,
        snap.pointer.clicks.len(),
        n,
        corr
    );
    assert!(corr > 0.95);
}
mod direct;
mod workflow;

#[test]
fn portrait_wide_and_landscape_gif_ignore_preview_and_only_burn_snapshot_captions() {
    let (host, mut editor, dir) = fixture();
    let original = editor.history.current();
    let trimmed = original
        .remove_ranges(&[(0.318, original.timeline.duration())], 0.)
        .unwrap().0;
    for (name, aspect, expected) in [
        ("landscape", 16./9., (640,360)),
        ("portrait", 9./16., (360,640)),
        ("wide", 2.5, (900,360))
    ] {
        let mut doc = trimmed.to_document();
        doc["Scene"]["Aspect"] = json!(aspect);
        editor.commit(Model::parse(doc).unwrap());
        editor.change_caption(-1, 0., 0.30, "字幕测试 Mio".into()).unwrap();
        let before = editor.history.current().clone();
        let mut frames = Vec::new();
        for burn in [false,true] {
            let s = Snapshot::from_editor(&editor, burn);
            let path = dir.join(format!("{name}-{burn}.gif"));
            let preview = mio_player::preview_size(&s.model,if burn {1920} else {640});
            assert_ne!(preview, (0,0));
            assert_eq!(s.model.visual[1].is_empty(),!burn);
            for fps in [10,12,15,20,24] {
                for edge in [360,480,720,1080] {
                    let o = s.options(path.clone(),"gif",edge,fps,"standard",true).unwrap();
                    assert_eq!(o.height.min(o.width),edge);
                    assert!(!o.hardware);
                    assert_eq!(o.fps,fps);
                }
            }
            let opts=s.options(path.clone(),"gif",360,15,"standard",true).unwrap();
            assert_eq!((opts.width,opts.height),expected);
            host.movie.start(host.clone(),s,opts).unwrap();
            let status=wait(&host);
            assert_eq!(status["state"],"done","{status}");
            assert_eq!(status["report"]["frames"],5);
            let codecs=host.codecs().unwrap();
            let info=codecs.probe(&path).unwrap();
            assert!(!info.has_audio);
            assert_eq!((info.width,info.height),expected);
            frames.push(codecs.frame_png(&path,0.13).unwrap());
        }
        assert!(!frames[0].is_empty() && frames[0]!=frames[1],"{name}");
        assert!(Arc::ptr_eq(&before, editor.history.current()));
        assert_eq!(before.visual[1].len(),1);
    }
}

#[test]
fn mp4_all_resolutions_frame_rates_quality_and_encoder_requests() {
    let (_, editor, dir) = fixture();
    let snapshot = Snapshot::from_editor(&editor, true);
    let path = dir.join("target.MP4");
    for short in [720,1080,1440,2160] {
        for fps in [24,25,30,50,60] {
            for (i,quality) in ["small","standard","high"].into_iter().enumerate() {
                for hardware in [true,false] {
                    let opts=snapshot.options(path.clone(),"mp4",short,fps,quality,hardware).unwrap();
                    assert_eq!(opts.width.min(opts.height),short);
                    assert_eq!(opts.fps,fps);
                    assert_eq!(opts.quality,i as i32);
                    assert_eq!(opts.hardware,hardware);
                    assert_eq!(opts.project_path.as_ref(),Some(&editor.path));
                    assert_eq!(opts.path,path);
                }
            }
        }
    }
    for (short,fps,quality) in [(480,30,"standard"),(1080,15,"standard"),(1080,60,"other")] {
        assert!(snapshot.options(path.clone(),"mp4",short,fps,quality,true).is_err());
    }
}

#[test]
fn export_reveal_resolves_exact_unicode_pidl_and_reports_shell_failure_without_launching() {
    use windows_sys::Win32::UI::Shell::SHGetPathFromIDListW;
    use std::os::windows::ffi::OsStringExt;
    let (h,_)=crate::captions::test_files::generated_project();
    let file=h.home.join("完成 [音画] - Recorduo.mp4");
    fs::write(&file,b"synthetic export").unwrap();
    assert!(reveal_export(&h).is_err());
    {
        let mut job=h.movie.job.lock().unwrap();
        job.state="done";
        job.result=Some(file.clone());
    }
    for hr in [0,0x80070005u32 as i32] {
        let expected=file.clone();
        TEST_REVEAL.set(Some(Box::new(move|pidl,count,children,flags| {
            assert_eq!((count,flags),(0,0));
            assert!(children.is_null());
            let mut path=[0u16;260];
            assert_ne!(unsafe{SHGetPathFromIDListW(pidl,path.as_mut_ptr())},0);
            let end=path.iter().position(|&u|u==0).unwrap();
            let selected=PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
            assert_eq!(selected.canonicalize().unwrap(),expected.canonicalize().unwrap());
            hr
        })));
        let result=crate::commands::invoke(&h,"reveal_export",Value::Null);
        assert!(TEST_REVEAL.take().is_none());
        if hr<0 { assert!(result.unwrap_err().contains("0x80070005")); }
        else {assert!(result.is_ok());}
        assert_eq!(h.movie.status()["state"],"done");
    }
    fs::rename(&file,file.with_extension("renamed")).unwrap();
    assert_eq!(reveal_export(&h).unwrap_err(),"找不到已导出的文件");
    assert!(reveal_item(&file).is_err());
    fs::create_dir(&file).unwrap();
    assert!(reveal_item(&file).is_err());
}

#[test]
#[ignore = "Requires an isolated portable release with its verified first-run cache and a GPU"]
fn portable_cache_preview_and_export() {
    let home = env("RECORDUO_TEST_PORTABLE");
    assert!(home.join("portable.flag").is_file());
    let runtime = crate::setup::offline(&home, false).unwrap();
    let codecs = &runtime.codecs;
    assert!(codecs.component_root().starts_with(home.join("UserData/Components")));
    mio_skia::set_home(codecs.component_root()).unwrap();
    let host = Host {
        runtime_dir: Some(runtime.directory),
        codecs: std::sync::OnceLock::from(Ok(codecs.clone())),
        home,
        smoke: true,
        ..Host::default()
    };
    let tmp = std::env::temp_dir().join(format!("recorduo-first-run-{}", std::process::id()));
    fs::create_dir(&tmp).unwrap();
    let sample = tmp.join("source.mp4");
    assert!(codecs.ffmpeg_command().unwrap()
        .args(["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=0.5",
               "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo:d=0.5",
               "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac"])
        .arg(&sample).status().unwrap().success());
    let editor = Editor::open(&sample, codecs).unwrap();
    let s = Snapshot::from_editor(&editor, true);
    let mut preview = Engine::new(&host.home, s.model.clone(), &s.pointer, codecs.clone(),
        Output::Preview(640), Stop::default()).unwrap();
    preview.prepare(0.1, false, false).unwrap();
    assert_eq!(preview.backend(), "D3D11 / HLSL");
    drop(preview);
    let output = tmp.join("result.mp4");
    let options = s.options(output.clone(), "mp4", 720, 30, "high", false).unwrap();
    let report = s.render(&host, &options, &Cancel::default()).unwrap();
    let info = codecs.probe(&output).unwrap();
    assert_eq!((info.width, info.height, report.frames), (1280, 720, 15));
    assert!(info.has_audio && (info.duration - 0.5).abs() < 0.05);
    fs::remove_file(output).unwrap();
    fs::remove_file(sample).unwrap();
    fs::remove_dir(tmp).unwrap();
}
