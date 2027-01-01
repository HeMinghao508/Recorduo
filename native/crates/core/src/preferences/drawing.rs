//! DrawingDefaults and AnnotationLook transfer only the compatible fields of
//! a mark. Unknown project data stays on the receiving, immutable snapshot.
use super::{Preferences, parse_color};
use serde_json::{Value, json};

pub fn styled(kind: &str) -> bool {
    matches!(
        kind,
        "rect" | "dashed" | "text" | "arrow" | "line" | "ellipse"
    )
}
fn boxed(kind: &str) -> bool {
    matches!(kind, "rect" | "dashed" | "blur")
}
fn enabled(kind: &str) -> bool {
    styled(kind) || matches!(kind, "blur" | "spotlight" | "loupe")
}
fn bounded(value: &Value, lo: f32, hi: f32) -> Option<f32> {
    value
        .as_f64()
        .map(|n| n as f32)
        .filter(|n| (lo..=hi).contains(n))
}
fn normalized(v: &Value, lo: f32, hi: f32, default: f32) -> f32 {
    v.as_f64()
        .map(|n| n as f32)
        .filter(|n| n.is_finite())
        .unwrap_or(default)
        .clamp(lo, hi)
}
/// A numeric radius, including zero, takes precedence over the legacy switch.
pub fn corner_radius(raw: &Value) -> f32 {
    if !boxed(raw["Kind"].as_str().unwrap_or("")) {
        return 0.;
    }
    let legacy = if raw["Rounded"] == true { 12. } else { 0. };
    normalized(&raw["CornerRadius"], 0., 100., legacy)
}
pub fn blur_strength(raw: &Value) -> f32 {
    if raw["Kind"] == "blur" {
        normalized(&raw["BlurStrength"], 1., 40., 9.)
    } else {
        9.
    }
}
pub fn fresh(kind: &str) -> Value {
    let custom = styled(kind);
    let mut d = json!({
        "Kind":kind,"Text":"","X":0.5,"Y":0.5,"Width":0.25,"Height":0.18,"Color":"#FFCE53",
        "Size":if kind=="text"{56}else{2},"Animate":true,"ReverseX":false,"ReverseY":false,"Rounded":false,
        "Glow":if custom{0.2}else{0.},"Shadow":if custom{0.5}else{0.},"ShadowSoftness":3,"ShadowDistance":3
    });
    if boxed(kind) {
        d["CornerRadius"] = json!(0);
    }
    if kind == "blur" {
        d["BlurStrength"] = json!(9);
    }
    if kind == "spotlight" {
        d["Spot"] = spot(&json!({}), true)
    }
    if kind == "loupe" {
        d["Loupe"] = glass(&json!({}))
    }
    d
}
fn spot(v: &Value, current: bool) -> Value {
    let shape = match v["Shape"].as_str() {
        Some(s @ ("rect" | "ellipse" | "circle")) => s,
        _ if current => "circle",
        _ => "rect",
    };
    json!({"Shape":shape,"Follow":v["Follow"].as_bool().unwrap_or(current),
        "Speed":normalized(&v["Speed"],0.35,2.,1.),"Darkness":normalized(&v["Darkness"],0.,1.,0.7),
        "Feather":normalized(&v["Feather"],0.,0.85,0.22)})
}
fn glass(v: &Value) -> Value {
    json!({"Zoom":normalized(&v["Zoom"],1.,6.,2.),"Refraction":normalized(&v["Refraction"],0.,1.,0.72),
        "Shadow":normalized(&v["Shadow"],0.,1.,0.48),"Follow":v["Follow"].as_bool().unwrap_or(false)})
}
/// Project values for the inspector, including legacy absent nested styles.
pub fn resolved(raw: &Value) -> Value {
    let kind = raw["Kind"].as_str().unwrap_or("");
    let mut d = fresh(kind);
    for (key, v) in d.as_object_mut().unwrap() {
        if let Some(actual) = raw.get(key).filter(|x| !x.is_null()) {
            *v = actual.clone()
        }
    }
    if d["Size"].as_f64() == Some(0.) {
        d["Size"] = json!(if kind == "text" { 56 } else { 2 })
    }
    d["ShadowSoftness"] = json!(normalized(&d["ShadowSoftness"], 0., 32., 3.));
    d["ShadowDistance"] = json!(normalized(&d["ShadowDistance"], 0., 64., 3.));
    if boxed(kind) {
        let radius = corner_radius(raw);
        d["CornerRadius"] = json!(radius);
        d["Rounded"] = json!(radius > 0.);
    }
    if kind == "blur" {
        d["BlurStrength"] = json!(blur_strength(raw));
    }
    if kind == "spotlight" {
        d["Spot"] = spot(&raw["Spot"], raw["Spot"].is_object())
    }
    if kind == "loupe" {
        d["Loupe"] = glass(&raw["Loupe"])
    }
    d
}
pub fn take(raw: &Value) -> Value {
    let d = resolved(raw);
    let kind = d["Kind"].as_str().unwrap_or("");
    json!({"Color":d["Color"],"Glow":d["Glow"],"Shadow":d["Shadow"],"Animate":d["Animate"],
        "Rounded":boxed(kind).then_some(&d["Rounded"]),
        "CornerRadius":boxed(kind).then_some(&d["CornerRadius"]),
        "BlurStrength":(kind=="blur").then_some(&d["BlurStrength"]),
        "FontSize":(kind=="text").then_some(&d["Size"]),
        "Stroke":(kind!="text"&&styled(kind)).then_some(&d["Size"]),
        "ShadowSoftness":d["ShadowSoftness"],"ShadowDistance":d["ShadowDistance"]})
}
pub fn apply(raw: &mut Value, style: &Value) {
    apply_look(raw, style, true);
}
fn apply_look(raw: &mut Value, style: &Value, explicit: bool) {
    if !style.is_object() {
        return;
    }
    let kind = raw["Kind"].as_str().unwrap_or("");
    let text = kind == "text";
    let is_box = boxed(kind);
    let blur = kind == "blur";
    let valid = styled(kind);
    if let Some(c) = style["Color"].as_str().and_then(parse_color) {
        raw["Color"] = json!(c)
    }
    if explicit && let Some(on) = style["Animate"].as_bool() {
        raw["Animate"] = json!(on)
    }
    for key in ["Glow", "Shadow"] {
        if let Some(n) = bounded(&style[key], 0., 1.) {
            raw[key] = json!(n)
        }
    }
    if explicit {
        for (key, max) in [("ShadowSoftness", 32.), ("ShadowDistance", 64.)] {
            if let Some(n) = bounded(&style[key], 0., max) {
                raw[key] = json!(n)
            }
        }
    }
    if is_box {
        let mut radius = bounded(&style["CornerRadius"], 0., 100.);
        if explicit && style["CornerRadius"].is_null() {
            radius = style["Rounded"].as_bool().map(|on| if on { 12. } else { 0. });
        }
        if let Some(radius) = radius {
            raw["CornerRadius"] = json!(radius);
            raw["Rounded"] = json!(radius > 0.);
        }
    }
    if blur && let Some(n) = bounded(&style["BlurStrength"], 1., 40.) {
        raw["BlurStrength"] = json!(n);
    }
    let compatible = if text {
        bounded(&style["FontSize"], 18., 160.)
    } else {
        bounded(&style["Stroke"], 1., 26.)
    };
    if valid && let Some(n) = compatible {
        raw["Size"] = json!(n)
    }
}

pub fn remember(previous: &Value, raw: &Value, resized: bool, has_pointer: bool) -> Option<Value> {
    let kind = raw["Kind"].as_str()?;
    if !enabled(kind) {
        return None;
    }
    // Remember editable values only. Editing the color of an old rounded
    // rectangle must not promote its implicit 12 px radius to a tool default.
    let mut look = take(raw);
    let fields = look.as_object_mut().unwrap();
    for key in ["Animate", "ShadowSoftness", "ShadowDistance", "Rounded"] {
        fields.remove(key);
    }
    if !raw["CornerRadius"].is_number() {
        fields.remove("CornerRadius");
    }
    let mut data = json!({"Look":look});
    for key in ["Width", "Height"] {
        let source = if resized { raw } else { previous };
        if let Some(n) = bounded(&source[key], f32::MIN_POSITIVE, 1.) {
            data[key] = json!(n)
        }
    }
    if matches!(kind, "spotlight" | "loupe") {
        let (key, mut style) = if kind == "loupe" {
            ("Loupe", glass(&raw["Loupe"]))
        } else {
            ("Light", spot(&raw["Spot"], raw["Spot"].is_object()))
        };
        if !has_pointer {
            style["Follow"] = json!(
                previous[key]["Follow"]
                    .as_bool()
                    .unwrap_or(kind == "spotlight")
            )
        }
        data[key] = style;
    }
    Some(data)
}
pub fn reuse(raw: &mut Value, tool: &Value, resized: bool, has_pointer: bool, aspect: f64) {
    if !tool["Look"].is_object() {
        return;
    }
    apply_look(raw, &tool["Look"], false);
    if !resized {
        for key in ["Width", "Height"] {
            if let Some(n) = bounded(&tool[key], f32::MIN_POSITIVE, 1.) {
                raw[key] = json!(n)
            }
        }
    }
    if raw["Kind"] == "loupe" {
        if tool["Loupe"].is_object() {
            raw["Loupe"] = glass(&tool["Loupe"])
        }
        if !has_pointer {
            raw["Loupe"]["Follow"] = json!(false)
        }
        raw["Height"] = json!(raw["Width"].as_f64().unwrap_or(0.25) as f32 * aspect as f32);
    } else if raw["Kind"] == "spotlight" {
        if tool["Light"].is_object() {
            raw["Spot"] = spot(&tool["Light"], true)
        }
        if !has_pointer {
            raw["Spot"]["Follow"] = json!(false)
        }
    }
}
impl Preferences {
    pub fn put_mark_style(&mut self, slot: i32, raw: Option<&Value>) -> Result<(), String> {
        if !(1..=4).contains(&slot) {
            return Err("样式槽编号无效".into());
        }
        if let Some(raw) = raw {
            if !styled(raw["Kind"].as_str().unwrap_or("")) {
                return Err("该标注不支持样式".into());
            }
            self.annotation_styles.insert(slot, take(raw));
        } else {
            self.annotation_styles.remove(&slot);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_old_rounding() {
        for k in [
            "rect",
            "dashed",
            "text",
            "arrow",
            "line",
            "ellipse",
            "blur",
            "spotlight",
            "loupe",
            "magnify",
        ] {
            let raw = resolved(&json!({"Kind":k,"Size":0}));
            assert_eq!(raw["Color"], "#FFCE53");
            assert_eq!(raw["Size"], if k == "text" { 56 } else { 2 });
            assert_eq!(raw["Glow"], if styled(k) { 0.2 } else { 0. });
            assert_eq!(raw["Shadow"], if styled(k) { 0.5 } else { 0. });
            assert_eq!(raw["Animate"], true);
            for (key, v) in [
                ("X", 0.5),
                ("Y", 0.5),
                ("Width", 0.25),
                ("Height", 0.18),
                ("ShadowSoftness", 3.),
                ("ShadowDistance", 3.),
            ] {
                assert_eq!(raw[key].as_f64(), Some(v));
            }
        }
        let v = resolved(&json!({"Kind":"spotlight","ShadowSoftness":50,"ShadowDistance":90}));
        assert_eq!(v["Spot"]["Shape"], "rect");
        assert_eq!(v["Spot"]["Follow"], false);
        assert_eq!(v["ShadowSoftness"].as_f64(), Some(32.));
        assert_eq!(v["ShadowDistance"].as_f64(), Some(64.));
    }
    #[test]
    fn remembered_tools_only_reuse_explicit_radius_and_editable_controls() {
        let legacy = json!({"Kind":"rect","Rounded":true,"Animate":false,
            "ShadowSoftness":19,"ShadowDistance":22,"Color":"#445566"});
        let old_look = json!({"Look":legacy});
        assert_eq!(corner_radius(&legacy), 12.);
        let saved = remember(&Value::Null, &legacy, false, true).unwrap();
        for tool in [&old_look, &saved] {
            let mut next = fresh("rect");
            reuse(&mut next, tool, false, true, 1.);
            assert_eq!(next["Color"], "#445566");
            assert_eq!(corner_radius(&next), 0.);
            assert_eq!(next["Animate"], true);
            assert_eq!(next["ShadowSoftness"], 3);
            assert_eq!(next["ShadowDistance"], 3);
        }
        let mut target = fresh("dashed");
        apply(&mut target, &old_look["Look"]);
        assert_eq!(corner_radius(&target), 12.);
        assert_eq!(target["Animate"], false);
        assert_eq!(target["ShadowSoftness"].as_f64(), Some(19.));
        assert_eq!(target["ShadowDistance"].as_f64(), Some(22.));
        target["CornerRadius"] = json!(0);
        assert_eq!(corner_radius(&target), 0.);
        for kind in ["rect", "dashed", "blur"] {
            let mut mark = fresh(kind);
            assert_eq!(corner_radius(&mark), 0.);
            mark["CornerRadius"] = json!(17.5);
            if kind == "blur" {
                assert_eq!(blur_strength(&mark), 9.);
                mark["BlurStrength"] = json!(24.5);
            }
            let tool = remember(&Value::Null, &mark, false, true).unwrap();
            let mut next = fresh(kind);
            reuse(&mut next, &tool, false, true, 1.);
            assert_eq!(corner_radius(&next), 17.5);
            assert_eq!(next["BlurStrength"], mark["BlurStrength"]);
        }
    }
    #[test]
    fn slots_preserve_text_direction_and_only_compatible_thickness() {
        let mut prefs = Preferences::default();
        let mut text = json!({"Kind":"text","Text":"synthetic","Size":99,"Start":1.2,"X":0.4,"Color":"#FFFFFF"});
        let mut arrow = json!({"Kind":"arrow","ReverseX":true,"Size":11,"Color":"#123456"});
        assert!(prefs.put_mark_style(0, Some(&text)).is_err());
        assert!(prefs.put_mark_style(5, Some(&text)).is_err());
        assert!(prefs.put_mark_style(2, Some(&fresh("blur"))).is_err());
        let shape = json!({"Kind":"rect","Rounded":true,"Size":5});
        for (i, item) in [&text, &arrow, &shape, &text].into_iter().enumerate() {
            prefs.put_mark_style(i as i32 + 1, Some(item)).unwrap()
        }
        apply(&mut arrow, &prefs.annotation_styles[&1]);
        apply(&mut text, &prefs.annotation_styles[&2]);
        assert_eq!(arrow["ReverseX"], true);
        assert_eq!(arrow["Size"], 11);
        assert_eq!(text["Size"], 99);
        assert_eq!(text["Color"], "#123456");
        assert_eq!(text["Text"], "synthetic");
        assert_eq!(arrow["Color"], "#FFFFFF");
        assert!(arrow.get("Text").is_none());
        apply(&mut arrow, &prefs.annotation_styles[&3]);
        assert!(arrow.get("Rounded").is_none());
        let mut dashed = fresh("dashed");
        apply(&mut dashed, &prefs.annotation_styles[&3]);
        assert_eq!(dashed["Rounded"], true);
        assert_eq!(dashed["Size"].as_f64(), Some(5.));
        prefs.put_mark_style(2, None).unwrap();
        assert_eq!(prefs.annotation_styles.len(), 3);
        assert!(prefs.drawing_tools.is_empty());
    }
    #[test]
    fn memory_ignores_content_bounds_and_invalid_extents() {
        let mut raw = json!({"Kind":"text","X":0.7,"Text":"private","Start":2,"ReverseX":true,"Width":0.15,"Height":0.12});
        let first = remember(&Value::Null, &raw, true, true).unwrap();
        raw["Color"] = json!("#FFFFFF");
        raw["Width"] = json!(0.8);
        let tool = remember(&first, &raw, false, true).unwrap();
        let mut output = fresh("text");
        reuse(&mut output, &tool, false, true, 1.);
        assert_eq!(output["Width"], json!(0.15f32));
        assert_eq!(output["Color"], "#FFFFFF");
        for key in ["Text", "Start", "X", "ReverseX", "Kind"] {
            assert!(!tool.to_string().contains(key))
        }
        assert_eq!(output["Text"], "");
        assert_eq!(output["X"], 0.5);
        assert_eq!(output["ReverseX"], false);
        let mut bad = tool.clone();
        bad["Width"] = json!(100.);
        let mut fallback = fresh("text");
        reuse(&mut fallback, &bad, false, true, 1.);
        assert_eq!(fallback["Width"], 0.25);
        let mut drawn = fresh("text");
        reuse(&mut drawn, &tool, true, true, 1.);
        assert_eq!(drawn["Width"], 0.25);
    }
    #[test]
    fn optical_memory_preserves_follow_without_pointer() {
        for (kind, key, property) in [("loupe", "Loupe", "Loupe"), ("spotlight", "Light", "Spot")] {
            let mut raw = fresh(kind);
            raw[property]["Follow"] = json!(true);
            raw["Width"] = json!(0.3);
            let previous = remember(&Value::Null, &raw, true, true).unwrap();
            let mut no_pointer = fresh(kind);
            reuse(&mut no_pointer, &previous, false, false, 2.);
            assert_eq!(no_pointer[property]["Follow"], false);
            let next = remember(&previous, &no_pointer, false, false).unwrap();
            assert_eq!(next[key]["Follow"], true);
            let mut follow = fresh(kind);
            reuse(&mut follow, &next, false, true, 2.);
            assert_eq!(follow[property]["Follow"], true);
            if kind == "loupe" {
                assert_eq!(follow["Height"], json!(0.6f32))
            }
        }
    }
}
