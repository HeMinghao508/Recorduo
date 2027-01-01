use super::{Editor, Host, blocking, number};
use mio_core::{
    camera::Rect,
    cursor::EditedPointer,
    model::Model,
    preferences::{drawing, parse_color},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub struct DrawingMemory(Mutex<Option<Memory>>);
struct Memory {
    tools: BTreeMap<String, Value>,
    slots: BTreeMap<i32, Value>,
    dirty: bool,
}
impl Host {
    fn drawing_memory<T>(
        &self,
        f: impl FnOnce(&mut Memory) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut lock = self.drawing.0.lock().map_err(|_| "绘制工具忙")?;
        if lock.is_none() {
            let prefs = if self.home.as_os_str().is_empty() {
                mio_core::preferences::Preferences::default()
            } else {
                self.prefs()?
            };
            *lock = Some(Memory {
                tools: prefs.drawing_tools,
                slots: prefs.annotation_styles,
                dirty: false,
            })
        }
        f(lock.as_mut().unwrap())
    }
    pub(crate) fn tool_defaults(&self, kind: &str) -> Result<Value, String> {
        self.drawing_memory(|cache| Ok(cache.tools.get(kind).cloned().unwrap_or_default()))
    }
    pub(crate) fn remember_mark(
        &self,
        d: &Value,
        resized: bool,
        has_pointer: bool,
    ) -> Result<(), String> {
        self.drawing_memory(|cache| {
            let kind = d["Kind"].as_str().ok_or("缺少标注类别")?;
            let old = cache.tools.get(kind).unwrap_or(&Value::Null);
            if let Some(memory) = drawing::remember(old, d, resized, has_pointer)
                && &memory != old
            {
                cache.tools.insert(kind.to_string(), memory);
                cache.dirty = true;
            }
            Ok(())
        })
    }
    pub(crate) fn flush_tools(&self) -> Result<(), String> {
        let mut lock = self.drawing.0.lock().map_err(|_| "绘制工具忙")?;
        if let Some(memory) = lock.as_mut().filter(|m| m.dirty) {
            self.update_prefs(|p| {
                p.drawing_tools.clone_from(&memory.tools);
                Ok(())
            })?;
            memory.dirty = false;
        }
        Ok(())
    }
    pub(super) fn mark_info(&self, e: &Editor, index: i32) -> Result<Value, String> {
        let raw = e.history.current().visual[2]
            .get(index as usize)
            .ok_or("标注已移除")?;
        let mut d = drawing::resolved(&raw.detail);
        d["CanFollow"] = json!(!e.automatic.full.samples.is_empty());
        if drawing::styled(d["Kind"].as_str().unwrap_or("")) {
            d["Slots"] = self.drawing_memory(|memory| {
                Ok(json!(
                    (1..=4).map(|i| memory.slots.get(&i)).collect::<Vec<_>>()
                ))
            })?;
        }
        Ok(d)
    }
    pub(super) fn change_mark(
        &self,
        e: &Editor,
        index: i32,
        op: &str,
        value: &Value,
        time: f64,
        persist: bool,
    ) -> Result<Model, String> {
        let doc = e.history.current().as_ref();
        let cue = doc.visual[2].get(index as usize).ok_or("标注已移除")?;
        let mut d = cue.detail.as_ref().clone();
        let before = drawing::resolved(&d);
        let kind = before["Kind"].as_str().ok_or("未知标注")?;
        let custom = drawing::styled(kind);
        let spot = kind == "spotlight";
        let loupe = kind == "loupe";
        let magnify = kind == "magnify";
        let can_follow = !e.automatic.full.samples.is_empty();
        let numeric = |lo, hi| -> Result<Value, String> {
            Ok(json!(
                number(value.as_f64().ok_or("数值无效")?, lo, hi)? as f32
            ))
        };
        let set_nested = |d: &mut Value, field: &str, key: &str, v: Value| {
            if !d[field].is_object() {
                d[field] = before[field].clone()
            }
            d[field][key] = v;
        };
        match op {
            "saveStyle" | "clearStyle" | "applyStyle" if custom => {
                let slot = value
                    .as_i64()
                    .filter(|v| (1..=4).contains(v))
                    .ok_or("样式槽编号无效")? as i32;
                self.drawing_memory(|memory| {
                    if op == "applyStyle" {
                        let style = memory.slots.get(&slot).ok_or("样式槽为空")?;
                        let mut updated = d.clone();
                        drawing::apply(&mut updated, style);
                        if drawing::take(&d) != drawing::take(&updated) {
                            d = updated
                        }
                    } else {
                        // Only replace the in-memory dictionary after the profile
                        // has been atomically published to disk.
                        memory.slots = self.update_prefs(|p| {
                            p.put_mark_style(slot, (op == "saveStyle").then_some(&d))?;
                            Ok(p.annotation_styles.clone())
                        })?;
                    }
                    Ok(())
                })?;
                if op != "applyStyle" {
                    return Ok(doc.clone());
                }
            }
            "Text" if kind == "text" => {
                d["Text"] = json!(
                    value
                        .as_str()
                        .filter(|s| s.len() <= 262144)
                        .ok_or("文字过长")?
                )
            }
            "Color" if custom || magnify => {
                d["Color"] = json!(value.as_str().and_then(parse_color).ok_or("颜色无效")?)
            }
            "Size" if custom => {
                d[op] = if kind == "text" {
                    numeric(18., 160.)?
                } else {
                    numeric(1., 26.)?
                }
            }
            "Glow" | "Shadow" if custom => d[op] = numeric(0., 1.)?,
            "CornerRadius" if matches!(kind, "rect" | "dashed" | "blur") => {
                d[op] = numeric(0., 100.)?;
                if kind != "blur" {
                    d["Rounded"] = json!(d[op].as_f64().unwrap() > 0.);
                }
            }
            "BlurStrength" if kind == "blur" => d[op] = numeric(1., 40.)?,
            "Shape" if spot && matches!(value.as_str(), Some("circle" | "ellipse" | "rect")) => {
                set_nested(&mut d, "Spot", op, value.clone())
            }
            "Speed" if spot => set_nested(&mut d, "Spot", op, numeric(0.35, 2.)?),
            "Feather" if spot => set_nested(&mut d, "Spot", op, numeric(0., 0.85)?),
            "Darkness" if spot => set_nested(&mut d, "Spot", op, numeric(0., 1.)?),
            "Zoom" if loupe => set_nested(&mut d, "Loupe", op, numeric(1., 6.)?),
            "Refraction" | "Shadow" if loupe => set_nested(&mut d, "Loupe", op, numeric(0., 1.)?),
            "Width" if spot || magnify || loupe => {
                d[op] = numeric(0.01, 1.)?;
                if loupe {
                    d["Height"] =
                        json!(d[op].as_f64().unwrap() as f32 * mio_player::aspect(doc) as f32)
                }
            }
            "Height" if magnify || (spot && before["Spot"]["Shape"] != "circle") => {
                d[op] = numeric(0.01, 1.)?
            }
            "Follow" if (spot || loupe) && can_follow => {
                let field = if spot { "Spot" } else { "Loupe" };
                if before[field]["Follow"] == true {
                    let long_edge = value["longEdge"]
                        .as_u64()
                        .filter(|x| (160..=4096).contains(x))
                        .ok_or("预览尺寸无效")?;
                    let center = resolved_center(e, &before, time, long_edge as u32)?;
                    d["X"] = json!(center[0]);
                    d["Y"] = json!(center[1]);
                }
                if loupe || before["Spot"]["Shape"] == "circle" {
                    d["Height"] = json!(
                        before["Width"].as_f64().ok_or("无效尺寸")? as f32
                            * mio_player::aspect(doc) as f32
                    )
                }
                let follow = value["checked"].as_bool().ok_or("开关无效")?;
                set_nested(&mut d, field, op, json!(follow));
            }
            _ => return Err("该标注不支持此操作".into()),
        }
        if !persist {
            // Match the paused stage: keep the selected mark fully visible
            // even at its first frame. Never write this override to history.
            d["Animate"] = json!(false);
        } else if op != "Text" {
            self.remember_mark(&d, matches!(op, "Width" | "Height"), can_follow)?;
        }
        let mut next = doc.clone();
        if d != *cue.detail {
            let mut marks = doc.visual[2].to_vec();
            marks[index as usize].detail = Arc::new(d);
            next.visual[2] = marks.into();
        }
        Ok(next)
    }
}

fn resolved_center(e: &Editor, d: &Value, time: f64, long_edge: u32) -> Result<[f32; 2], String> {
    let doc = e.history.current();
    let input = mio_player::camera_input(&e.automatic.full);
    let at = time.clamp(0., (doc.timeline.duration() - 0.0001).max(0.));
    let speed = if d["Kind"] == "loupe" {
        1.65
    } else {
        d["Spot"]["Speed"].as_f64().unwrap_or(1.) as f32
    };
    let authored = ["X", "Y"].map(|key| d[key].as_f64().unwrap_or(0.5) as f32);
    let Some([x, y]) = EditedPointer::from_model(doc, &input)?.follow(at, speed) else {
        return Ok(authored);
    };
    let (w, h) = mio_player::preview_size(doc, long_edge);
    let f = Rect::frame_from_model(doc, w, h)?;
    let c = Rect::crop_from_model(doc)?;
    Ok([
        (f.left + (x - c.left) * f.width() / c.width()).clamp(f.left, f.right),
        (f.top + (y - c.top) * f.height() / c.height()).clamp(f.top, f.bottom),
    ])
}
pub(crate) fn flush_drawing(state: &crate::Shared) -> Result<(), String> {
    let h = state.clone();
    blocking(move || h.flush_tools())
}
#[cfg(test)]
mod tests {
    use super::*;
    use mio_core::model::Cue;
    use std::path::PathBuf;
    fn marks() -> Host {
        let mut h = crate::inspector::tests::fixture();
        h.home = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.local/oracle")
            .join(format!(
                "drawing-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        {
            let mut lock = h.editor.lock().unwrap();
            let e = lock.as_mut().unwrap();
            let mut m = e.history.current().as_ref().clone();
            m.visual[2] = [
                "text",
                "rect",
                "spotlight",
                "blur",
                "magnify",
                "loupe",
                "dashed",
                "ellipse",
                "arrow",
                "line",
            ]
            .map(|kind| Cue {
                start: 0.,
                end: 1.,
                detail: Arc::new(drawing::fresh(kind)),
            })
            .into();
            e.commit(m)
        }
        h
    }
    fn edit(h: &Host, index: i32, field: &str, value: Value) -> Result<Value, String> {
        let rev = h.editor.lock().unwrap().as_ref().unwrap().revision;
        h.inspect_look(rev, "mark", index, field, &value, 0.4)
    }
    #[test]
    fn style_slots_save_clear_apply_are_atomic_and_separate_from_tool_memory() {
        let mut h = marks();
        edit(&h, 0, "Text", json!("test content")).unwrap();
        assert!(h.tool_defaults("text").unwrap().is_null());
        edit(&h, 0, "Color", json!("#3252bf")).unwrap();
        edit(&h, 0, "Size", json!(160)).unwrap();
        let saved = edit(&h, 0, "saveStyle", json!(2)).unwrap();
        assert!(saved.get("session").is_none());
        let before = h.prefs().unwrap().annotation_styles;
        assert_eq!(before[&2]["Color"], "#3252BF");
        assert_eq!(before[&2]["FontSize"].as_f64(), Some(160.));
        assert!(before[&2].get("Text").is_none());
        let home = h.home.clone();
        h.home = h.profile().join("preferences.json");
        assert!(edit(&h, 0, "clearStyle", json!(2)).is_err());
        assert!(edit(&h, 0, "saveStyle", json!(4)).is_err());
        assert_eq!(
            edit(&h, 1, "read", Value::Null).unwrap()["settings"]["Slots"],
            saved["settings"]["Slots"]
        );
        h.home = home;
        assert_eq!(h.prefs().unwrap().annotation_styles, before);
        let applied = edit(&h, 1, "applyStyle", json!(2)).unwrap();
        assert_eq!(applied["settings"]["Color"], "#3252BF");
        assert_eq!(applied["settings"]["Size"].as_f64(), Some(2.));
        assert!(
            edit(&h, 1, "applyStyle", json!(2))
                .unwrap()
                .get("session")
                .is_none()
        );
        edit(&h, 1, "clearStyle", json!(2)).unwrap();
        h.flush_tools().unwrap();
        let prefs = h.prefs().unwrap();
        assert!(prefs.annotation_styles.is_empty());
        assert_eq!(prefs.drawing_tools["rect"]["Look"]["Color"], "#3252BF");
        assert!(
            !serde_json::to_string(&prefs.drawing_tools)
                .unwrap()
                .contains("test content")
        );
    }
    #[test]
    fn stopping_follow_freezes_the_stage_position_at_the_current_preview_size() {
        let h = marks();
        for (index, field, speed, edge) in [(2, "Spot", 1.4, 960), (5, "Loupe", 1.65, 1920)] {
            if index == 2 {
                edit(&h, index, "Speed", json!(speed)).unwrap();
            }
            edit(&h, index, "Follow", json!({"checked":true,"longEdge":edge})).unwrap();
            let (center, aspect) = {
                let guard = h.editor.lock().unwrap();
                let e = guard.as_ref().unwrap();
                let doc = e.history.current();
                let inputs = mio_player::camera_input(&e.automatic.full);
                let pointer = EditedPointer::from_model(doc, &inputs).unwrap();
                let [x, y] = pointer
                    .follow(0.4, speed)
                    .expect("demo has a pointer track");
                let (w, h) = mio_player::preview_size(doc, edge);
                let frame = Rect::frame_from_model(doc, w, h).unwrap();
                let crop = Rect::crop_from_model(doc).unwrap();
                let x = frame.left + (x - crop.left) / crop.width() * frame.width();
                let y = frame.top + (y - crop.top) / crop.height() * frame.height();
                (
                    [
                        x.clamp(frame.left, frame.right),
                        y.clamp(frame.top, frame.bottom),
                    ],
                    mio_player::aspect(doc),
                )
            };
            let reply = edit(
                &h,
                index,
                "Follow",
                json!({"checked":false,"longEdge":edge}),
            )
            .unwrap();
            let d = &reply["settings"];
            assert_eq!(d[field]["Follow"], false);
            for (coord, expected) in ["X", "Y"].into_iter().zip(center) {
                assert!((d[coord].as_f64().unwrap() - expected as f64).abs() < 0.000001);
            }
            assert!(
                (d["Height"].as_f64().unwrap() - d["Width"].as_f64().unwrap() * aspect).abs()
                    < 0.000001
            );
        }
    }
    #[test]
    fn mark_controls_restrict_ranges_types_and_lens_geometry() {
        let h = marks();
        for (id, field, val) in [
            (0, "Size", json!(17)),
            (1, "Size", json!(27)),
            (2, "Shape", json!("bad")),
            (3, "saveStyle", json!(1)),
            (4, "Animate", json!(true)),
            (5, "Zoom", json!(6.1)),
            (6, "ShadowSoftness", json!(3.)),
            (1, "Rounded", json!(true)),
            (8, "ShadowDistance", json!(3.)),
            (0, "Animate", json!(false)),
            (7, "CornerRadius", json!(5.)),
            (1, "CornerRadius", json!(-1.)),
            (6, "CornerRadius", json!(101.)),
            (1, "BlurStrength", json!(9.)),
            (3, "BlurStrength", json!(0.)),
            (3, "BlurStrength", json!(41.)),
            (3, "Width", json!(0.5)),
            (3, "Height", json!(0.5)),
            (9, "Text", json!("x")),
        ] {
            assert!(edit(&h, id, field, val).is_err(), "index {id}, {field}")
        }
        for id in [0, 1, 6, 7, 8, 9] {
            for (field, v) in [("Glow", 0.7), ("Shadow", 0.45)] {
                let reply = edit(&h, id, field, json!(v)).unwrap();
                assert_eq!(reply["settings"][field].as_f64().unwrap() as f32, v as f32)
            }
        }
        for id in [1, 3, 6] {
            edit(&h, id, "CornerRadius", json!(27.)).unwrap();
        }
        edit(&h, 3, "BlurStrength", json!(24.)).unwrap();
        edit(&h, 4, "Width", json!(1.)).unwrap();
        edit(&h, 4, "Height", json!(0.01)).unwrap();
        edit(&h, 2, "Shape", json!("ellipse")).unwrap();
        edit(&h, 2, "Height", json!(0.43)).unwrap();
        edit(&h, 2, "Feather", json!(0.85)).unwrap();
        edit(&h, 5, "Zoom", json!(5.25)).unwrap();
        let lens = edit(&h, 5, "Width", json!(0.7)).unwrap();
        let aspect = lens["session"]["aspect"].as_f64().unwrap();
        assert!((lens["settings"]["Height"].as_f64().unwrap() - 0.7 * aspect).abs() < 1e-6);
        assert_eq!(lens["settings"]["Loupe"]["Zoom"], 5.25);
        h.flush_tools().unwrap();
        assert_eq!(
            h.prefs().unwrap().drawing_tools["loupe"]["Width"],
            json!(0.7f32)
        );
        let g = h.editor.lock().unwrap();
        Model::parse(g.as_ref().unwrap().history.current().to_document()).unwrap();
    }
}
