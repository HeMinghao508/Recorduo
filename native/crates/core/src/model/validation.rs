//! Validation of the version-1 PascalCase document, before resolving any assets.
//! Omitted constructor arguments take their original values. Explicit null is
//! accepted only on nullable properties. Unknown keys are retained by Model.
use serde_json::Value;
type Check<T = ()> = Result<T, String>;

/// Value-type constructor parameters with no explicit default are zero in
/// System.Text.Json. Only materialize the fields consumed by the timeline.
pub(super) fn normalize_missing(v: &mut Value) {
    // The mixer deserializes the analysis directly from model metadata.
    if let Some(d) = v.get_mut("Ducking").and_then(Value::as_object_mut) {
        for key in ["Enabled", "Microphone"] {
            if !d.contains_key(key) {
                d.insert(key.into(), false.into());
            }
        }
        if let Some(regions) = d.get_mut("Regions").and_then(Value::as_array_mut) {
            for r in regions.iter_mut().filter_map(Value::as_object_mut) {
                if !r.contains_key("Start") {
                    r.insert("Start".into(), 0.into());
                }
            }
        }
    }
    for key in ["Clips", "Audio", "Zooms", "Captions", "Annotations"] {
        let Some(track) = v.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        for item in track.iter_mut().filter_map(Value::as_object_mut) {
            if key != "Clips" && !item.contains_key("Start") {
                item.insert("Start".into(), 0.into());
            }
            if matches!(key, "Clips" | "Audio") && !item.contains_key("In") {
                item.insert("In".into(), 0.into());
            }
        }
    }
}

fn require(valid: bool, key: &str) -> Check {
    if valid {
        Ok(())
    } else {
        Err(format!("工程字段无效 {key}"))
    }
}

fn field<'a>(v: &'a Value, key: &str, nullable: bool) -> Check<Option<&'a Value>> {
    match v.get(key) {
        None => Ok(None),
        Some(Value::Null) if nullable => Ok(None),
        Some(value) if value.is_object() => Ok(Some(value)),
        _ => Err(format!("工程记录无效 {key}")),
    }
}

fn records<'a>(v: &'a Value, key: &str) -> Check<&'a [Value]> {
    match v.get(key) {
        None => Ok(&[]),
        Some(Value::Array(items)) if items.iter().all(Value::is_object) => Ok(items),
        _ => Err(format!("工程轨道无效 {key}")),
    }
}

fn number(v: &Value, key: &str, default: f64) -> Check<f64> {
    match v.get(key) {
        None => Ok(default),
        Some(x) => x
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("工程数值无效 {key}")),
    }
}
fn single(v: &Value, key: &str, default: f32) -> Check<f32> {
    let value = number(v, key, default as f64)? as f32;
    require(value.is_finite(), key)?;
    Ok(value)
}
fn ranges(v: &Value, spec: &[(&str, f32, f32)]) -> Check {
    for &(key, min, max) in spec {
        if v.get(key).is_some() {
            require((min..=max).contains(&single(v, key, 0.)?), key)?;
        }
    }
    Ok(())
}

/// Typed properties read by the original deserializer, including fields that
/// do not have a separate range constraint. String properties may be null
/// unless ProjectValidation explicitly requires non-null text.
fn types(v: &Value, numbers: &[&str], flags: &[&str], strings: &[&str]) -> Check {
    for &key in numbers {
        number(v, key, 0.)?;
    }
    for &key in flags {
        require(v.get(key).is_none_or(Value::is_boolean), key)?;
    }
    for &key in strings {
        require(v[key].is_null() || v[key].is_string(), key)?;
    }
    Ok(())
}
fn integer(v: &Value, key: &str, default: i32) -> Check<i32> {
    match v.get(key) {
        None => Ok(default),
        Some(n) => n
            .as_i64()
            .and_then(|x| i32::try_from(x).ok())
            .ok_or_else(|| format!("整数无效 {key}")),
    }
}
fn path(v: &Value) -> Check {
    require(
        v["Path"].as_str().is_some_and(|p| !p.trim().is_empty()),
        "Path",
    )
}
fn placement(v: &Value) -> Check {
    ranges(v, &[("X", 0., 1.), ("Y", 0., 1.)])?;
    require(
        (0.15..=0.65).contains(&single(v, "Size", 0.)?),
        "Placement.Size",
    )
}
pub(super) fn webcam_style(v: &Value) -> Check {
    ranges(
        v,
        &[
            ("Margin", 0., 160.),
            ("Roundness", 0., 1.),
            ("Shrink", 0., 0.8),
            ("Blur", 0., 2.),
            ("LightAngle", 0., 360.),
            ("Softness", 0.1, 2.),
            ("Shadow", 0., 1.),
        ],
    )?;
    types(v, &[], &["Mirror", "PhysicalShadow", "AvoidCursor"], &[])?;
    if !v["Size"].is_null() {
        ranges(v, &[("Size", 0.15, 0.65)])?;
    }
    if let Some(fixed) = field(v, "Fixed", true)? {
        placement(fixed)?;
    }
    if let Some(outline) = field(v, "Outline", true)? {
        types(outline, &["Width", "Opacity"], &["Enabled"], &["Color"])?;
    }
    Ok(())
}
pub(super) fn webcam(v: &Value) -> Check {
    webcam_style(v)?;
    types(v, &[], &["Visible"], &[])?;
    let replacement = field(v, "Replacement", true)?;
    if v["Path"].is_null() {
        require(replacement.is_some(), "Webcam.Path")?;
    } else {
        path(v)?;
    }
    if let Some(other) = replacement {
        path(other)?;
        let d = number(other, "Duration", 0.)?;
        let fps = number(other, "Fps", 0.)?;
        require(
            (d == 0. && fps == 0.) || (d > 0. && (1.0..=240.).contains(&fps)),
            "Webcam.Replacement",
        )?;
    }
    let duration = number(v, "Duration", 0.)?;
    let keys = records(v, "Keys")?;
    require(duration > 0. && !keys.is_empty(), "Webcam.Keys")?;
    let mut previous = -1.;
    for (i, k) in keys.iter().enumerate() {
        let time = number(k, "Time", 0.)?;
        require(
            (i != 0 || time == 0.) && time > previous && time <= duration,
            "Webcam.Time",
        )?;
        placement(field(k, "Placement", false)?.ok_or("缺少摄像头位置")?)?;
        previous = time;
    }
    Ok(())
}
fn annotation_bounds(v: &Value, original: bool) -> Check {
    let width = single(v, "Width", if original { 0. } else { 0.25 })?;
    let height = single(v, "Height", if original { 0. } else { 0.18 })?;
    require(
        width > 0. && width <= 1. && height > 0. && height <= 20.,
        "Annotation.Size",
    )?;
    ranges(v, &[("X", 0., 1.), ("Y", 0., 1.)])
}
fn annotation(v: &Value) -> Check {
    require(
        v["Kind"].is_string() && v.get("Text").is_none_or(Value::is_string),
        "Annotation.Text",
    )?;
    annotation_bounds(v, false)?;
    types(
        v,
        &["Size", "ShadowSoftness", "ShadowDistance"],
        &["Animate", "ReverseX", "ReverseY", "Rounded"],
        &["Color"],
    )?;
    ranges(v, &[
        ("Glow", 0., 1.), ("Shadow", 0., 1.),
        ("CornerRadius", 0., 100.), ("BlurStrength", 1., 40.),
    ])?;
    if let Some(frame) = field(v, "OriginalFrame", true)? {
        annotation_bounds(frame, true)?;
        require(
            (0.05..=20.).contains(&number(frame, "Aspect", 0.)?),
            "OriginalFrame.Aspect",
        )?;
        if !frame["Padding"].is_null() {
            ranges(frame, &[("Padding", 0., 0.48)])?;
        }
    }
    if let Some(loupe) = field(v, "Loupe", true)? {
        ranges(
            loupe,
            &[("Zoom", 1., 6.), ("Refraction", 0., 1.), ("Shadow", 0., 1.)],
        )?;
        types(loupe, &[], &["Follow"], &[])?;
    }
    if let Some(spot) = field(v, "Spot", true)? {
        types(spot, &["Darkness", "Feather", "Speed"], &["Follow"], &[])?;
        require(
            spot.get("Shape")
                .is_none_or(|s| matches!(s.as_str(), Some("circle" | "ellipse" | "rect"))),
            "Spot.Shape",
        )?;
    }
    Ok(())
}
#[test]
fn annotation_corner_and_blur_ranges_accept_old_and_fractional_values() {
    use serde_json::json;
    assert!(annotation(&json!({"Kind":"rect","Rounded":true})).is_ok());
    for (field, min, max) in [("CornerRadius", 0., 100.), ("BlurStrength", 1., 40.)] {
        let mut mark = json!({"Kind":"blur"});
        for n in [min, min + 0.5, max] {
            mark[field] = json!(n);
            assert!(annotation(&mark).is_ok());
        }
        for bad in [json!(min - 0.5), json!(max + 0.5), json!("9"), Value::Null] {
            mark[field] = bad;
            assert!(annotation(&mark).is_err());
        }
    }
}
fn sound(v: &Value) -> Check {
    types(
        v,
        &["Volume"],
        &["HasAudio", "SystemAudio", "SourceMuted", "ShowAllKeys"],
        &["PointerPath"],
    )?;
    require(
        v["SystemAudio"] != true || v["HasAudio"] == true,
        "SystemAudio",
    )?;
    if let Some(mic) = field(v, "Microphone", true)? {
        path(mic)?;
        require(
            (0.0..=4.).contains(&number(mic, "Volume", 1.)?),
            "Microphone.Volume",
        )?;
        types(mic, &[], &["Muted"], &[])?;
        if let Some(voice) = field(mic, "Voice", false)? {
            ranges(voice, &[("Strength", 0., 1.)])?;
            types(voice, &[], &["Enabled"], &[])?;
        }
    }
    for a in records(v, "Audio")? {
        path(a)?;
        types(a, &["Volume", "SourceDuration"], &[], &[])?;
        // Start, In, Out, Speed and derived end are checked by model::track.
    }
    if let Some(d) = field(v, "Ducking", true)? {
        types(d, &[], &["Enabled", "Microphone"], &[])?;
        let regions = records(d, "Regions")?;
        require(
            (1..=200000).contains(&regions.len())
                && (1..=30).contains(&integer(d, "ReductionDb", 12)?),
            "Ducking",
        )?;
        let mut last = 0.;
        let limit = number(v, "SourceDuration", 0.)? + 0.001;
        for r in regions {
            let a = number(r, "Start", 0.)?;
            let b = number(r, "End", 0.)?;
            require(a >= last && b > a && b <= limit, "Ducking.Regions")?;
            last = b;
        }
    }
    if let Some(s) = field(v, "Sounds", false)? {
        ranges(s, &[("MouseVolume", 0., 1.), ("KeyboardVolume", 0., 1.)])?;
        types(s, &[], &["Mouse", "Keyboard"], &["Preset"])?;
    }
    Ok(())
}

fn appearance(v: &Value) -> Check {
    if let Some(s) = field(v, "Scene", false)? {
        types(
            s,
            &[
                "Aspect",
                "Padding",
                "Radius",
                "Shadow",
                "LightAngle",
                "ShadowLength",
                "Softness",
                "BorderWidth",
                "BorderOpacity",
            ],
            &["PhysicalShadow", "Border"],
            &[
                "Background",
                "Color",
                "Color2",
                "ImagePath",
                "Wallpaper",
                "BorderColor",
            ],
        )?;
        if !s["CropAspect"].is_null() {
            let aspect = number(s, "CropAspect", 0.)?;
            require(aspect == 0. || (0.05..=20.).contains(&aspect), "CropAspect")?;
        }
        for (a, b) in [("CropLeft", "CropRight"), ("CropTop", "CropBottom")] {
            let (a, b) = (single(s, a, 0.)?, single(s, b, 0.)?);
            require(a >= 0. && b >= 0. && a + b < 1., "Scene.Crop")?;
        }
    }
    if let Some(c) = field(v, "Cursor", false)? {
        types(
            c,
            &["Size", "Smooth", "Blur", "Sharpness", "Press", "Sway"],
            &[
                "Visible",
                "Shadow",
                "ShowKeys",
                "UseReal",
                "OriginalPrimary",
                "FilterChanges",
                "HideWhileTyping",
                "LoopCursor",
                "DragReleaseScale",
            ],
            &["Style", "Effect"],
        )?;
        ranges(
            c,
            &[("OpticalStrength", 0., 2.), ("OpticalRange", 0.25, 2.)],
        )?;
        integer(c, "PressDurationMs", 290)?;
        require(records(c, "Library")?.len() <= 64, "Cursor.Library")?;
    }
    if let Some(c) = field(v, "Camera", false)? {
        types(c, &["Blur", "SafeArea"], &["Connect"], &[])?;
        integer(c, "Motion", 0)?;
        // Legacy out-of-range tuning is ignored independently of the spring.
        if let Some(t) = field(c, "Tuning", true)? {
            types(
                t,
                &[
                    "EnterScale",
                    "ExitScale",
                    "Tracking",
                    "ConnectionGap",
                    "Bias",
                ],
                &["Enabled"],
                &[],
            )?;
            if !t["SafeArea"].is_null() {
                number(t, "SafeArea", 0.)?;
            }
            if let Some(s) = field(t, "Spring", true)? {
                types(s, &["Mass", "Stiffness", "Damping"], &[], &[])?;
            }
        }
    }
    if let Some(s) = field(v, "Shortcuts", false)? {
        types(
            s,
            &[],
            &["IslandStroke"],
            &["Animation", "Position", "IslandColor"],
        )?;
        ranges(s, &[("Size", 0.4, 3.), ("Hold", 0.2, 5.)])?;
        if !s["IslandTopMargin"].is_null() {
            ranges(s, &[("IslandTopMargin", 0., 300.)])?;
        }
    }
    if let Some(s) = field(v, "CaptionStyle", false)? {
        types(s, &[], &["WordSlide", "RevealWords"], &[])?;
        if !s["Slide"].is_null() {
            types(s, &[], &["Slide"], &[])?;
        }
        for look in [Some(s), field(s, "Card", false)?, field(s, "Reveal", false)?]
            .into_iter()
            .flatten()
        {
            types(
                look,
                &["Size", "Y", "Background"],
                &[],
                &["Color", "BackgroundColor"],
            )?;
        }
    }
    Ok(())
}

/// Companion to Model::parse. Size, depth, media dimensions, the clip
/// timeline, track intervals and computed audio endpoints are checked there.
pub(super) fn validate(v: &Value) -> Check {
    types(v, &[], &["VideoSR", "CursorSR", "PreferRTX"], &[])?;
    // Even valid source durations can vanish when added to a long timeline.
    // Project.Spans rejects a zero-width span after floating-point rounding.
    let mut position = 0.0;
    for c in records(v, "Clips")? {
        let duration = (number(c, "Out", 0.)? - number(c, "In", 0.)?) / number(c, "Speed", 1.)?;
        let end = position + duration;
        require(end.is_finite() && end > position, "Clips.Duration")?;
        position = end;
    }
    appearance(v)?;
    sound(v)?;
    if let Some(style) = field(v, "PendingWebcamStyle", true)? {
        webcam_style(style)?;
    }
    if let Some(track) = field(v, "Webcam", true)? {
        webcam(track)?;
    }
    for z in records(v, "Zooms")? {
        types(z, &["X", "Y"], &["Follow"], &[])?;
        require(single(z, "Scale", 1.8)? > 0., "Zoom.Scale")?;
        single(z, "Transition", 1.522575)?;
        if !z["ExitTransition"].is_null() {
            require(number(z, "ExitTransition", 0.)? > 0., "Zoom.ExitTransition")?;
        }
    }
    for a in records(v, "Annotations")? {
        annotation(a)?;
    }
    for c in records(v, "Captions")? {
        require(c["Text"].is_string(), "Caption.Text")?;
        if !c["Beats"].is_null() {
            for beat in records(c, "Beats")? {
                integer(beat, "Offset", 0)?;
                number(beat, "Fraction", 0.)?;
            }
        }
    }
    Ok(())
}

