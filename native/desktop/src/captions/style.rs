//! A caption look controls the ink and backplate, never the text layout.
use mio_core::{model::Model, preferences::parse_color};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct Preset {
    pub id: &'static str,
    pub title: &'static str,
    pub ink: u32,
    pub fill: u32,
    pub opacity: f64,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "classic",
        title: "经典|Classic",
        ink: 0xffffff,
        fill: 0x08080a,
        opacity: 0.68,
    },
    Preset {
        id: "clean",
        title: "简洁|Clean",
        ink: 0xffffff,
        fill: 0x08080a,
        opacity: 0.,
    },
    Preset {
        id: "paper",
        title: "纸白|Paper",
        ink: 0x171820,
        fill: 0xffffff,
        opacity: 0.96,
    },
];

pub fn default_value(key: &str) -> Option<f64> {
    match key {
        "Size" => Some(42.),
        "Y" => Some(0.88),
        "Background" => Some(PRESETS[0].opacity),
        _ => None,
    }
}

fn active(style: &Value, opacity: f64) -> Option<&'static Preset> {
    let color = |key: &str, fallback| {
        style[key]
            .as_str()
            .and_then(parse_color)
            .and_then(|hex| u32::from_str_radix(&hex[1..], 16).ok())
            .unwrap_or(fallback)
    };
    let ink = color("Color", PRESETS[0].ink);
    let fill = color("BackgroundColor", PRESETS[0].fill);
    PRESETS.iter().find(|preset| {
        if opacity == 0. && ink == 0xffffff {
            preset.opacity == 0.
        } else {
            preset.opacity > 0. && ink == preset.ink && fill == preset.fill
        }
    })
}

pub fn settings(p: &Model) -> Value {
    let style = &p.metadata["CaptionStyle"];
    let opacity = style["Background"].as_f64().unwrap_or(PRESETS[0].opacity);
    let number = |key: &str| style[key].as_f64().or_else(|| default_value(key));
    json!({
        "Style": active(style, opacity).map(|preset| preset.id),
        "Size": number("Size"),
        "Y": number("Y"),
        "Background": opacity
    })
}

pub fn change(p: &Model, op: &str, value: &Value) -> Result<Model, String> {
    let mut next = p.clone();
    if op != "Style" {
        let range = match op {
            "Size" => 20.0..=100.0,
            "Y" => 0.05..=0.95,
            "Background" => 0.0..=1.0,
            _ => return Err("未知字幕属性".into()),
        };
        let n = value
            .as_f64()
            .filter(|v| range.contains(v))
            .ok_or("无效的字幕数值")?;
        if p.metadata["CaptionStyle"][op]
            .as_f64()
            .or_else(|| default_value(op))
            == Some(n)
        {
            return Ok(next);
        }
        let style = &mut Arc::make_mut(&mut next.metadata)["CaptionStyle"];
        style[op] = json!(n);
        if op == "Background" {
            style.as_object_mut().unwrap().remove("LastPlateOpacity");
        }
        return Ok(next);
    }

    let preset = PRESETS
        .iter()
        .find(|p| value.as_str() == Some(p.id))
        .ok_or("无效的字幕样式")?;
    let saved = &p.metadata["CaptionStyle"];
    let opacity = saved["Background"].as_f64().unwrap_or(PRESETS[0].opacity);
    let current = active(saved, opacity);
    if current.is_some_and(|p| p.id == preset.id) {
        return Ok(next);
    }
    // Clean has no plate. Carry a manually adjusted opacity through it so
    // returning to a filled look restores the user's setting.
    let custom = if opacity == 0. {
        saved["LastPlateOpacity"].as_f64()
    } else {
        current
            .filter(|p| (p.opacity - opacity).abs() > 1e-6)
            .map(|_| opacity)
    }
    .filter(|v| *v > 0. && *v <= 1.);
    let style = &mut Arc::make_mut(&mut next.metadata)["CaptionStyle"];
    style["Color"] = json!(format!("#{:06X}", preset.ink));
    style["BackgroundColor"] = json!(format!("#{:06X}", preset.fill));
    style["Background"] = json!(if preset.opacity == 0. {
        0.
    } else {
        custom.unwrap_or(preset.opacity)
    });
    let fields = style.as_object_mut().unwrap();
    for legacy in [
        "Slide",
        "WordSlide",
        "RevealWords",
        "Card",
        "Reveal",
        "LastPlateOpacity",
    ] {
        fields.remove(legacy);
    }
    if preset.opacity == 0.
        && let Some(alpha) = custom
    {
        style["LastPlateOpacity"] = json!(alpha);
    }
    Ok(next)
}
