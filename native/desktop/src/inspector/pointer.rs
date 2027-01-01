//! CursorInspector and InputInspector projections. Library images never cross
//! the normal settings bridge, and a page contains at most 60 captured labels.
use super::{Editor, Model, blocking, number};
use mio_core::{cursor::Style, preferences::Shortcuts};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use crate::commands::Response;

pub(crate) const FAMILIES: [&str; 5] = ["macos", "tahoe", "tahoe-inverted", "dot", "figma"];
pub(crate) const ROLES: [&str; 10] = [
    "arrow", "text", "hand", "cross", "sizeall", "sizewe", "sizens", "sizenwse", "sizenesw", "up",
];
const COLORS: [&str; 8] = [
    "#39393C", "#86868B", "#FFFFFF", "#FF655F", "#FFCE53", "#4FD6A5", "#649DFF", "#AD82FA",
];
fn value(v: &Value, lo: f64, hi: f64) -> Result<Value, String> {
    Ok(json!(number(v.as_f64().ok_or("无效数值")?, lo, hi)? as f32))
}
fn flag(v: &Value) -> Result<Value, String> {
    v.as_bool().map(Value::Bool).ok_or("无效开关".into())
}
fn allowed(v: &Value, values: &[&str]) -> bool {
    v.as_str().is_some_and(|s| values.contains(&s))
}
pub(super) fn cursor(doc: &Model) -> Result<Style, String> {
    let mut settings = json!(Style::default());
    for (key, entry) in settings.as_object_mut().unwrap() {
        if key != "Library"
            && let Some(v) = doc.metadata["Cursor"].get(key)
        {
            *entry = v.clone();
        }
    }
    Style::deserialize(&settings).map_err(|e| e.to_string())
}
pub(super) fn cursor_info(e: &Editor) -> Result<Value, String> {
    let d = cursor(e.history.current())?;
    let track = &e.automatic.full;
    Ok(
        json!({"style":d,"defaults":Style::default(),"family":d.family(),
        "assets":track.assets.len(),"empty":track.samples.is_empty()&&track.keys.is_empty(),
        "editable":track.samples.iter().any(|s|s.shape!="hidden")}),
    )
}
pub(super) fn change_cursor(e: &Editor, op: &str, v: &Value) -> Result<Model, String> {
    let track = &e.automatic.full;
    if !track.samples.iter().any(|s| s.shape != "hidden") {
        return Err("没有可替换的指针".into());
    }
    let mut m = e.history.current().as_ref().clone();
    let old = cursor(&m)?;
    let d = &mut Arc::make_mut(&mut m.metadata)["Cursor"];
    let assets = !track.assets.is_empty();
    match op {
        "Reset" => {
            let defaults = json!(Style::default());
            for (key, v) in defaults.as_object().unwrap() {
                if !matches!(key.as_str(), "Library" | "ShowKeys" | "UseReal") {
                    d[key] = v.clone()
                }
            }
        }
        "Style" if allowed(v, &FAMILIES) => {
            d["Style"] = v.clone();
            d["OriginalPrimary"] = false.into();
        }
        "Effect" if allowed(v, &["none", "ripple", "halo", "optical"]) => d[op] = v.clone(),
        "OpticalStrength" if old.effect == "optical" => d[op] = value(v, 0., 2.)?,
        "OpticalRange" if old.effect == "optical" => d[op] = value(v, 0.25, 2.)?,
        "UseReal" if assets => d[op] = flag(v)?,
        "OriginalPrimary" if assets && old.use_real => d[op] = flag(v)?,
        "Visible" | "FilterChanges" | "DragReleaseScale" | "HideWhileTyping" | "LoopCursor" => {
            d[op] = flag(v)?
        }
        "Smooth" | "Press" => d[op] = value(v, 0., 1.)?,
        "Sway" => d[op] = value(v, 0., mio_core::cursor::MAX_SWAY as f64)?,
        "Sharpness" if assets && old.use_real => d[op] = value(v, 0., 1.)?,
        "Size" => d[op] = value(v, 0.5, 10.)?,
        "Blur" => d[op] = value(v, 0., 2.)?,
        "PressDurationMs" => {
            d[op] = json!(
                v.as_i64()
                    .filter(|n| (60..=i64::from(mio_core::cursor::MAX_PRESS_DURATION_MS)).contains(n))
                    .ok_or("按下与弹起时长超出范围")?
            )
        }
        _ => return Err("无效的光标设置".into()),
    }
    Ok(m)
}
fn all_available(e: &Editor) -> bool {
    e.automatic.full.display_keys.as_ref().is_some_and(|keys| {
        e.history
            .current()
            .timeline
            .events(keys, |k| k.time)
            .next()
            .is_some()
    })
}
fn shown(e: &Editor) -> bool {
    e.history.current().metadata["ShowAllKeys"] == true
}
fn original_margin(aspect: f64, s: &Shortcuts) -> f64 {
    let unit = (1080. * aspect.max(1.) / 1920.).min(1080. * (1. / aspect).max(1.) / 900.);
    ((94. - if s.island_stroke { 34.8 } else { 34. } * 1.35) * unit * s.size as f64)
        .round_ties_even()
}
pub(super) fn input_info(e: &Editor, page: i32) -> Result<Value, String> {
    let doc = e.history.current();
    let mut s = Shortcuts::from_model(doc)?;
    let original = original_margin(mio_player::aspect(doc), &s);
    // The native control needs the computed margin for legacy documents.
    // Keep the stored None until the user actually moves the slider.
    if s.island_top_margin.is_none() { s.island_top_margin = Some(original as f32); }
    let all = all_available(e);
    let track=&e.automatic.full;
    let typing=if let Some(points)=&track.typing{
        doc.timeline.events(points,|p|p.time).next().is_some()
    }else{doc.timeline.events(&track.taps,|t|*t).next().is_some()};
    let keys = track.displayed_keys(shown(e));
    let mut events = doc
        .timeline
        .events(keys, |k| k.time)
        .skip(page.max(0) as usize * 60);
    let rows = events
        .by_ref()
        .take(60)
        .map(|(time, i, _)| json!({"at":time,"label":keys[i].text}))
        .collect::<Vec<_>>();
    Ok(
        json!({"style":s,"defaults":Shortcuts::default(),"all":all,"showAll":all&&shown(e),"show":cursor(doc)?.show_keys,
        "rows":rows,"typing":typing,"more":events.next().is_some(),"original":original}),
    )
}
pub(super) fn change_input(e: &Editor, op: &str, v: &Value) -> Result<Model, String> {
    let mut m = e.history.current().as_ref().clone();
    let keys = e.automatic.full.displayed_keys(shown(e));
    let has = m.timeline.events(keys, |k| k.time).next().is_some();
    let all = all_available(e);
    let active = has && cursor(&m)?.show_keys;
    let s = Shortcuts::from_model(&m)?;
    let island = s.animation == "island";
    let d = Arc::make_mut(&mut m.metadata);
    match op {
        "ShowKeys" if all || has => d["Cursor"]["ShowKeys"] = flag(v)?,
        "ShowAllKeys" if all => {
            d["ShowAllKeys"] = flag(v)?;
            if *v == true {
                d["Cursor"]["ShowKeys"] = true.into()
            }
        }
        _ if !active => return Err("请先显示快捷键".into()),
        "Animation" if allowed(v, &["dissolve", "fade", "island"]) => {
            if v == "island" && !island && s.island_top_margin.is_none() {
                d["Shortcuts"]["IslandTopMargin"] = json!(Shortcuts::default().island_top_margin);
            }
            d["Shortcuts"][op] = v.clone()
        }
        "Position" if allowed(v, &["auto", "left", "center", "right", "top"]) => {
            d["Shortcuts"][op] = v.clone()
        }
        "Size" => d["Shortcuts"][op] = value(v, 0.55, 2.)?,
        "Hold" => d["Shortcuts"][op] = value(v, 0.2, 3.)?,
        "IslandStroke" if island => d["Shortcuts"][op] = flag(v)?,
        "IslandColor" if island && s.island_stroke && allowed(v, &COLORS) => {
            d["Shortcuts"][op] = v.clone()
        }
        "IslandTopMargin" if island && matches!(s.position.as_str(), "auto" | "top") => {
            d["Shortcuts"][op] = value(v, 0., 300.)?
        }
        _ => return Err("无效的按键设置".into()),
    }
    Ok(m)
}
// The D2D consumer expects the same premultiplied BGRA as the Skia producer.
pub(super) fn bgra((w,h,pixels):(u32,u32,Vec<u8>))->Response{
    let mut out = Vec::with_capacity(pixels.len() + 8);
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&pixels);
    Response::new(out)
}
pub(crate) fn cursor_tile(style: String, role: String, shadow: bool) -> Result<Response, String> {
    if !(FAMILIES.contains(&style.as_str()) || style == "blue") || !ROLES.contains(&role.as_str()) {
        return Err("未知的光标形态".into());
    }
    blocking(move || mio_scene::native::cursor_preview(&style, &role, shadow).map(bgra))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Host;
    use mio_pointer::{KeyEvent, PointerSample, PointerTrack};
    fn update(h: &Host, section: &str, key: &str, v: Value) -> Result<Value, String> {
        let r = h.editor.lock().unwrap().as_ref().unwrap().revision;
        h.inspect_look(r, section, 0, key, &v, 0.)
            .map(|s| s["settings"].clone())
    }
    #[test]
    fn cursor_ranges_reset_and_disabled_states() {
        let host = crate::inspector::tests::fixture();
        let edit = |k, v| update(&host, "cursor", k, v);
        let read = || edit("read", Value::Null).unwrap();
        let setup = |track: PointerTrack| {
            host.editor.lock().unwrap().as_mut().unwrap().automatic.full = Arc::new(track)
        };
        setup(PointerTrack::default());
        assert_eq!(read()["empty"], true);
        assert!(edit("Size", json!(4.)).is_err());
        setup(PointerTrack {
            samples: vec![PointerSample {
                shape: "hidden".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(read()["editable"], false);
        setup(PointerTrack {
            samples: vec![PointerSample::default()],
            ..Default::default()
        });
        assert_eq!(read()["editable"], true);
        let old = read()["style"].clone();
        assert_eq!(old["DragReleaseScale"], true);
        assert_eq!(old["HideWhileTyping"], true);
        assert_eq!(old["LoopCursor"], false);
        for (k, v) in [
            ("Size", json!(10.1)),
            ("Smooth", json!(-0.1)),
            ("Sway", json!(1.51)),
            ("Blur", json!(3.)),
            ("Effect", json!("glow")),
            ("Press", json!(-2.)),
            ("PressDurationMs", json!(59)),
            ("PressDurationMs", json!(801)),
            ("OriginalPrimary", json!(true)),
            ("UseReal", json!(true)),
            ("FilterChanges", json!("false")),
            ("DragReleaseScale", json!("false")),
            ("HideWhileTyping", json!("false")),
            ("LoopCursor", json!("true")),
        ] {
            assert!(edit(k, v).is_err(), "{k}");
        }
        let manual = edit("HideWhileTyping", json!(false)).unwrap();
        assert_eq!(manual["style"]["HideWhileTyping"], false);
        assert_eq!(manual["style"]["Visible"], old["Visible"]);
        let looped = edit("LoopCursor", json!(true)).unwrap();
        assert_eq!(looped["style"]["LoopCursor"], true);
        assert_eq!(looped["style"]["HideWhileTyping"], false);
        let disabled = edit("DragReleaseScale", json!(false)).unwrap();
        assert_eq!(disabled["style"]["DragReleaseScale"], false);
        for key in ["Press", "PressDurationMs", "Effect"] {
            assert_eq!(disabled["style"][key], old[key]);
        }
        for family in FAMILIES {
            let s = edit("Style", json!(family)).unwrap();
            assert_eq!(s["family"], family);
            assert_eq!(s["style"]["OriginalPrimary"], false)
        }
        for (k, v) in [
            ("Size", json!(10.)),
            ("Smooth", json!(0.)),
            ("Sway", json!(1.5)),
            ("Blur", json!(2.)),
            ("Effect", json!("halo")),
            ("Press", json!(1.)),
            ("PressDurationMs", json!(60)),
            ("PressDurationMs", json!(800)),
        ] {
            assert_eq!(edit(k, v.clone()).unwrap()["style"][k], v)
        }
        assert!(edit("OpticalStrength", json!(1.)).is_err());
        assert!(edit("OpticalRange", json!(1.)).is_err());
        let optical = edit("Effect", json!("optical")).unwrap();
        for (key, min, other) in [
            ("OpticalStrength", 0., "OpticalRange"),
            ("OpticalRange", 0.25, "OpticalStrength"),
        ] {
            let before = read()["style"][other].clone();
            for invalid in [json!(min - 0.01), json!(2.01), json!("100%")] {
                assert!(edit(key, invalid).is_err());
            }
            for value in [min, 1., 2.] {
                let updated = edit(key, json!(value)).unwrap();
                assert_eq!(updated["style"][key], json!(value));
                assert_eq!(updated["style"][other], before);
                for independent in ["Press", "PressDurationMs", "Effect"] {
                    assert_eq!(updated["style"][independent], optical["style"][independent]);
                }
            }
        }
        edit("Effect", json!("none")).unwrap();
        let restored = edit("Effect", json!("optical")).unwrap();
        assert_eq!(restored["style"]["OpticalRange"], json!(2.));
        let reset = edit("Reset", Value::Null).unwrap();
        let mut expected = reset["defaults"].clone();
        for key in ["UseReal", "ShowKeys"] {
            expected[key] = old[key].clone()
        }
        assert_eq!(reset["style"], expected);
        assert_eq!(expected["DragReleaseScale"], true);
        assert_eq!(expected["HideWhileTyping"], true);
        assert_eq!(expected["LoopCursor"], false);
        assert_eq!(expected["PressDurationMs"], 290);
        assert_eq!(expected["OpticalStrength"], json!(1.));
        assert_eq!(expected["OpticalRange"], json!(1.));
        assert_eq!(expected["Press"], json!(2f32 / 3.5));
        for family in FAMILIES.into_iter().chain(["blue"]) {
            for role in ROLES {
                for shadow in [true, false] {
                    let (w, h, bytes) =
                        mio_scene::native::cursor_preview(family, role, shadow).unwrap();
                    assert_eq!(bytes.len(), (w * h * 4) as usize);
                    assert!(bytes.chunks_exact(4).any(|p| p[3] > 0));
                }
            }
        }
    }
    #[test]
    fn shortcut_pages_only_retain_visible_keys_and_keep_opt_in_separate() {
        let h = crate::inspector::tests::fixture();
        {
            let mut guard = h.editor.lock().unwrap();
            let e = guard.as_mut().unwrap();
            let clip = &e.history.current().timeline.clips()[0];
            let mut track = PointerTrack {
                display_keys: Some(
                    (0..67)
                        .map(|i| KeyEvent {
                            time: clip.input + i as f64 * (clip.out - clip.input) / 67.,
                            text: format!("key{i}"),
                        })
                        .collect(),
                ),
                ..Default::default()
            };
            track.keys.push(KeyEvent {
                time: 1e6,
                text: "discarded".into(),
            });
            e.automatic.full = Arc::new(track);
            let mut m = e.history.current().as_ref().clone();
            Arc::make_mut(&mut m.metadata)["ShowAllKeys"] = false.into();
            e.commit(m);
        }
        let edit = |k, v| update(&h, "input", k, v);
        let start = edit("read", Value::Null).unwrap();
        assert_eq!(start["rows"], json!([]));
        assert_eq!(start["all"], true);
        let first = edit("ShowAllKeys", true.into()).unwrap();
        assert_eq!(first["show"], true);
        assert_eq!(first["rows"].as_array().unwrap().len(), 60);
        assert_eq!(first["more"], true);
        let second = input_info(h.editor.lock().unwrap().as_ref().unwrap(), 1).unwrap();
        assert_eq!(second["rows"][0]["label"], "key60");
        assert!(edit("Animation", json!("slide")).is_err());
        for mode in ["fade", "dissolve", "island"] {
            assert_eq!(
                edit("Animation", mode.into()).unwrap()["style"]["Animation"],
                mode
            );
        }
        for place in ["left", "center", "right", "top", "auto"] {
            assert_eq!(
                edit("Position", place.into()).unwrap()["style"]["Position"],
                place
            );
        }
        edit("IslandStroke", true.into()).unwrap();
        for color in COLORS {
            edit("IslandColor", color.into()).unwrap();
        }
        for (k, v) in [("Size", 2.), ("Hold", 3.), ("IslandTopMargin", 300.)] {
            assert_eq!(edit(k, json!(v)).unwrap()["style"][k], json!(v));
            assert!(edit(k, json!(v + 0.01)).is_err());
        }
        let legacy = Shortcuts::deserialize(&json!({})).unwrap();
        assert_eq!(original_margin(16. / 9., &legacy), 47.);
        assert_eq!(original_margin(9. / 16., &legacy), 26.);
        let off = edit("ShowAllKeys", false.into()).unwrap();
        assert_eq!(off["show"], true);
        assert_eq!(off["rows"], json!([]));
        h.editor.lock().unwrap().as_mut().unwrap().automatic.full = Arc::default();
        assert!(edit("ShowKeys", true.into()).is_err());
    }
}
