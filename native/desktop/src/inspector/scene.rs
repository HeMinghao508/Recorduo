use super::{Host, blocking, number};
use mio_core::{
    model::Model,
    preferences::{RATIOS, Scene, parse_color},
};
use mio_scene::native::{WALLPAPERS, thumbnail};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use crate::commands::Response;


fn scene_setting(doc: &Model) -> Result<Value, String> {
    let scene = Scene::from_model(doc)?;
    let mut report = json!(scene);
    report.as_object_mut().unwrap().remove("ImagePath");
    if scene.background=="image"&&let Some(path)=scene.image_path.as_deref(){
        // Transient thumbnail identity. The UI never needs the local path.
        use std::hash::{BuildHasher,RandomState};
        static SEED:std::sync::OnceLock<RandomState>=std::sync::OnceLock::new();
        report["tileId"]=json!(SEED.get_or_init(RandomState::new).hash_one(path));
    }
    Ok(report)
}
fn change_scene(
    doc: &Model,
    field: &str,
    value: &Value,
    image: Option<&Path>,
) -> Result<Model, String> {
    let scene = Scene::from_model(doc)?;
    let text = || value.as_str().ok_or("无效参数".to_string());
    let decimal = |low, high| number(value.as_f64().ok_or("无效数值")?, low, high);
    let color = |value: &Value| value.as_str().and_then(parse_color).ok_or("无效颜色");
    let mut next = doc.clone();
    if field == "Aspect" {
        let aspect = decimal(0., 20.)?;
        if aspect != 0. && !RATIOS.iter().any(|r| (r.1 - aspect).abs() < 1e-10) {
            return Err("不支持的画幅".into());
        }
        return doc.with_layout(aspect, scene.padding);
    }
    if field == "Padding" {
        return doc.with_layout(scene.aspect, decimal(0., 0.28)? as f32);
    }
    if field == "Crop" {
        let raw = value.as_object().ok_or("非法裁剪")?;
        if !raw.contains_key("aspect") {
            return Err("缺少裁剪比例".into());
        }
        let input = |k: &str| -> Result<f32, String> {
            Ok(number(
                raw.get(k).and_then(Value::as_f64).ok_or("缺少边界")?,
                0.,
                1.,
            )? as f32)
        };
        let aspect = raw
            .get("aspect")
            .filter(|v| !v.is_null())
            .map(|n| n.as_f64().ok_or("无效比例"))
            .transpose()?;
        let new = Scene {
            crop_left: input("left")?,
            crop_top: input("top")?,
            crop_right: input("right")?,
            crop_bottom: input("bottom")?,
            crop_aspect: aspect,
            ..scene
        };
        return doc.with_crop(&new);
    }
    if field == "Reset" {
        next = doc.with_layout(scene.aspect, Scene::default().padding)?
    }
    let raw = &mut Arc::make_mut(&mut next.metadata)["Scene"];
    if raw.is_null() {
        *raw = json!({});
    }
    if !raw.is_object() {
        return Err("无效场景".into());
    }
    match field {
        "Background" if matches!(text()?, "wallpaper" | "gradient" | "solid" | "blur") => {
            raw["Background"] = value.clone();
            raw["ImagePath"] = Value::Null;
        }
        "Wallpaper" => {
            let name = text()?;
            if !WALLPAPERS.iter().any(|w| w.0 == name) {
                return Err("无效壁纸".into());
            }
            raw["Wallpaper"] = value.clone();
            raw["ImagePath"] = Value::Null;
            raw["Background"] = json!("wallpaper");
        }
        "Import" => {
            let Some(file) = image else {
                return Ok(doc.clone());
            };
            raw["Background"] = json!("image");
            raw["ImagePath"] = json!(file.to_str().ok_or("背景路径无效")?);
        }
        "Gradient" => {
            raw["Color"] = json!(color(&value[0])?);
            raw["Color2"] = json!(color(&value[1])?);
        }
        "Color" | "Color2" | "BorderColor" => raw[field] = json!(color(value)?),
        "PhysicalShadow" | "Border" => raw[field] = json!(value.as_bool().ok_or("开关参数无效")?),
        "Radius" | "Shadow" | "ShadowLength" | "LightAngle" | "Softness" | "BorderWidth"
        | "BorderOpacity" => {
            let (lo, hi) = match field {
                "Radius" => (0., 108.),
                "ShadowLength" => (0., 240.),
                "LightAngle" => (0., 360.),
                "Softness" => (0.1, 2.),
                "BorderWidth" => (0.5, 12.),
                _ => (0., 1.),
            };
            raw[field] = json!(decimal(lo, hi)? as f32)
        }
        "Reset" => {
            // StylePreset(Scene: new()) excludes source cropping and aspect.
            let defaults = json!(Scene::default());
            for (k, v) in defaults.as_object().unwrap() {
                if k != "Aspect" && !k.starts_with("Crop") {
                    raw[k] = v.clone()
                }
            }
        }
        _ => return Err("无效的背景设置".into()),
    }
    Ok(next)
}

fn open_image(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    crate::store::local(path)?;
    let native = path.canonicalize().map_err(|e| e.to_string())?;
    let native = native.to_str().ok_or("无效的素材路径")?;
    crate::store::local(Path::new(native.strip_prefix(r"\\?\").unwrap_or(native)))?;
    thumbnail(path).map_err(|_| "无法读取图片，请选择有效图片，最大 64 MiB、4000 万像素。".into())
}

impl Host {
    /// Text and color drafts share the same validators as commit. Only these
    /// explicitly whitelisted fields may run without persisting preferences.
    pub(crate) fn preview_field(&self,revision:u64,section:&str,index:i32,key:&str,value:&str,time:f64)->Result<(),String>{
        let guard=self.editor.try_lock().map_err(|_|"工程忙")?;
        let e=guard.as_ref().filter(|e|e.revision==revision).ok_or("工程已更新")?;
        let p=e.history.current();
        let val=json!(value);
        let draft=match(section,key){
            ("scene","Color"|"Color2"|"BorderColor")=>change_scene(p,key,&val,None)?,
            ("mark","Color"|"Text") if index>=0=>self.change_mark(e,index,key,&val,time,false)?,
            ("inset","BorderColor")=>super::inset::change(e,key,&val,time,None)?,
            _=>return Err("不支持的预览字段".into())
        };
        drop(guard);
        self.preview.draft(revision,Arc::new(draft))
    }
    /// Apply one scalar to a transient snapshot. Do not touch history, tool
    /// preferences, assets or the save destination until the button goes up.
    pub(crate) fn preview_scalar(&self,revision:u64,section:&str,index:i32,key:&str,value:f64,time:f64)->Result<(),String>{
        let guard=self.editor.try_lock().map_err(|_|"工程忙")?;
        let e=guard.as_ref().filter(|e|e.revision==revision).ok_or("工程已更新")?;
        let p=e.history.current();
        let val=if key=="PressDurationMs"{json!(value.round()as i64)}else{json!(value)};
        let draft=match section{
            "caption"=>crate::captions::style::change(p,key,&val)?,
            "scene"=>change_scene(p,key,&val,None)?,
            "mark" if index>=0=>self.change_mark(e,index,key,&val,time,false)?,
            "cursor"=>super::pointer::change_cursor(e,key,&val)?,
            "input"=>super::pointer::change_input(e,key,&val)?,
            "video" if key.starts_with("Clip")=>super::inset::clip_change(p,index,key,&val)?,
            "inset"=>super::inset::change(e,key,&val,time,None)?,
            "motion"=>super::tune(p,key,value)?,
            "zoom" if index>=0=>super::shot(e,index as usize,key,value)?,
            _=>return Ok(())
        };
        self.preview.draft(revision,Arc::new(draft))
    }
    pub(super) fn inspect_look(
        &self,
        revision: u64,
        section: &str,
        index: i32,
        op: &str,
        value: &Value,
        time: f64,
    ) -> Result<Value, String> {
        if !time.is_finite() {
            return Err("无效时间".into());
        }
        if matches!(section, "presets" | "presets_en") {
            return self.preset_ops(revision, op, value, section == "presets_en");
        }
        let inset = if section == "inset" {
            self.choose_inset(revision, op)?
        } else {
            None
        };
        let image = if section == "scene" && op == "Import" {
            let selected=self.pick_asset("选择背景图片 · Select background image",&[("Image",crate::picker::IMAGES)])?;
            if let Some(file) = selected.as_ref() {
                open_image(file)?;
            }
            selected
        } else {
            None
        };
        let mut guard = self.editor.lock().map_err(|_| "工程忙")?;
        let e = guard
            .as_mut()
            .filter(|e| e.revision == revision)
            .ok_or("工程已更新")?;
        let current = e.history.current().as_ref();
        let mut response = json!({});
        if op != "read" {
            let next = match section {
                "caption" => crate::captions::style::change(current, op, value)?,
                "scene" => change_scene(current, op, value, image.as_deref())?,
                "mark" => self.change_mark(e, index, op, value, time, true)?,
                "cursor" => super::pointer::change_cursor(e, op, value)?,
                "input" => super::pointer::change_input(e, op, value)?,
                "library" => super::library::change(e, op, value)?,
                "volumes" if op.starts_with("Clip") => super::inset::clip_change(current,index,op,value)?,
                "mix" | "volumes" => super::mix::change(e, index, op, value)?,
                "inset" => super::inset::change(e, op, value, time, inset)?,
                _ => return Err("无效面板".into()),
            };
            let group = match op {
                "Background" if section == "scene" => None,
                "Aspect" | "Wallpaper" | "Import" | "Reset" | "Crop" | "Color"
                | "Color2" | "Gradient" | "Border" | "PhysicalShadow" | "applyStyle" | "Shape"
                | "Follow" | "Effect" | "Style" => None,
                "ClipMode" | "ClipCorner" => None,
                _ if section == "library" => None,
                "Image" | "Video" | "Restore" | "Move" | "Corner" | "AvoidCursor" | "Mirror"
                | "Visible"
                    if section == "inset" =>
                {
                    None
                }
                "Mute" | "MicMute" | "Voice" | "Mouse" | "Keyboard" | "Preset"
                    if matches!(section, "mix" | "volumes") =>
                {
                    None
                }
                "Volume" | "MicVolume" | "Strength" if matches!(section, "mix" | "volumes") => {
                    Some(format!("audio:{op}"))
                }
                "UseReal" | "OriginalPrimary" | "FilterChanges" | "DragReleaseScale" | "HideWhileTyping"
                | "LoopCursor" | "ShowKeys" | "ShowAllKeys" | "Animation" | "Position" | "IslandStroke"
                | "IslandColor" => None,
                _ => Some(format!("appearance:{section}:{index}:{op}")),
            };
            e.commit_group(next, group.as_deref());
            if revision != e.revision {
                self.changed_appearance(e);
                response["session"] = e.session()
            }
        }
        response["revision"] = json!(e.revision);
        response["settings"] = match section {
            "caption" => crate::captions::style::settings(e.history.current()),
            "scene" => scene_setting(e.history.current())?,
            "mark" => self.mark_info(e, index)?,
            "cursor" => super::pointer::cursor_info(e)?,
            "input" => super::pointer::input_info(e, index)?,
            "library" => super::library::info(e)?,
            "mix" | "volumes" => {
                let mut s=super::mix::info(e, section == "volumes")?;
                if section=="volumes" { super::inset::clip_info(e.history.current(),index,&mut s); }
                s
            },
            "inset" => super::inset::info(e, time)?,
            _ => return Err("无效面板".into()),
        };
        Ok(response)
    }
}
pub(crate) fn inspect_look(
    state: &crate::Shared,
    revision: u64,
    section: String,
    index: i32,
    op: String,
    value: Value,
    time: f64,
) -> Result<Value, String> {
    let host = state.clone();
    blocking(move || host.inspect_look(revision, &section, index, &op, &value, time))
}

pub(crate) fn scene_tile(state: &crate::Shared, revision: u64) -> Result<Response, String> {
    let host = state.clone();
    blocking(move || {
        let path = {
            let guard = host.editor.lock().map_err(|_| "工程忙")?;
            let editor = guard
                .as_ref()
                .filter(|e| e.revision == revision)
                .ok_or("工程已更新")?;
            let scene = Scene::from_model(editor.history.current())?;
            scene
                .image_path
                .filter(|_| scene.background == "image")
                .ok_or("没有背景图片")?
        };
        let (width, height, data) = open_image(Path::new(&path))?;
        Ok(Response::new(cover(width as usize, height as usize, &data)))
    })
    
}
// Center-cover resampling in premultiplied space. Return only one fixed-size
// straight RGBA tile, never the source bytes or its local file name.
fn cover(w: usize, h: usize, data: &[u8]) -> Vec<u8> {
    const W: usize = 144;
    const H: usize = 88;
    let scale = (w as f64 / W as f64).min(h as f64 / H as f64);
    let axis = |point: usize, n: usize, out: usize| {
        let f = (((point as f64 + 0.5) - out as f64 * 0.5) * scale + n as f64 * 0.5 - 0.5)
            .clamp(0., (n - 1) as f64);
        (f as usize, ((f as usize) + 1).min(n - 1), f.fract())
    };
    let mut result = Vec::with_capacity(W * H * 4);
    for y in 0..H {
        let (t, b, dy) = axis(y, h, H);
        for x in 0..W {
            let (l, r, dx) = axis(x, w, W);
            let pixel = |i: usize| {
                let row = |j: usize| {
                    data[(j * w + l) * 4 + i] as f64 * (1. - dx)
                        + data[(j * w + r) * 4 + i] as f64 * dx
                };
                row(t) * (1. - dy) + row(b) * dy
            };
            let a = pixel(3);
            for i in [2, 1, 0] {
                result.push(if a > 0. {
                    (pixel(i) * 255. / a).round() as u8
                } else {
                    0
                })
            }
            result.push(a.round() as u8);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::tests::fixture;

    #[test]
    fn scene_defaults_bounds_color_reframing_and_history() {
        let host = fixture();
        let edit = |rev, field, val| host.inspect_look(rev, "scene", -1, field, &val, 0.);
        let before = edit(1, "read", Value::Null).unwrap();
        assert!(before["settings"].get("ImagePath").is_none());
        for (field, value) in [
            ("Padding", json!(0.29)),
            ("Aspect", json!(2.5)),
            ("BorderWidth", json!(0.2)),
            ("Wallpaper", json!("../../image")),
            ("BorderColor", json!("#123")),
            ("ImportPath", json!("denied")),
        ] {
            assert!(edit(1, field, value).is_err())
        }
        let first = edit(1, "Aspect", json!(9. / 16.)).unwrap();
        assert_eq!(first["session"]["aspect"], 9. / 16.);
        assert!(edit(1, "Border", json!(true)).is_err());
        assert_eq!(
            edit(2, "BorderColor", json!("eac721")).unwrap()["settings"]["BorderColor"],
            "#EAC721"
        );
        let width = edit(3, "BorderWidth", json!(4.5)).unwrap();
        assert_eq!(width["settings"]["BorderWidth"], 4.5);
        let color = edit(4, "BorderColor", json!("#77c0f1")).unwrap();
        assert_eq!(color["settings"]["BorderColor"], "#77C0F1");
        edit(5, "BorderColor", json!("#88ff00")).unwrap();
        let mut guard = host.editor.lock().unwrap();
        let editor = guard.as_mut().unwrap();
        editor.edit("undo", 0, 0., 0.).unwrap();
        assert_eq!(
            Scene::from_model(editor.history.current())
                .unwrap()
                .border_color,
            "#EAC721"
        );
        drop(guard);
        let crop = json!({"aspect":0,"left":0.1,"top":0.1,"right":0.1,"bottom":0.1});
        let updated = edit(7, "Crop", crop).unwrap();
        assert_eq!(updated["settings"]["Aspect"], 9. / 16.);
        {
            let mut g = host.editor.lock().unwrap();
            let editor = g.as_mut().unwrap();
            let after = editor.history.current().clone();
            editor.edit("undo", 0, 0., 0.).unwrap();
            assert!(!Arc::ptr_eq(&after, editor.history.current()));
            editor.edit("redo", 0, 0., 0.).unwrap();
            assert!(Arc::ptr_eq(&after, editor.history.current()));
        }
        let reset = edit(10, "Reset", Value::Null).unwrap();
        assert_eq!(reset["settings"]["Aspect"], 9. / 16.);
        assert_eq!(reset["settings"]["CropLeft"], json!(0.1f32));
        assert_eq!(reset["settings"]["BorderWidth"], 1.5);
        assert_eq!(reset["settings"]["Wallpaper"], "Midnight");
        assert_eq!(reset["settings"]["LightAngle"], 333.);
        let old = host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .as_ref()
            .clone();
        let mut absent = old.clone();
        Arc::make_mut(&mut absent.metadata)
            .as_object_mut()
            .unwrap()
            .remove("Scene");
        assert_eq!(scene_setting(&absent).unwrap()["Wallpaper"], "Midnight");
        let default: Value =
            serde_json::from_str(include_str!("../../defaults/import.json")).unwrap();
        assert_eq!(default["Scene"]["Wallpaper"], "Midnight");
    }

    #[test]
    fn marks_survive_all_ratios_padding_reset_and_crop() {
        use mio_core::model::Cue;
        let host = fixture();
        let guard = host.editor.lock().unwrap();
        let mut doc = guard
            .as_ref()
            .unwrap()
            .history
            .current()
            .with_layout(0., 0.067)
            .unwrap();
        doc.visual[2]=["arrow","blur","spotlight"].map(|kind|Cue{
            start:0.,end:2.,detail:Arc::new(json!({"Kind":kind,"X":0.88f32,"Y":0.35f32,
            "Width":0.23f32,"Height":0.2f32,"ReverseX":true,"Color":"#87AB55","Spot":{"Darkness":0.75}}))
        }).into();
        let original = doc.visual[2].clone();
        for (_, aspect) in RATIOS {
            let wide = change_scene(&doc, "Aspect", &json!(aspect), None).unwrap();
            let other = change_scene(&wide, "Padding", &json!(0.28), None).unwrap();
            for mark in other.visual[2].iter() {
                let d = &mark.detail;
                for (pos, size) in [("X", "Width"), ("Y", "Height")] {
                    let p = d[pos].as_f64().unwrap();
                    let half = d[size].as_f64().unwrap() / 2.;
                    assert!(p - half >= -1e-6 && p + half <= 1. + 1e-6);
                }
                assert_eq!(d["Color"], "#87AB55");
                assert_eq!(d["ReverseX"], true);
                assert_eq!(d["Spot"]["Darkness"], 0.75);
            }
            let reset = change_scene(&other, "Reset", &Value::Null, None).unwrap();
            let restored = change_scene(&reset, "Aspect", &json!(0.), None).unwrap();
            assert_eq!(restored.visual[2], original);
            let cropped = change_scene(
                &other,
                "Crop",
                &json!({"left":0.01,"top":0.05,"right":0.4,"bottom":0.5,"aspect":null}),
                None,
            )
            .unwrap();
            assert!(Arc::ptr_eq(&cropped.visual[2], &other.visual[2]));
            assert!(std::ptr::eq(cropped.timeline.clips(), doc.timeline.clips()));
        }
    }

    #[test]
    fn import_tile_validation_and_switching_clears_path() {
        let ffmpeg=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(ffmpeg.parent().unwrap()).unwrap();
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/wallpapers/Midnight.jpg");
        let (w, h, buf) = open_image(&file).unwrap();
        assert_eq!(cover(w as usize, h as usize, &buf).len(), 144 * 88 * 4);
        let tile = cover(3, 1, &[0, 0, 255, 255, 10, 20, 100, 128, 255, 0, 0, 255]);
        let mid = (44 * 144 + 72) * 4;
        assert_eq!(tile[mid + 3], 129);
        assert!(tile[mid] > 190 && tile[mid + 2] < 30);
        assert!(
            open_image(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("Cargo.toml")
                    .as_path()
            )
            .is_err()
        );
        let host = fixture();
        let guard = host.editor.lock().unwrap();
        let initial = guard.as_ref().unwrap().history.current().as_ref();
        let imported = change_scene(initial, "Import", &Value::Null, Some(&file)).unwrap();
        assert_eq!(imported.metadata["Scene"]["Background"], "image");
        for (field, val) in [
            ("Background", "blur"),
            ("Background", "solid"),
            ("Wallpaper", "Midnight"),
        ] {
            let result = change_scene(&imported, field, &json!(val), None).unwrap();
            assert!(result.metadata["Scene"]["ImagePath"].is_null());
            assert!(imported.metadata["Scene"]["ImagePath"].is_string());
        }
    }
}
