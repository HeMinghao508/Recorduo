use super::*;
use std::{fs, path::PathBuf};
fn folder(key: &str) -> PathBuf {
    std::env::var_os(key).unwrap().into()
}
fn editor() -> Editor {
    let codecs = mio_media::Codecs::open(&folder("MIO_FFMPEG_DIR")).unwrap();
    Editor::open(&folder("MIO_TOUR_DIR").join("示例工程.recorduo"), &codecs).unwrap()
}
#[test]
fn regular_caption_looks_preserve_layout_and_ignore_old_modes() {
    let mut p = editor().history.current().as_ref().clone();
    Arc::make_mut(&mut p.metadata).as_object_mut().unwrap().remove("CaptionStyle");
    assert_eq!(style::settings(&p), json!({"Style":"classic","Size":42.,"Y":0.88,"Background":0.68}));
    let first = style::change(&p, "Style", &json!("paper")).unwrap();
    assert_eq!(first.metadata["CaptionStyle"]["Color"], "#171820");
    assert!(p.metadata["CaptionStyle"].is_null());
    Arc::make_mut(&mut p.metadata)["CaptionStyle"] = json!({
        "Slide":true,"WordSlide":true,"RevealWords":true,"Size":39,"Y":0.73,"Color":"#ffd65a",
        "Card":{"BackgroundColor":"#652315"},"Reveal":{"Size":64},"Extension":7
    });
    assert!(style::settings(&p)["Style"].is_null());
    for (op, value) in [
        ("Slide", json!(true)), ("WordSlide", json!(true)), ("RevealWords", json!(true)),
        ("BackgroundColor", json!("#123456")), ("Color", json!("#FFFFFF")),
        ("Size", json!(101)), ("Y", json!(0.99)), ("Background", json!(-0.1)),
        ("Size", json!("42")), ("Y", Value::Null), ("Background", json!(true)),
        ("Style", json!("amber")), ("Style", json!("mint")), ("Style", json!("indigo")),
        ("Style", json!("unknown")), ("Style", json!(0)),
    ] {
        assert!(style::change(&p, op, &value).is_err(), "{op}");
    }
    for preset in style::PRESETS {
        let q = style::change(&p, "Style", &json!(preset.id)).unwrap();
        let s = &q.metadata["CaptionStyle"];
        assert_eq!(s["Extension"], 7);
        assert_eq!(s["Size"], 39);
        assert_eq!(s["Background"], preset.opacity);
        assert_eq!(s["Y"], 0.73);
        assert_eq!(s["Color"], format!("#{:06X}", preset.ink));
        assert_eq!(s["BackgroundColor"], format!("#{:06X}", preset.fill));
        assert!(s["Slide"].is_null() && s["WordSlide"].is_null() && s["RevealWords"].is_null());
        let r = mio_core::model::Model::parse(q.to_document()).unwrap();
        assert_eq!(style::settings(&r)["Style"], preset.id);
        assert!(Arc::ptr_eq(&q.visual[1], &p.visual[1]));
        assert_eq!(r.to_document()["Captions"], p.to_document()["Captions"]);
    }
}


#[test]
fn caption_controls_survive_clean_and_project_roundtrip() {
    let mut p = editor().history.current().as_ref().clone();
    Arc::make_mut(&mut p.metadata)["CaptionStyle"] = json!({});
    for (key, n) in [("Size", 55.), ("Y", 0.64), ("Background", 0.46)] {
        p = style::change(&p, key, &json!(n)).unwrap();
        assert_eq!(style::settings(&p)["Style"], "classic");
    }
    for (id, alpha) in [("clean",0.), ("paper",0.46), ("classic",0.46)] {
        let next = style::change(&p, "Style", &json!(id)).unwrap();
        p = mio_core::model::Model::parse(next.to_document()).unwrap();
        assert_eq!(style::settings(&p), json!({"Style":id,"Size":55.,"Y":0.64,"Background":alpha}));
    }
}

#[test]
fn cue_editor_line_endings_preserve_beats_and_unchanged_history() {
    let mut e = editor();
    let source = "中文🎬\n\n第二行\r结尾\r\n";
    let native = "中文🎬\r\n\r\n第二行\r\n结尾\r\n";
    e.set_captions(vec![Cue {
        start: 0.,
        end: 2.,
        detail: Arc::new(json!({"Text":source, "Beats":[{"Start":0.,"End":1.,"Text":"中文"}]})),
    }]);
    let original = e.history.current().clone();
    let rev = e.revision;
    e.change_caption(0, 0., 2., native.into()).unwrap();
    assert_eq!(e.revision, rev);
    assert!(Arc::ptr_eq(&original, e.history.current()));
    e.change_caption(0, 0., 2.5, native.into()).unwrap();
    let cue = &e.history.current().visual[1][0];
    assert_eq!(cue.end, 2.5);
    assert!(Arc::ptr_eq(&cue.detail, &original.visual[1][0].detail));
    assert_eq!(cue.detail["Text"], source);
    assert_eq!(cue.detail["Beats"][0]["Text"], "中文");

    // Removing the final line break is an edit, as are changed characters,
    // altered whitespace and removal of an empty line.
    assert!(!same_multiline_text(source, native.trim_end()));
    assert!(!same_multiline_text(
        source,
        &native.replacen("\r\n", "", 1)
    ));
    assert!(!same_multiline_text(
        source,
        &native.replace("第二行", " 第二行")
    ));
    e.change_caption(0, 0., 2.5, native.replace("第二行", "新行"))
        .unwrap();
    assert!(
        e.history.current().visual[1][0]
            .detail
            .get("Beats")
            .is_none()
    );
    assert_eq!(original.visual[1][0].detail["Text"], source);
    assert_eq!(
        original.visual[1][0].detail["Beats"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn cue_merge_split_and_export() {
    let mut e = editor();
    let make = |start, end, text: &str| Cue {
        start,
        end,
        detail: Arc::new(json!({"Text":text,"Beats":[{"Start":start,"End":end,"Text":text}]})),
    };
    e.set_captions(vec![
        make(2., 3., "乙"),
        make(4., 5., "丙"),
        make(1., 3.7, "甲"),
        make(1., 2., "同时"),
    ]);
    let original = e.history.current().clone();
    let v = e.alter_cue(2, "merge", 0.).unwrap();
    assert_eq!(v["cueIndex"], 1);
    let a = &e.history.current().visual[1][1];
    assert_eq!(a.end, 3.7);
    assert_eq!(a.detail["Text"], "甲 乙");
    assert!(a.detail.get("Beats").is_none());
    assert_eq!(original.visual[1].len(), 4);
    assert!(e.alter_cue(1, "split", 1.).is_err());
    assert!(e.alter_cue(1, "split", 2.).is_ok());
    assert_eq!(e.history.current().visual[1].len(), 4);
    e.change_caption(0, 4., 5., "第一行\n第二行".into())
        .unwrap();
    assert!(
        e.history.current().visual[1][0]
            .detail
            .get("Beats")
            .is_none()
    );
    assert!(e.append_subtitles("not timed").is_err());
    e.append_subtitles("WEBVTT\n\n00:00:01.000 --> 00:00:02.200\n测试")
        .unwrap();
    assert_eq!(e.history.current().visual[1].len(), 5);
    let mut p = original.as_ref().clone();
    Arc::make_mut(&mut p.metadata)["CaptionStyle"] = json!({"WordSlide":true});
    let cues = p.visual[1].iter().map(snapshot).collect::<Vec<_>>();
    let dir = folder("MIO_ORACLE_DIR").join(format!("cues-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    assert!(!source_name(&e).is_empty());
    for ext in ["srt", "VTT"] {
        let path = dir.join(format!("测试.{ext}"));
        fs::write(&path, b"previous").unwrap();
        assert!(export_to(&path, &[]).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        export_to(&path, &cues).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        assert!(data.contains("同时") && !data.starts_with('\u{feff}'));
        assert_eq!(data.starts_with("WEBVTT"), ext == "VTT");
        assert!(
            mio_captions::parse(&data, 10.)
                .iter()
                .any(|c| c.text == "甲" && c.start == 1. && c.end == 3.7)
        );
        let held =
            std::os::windows::fs::OpenOptionsExt::share_mode(fs::File::options().read(true), 1)
                .open(&path)
                .unwrap();
        assert!(export_to(&path, &cues[..1]).is_err());
        drop(held);
        assert_eq!(fs::read_to_string(path).unwrap(), data);
    }
    assert!(export_to(&dir.join("bad.txt"), &cues).is_err());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}
