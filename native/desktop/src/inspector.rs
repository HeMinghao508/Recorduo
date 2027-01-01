//! SettingsInspector, DeveloperSettings and LensInspector commands. All values
//! originate in the project snapshot and use the renderer's response evaluator.
pub mod crop;
pub mod marks;
mod presets;
pub mod pointer;
pub mod library;
pub mod inset;
pub mod mix;
pub mod scene;
#[cfg(test)]
pub(crate) mod picker;
use super::{Editor, Host, blocking};
use mio_core::{
    camera::{Settings, ZoomClip},
    model::{Cue, Model},
    motion::{Motion, Response, Spring, Timing, Tuning},
};
use serde_json::{Value, json};
use std::sync::Arc;

// Keep the editor ceiling aligned with the native camera and GPU canvas.
pub(crate) const MAX_LENS_SCALE: f64 = 10.;

fn number(value: f64, min: f64, max: f64) -> Result<f64, String> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err("参数不在允许的范围内".into())
    }
}
fn toggle(value: f64) -> Result<bool, String> {
    match value {
        0. => Ok(false),
        1. => Ok(true),
        _ => Err("开关参数无效".into()),
    }
}
fn tuning_json(t: Tuning) -> Value {
    let spring = t
        .spring
        .map(|s| json!({"Mass":s.mass,"Stiffness":s.stiffness,"Damping":s.damping}));
    json!({"Enabled":true,"EnterScale":t.enter_scale,"ExitScale":t.exit_scale,"Tracking":t.tracking,
        "SafeArea":t.safe_area,"ConnectionGap":t.connection_gap,"Bias":t.bias,"Spring":spring})
}
fn tune(project: &Model, op: &str, value: f64) -> Result<Model, String> {
    if matches!(op, "VideoSR" | "CursorSR" | "PreferRTX") {
        let enabled = toggle(value)?;
        let mut next = project.clone();
        if project.metadata[op].as_bool().unwrap_or(op == "PreferRTX") != enabled {
            Arc::make_mut(&mut next.metadata)[op] = enabled.into();
        }
        return Ok(next);
    }
    if op == "motion" {
        return project.with_motion(match value {
            0. => Motion::Smooth,
            2. => Motion::Responsive,
            3. => Motion::Fast,
            _ => return Err("未知运动预设".into()),
        });
    }
    let settings = Settings::from_model(project)?;
    let mut next = project.clone();
    let meta = Arc::make_mut(&mut next.metadata);
    if meta.get("Camera").is_none() {
        meta["Camera"] = json!({})
    }
    let camera = &mut meta["Camera"];
    if !camera.is_object() {
        return Err("镜头参数无效".into());
    }
    let mut t = settings.tuning.unwrap_or_default().active();
    match op {
        "connect" => camera["Connect"] = json!(toggle(value)?),
        "blur" => camera["Blur"] = json!(number(value, 0., 5.)? as f32),
        "reset" => camera["Tuning"] = Value::Null,
        "applySaved" => {
            let Some(old) = settings.tuning.filter(|v| !v.enabled) else {
                return Err("未找到旧参数".into());
            };
            if !(Tuning {
                enabled: true,
                ..old
            })
            .active()
            .enabled
            {
                return Err("旧参数无效".into());
            }
            camera["Tuning"]["Enabled"] = json!(true);
        }
        _ => {
            match op {
                "spring" => t.spring = toggle(value)?.then(Spring::default),
                "mass" | "stiffness" | "damping" => {
                    let mut s = t.spring.unwrap_or_default();
                    match op {
                        "mass" => s.mass = value,
                        "stiffness" => s.stiffness = value,
                        _ => s.damping = value,
                    }
                    if !s.valid() {
                        return Err("弹簧参数无效".into());
                    }
                    t.spring = Some(s);
                }
                "enterScale" => t.enter_scale = number(value, 0.25, 2.5)?,
                "exitScale" => t.exit_scale = number(value, 0.25, 2.5)?,
                "tracking" => t.tracking = number(value, 0.25, 2.5)? as f32,
                "bias" => t.bias = number(value, -0.9, 0.9)? as f32,
                "safeArea" => {
                    let v = number(value, 0.1, 0.92)? as f32;
                    t.safe_area = (v != settings.safe_area.clamp(0.1, 0.92)).then_some(v);
                }
                "connectionGap" if settings.connect => t.connection_gap = number(value, 0., 3.)?,
                _ => return Err("未知镜头设置".into()),
            }
            let config = tuning_json(t);
            camera["Tuning"] = if config == tuning_json(Tuning::default()) {
                Value::Null
            } else {
                config
            };
        }
    }
    Ok(next)
}
fn lens(p: &Model, index: usize) -> Result<ZoomClip, String> {
    let c = p.visual[0].get(index).ok_or("未选中镜头")?;
    let raw: ZoomClip =
        serde::Deserialize::deserialize(c.detail.as_ref()).map_err(|e| e.to_string())?;
    Ok(ZoomClip {
        start: c.start,
        end: c.end,
        ..raw
    })
}
fn shot(editor: &Editor, index: usize, op: &str, value: f64) -> Result<Model, String> {
    let p = editor.history.current().as_ref();
    let mut next = p.clone();
    let z = lens(p, index)?;
    let mut detail = p.visual[0][index].detail.as_ref().clone();
    match op {
        "follow" => {
            let follow = toggle(value)?;
            if z.follow == follow {
                return Ok(next);
            }
            let framed = editor.automatic.frame_lens(p, z, follow)?;
            if follow && !framed.follow {
                return Err("没有指针或连续输入".into());
            }
            detail["X"] = json!(framed.x);
            detail["Y"] = json!(framed.y);
            detail["Follow"] = json!(follow);
        }
        "scale" => detail["Scale"] = json!(number(value, 1., MAX_LENS_SCALE)? as f32),
        "enter" | "exit" | "presetTiming" => {
            let camera = Settings::from_model(p)?;
            let v = if op == "presetTiming" {
                z.use_preset_timing()
            } else {
                z.with_timing(op == "enter", value, camera)
            };
            detail["Transition"] = json!(v.transition);
            detail["ExitTransition"] = json!(v.exit_transition);
        }
        _ => return Err("未知镜头属性".into()),
    }
    Arc::make_mut(&mut next.visual[0])[index] = Cue {
        start: z.start,
        end: z.end,
        detail: Arc::new(detail),
    };
    Ok(next)
}
fn info(editor: &Editor, index: i32) -> Result<Value, String> {
    let p = editor.history.current();
    let s = Settings::from_model(p)?;
    if index >= 0 {
        let z = lens(p, index as usize)?;
        let (enter, exit) = z.timing(s);
        let old = z.timing(Settings::default());
        let max = 5f64.max(enter).max(exit).max(old.0).max(old.1);
        let auto = editor.automatic.can_follow(p, z)?;
        return Ok(
            json!({"index":index,"start":z.start,"end":z.end,"follow":z.follow,"canFollow":auto,
            "scale":z.scale,"enter":enter,"exit":exit,"maximum":max,"custom":z!=z.use_preset_timing()}),
        );
    }
    let raw = s.tuning.unwrap_or_default();
    let active = raw.active();
    let spring = active.spring.unwrap_or_default();
    let defaults = tuning_json(Tuning::default());
    let preset = Timing::default().seconds(s.motion, Tuning::default());
    let response = Response::for_camera(s.motion, active);
    let reference = Response::for_camera(s.motion, Tuning::default());
    let trace = |r: &Response| (0..=256).map(|i| r.at(i as f64 / 256.)).collect::<Vec<_>>();
    Ok(json!({
        "VideoSR":p.metadata["VideoSR"] == true, "CursorSR":p.metadata["CursorSR"] == true,
        "PreferRTX":p.metadata["PreferRTX"].as_bool().unwrap_or(true),
        "motion":s.motion as i32, "blur":s.blur,"connect":s.connect,"area":s.area(),"initialArea":s.safe_area.clamp(0.1,0.92),
        "applySaved":!raw.enabled && tuning_json(raw)!=defaults,"reset":tuning_json(active)!=defaults,
        "spring":active.spring.is_some(),"mass":spring.mass,"stiffness":spring.stiffness,"damping":spring.damping,
        "ratio":spring.damping_ratio(),"enterScale":active.enter_scale,"exitScale":active.exit_scale,
        "baseEnter":preset.0,"baseExit":preset.1,"bias":active.bias,"tracking":active.tracking,
        "connectionGap":active.connection_gap,"curve":trace(&response),"reference":trace(&reference)
    }))
}

impl Host {
    fn inspect_camera(
        &self,
        revision: u64,
        index: i32,
        op: &str,
        value: f64,
    ) -> Result<Value, String> {
        if !value.is_finite() {
            return Err("无效参数".into());
        }
        let mut guard = self.editor.lock().map_err(|_| "工程忙")?;
        let ed = guard
            .as_mut()
            .filter(|e| e.revision == revision)
            .ok_or("工程已更新")?;
        let p = ed.history.current().as_ref();
        if op == "sample" {
            let s = Settings::from_model(p)?;
            return Ok(json!(
                Response::for_camera(s.motion, s.tuning.unwrap_or_default())
                    .at(number(value, 0., 1.)?)
            ));
        }
        let mut response = json!({});
        if op != "read" {
            let next = if op == "count" || op == "regenerate" {
                if p.timeline.duration() < 2.2 {
                    return Ok(json!({"reason":"short","count":0}));
                }
                let mut source = p.clone();
                source.visual[0] = Arc::from([]);
                if !ed.automatic.available(&source) {
                    return Ok(json!({"reason":"empty","count":0}));
                }
                let generated = ed.automatic.suggest(&source)?;
                let count = generated.visual[0].len();
                if op == "count" {
                    return Ok(json!({"count":count}));
                }
                if count as f64 != value {
                    return Err("建议的镜头数量已更新".into());
                }
                generated
            } else if index < 0 {
                tune(p, op, value)?
            } else {
                shot(ed, index as usize, op, value)?
            };
            let key = match op {
                "motion" | "connect" | "spring" | "reset" | "applySaved" | "follow"
                | "presetTiming" | "regenerate" | "VideoSR" | "CursorSR" | "PreferRTX" => None,
                _ => Some(format!("inspector:{index}:{op}")),
            };
            ed.commit_group(next, key.as_deref());
            if ed.revision != revision {
                self.changed_appearance(ed);
                response["session"] = ed.session();
            }
        }
        response["revision"] = json!(ed.revision);
        if op != "regenerate" {
            response["settings"] = info(ed, index)?
        }
        Ok(response)
    }
}
pub(crate) fn inspect_camera(
    state: &crate::Shared,
    revision: u64,
    index: i32,
    op: String,
    value: f64,
) -> Result<Value, String> {
    let host = state.clone();
    blocking(move || host.inspect_camera(revision, index, &op, value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    pub(super) fn fixture() -> Host {
        let folder = |key: &str| PathBuf::from(std::env::var_os(key).unwrap());
        let host = Host {
            smoke: true,
            ..Host::default()
        };
        host.codecs
            .set(Ok(crate::Codecs::open(&folder("MIO_FFMPEG_DIR")).unwrap()))
            .ok()
            .unwrap();
        host.install(folder("MIO_TOUR_DIR").join("示例工程.recorduo"))
            .unwrap();
        host
    }
    #[test]
    fn lens_scale_ten_round_trips_and_preserves_previous_snapshot() {
        let host = fixture();
        let mut lock = host.editor.lock().unwrap();
        let ed = lock.as_mut().unwrap();
        ed.commit(Model::parse(json!({"Source":"synthetic.mp4","Width":1920,"Height":1080,
            "Fps":60,"SourceDuration":10,"Clips":[{"In":0,"Out":10}],
            "Zooms":[{"Start":1.,"End":9.,"Scale":4.,"Follow":false,"X":0.5,"Y":0.5}]})).unwrap());
        assert!(shot(ed, 0, "scale", 10.05).is_err());
        let ten = shot(ed, 0, "scale", 10.).unwrap();
        assert_eq!(lens(ed.history.current(), 0).unwrap().scale, 4.);
        let reopened = Model::parse(ten.to_document()).unwrap();
        assert_eq!(lens(&reopened, 0).unwrap().scale, 10.);
        let camera = mio_core::camera::Camera::from_model(&reopened, &Default::default()).unwrap();
        assert_eq!(camera.at(5., mio_core::camera::Rect::default()).scale, 10.);
    }
    #[test]
    fn super_resolution_settings_default_off_and_undo_independently() {
        let host = fixture();
        let apply = |key, value| {
            let rev = host.editor.lock().unwrap().as_ref().unwrap().revision;
            host.inspect_camera(rev, -1, key, value)
        };
        let read = || apply("read", 0.).unwrap()["settings"].clone();
        let old = read();
        assert_eq!(old["VideoSR"], false);
        assert_eq!(old["CursorSR"], false);
        assert_eq!(old["PreferRTX"], true);
        assert!(apply("VideoSR", 0.5).is_err());
        assert!(apply("PreferRTX", 1.).unwrap()["session"].is_null());
        apply("VideoSR", 1.).unwrap();
        assert_eq!(read()["CursorSR"], false);
        apply("PreferRTX", 0.).unwrap();
        apply("CursorSR", 1.).unwrap();
        let undo = || {
            host.editor.lock().unwrap().as_mut().unwrap().edit("undo", 0, 0., 0.).unwrap();
        };
        let doc = host.editor.lock().unwrap().as_ref().unwrap().history.current().to_document();
        let reopened = Model::parse(doc).unwrap();
        assert_eq!(reopened.metadata["VideoSR"], true);
        assert_eq!(reopened.metadata["CursorSR"], true);
        assert_eq!(reopened.metadata["PreferRTX"], false);
        undo();
        assert_eq!(read()["VideoSR"], true);
        assert_eq!(read()["CursorSR"], false);
        assert_eq!(read()["PreferRTX"], false);
        undo();
        assert_eq!(read()["PreferRTX"], true);
        undo();
        assert_eq!(read(), old);
    }
    #[test]
    fn imports_respect_explicit_preferences_but_opening_projects_does_not_change_them() {
        let mut host = fixture();
        host.home = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("starter-import-{}-{}", std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        host.data = Some(host.home.join("profile"));
        host.smoke = false;
        let current = || host.editor.lock().unwrap().as_ref().unwrap().history.current().clone();
        let before = current();
        let tour =
            PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.recorduo");
        host.install_with_motion(tour, Some(2)).unwrap();
        assert_eq!(before, current());
        let source = PathBuf::from(before.metadata["Source"].as_str().unwrap());
        let raw = crate::store::import(&source, host.codecs().unwrap().probe(&source).unwrap()).unwrap();
        let mut prefs = host.prefs().unwrap();
        let starter = prefs.styles.starter().unwrap();
        host.install(source.clone()).unwrap();
        let styled = current();
        assert_eq!(*styled, raw.apply_style(starter, true).unwrap());
        assert_eq!(Settings::from_model(&styled).unwrap().motion, Motion::Responsive);
        assert!(!host.editor.lock().unwrap().as_ref().unwrap().history.can_undo());

        let mut custom = starter.clone();
        custom["Name"] = json!("Custom");
        custom["Cursor"]["Size"] = json!(4.);
        host.update_prefs(|p| {
            p.styles.set("All1".into(), custom.clone())?;
            assert!(p.set_default_preset(Some("All1")));
            Ok(())
        }).unwrap();
        host.install(source.clone()).unwrap();
        assert_eq!(*current(), raw.apply_style(&custom, true).unwrap());
        host.update_prefs(|p| {
            assert!(p.set_default_preset(Some("Starter")));
            Ok(())
        }).unwrap();

        host.install_with_motion(source.clone(), Some(Motion::Fast as i32)).unwrap();
        assert_eq!(*current(), styled.with_motion(Motion::Fast).unwrap());
        let ignored = Editor::from_import(&source, raw.clone(), &prefs, Some(1)).unwrap();
        assert_eq!(ignored.history.current(), &styled);
        prefs.use_default_preset = false;
        let disabled = Editor::from_import(&source, raw.clone(), &prefs, None).unwrap();
        assert_eq!(disabled.history.current().as_ref(), &raw);

        host.update_prefs(|p| {
            assert!(p.styles.remove("Starter"));
            Ok(())
        }).unwrap();
        host.install(source).unwrap();
        assert_eq!(*current(), raw);
    }
    #[test]
    fn follow_focus_suggestions_and_replacement_use_retained_actions() {
        use mio_pointer::{ClickEvent, PointerSample, PointerTrack, TypingPoint};
        let host = fixture();
        let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("motion-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let install = |name: &str, track: PointerTrack, crop: f32, length: f64| {
            let path = dir.join(format!("{name}.miopointer"));
            mio_pointer::save(&path, &track, 10.).unwrap();
            let doc=Model::parse(json!({"Source":"./synthetic.mp4","Width":1920,"Height":1080,"Fps":60,
                "SourceDuration":10,"Clips":[{"In":0,"Out":length}],"Scene":{"CropLeft":crop},
                "PointerPath":path.to_string_lossy(),"Zooms":[{"Start":0.5,"End":1.8,"Follow":false,"Scale":1.8}]})).unwrap();
            let mut guard = host.editor.lock().unwrap();
            let ed = guard.as_mut().unwrap();
            ed.automatic = crate::automatic::Automatic::read(&doc).unwrap();
            ed.commit(doc);
            ed.revision
        };
        let typing = PointerTrack {
            typing: Some(
                (0..4)
                    .map(|i| TypingPoint {
                        time: 1. + 0.16 * i as f64,
                        x: Some(0.26),
                        y: Some(0.45),
                    })
                    .collect(),
            ),
            ..Default::default()
        };
        let rev = install("short", typing.clone(), 0., 2.);
        assert_eq!(
            host.inspect_camera(rev, -1, "count", 0.).unwrap()["reason"],
            "short"
        );
        let rev = install("clipped", typing.clone(), 0.6, 10.);
        assert_eq!(
            host.inspect_camera(rev, -1, "count", 0.).unwrap()["reason"],
            "empty"
        );
        assert_eq!(
            host.inspect_camera(rev, 0, "read", 0.).unwrap()["settings"]["canFollow"],
            false
        );
        assert!(host.inspect_camera(rev, 0, "follow", 1.).is_err());
        let rev = install("typing", typing.clone(), 0., 10.);
        assert_eq!(
            host.inspect_camera(rev, 0, "read", 0.).unwrap()["settings"]["canFollow"],
            true
        );
        host.inspect_camera(rev, 0, "follow", 1.).unwrap();
        let focus = || {
            lens(
                host.editor
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .history
                    .current(),
                0,
            )
            .unwrap()
        };
        assert_eq!((focus().x, focus().y), (0.26, 0.45));
        let mut both = typing;
        both.samples = vec![
            PointerSample {
                time: 0.,
                x: 0.71,
                y: 0.35,
                ..Default::default()
            },
            PointerSample {
                time: 3.,
                x: 0.71,
                y: 0.35,
                ..Default::default()
            },
        ];
        let rev = install("both", both, 0.1, 10.);
        host.inspect_camera(rev, 0, "follow", 1.).unwrap();
        assert!((focus().x - 0.71).abs() < 1e-5);
        host.inspect_camera(rev + 1, 0, "follow", 0.).unwrap();
        assert_eq!((focus().x, focus().y), (0.55, 0.5));
        let click = PointerTrack {
            clicks: vec![ClickEvent {
                time: 4.,
                x: 0.5,
                y: 0.6,
                button: 0,
            }],
            ..Default::default()
        };
        let rev = install("click", click, 0., 10.);
        assert_eq!(
            host.inspect_camera(rev, -1, "count", 0.).unwrap()["count"],
            1
        );
        let before = host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .clone();
        assert!(host.inspect_camera(rev, -1, "regenerate", 2.).is_err());
        let result = host.inspect_camera(rev, -1, "regenerate", 1.).unwrap();
        assert_eq!(result["session"]["revision"], rev + 1);
        assert!(focus().follow);
        let mut guard = host.editor.lock().unwrap();
        let ed = guard.as_mut().unwrap();
        ed.edit("undo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(&before, ed.history.current()));
    }
    #[test]
    fn inactive_tuning_is_opt_in_and_resets_are_independent() {
        let host = fixture();
        {
            let mut guard = host.editor.lock().unwrap();
            let ed = guard.as_mut().unwrap();
            let mut doc = (**ed.history.current()).clone();
            Arc::make_mut(&mut doc.metadata)["Camera"] =
                json!({"Motion":3,"Tuning":{"Enabled":false,"EnterScale":1.6}});
            ed.commit(doc);
        }
        let read = host.inspect_camera(2, -1, "read", 0.).unwrap();
        assert_eq!(read["settings"]["applySaved"], true);
        assert_eq!(read["settings"]["enterScale"], 1.);
        assert!(read.get("session").is_none());
        assert!(host.inspect_camera(2, -1, "mass", 0.2).is_err());
        host.inspect_camera(2, -1, "applySaved", 0.).unwrap();
        let tuned = host.inspect_camera(3, -1, "damping", 2.).unwrap();
        let s = &tuned["settings"];
        assert_eq!(s["enterScale"], 1.6);
        assert_eq!(s["ratio"], 0.1);
        assert_ne!(s["curve"], s["reference"]);
        for i in 0..=256 {
            let x = host
                .inspect_camera(4, -1, "sample", i as f64 / 256.)
                .unwrap();
            assert_eq!(x, s["curve"][i]);
        }
        let reset = host.inspect_camera(4, -1, "spring", 0.).unwrap();
        assert_eq!(reset["settings"]["spring"], false);
        assert_eq!(reset["settings"]["enterScale"], 1.6);
        let defaults = host.inspect_camera(5, -1, "reset", 0.).unwrap();
        assert_eq!(defaults["settings"]["reset"], false);
        assert_eq!(defaults["settings"]["enterScale"], 1.);
    }
    #[test]
    fn explicit_lens_timing_remains_pinned_and_sliders_merge() {
        let host = fixture();
        let before = host.inspect_camera(1, 0, "read", 0.).unwrap();
        let entered = host.inspect_camera(1, 0, "enter", 2.12).unwrap();
        assert_eq!(entered["settings"]["exit"], before["settings"]["exit"]);
        assert_eq!(entered["settings"]["custom"], true);
        let later = host.inspect_camera(2, 0, "enter", 2.23).unwrap();
        host.inspect_camera(3, -1, "enterScale", 1.24).unwrap();
        assert_eq!(
            host.inspect_camera(4, 0, "read", 0.).unwrap()["settings"],
            later["settings"]
        );
        host.inspect_camera(4, 0, "presetTiming", 0.).unwrap();
        let mut guard = host.editor.lock().unwrap();
        let ed = guard.as_mut().unwrap();
        Model::parse(ed.history.current().to_document()).unwrap();
        for _ in 0..3 {
            ed.edit("undo", 0, 0., 0.).unwrap();
        }
        assert_eq!(info(ed, 0).unwrap(), before["settings"]);
        assert!(!ed.history.can_undo());
    }
    #[test]
    fn settings_limits_preset_and_auto_are_revision_guarded() {
        let host = fixture();
        for (key, bad) in [
            ("stiffness", 24.),
            ("damping", 81.),
            ("motion", 1.),
            ("bias", 0.91),
            ("safeArea", 0.09),
            ("connectionGap", -1.),
            ("blur", 5.1),
        ] {
            assert!(host.inspect_camera(1, -1, key, bad).is_err());
        }
        assert!(host.inspect_camera(0, -1, "read", 0.).is_err());
        assert!(host.inspect_camera(1, 99, "read", 0.).is_err());
        let mut guard = host.editor.lock().unwrap();
        let ed = guard.as_mut().unwrap();
        let before = ed.history.current();
        let doc = tune(before, "motion", 2.).unwrap();
        assert_eq!(
            doc.metadata["Cursor"]["Smooth"],
            json!(Motion::Responsive.profile().smooth)
        );
        assert_eq!(
            doc.metadata["Camera"]["SafeArea"],
            json!(Motion::Responsive.profile().area)
        );
        assert_eq!(before.visual, doc.visual);
        drop(guard);
        let count = host.inspect_camera(1, -1, "count", 0.).unwrap()["count"]
            .as_u64()
            .unwrap();
        assert_eq!(
            host.inspect_camera(1, -1, "read", 0.).unwrap()["revision"],
            1
        );
        if count > 0 {
            assert!(
                host.inspect_camera(1, -1, "regenerate", count as f64 + 1.)
                    .is_err()
            );
            assert!(
                host.inspect_camera(1, -1, "regenerate", count as f64)
                    .is_ok()
            );
        }
    }
}
