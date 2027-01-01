//! Synthetic SAPI clip only. Never opens an existing project or recording.
use super::*;
use mio_transcription::{
    models::SILERO,
    native::{self, Analysis, Task},
    review::Review,
};
#[test]
#[ignore = "Run tools/Test-Speech.ps1 with a verified local Silero model"]
fn synthetic_vad_export() {
    let folder = env("MIO_SPEECH_FIXTURE");
    let source = folder.join("voice.mkv");
    let (host, _, dir) = fixture();
    let data = dir.join("speech");
    let path = SILERO.path(&data);
    let native = host.home.join("Speech");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let model = folder.join(path.file_name().unwrap());
    let cancel = Cancel::default();
    fs::copy(&model, &path).unwrap();
    assert!(SILERO.installed(&data, &cancel).unwrap());
    // After verification, substitute different bytes of the same length.
    let mut tampered = fs::read(&path).unwrap();
    tampered[110] ^= 0x40;
    fs::write(&path, &tampered).unwrap();
    assert!(native::Silero::open(&native, &data, &cancel).is_err());
    fs::copy(&model, &path).unwrap();
    assert!(SILERO.installed(&data, &cancel).unwrap());
    let codecs = host.codecs().unwrap();
    let mut editor = Editor::open(&source, &codecs).unwrap();
    let snapshot = editor.history.current().clone();
    let job = || Task::Pauses {
        minimum: 0.60,
        keep: 0.22,
    };
    let ff = env("MIO_FFMPEG_DIR");
    let stop = Cancel::default();
    assert!(
        native::analyze(job(), &snapshot, &native, &data, &ff, &stop, |v| {
            if v > 0.4 {
                stop.cancel()
            }
        })
        .is_err()
    );
    assert!(stop.is_cancelled());
    let mut progress = vec![];
    let Analysis::Pauses(result) =
        native::analyze(job(), &snapshot, &native, &data, &ff, &cancel, |v| {
            progress.push(v)
        })
        .unwrap()
    else {
        unreachable!()
    };
    assert!(progress.windows(2).all(|a| a[0] <= a[1]));
    assert!(progress.contains(&0.1) && progress.contains(&1.));
    println!(
        "cuts {:?} input {}s",
        result.cuts,
        snapshot.timeline.duration()
    );
    assert!(result.has_speech && result.cuts.len() == 4);
    for ((a, b), (u, v)) in
        result
            .cuts
            .iter()
            .zip([(0., 0.740), (3.886, 5.170), (5.710, 6.546), (8.636, 9.375)])
    {
        assert!((a - u).abs() < 0.00051 && (b - v).abs() < 0.00051);
    }
    let edges = fs::read_to_string(folder.join("spans.txt"))
        .unwrap()
        .trim_start_matches('\u{feff}')
        .lines()
        .map(|s| s.trim().parse::<f64>().unwrap())
        .collect::<Vec<_>>();
    for pair in edges.chunks_exact(2) {
        assert!(
            result
                .cuts
                .iter()
                .all(|&(a, b)| b <= pair[0] || a >= pair[1])
        )
    }
    let pointer = editor.automatic.full.clone();
    let mut review = Review::new(&snapshot, pointer.clone(), result.cuts, &cancel).unwrap();
    review.select(1, false).unwrap();
    let item = review.listen(&snapshot, &pointer, Some(1), true).unwrap();
    let whole = review.listen(&snapshot, &pointer, None, true).unwrap();
    assert!(item.model.timeline.duration() < whole.model.timeline.duration());
    assert_eq!(whole.end, whole.model.timeline.duration());
    assert_eq!(review.count(), 3);
    review.select(1, true).unwrap();
    let at = review.apply(&mut editor.history, &pointer, 6.6).unwrap();
    let duration = editor.history.current().timeline.duration();
    println!("cut {:.6}s head {at:.6}", duration);
    assert!((duration - 5.776).abs() < 0.00051);
    editor.history.undo();
    assert!(Arc::ptr_eq(&snapshot, editor.history.current()));
    editor.history.redo();
    let project = dir.join("cut.recorduo");
    crate::store::save(editor.history.current(), &project, true).unwrap();
    let loaded = Editor::open(&project, &codecs).unwrap();
    assert_eq!(loaded.history.current().metadata["Source"], json!(source));
    assert_eq!(loaded.history.current().timeline.duration(), duration);
    let s = Snapshot::from_editor(&loaded, true);
    let dest = dir.join("cut.mp4");
    let options = s
        .options(dest.clone(), "mp4", 720, 30, "standard", false)
        .unwrap();
    host.movie.start(host.clone(), s, options).unwrap();
    let status = wait(&host);
    assert_eq!(status["state"], "done", "{status}");
    let probed = codecs.probe(&dest).unwrap();
    println!("reopened {probed:?}");
    assert!(probed.has_audio && (probed.duration - duration).abs() < 0.05);
    let probe = std::process::Command::new(ff.join("ffprobe.exe"))
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,duration,nb_frames",
            "-of",
            "json",
        ])
        .arg(&dest)
        .output()
        .unwrap();
    assert!(probe.status.success());
    let streams = serde_json::from_slice::<Value>(&probe.stdout).unwrap()["streams"].clone();
    println!("streams {streams}");
    for stream in streams.as_array().unwrap() {
        let sec = stream["duration"].as_str().unwrap().parse::<f64>().unwrap();
        assert!((sec - duration).abs() < 0.05)
    }
}

#[test]
#[ignore = "Dedicated on-demand Whisper acceptance only, not the offline suite"]
fn synthetic_recognition() {
    use mio_transcription::{
        models::{SMALL, Selection, TINY},
        recognition,
    };
    let dir = env("MIO_SPEECH_FIXTURE");
    let home = env("MIO_SPEECH_MODELS");
    let (host, _, _) = fixture();
    let editor = Editor::open(&dir.join("voice.mkv"), &host.codecs().unwrap()).unwrap();
    let p = editor.history.current().clone();
    let pointer = editor.automatic.full.clone();
    let ff = env("MIO_FFMPEG_DIR");
    let native = host.home.join("Speech");
    for m in [TINY, SMALL] {
        let token = Cancel::default();
        println!("{} pinned {}", m.name(), m.size());
        m.ensure(&home, &token, |v| {
            if (v * 100.).round() as u32 % 20 == 0 {
                println!("{} {:.0}%", m.name(), v * 100.)
            }
        })
        .unwrap();
        let mut decoder =
            native::Whisper::open(&native, &home, &Selection::BuiltIn(m), &token).unwrap();
        let stop = Cancel::default();
        assert!(
            recognition::mixed(&p, &pointer, &ff, "auto", &mut decoder, &stop, |v| {
                if v > 0.15 {
                    stop.cancel()
                }
            })
            .is_err()
        );
        assert!(stop.is_cancelled());
        for lang in ["auto", "zh", "en"] {
            let mut progress = Vec::new();
            let captions = recognition::mixed(&p, &pointer, &ff, lang, &mut decoder, &token, |v| {
                progress.push(v)
            })
            .unwrap();
            let words = captions.iter().map(|c| c.beats.len()).sum::<usize>();
            println!(
                "{} {} {} cues {} anchors, progress {:?}..{:?}",
                m.name(),
                lang,
                captions.len(),
                words,
                progress.first(),
                progress.last()
            );
            assert!(!captions.is_empty() && progress.windows(2).all(|a| a[0] <= a[1]));
            assert_eq!(progress.last(), Some(&1.));
            for cue in captions {
                assert!(
                    cue.start >= 0.
                        && cue.end > cue.start
                        && cue.end <= p.timeline.duration() + 1e-6
                );
                assert!(cue.beats.iter().all(|b| (0.0..=1.0).contains(&b.fraction)
                    && b.offset <= cue.text.encode_utf16().count()));
                assert!(
                    cue.beats
                        .windows(2)
                        .all(|a| a[0].fraction <= a[1].fraction && a[0].offset <= a[1].offset)
                );
            }
        }
    }
}
