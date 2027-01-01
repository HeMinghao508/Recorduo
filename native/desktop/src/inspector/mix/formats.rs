//! The picker is bypassed. Everything after selection uses the desktop importer.
use super::*;
use mio_audio::{AudioRuntime, Cancel, MixMode, Mixer, Stereo, frame};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn env(key: &str) -> PathBuf {
    std::env::var_os(key).unwrap().into()
}

fn signals(dir: &Path) -> Vec<PathBuf> {
    let bin = env("MIO_FFMPEG_DIR");
    let mut command = Command::new(bin.join("ffmpeg.exe"));
    command
        .current_dir(&bin)
        .creation_flags(0x08000000)
        .env_remove("FFREPORT")
        .args([
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-filter_threads",
            "1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=3000:sample_rate=48000:duration=0.32",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=96x54:r=10:d=8",
        ]);
    for hz in [1000, 2000] {
        command.args(["-f","lavfi","-i"]).arg(format!(
            r"aevalsrc=0.24*sin(2*PI*{hz}*t)*(between(t\,1.1\,1.7)+between(t\,3.7\,4.3)+between(t\,6.3\,6.75)):s=48000:d=8"
        ));
    }
    assert_eq!(
        AUDIO,
        ["wav", "mp3", "flac", "aac", "m4a", "ogg", "opus", "mp4"]
    );
    let mut paths = Vec::new();
    for ext in AUDIO {
        let encoder = match *ext {
            "wav" => "pcm_s16le",
            "flac" => "flac",
            "aac" | "m4a" | "mp4" => "aac",
            "mp3" => "libmp3lame",
            "ogg" => "libvorbis",
            "opus" => "libopus",
            _ => unreachable!(),
        };
        let path = dir.join(format!("试音 [A] {}.{ext}", "long-name-".repeat(6)));
        if *ext == "mp4" {
            command.args(["-map", "1:v", "-c:v", "mpeg4", "-t", "0.32"]);
        }
        command
            .args(["-map", "0:a", "-c:a", encoder, "-threads", "1"])
            .arg(&path);
        paths.push(path);
    }
    command
        .args(["-map", "1:v", "-an", "-c:v", "mpeg4", "-threads", "1"])
        .arg(dir.join("silent.mp4"))
        .args([
            "-map", "1:v", "-map", "2:a", "-c:v", "mpeg4", "-c:a", "aac", "-threads", "1",
        ])
        .arg(dir.join("recording.mp4"))
        .args(["-map", "3:a", "-c:a", "flac", "-threads", "1"])
        .arg(dir.join("microphone.flac"));
    let result = command.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    paths
}

fn snapshot(host: &Host) -> (u64, Arc<Model>) {
    let guard = host.editor.lock().unwrap();
    let editor = guard.as_ref().unwrap();
    (editor.revision, editor.history.current().clone())
}

fn waveform_peak(host: &crate::Shared, row: &Value, bins: usize) -> f32 {
    let id = row["id"].as_u64().unwrap();
    let raw = crate::overview::timeline_data(host, id).unwrap().0;
    assert_eq!(raw.len(), bins * 4);
    raw.chunks_exact(4)
        .map(|b| {
            let p = f32::from_le_bytes(b.try_into().unwrap());
            assert!((0.0..=1.).contains(&p));
            p
        })
        .fold(0., f32::max)
}

fn pcm(doc: &Model, mode: MixMode) -> Vec<Stereo> {
    pcm_with_actions(doc, mode, &Default::default())
}
fn pcm_with_actions(doc: &Model, mode: MixMode, track: &mio_pointer::PointerTrack) -> Vec<Stereo> {
    let runtime = AudioRuntime::open(&env("MIO_FFMPEG_DIR")).unwrap();
    let mut mixer = Mixer::new(&runtime, doc, track, 0., mode, Cancel::default()).unwrap();
    let mut block = vec![[0.; 2]; 4096];
    let mut data = Vec::new();
    loop {
        let len = mixer.read(&mut block).unwrap();
        if len == 0 {
            break;
        }
        let peak = block[..len]
            .iter()
            .flatten()
            .map(|v| v.abs())
            .fold(0., f32::max);
        assert_eq!(
            mixer.peak(),
            peak,
            "meter must use this block, including the short tail"
        );
        assert!(peak.is_finite() && peak <= 1.);
        data.extend_from_slice(&block[..len]);
    }
    assert_eq!(data.len() as i64, frame(doc.timeline.duration()));
    data
}

// Orthogonal 80 ms windows separate captured system audio, microphone and
// independently placed imports, even where the three signals overlap.
fn tone(samples: &[Stereo], at: f64, hz: f64) -> f64 {
    let start = frame(at) as usize;
    let n = frame(0.08) as usize;
    let (mut a, mut b) = (0., 0.);
    for (i, s) in samples[start..start + n].iter().enumerate() {
        let (x, y) = (std::f64::consts::TAU * hz * i as f64 / mio_audio::RATE as f64).sin_cos();
        a += s[0] as f64 * x;
        b += s[0] as f64 * y;
    }
    a.hypot(b) * 2. / n as f64
}

#[test]
fn all_picker_formats_mix_after_cut_with_recordings_on_source_clock() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env("MIO_ORACLE_DIR").join(format!("mix-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let paths = signals(&root);
    let host = Arc::new(crate::inspector::tests::fixture());
    let project = Model::parse(json!({
        "Source":root.join("recording.mp4"),"Width":96,"Height":54,"SourceDuration":8.,"Fps":10.,
        "HasAudio":true,"SystemAudio":true,"Microphone":{"Path":root.join("microphone.flac")},
        "Clips":[{"In":0.,"Out":1.},{"In":1.,"Out":2.},{"In":2.,"Out":6.},{"In":6.,"Out":8.}]
    }))
    .unwrap();
    host.editor
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .commit(project);
    let (old_rev, old) = snapshot(&host);
    assert_eq!(
        host.install_music(old_rev, &old, 0., &root.join("silent.mp4"))
            .unwrap_err(),
        NO_AUDIO
    );
    assert!(Arc::ptr_eq(&snapshot(&host).1, &old));
    for (i, path) in paths.iter().enumerate() {
        let (rev, before) = snapshot(&host);
        let at = 0.2 + i as f64 * 0.5;
        host.install_music(rev, &before, at, path)
            .unwrap_or_else(|e| panic!("{}: {e}", AUDIO[i]));
        let (_, after) = snapshot(&host);
        assert_eq!(before.music.len(), i);
        let cue = &after.music[i];
        assert_eq!(cue.start, at);
        assert_eq!(cue.detail["Path"], json!(path));
        assert_eq!(cue.detail["In"], 0.);
        assert_eq!(cue.detail["SourceDuration"], cue.detail["Out"]);
        assert!(
            (0.28..0.47).contains(&(cue.end - at)),
            "{} duration {}",
            AUDIO[i],
            cue.end - at
        );
        let g = host.editor.lock().unwrap();
        let settings = info(g.as_ref().unwrap(), false).unwrap();
        assert_eq!(settings["music"][i]["path"], json!(path));
        assert_eq!(settings["music"][i]["start"], at);
    }
    let (rev, mixed) = snapshot(&host);
    let index = crate::overview::timeline_index(&host, rev).unwrap();
    let tracks = index["music"].as_array().unwrap();
    assert_eq!(tracks.len(), AUDIO.len());
    for (row, ext) in tracks.iter().zip(AUDIO) {
        let peak = waveform_peak(&host, row, 2600);
        assert!((0.08..0.22).contains(&peak), "{ext} peak={peak}");
        assert_eq!(row["gain"], 1.);
    }
    assert_eq!(
        host.install_music(old_rev, &old, 1., &paths[1])
            .unwrap_err(),
        STALE
    );
    assert_eq!(rev, snapshot(&host).0);
    assert!(Arc::ptr_eq(&mixed, &snapshot(&host).1));
    {
        let mut guard = host.editor.lock().unwrap();
        let e = guard.as_mut().unwrap();
        e.edit("delete", 1, 1.25, 0.).unwrap();
        e.edit("speed", 1, 1.25, 2.).unwrap();
    }
    let (_, edited) = snapshot(&host);
    assert_eq!(edited.timeline.duration(), 5.);
    assert!(Arc::ptr_eq(&mixed.music, &edited.music));
    let saved = root.join("eight.recorduo");
    crate::store::save_copy(&edited, &saved).unwrap();
    let opened = crate::store::load(&saved).unwrap();
    assert_eq!(opened.music, edited.music);
    assert_eq!(opened.timeline, edited.timeline);
    let before = pcm(&mixed, MixMode::Playback);
    let after = pcm(&opened, MixMode::Export);
    for (i, ext) in AUDIO.iter().enumerate() {
        let t = 0.3 + i as f64 * 0.5;
        let a = tone(&before, t, 3000.);
        let b = tone(&after, t, 3000.);
        assert!(
            a > 0.03 && b > 0.03 && (a - b).abs() < 0.004,
            "{ext} {a} {b}"
        );
        eprintln!(
            "U123 {ext} start={:.2} imported={} edited={}",
            opened.music[i].start, a, b
        );
    }
    for hz in [1000., 2000.] {
        for (time, original) in [(1.3, true), (1.96, false), (3.45, false)] {
            let a = tone(&before, time, hz);
            let b = tone(&after, time, hz);
            let (on, off) = if original { (a, b) } else { (b, a) };
            assert!(
                on > 0.055 && off < 0.013,
                "{time} s, {hz} Hz before={a} after={b}"
            );
        }
    }
    drop(host);
    for file in paths.into_iter().chain([
        saved,
        root.join("silent.mp4"),
        root.join("recording.mp4"),
        root.join("microphone.flac"),
    ]) {
        fs::remove_file(file).unwrap()
    }
    fs::remove_dir(root).unwrap()
}

#[test]
fn hidden_pointer_click_presets_and_legacy_shortcuts_match_export_pcm() {
    let mut doc = json!({"Source":"metadata.mp4","Width":96,"Height":54,"SourceDuration":4.,"Fps":30.,
        "HasAudio":false,"Cursor":{"Visible":false,"ShowKeys":false},
        "Sounds":{"Mouse":true,"Keyboard":true,"MouseVolume":1.,"KeyboardVolume":0.8},
        "Clips":[{"In":1.,"Out":3.}]});
    let mut track = mio_pointer::PointerTrack::default();
    track.clicks = [0.9, 1.2, 3.]
        .map(|time| mio_pointer::ClickEvent {
            time,
            x: 0.25,
            y: 0.4,
            button: 0,
        })
        .into();
    track.keys = vec![mio_pointer::KeyEvent {
        time: 2.2,
        text: "test".into(),
    }];
    let render = |doc: &Value, track: &mio_pointer::PointerTrack| {
        let model = Model::parse(doc.clone()).unwrap();
        let mixed = pcm_with_actions(&model, MixMode::Export, track);
        assert_eq!(mixed, pcm_with_actions(&model, MixMode::Playback, track));
        mixed
    };
    let classic = render(&doc, &track);
    doc["Sounds"]["Preset"] = "mechanical".into();
    let mechanical = render(&doc, &track);
    let sample = |t| frame(t) as usize;
    let energy = |data: &[Stereo], t, z| {
        data[sample(t)..sample(z)]
            .iter()
            .map(|pair| pair[0].abs())
            .fold(0., f32::max)
    };
    for data in [&classic, &mechanical] {
        assert_eq!(energy(data, 0., 0.2), 0.);
        assert!(energy(data, 0.2, 0.5) > 0.01);
        assert!(energy(data, 1.2, 1.5) > 0.01);
    }
    assert_ne!(classic[..sample(0.55)], mechanical[..sample(0.55)]);
    assert_eq!(classic[sample(1.2)..], mechanical[sample(1.2)..]);
    doc["Sounds"]["MouseVolume"] = 0.5.into();
    doc["Sounds"]["KeyboardVolume"] = 0.4.into();
    let reduced = render(&doc, &track);
    for (a, b) in mechanical.iter().zip(reduced) {
        assert!((a[0] * 0.5 - b[0]).abs() < 0.000001);
    }
    track.taps = vec![3.];
    let no_keys = render(&doc, &track);
    assert_eq!(energy(&no_keys, 1.2, 1.5), 0.);
}

fn write_wave(host: &Host, name: &str, hz: f64) -> PathBuf {
    let path = host.home.join(name);
    let bytes = 96_000_u32 * 2;
    let mut data = b"RIFF".to_vec();
    data.extend((bytes + 36).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16_u32.to_le_bytes());
    data.extend([1, 0, 1, 0]);
    data.extend(48_000_u32.to_le_bytes());
    data.extend(96_000_u32.to_le_bytes());
    data.extend([2, 0, 16, 0]);
    data.extend(b"data");
    data.extend(bytes.to_le_bytes());
    for i in 0..96_000 {
        let sample = (5000. * (std::f64::consts::TAU * hz * (i as f64) / 48_000.).sin()) as i16;
        data.extend(sample.to_le_bytes());
    }
    fs::write(&path, data).unwrap();
    path
}
#[test]
fn gain_mute_and_ducking_match_the_waveform_playback_and_export_at_every_sample() {
    let (host, _) = crate::captions::test_files::generated_project();
    let wave = |name: &str, hz: f64| write_wave(&host, name, hz);
    let mut doc = json!({"Source":wave("source.wav",1000.),"Width":96,"Height":54,"SourceDuration":2.,"Fps":30.,
        "HasAudio":true,"SystemAudio":true,"Microphone":{"Path":wave("mic.wav",2000.)},
        "Ducking":{"Enabled":true,"Microphone":true,"Regions":[{"Start":0.64,"End":1.24}],"ReductionDb":12},
        "Clips":[{"In":0.,"Out":2.}],
        "Audio":[{"Path":wave("independent.wav",3000.),"Start":0.,"In":0.,"Out":2.,"Speed":1.,"Volume":1.}]});
    let solo = |source: bool, mic: bool, music: bool| {
        let mut d = doc.clone();
        d["Ducking"]["Enabled"] = false.into();
        d["SourceMuted"] = (!source).into();
        d["Microphone"]["Muted"] = (!mic).into();
        d["Audio"][0]["Volume"] = if music { 1. } else { 0. }.into();
        pcm(&Model::parse(d).unwrap(), MixMode::Playback)
    };
    let system = solo(true, false, false);
    let mic = solo(false, true, false);
    let music = solo(false, false, true);
    for (data, hz) in [(&system, 1000.), (&mic, 2000.), (&music, 3000.)] {
        assert!(tone(data, 1., hz) > 0.05);
    }
    for (mute, volume, db) in [
        (false, 1.5, 1),
        (false, 1.5, 12),
        (false, 1.5, 30),
        (false, 0., 12),
        (true, 1.5, 12),
    ] {
        doc["Volume"] = 0.5.into();
        doc["Microphone"]["Volume"] = json!(volume);
        doc["Microphone"]["Muted"] = json!(mute);
        doc["Audio"][0]["Volume"] = 0.75.into();
        doc["Ducking"]["ReductionDb"] = json!(db);
        let model = Model::parse(doc.clone()).unwrap();
        let rev = {
            let mut g = host.editor.lock().unwrap();
            let e = g.as_mut().unwrap();
            e.commit(model.clone());
            e.revision
        };
        let (index, envelope) = crate::overview::timeline_assets(&host, rev).unwrap();
        let recorded = &index["recorded"];
        assert_eq!(recorded[0]["gain"], 0.5);
        assert_eq!(recorded[1]["gain"], if mute { 0. } else { volume });
        assert_eq!(index["music"][0]["gain"], 0.75);
        if db == 1 {
            for (track, bins) in [
                (&recorded[0], 2400),
                (&recorded[1], 2400),
                (&index["music"][0], 2600),
            ] {
                let peak = waveform_peak(&host, track, bins);
                assert!(
                    (peak - 5000. / 32768.).abs() < 0.03,
                    "unexpected generated tone peak {peak}"
                );
            }
        }
        let audible = !mute && volume > 0.;
        assert_eq!(envelope.is_some(), audible);
        if let Some(env) = &envelope {
            assert_eq!(env.spans(), &[(frame(0.64), frame(1.24))]);
            assert!((env.reduced_gain() - 10f32.powf(-(db as f32) / 20.)).abs() < 1e-6);
        }
        let playback = pcm(&model, MixMode::Playback);
        let exported = pcm(&model, MixMode::Export);
        for i in 0..playback.len() {
            let gain = envelope.as_ref().map_or(1., |env| env.gain_at(i as i64));
            for c in 0..2 {
                let expected = system[i][c] * 0.5
                    + mic[i][c] * if audible { volume as f32 } else { 0. }
                    + music[i][c] * gain * 0.75;
                assert!(
                    (playback[i][c] - expected).abs() < 2e-6,
                    "playback sample {i} channel {c}"
                );
                assert!(
                    (exported[i][c] - expected).abs() < 2e-6,
                    "export sample {i} channel {c}"
                );
            }
        }
    }
}

#[test]
fn original_protected_cut_and_whole_auditions_keep_playback_pcm_on_the_original_clock() {
    use mio_transcription::{activity::PauseResult, native::Analysis};
    let (host, _) = crate::captions::test_files::generated_project();
    let model = Model::parse(
        json!({"Source":write_wave(&host,"recorded.wav",703.25),"Width":96,"Height":54,
        "SourceDuration":2.,"Fps":30.,"HasAudio":true,"Clips":[{"In":0.,"Out":2.}]}),
    )
    .unwrap();
    let recorded = pcm(&model, MixMode::Playback);
    {
        let mut g = host.editor.lock().unwrap();
        let editor = g.as_mut().unwrap();
        editor.commit(model);
        Arc::make_mut(&mut editor.automatic.full).taps = vec![0.4];
    }
    let (rev, saved) = snapshot(&host);
    let args = json!({"op":"review","generation":1,"revision":rev,"head":0.9});
    let pauses = PauseResult {
        has_speech: true,
        cuts: vec![(0.2, 0.5), (1., 1.2)],
    };
    let result = crate::speech::generated_analysis(&host, &args, Analysis::Pauses(pauses)).unwrap();
    assert_eq!(result["plan"]["count"], 1);
    assert_eq!(result["plan"]["blocked"], 1);
    for (index, after, removed) in [
        (Some(0), false, 0.),
        (Some(0), true, 0.5),
        (None, true, 0.2),
    ] {
        crate::preview::preview_control(
            &host,
            rev,
            "audition".into(),
            0.9,
            480,
            30,
            1.,
            false,
            index,
            Some(after),
            None,
        )
        .unwrap();
        let (active, _, play) = host.preview.inspector_snapshot();
        assert!(play);
        assert!((active.timeline.duration() - 2. + removed).abs() < 1e-6);
        let rendered = pcm(&active, MixMode::Playback);
        for t in [0.1, 0.21, 0.49, 0.8, 1.01, 1.41] {
            host.preview.generated_audition_clock(t);
            let status = crate::preview::preview_status(&host, rev).unwrap();
            let expected = if !after {
                t
            } else if index.is_none() {
                t + if t >= 1. { 0.2 } else { 0. }
            } else {
                t + if t >= 0.7 {
                    0.5
                } else if t >= 0.2 {
                    0.3
                } else {
                    0.
                }
            };
            assert!((status["time"].as_f64().unwrap() - expected).abs() < 1e-8);
            let start = frame(t) as usize;
            let reference = frame(expected) as usize;
            for j in 0..256 {
                assert!(
                    (rendered[start + j][0] - recorded[reference + j][0]).abs() < 1e-6,
                    "index={index:?} after={after} t={t}"
                );
            }
        }
        assert!(Arc::ptr_eq(&snapshot(&host).1, &saved));
    }
}
