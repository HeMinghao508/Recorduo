use super::*;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("scene")
}

#[test]
fn exact_type_layout() {
    let dir = root();
    let data: Value =
        serde_json::from_slice(&fs::read(dir.join("captions.json")).unwrap()).unwrap();
    let mut engine = Regular::new().unwrap();
    let layouts = data["layouts"].as_array().unwrap();
    for (index, r) in layouts.iter().enumerate() {
        let text = r["text"].as_str().unwrap();
        let size = r["size"].as_f64().unwrap() as f32;
        let area = Rect::from_xywh(-7., 34., r["extent"].as_i64().unwrap() as f32, 680.);
        let (actual, rect) = engine.measure(text, size, area, 1080., 1920.);
        let target = &r["block"];
        let lines: Vec<String> = serde_json::from_value(target["Lines"].clone()).unwrap();
        assert_eq!(actual.lines, lines, "line break {index}");
        for (k, v) in [
            ("Size", actual.size),
            ("Width", actual.width),
            ("Height", actual.height),
            ("Step", actual.step),
            ("Baseline", actual.baseline),
        ] {
            assert_eq!(v, target[k].as_f64().unwrap() as f32, "{index} {k}");
        }
        let expected: [f32; 4] = serde_json::from_value(r["box"].clone()).unwrap();
        assert_eq!(corners(rect), expected, "box {index}");
    }
    println!("{} exact layouts", layouts.len());
}

#[test]
fn legacy_and_import_caption_modes_preserve_cues() {
    let _ = root();
    let mut model = Model::parse(serde_json::json!({
        "Source":"generated", "Width":640, "Height":360, "Fps":60, "SourceDuration":4.,
        "Clips":[{"In":0., "Out":4., "Speed":1.}],
        "Captions":[{"Start":0.2, "End":2., "Text":"Hello 世界", "Beats":[{"Offset":6,"Fraction":0.5}]}]
    })).unwrap();
    let cues = model.visual[1].clone();
    for flags in [
        serde_json::json!({"WordSlide":true}),
        serde_json::json!({"Slide":true}),
        serde_json::json!({"RevealWords":true}),
        serde_json::json!({"Slide":true, "WordSlide":true, "RevealWords":true}),
    ] {
        let mut style = flags;
        style["Card"] = serde_json::json!({"Size":103,"Y":0.2});
        style["Reveal"] = serde_json::json!({"Size":105,"Y":0.3});
        std::sync::Arc::make_mut(&mut model.metadata)["CaptionStyle"] = style.clone();
        let regular = Captions::new(&model).unwrap().unwrap().style;
        assert_eq!((regular.size, regular.y, regular.ink), (42., 0.88, [255; 4]));
        assert_eq!(regular.fill, [10, 8, 8, 173]);
        assert_eq!(regular.shadow, 126);
        assert_eq!(model.metadata["CaptionStyle"], style);
        assert!(std::sync::Arc::ptr_eq(&model.visual[1], &cues));
    }
}

#[test]
fn regular_caption_colors_and_shadow_follow_the_plate() {
    let mut style = serde_json::json!({
        "Size":48., "Color":"#161718", "Y":0.72,
        "Background":0.8, "BackgroundColor":"#FFE879"
    });
    let light = Look::read(&style);
    assert_eq!((light.size, light.y), (48., 0.72));
    assert_eq!(light.ink, [24, 23, 22, 255]);
    assert_eq!(light.fill, [121, 232, 255, 204]);
    assert!(light.shadow < 126);
    style["Background"] = 0.into();
    style["Color"] = "#FFFFFF".into();
    let transparent = Look::read(&style);
    assert_eq!(transparent.fill[3], 0);
    assert_eq!(transparent.shadow, 126);
    style["BackgroundColor"] = "bad".into();
    style["Background"] = 1.into();
    assert_eq!(Look::read(&style).fill, [10, 8, 8, 255]);
}
