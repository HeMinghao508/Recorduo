//! File command boundary tests. No shell UI, media decoder or input devices.
use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn generated_project() -> (crate::Shared, PathBuf) {
    let mut nonce = [0; 8];
    getrandom::fill(&mut nonce).unwrap();
    let home = std::env::temp_dir().join(format!("mio-cues-{:016x}", u64::from_le_bytes(nonce)));
    fs::create_dir(&home).unwrap();
    let host = Arc::new(crate::Host {
        data: Some(home.join("profile")),
        home,
        smoke: true,
        ..Default::default()
    });
    fs::create_dir(host.profile()).unwrap();
    let ff = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    host.codecs.set(mio_media::Codecs::open(&ff)).ok().unwrap();
    let source = host.home.join("素材.take.01.mp4");
    fs::write(&source, b"source placeholder, metadata only").unwrap();
    let model = store::import(
        &source,
        mio_media::MediaInfo {
            width: 320,
            height: 180,
            duration: 480.,
            fps: 60.,
            has_audio: false,
        },
    )
    .unwrap();
    let project = host.home.join("工程.recorduo");
    store::save_copy(&model, &project).unwrap();
    host.install(project.clone()).unwrap();
    (host, project)
}

pub(super) mod picker {
    use std::{
        cell::RefCell,
        path::{Path, PathBuf},
    };

    struct Choice {
        name: Option<String>,
        path: Option<PathBuf>,
    }
    thread_local! {
        static NEXT:RefCell<Option<Choice>> = const { RefCell::new(None) };
        pub(super) static WHILE_OPEN: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    }
    pub(super) fn expect(root: &Path, name: Option<&str>, path: Option<&Path>) {
        if let Some(path) = path {
            assert_eq!(path.parent(), Some(root));
        }
        let next = Choice {
            name: name.map(str::to_owned),
            path: path.map(Path::to_owned),
        };
        assert!(NEXT.replace(Some(next)).is_none());
    }
    pub(super) fn consumed() {
        assert!(NEXT.take().is_none(), "picker was not consulted");
    }
    pub(crate) fn choose(filters:crate::picker::Filters,name:Option<&str>)->Option<PathBuf>{
        let choice=NEXT.take().expect("unexpected file picker");
        if let Some(change)=WHILE_OPEN.take(){change();}
        assert_eq!(name,choice.name.as_deref());
        let vtt=name.is_some_and(|s|s.ends_with(".vtt"));
        let extensions:Vec<_>=filters.iter().flat_map(|(_,ext)|ext.iter().copied()).collect();
        assert_eq!(extensions,if vtt { ["vtt","srt"] } else { ["srt","vtt"] });
        choice.path
    }
}

fn export(h: &crate::Shared, vtt: bool, selected: Option<&Path>) -> Result<bool, String> {
    let name = if vtt {
        "素材.take.01.vtt"
    } else {
        "素材.take.01.srt"
    };
    picker::expect(&h.home, Some(name), selected);
    let out = export_subtitles(h, vtt);
    picker::consumed();
    out
}

#[test]
fn cancelled_picker_invalid_extensions_and_denied_replace_preserve_files() {
    use std::os::windows::fs::OpenOptionsExt;
    let (h, project) = generated_project();
    let disk = fs::read(&project).unwrap();
    // Empty list must return before asking for any file.
    assert!(export_subtitles(&h, false).is_err());
    caption(&h, -1, 0.5, 1.25, "第一行\n第二行".into()).unwrap();
    let snapshot = || {
        h.editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .clone()
    };
    let original = snapshot();
    let out = h.home.join("素材.take.01.srt");
    fs::write(&out, b"keep existing target").unwrap();
    assert!(!export(&h, false, None).unwrap());
    assert!(!export(&h, true, None).unwrap());
    picker::expect(&h.home, None, None);
    assert!(import_subtitles(&h).unwrap().is_none());
    picker::consumed();
    for filename in [
        "no-extension",
        "mistake.srt.txt",
        "工程.recorduo",
        "素材.take.01.mp4",
    ] {
        let dest = h.home.join(filename);
        if !dest.exists() {
            fs::write(&dest, b"unchanged").unwrap();
        }
        let before = fs::read(&dest).unwrap();
        let error = export(&h, true, Some(&dest)).unwrap_err();
        assert!(error.contains(".srt") && error.contains(".vtt"));
        assert_eq!(fs::read(dest).unwrap(), before);
    }
    let held = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&out)
        .unwrap();
    assert!(export(&h, true, Some(&out)).is_err());
    drop(held);
    assert_eq!(fs::read(&out).unwrap(), b"keep existing target");
    assert!(export(&h, true, Some(&out)).unwrap());
    assert_eq!(
        fs::read_to_string(out).unwrap(),
        "1\n00:00:00,500 --> 00:00:01,250\n第一行\n第二行\n\n"
    );
    assert_eq!(fs::read(project).unwrap(), disk);
    assert!(Arc::ptr_eq(&original, &snapshot()));
    assert!(fs::read_dir(&h.home).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".mio-")
    }));
}

#[test]
fn saved_word_beats_reopen_but_text_formats_keep_complete_ordered_cues() {
    let (h, project) = generated_project();
    let text = "你好 🌿\nsecond line";
    let beats = json!([{"Offset":0,"Fraction":0.0},{"Offset":6,"Fraction":0.5}]);
    let revision = {
        let mut g = h.editor.lock().unwrap();
        let e = g.as_mut().unwrap();
        let model = style::change(e.history.current(), "Size", &json!(57)).unwrap();
        let model = style::change(&model, "Y", &json!(0.74)).unwrap();
        let model = style::change(&model, "Background", &json!(0.77)).unwrap();
        let model = style::change(&model, "Style", &json!("paper")).unwrap();
        e.commit(model);
        e.set_captions(vec![
            Cue {
                start: 3.,
                end: 4.,
                detail: Arc::new(json!({"Text":"last"})),
            },
            Cue {
                start: 0.5,
                end: 2.,
                detail: Arc::new(json!({"Text":text,"Beats":beats})),
            },
        ]);
        e.revision
    };
    crate::documents::save_document(&h, false, revision)
        .unwrap()
        .unwrap();
    crate::documents::discard_document(&h).unwrap();
    h.install(project).unwrap();
    let before = h
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone();
    assert_eq!(style::settings(&before), json!({
        "Style": "paper", "Size": 57., "Y": 0.74, "Background": 0.77
    }));
    assert_eq!(before.metadata["CaptionStyle"]["BackgroundColor"], "#FFFFFF");
    let index = before.visual[1]
        .iter()
        .position(|c| c.detail["Text"] == text)
        .unwrap();
    assert_eq!(before.visual[1][index].detail["Beats"], beats);
    for (vtt, ext) in [(false, "SrT"), (true, "vTT")] {
        let out = h.home.join(format!("result.{ext}"));
        assert!(export(&h, !vtt, Some(&out)).unwrap());
        let data = fs::read_to_string(&out).unwrap();
        let exact = if vtt {
            format!(
                "WEBVTT\n\n00:00:00.500 --> 00:00:02.000\n{text}\n\n00:00:03.000 --> 00:00:04.000\nlast\n\n"
            )
        } else {
            format!(
                "1\n00:00:00,500 --> 00:00:02,000\n{text}\n\n2\n00:00:03,000 --> 00:00:04,000\nlast\n\n"
            )
        };
        assert_eq!(data, exact);
        let cues = mio_captions::parse(&data, 480.);
        assert_eq!(cues.len(), 2);
        assert!(cues.iter().all(|c| c.beats.is_empty()));
    }
    let mut g = h.editor.lock().unwrap();
    let e = g.as_mut().unwrap();
    e.change_caption(index as i32, 0.25, 2.5, text.into())
        .unwrap();
    assert_eq!(e.history.current().visual[1][index].detail["Beats"], beats);
    e.change_caption(index as i32, 0.25, 2.5, "replacement".into())
        .unwrap();
    assert!(
        e.history.current().visual[1][index]
            .detail
            .get("Beats")
            .is_none()
    );
    e.edit("undo", 0, 0., 0.).unwrap();
    assert_eq!(e.history.current().visual[1][index].detail["Beats"], beats);
    e.edit("undo", 0, 0., 0.).unwrap();
    assert!(Arc::ptr_eq(&before, e.history.current()) && !e.dirty());
}

#[test]
fn truncated_utf16_cannot_commit_a_partial_cue() {
    let (h, _) = generated_project();
    let path = h.home.join("truncated.srt");
    let rev = || h.editor.lock().unwrap().as_ref().unwrap().revision;
    let initial = rev();
    for le in [false, true] {
        let mut bytes = "\u{feff}1\n00:00:00,000 --> 00:00:01,500\n测试\n"
            .encode_utf16()
            .flat_map(|v| if le { v.to_le_bytes() } else { v.to_be_bytes() })
            .collect::<Vec<_>>();
        bytes.push(0x45);
        fs::write(&path, bytes).unwrap();
        picker::expect(&h.home, None, Some(&path));
        assert!(import_subtitles(&h).is_err());
        picker::consumed();
        assert_eq!(rev(), initial);
    }
}

#[test]
fn utf16_long_list_last_row_deletion_undo_and_stale_split() {
    let (h, _) = generated_project();
    for (name, le, start, end) in [("first.srt", true, 0, 101), ("tail.vtt", false, 101, 137)] {
        let mut text = if le {
            String::new()
        } else {
            "WEBVTT\r\n\r\n".to_owned()
        };
        let sep = if le { ',' } else { '.' };
        for n in start..end {
            let t = |i: i32| format!("00:{:02}:{:02}{sep}000", i / 60, i % 60);
            text.push_str(&format!(
                "{} --> {}\r\n字幕 {n}\r\n下行\r\n\r\n",
                t(n),
                t(n + 1)
            ));
        }
        let path = h.home.join(name);
        let bytes = "\u{feff}"
            .encode_utf16()
            .chain(text.encode_utf16())
            .flat_map(|v| if le { v.to_le_bytes() } else { v.to_be_bytes() })
            .collect::<Vec<_>>();
        fs::write(&path, bytes).unwrap();
        picker::expect(&h.home, None, Some(&path));
        assert!(import_subtitles(&h).unwrap().is_some());
        picker::consumed();
    }
    let (before, rev) = {
        let g = h.editor.lock().unwrap();
        let e = g.as_ref().unwrap();
        (e.history.current().clone(), e.revision)
    };
    assert_eq!(before.visual[1].len(), 137);
    for i in [0, 4, 5, 99, 100, 101, 136] {
        let cue = &before.visual[1][i];
        assert_eq!(cue.detail["Text"], format!("字幕 {i}\n下行"));
        assert_eq!((cue.start, cue.end), (i as f64, i as f64 + 1.));
    }
    assert!(remove_caption(&h, 137).is_err());
    remove_caption(&h, 136).unwrap();
    assert!(transform_caption(&h, rev, 0, "split".into(), 0.5).is_err());
    let mut g = h.editor.lock().unwrap();
    let e = g.as_mut().unwrap();
    assert_eq!(e.history.current().visual[1].len(), 136);
    e.edit("undo", 0, 0., 0.).unwrap();
    assert!(Arc::ptr_eq(&before, e.history.current()));
}

#[test]
fn stale_import_does_not_append_to_a_different_or_edited_project() {
    for replace in [true, false] {
        let (h, project) = generated_project();
        let selected = h.home.join("sample.srt");
        fs::write(&selected, "1\n00:00:01,000 --> 00:00:02,500\nsource").unwrap();
        let user = h.clone();
        picker::expect(&h.home, None, Some(&selected));
        picker::WHILE_OPEN.set(Some(Box::new(move || {
            if replace {
                user.install(project).unwrap();
            } else {
                caption(&user, -1, 0., 1., "preserve".into()).unwrap();
            }
        })));
        assert_eq!(import_subtitles(&h).unwrap_err(), "工程已更新");
        picker::consumed();
        let g = h.editor.lock().unwrap();
        let cues = &g.as_ref().unwrap().history.current().visual[1];
        if replace {
            assert!(cues.is_empty());
        } else {
            assert_eq!(cues.len(), 1);
            assert_eq!(cues[0].detail["Text"], "preserve");
        }
    }
}
