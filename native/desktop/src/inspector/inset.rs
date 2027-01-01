//! Camera inset editing shares the player's decoder, camera curve and exact
//! Skia contour. Only a completed drag or media read can alter the project.
use super::{Editor, Host, Model, blocking, number};
use mio_core::{
    camera::{Camera, Rect},
    model::webcam::{Mode, Track},
    preferences::{Placement, parse_color},
};
use mio_player::Stop;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
const CHANGED: &str = "工程已更新";
const NO_CAMERA: &str = "没有可用的摄像头小窗";
const TIMEOUT: &str = "读取超时，请检查文件或选择其他素材。";
const IMAGE: &str = "请选择本地图片，最大 64 MiB、4000 万像素。";
const VIDEO: &str = "请选择包含可播放画面的视频文件。";
const WAIT: &str = "正在读取素材…";

static LOADING: AtomicBool = AtomicBool::new(false);
struct Reader;
impl Reader {
    fn start() -> Result<Self, String> {
        LOADING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| WAIT.into())
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        LOADING.store(false, Ordering::Release)
    }
}

fn timed<T: Send + 'static>(
    guard: Reader,
    deadline: Duration,
    f: impl FnOnce(&Stop) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let stop = Stop::default();
    let task = stop.clone();
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("mio-inset-open".into())
        .spawn(move || {
            let result = f(&task);
            drop(guard);
            let _ = send.send(result);
        })
        .map_err(|e| e.to_string())?;
    match receive.recv_timeout(deadline) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            stop.cancel();
            Err(TIMEOUT.into())
        }
        Err(_) => Err("无法读取素材".into()),
    }
}
impl Host {
    pub(super) fn choose_inset(&self, revision: u64, op: &str) -> Result<Option<Value>, String> {
        let image = match op {
            "Image" => true,
            "Video" => false,
            _ => return Ok(None),
        };
        let guard = Reader::start()?;
        let doc = {
            let lock = self.editor.lock().map_err(|_| CHANGED)?;
            lock.as_ref()
                .filter(|e| e.revision == revision)
                .ok_or(CHANGED)?
                .history
                .current()
                .clone()
        };
        let selected = if image {
            self.pick_asset(
                "选择替换图片 · Select replacement image",
                &[("Image", crate::picker::IMAGES)],
            )?
        } else {
            self.pick_asset(
                "选择替换视频 · Select replacement video",
                &[("Video", &["mp4", "mov", "mkv", "webm", "avi", "m4v", "wmv"])],
            )?
        };
        let Some(path) = selected else {
            return Ok(None);
        };
        let codecs = self.codecs()?;
        timed(guard, Duration::from_secs(15), move |stop| {
            mio_player::webcam::inspect(doc, &codecs, &path, image, stop)
                .map(Some)
                .map_err(|_| if image { IMAGE.into() } else { VIDEO.into() })
        })
    }
}
fn at(m: &Model, time: f64) -> f64 {
    time.clamp(0., (m.timeline.duration() - 0.0001).max(0.))
}
fn place(m: &Model, t: &Track, time: f64) -> Placement {
    t.at(m.timeline.locate(at(m, time)).1)
}
fn has_pointer(e: &Editor) -> bool {
    !e.automatic.full.samples.is_empty()
}
pub(super) fn info(e: &Editor, time: f64) -> Result<Value, String> {
    let m = e.history.current();
    let Some(t) = Track::read(m)? else {
        return Ok(json!({"exists":false}));
    };
    let p = place(m, &t, time);
    let o = t.outline.unwrap_or_default();
    let raw = &m.metadata["Webcam"];
    let corner = match (p.x, p.y) {
        (0., 0.) => 0,
        (1., 0.) => 1,
        (0., 1.) => 2,
        (1., 1.) => 3,
        _ => -1,
    };
    Ok(
        json!({"exists":true,"visible":t.visible,"pointer":has_pointer(e),
        "original":raw["Path"].is_string(),"replacement":raw["Replacement"]["Path"],
        "corner":corner,"size":p.size,"margin":t.margin,"roundness":t.roundness,
        "mirror":t.mirror,"avoid":t.avoid_cursor,"shrink":t.shrink,"blur":t.blur,
        "physical":t.physical_shadow,"light":t.light_angle,"softness":t.softness,"shadow":t.shadow,
        "Border":o.enabled,"BorderOpacity":o.opacity.clamp(0.,1.),"BorderWidth":o.width.clamp(0.5,12.),
        "BorderColor":parse_color(&o.color).unwrap_or_else(||"#67676B".into())}),
    )
}
/// Settings for the selected video clip. This index is independent of the
/// transport clock, which can be over a different clip during a property edit.
pub(super) fn clip_info(m: &Model, index: i32, s: &mut Value) {
    let Ok(i) = usize::try_from(index) else {
        return;
    };
    let enabled = m.metadata["Webcam"].is_object() && m.metadata["Webcam"]["Visible"] != false;
    s["clipCamera"] = json!(enabled);
    if !enabled {
        return;
    }
    let style = m.clip_webcam(i);
    let c = style.unwrap_or_default();
    let p = c.overlay();
    s["clipMode"] = style.map_or_else(|| json!("Inherit"), |v| json!(v.layout));
    s["clipSize"] = json!(p.size);
    s["clipMargin"] = json!(c.margin);
    s["clipRadius"] = json!(c.roundness);
    s["clipCorner"] = json!(match (p.x, p.y) {
        (0., 0.) => 0,
        (1., 0.) => 1,
        (0., 1.) => 2,
        (1., 1.) => 3,
        _ => -1,
    });
}

pub(super) fn clip_change(m: &Model, index: i32, op: &str, v: &Value) -> Result<Model, String> {
    let i = usize::try_from(index).map_err(|_| "请选择视频片段")?;
    if m.metadata["Webcam"].is_null() || m.metadata["Webcam"]["Visible"] == false {
        return Err(NO_CAMERA.into());
    }
    let mut c = m.clip_webcam(i).unwrap_or_default();
    let scalar = || v.as_f64().ok_or("参数无效");
    match op {
        "ClipMode" if v == "Inherit" => return m.with_clip_webcam(i, None),
        "ClipMode" => {
            c.layout = match v.as_str() {
                Some("Fullscreen") => Mode::Fullscreen,
                Some("Overlay") => Mode::Overlay,
                Some("Screen") => Mode::Screen,
                _ => return Err("无效的摄像头布局".into()),
            }
        }
        "ClipCorner" if c.layout == Mode::Overlay => {
            let n = v.as_u64().filter(|&x| x < 4).ok_or("无效的位置")?;
            c.placement = Some(Placement {
                x: (n % 2) as f32,
                y: (n / 2) as f32,
                ..c.overlay()
            });
        }
        "ClipSize" if c.layout == Mode::Overlay => {
            c.placement = Some(Placement {
                size: scalar()? as f32,
                ..c.overlay()
            })
        }
        "ClipMargin" if c.layout == Mode::Overlay => c.margin = scalar()? as f32,
        "ClipRadius" if c.layout == Mode::Overlay => c.roundness = scalar()? as f32,
        _ => return Err("无效的片段摄像头设置".into()),
    }
    m.with_clip_webcam(i, Some(c))
}

fn moved(m: &Model, dest: [f32; 2], time: f64, draft: bool) -> Result<Model, String> {
    let t = Track::read(m)?.filter(|t| t.visible).ok_or(NO_CAMERA)?;
    if !dest.iter().all(|v| (0.0..=1.0).contains(v)) {
        return Err("小窗坐标无效".into());
    }
    let i = m.timeline.locate(at(m, time)).0;
    if let Some(mut clip) = m.clip_webcam(i) {
        if clip.layout != Mode::Overlay {
            return Err(NO_CAMERA.into());
        }
        clip.placement = Some(Placement {
            x: dest[0],
            y: dest[1],
            ..clip.overlay()
        });
        return m.with_clip_webcam(i, Some(clip));
    }
    let p = place(m, &t, time);
    let mut next = m.clone();
    if draft || (p.x - dest[0]).abs() + (p.y - dest[1]).abs() > 0.00001 {
        let cam = &mut Arc::make_mut(&mut next.metadata)["Webcam"];
        cam["Fixed"] = json!(Placement {
            x: dest[0],
            y: dest[1],
            size: p.size
        });
        if draft {
            cam["AvoidCursor"] = false.into()
        }
    }
    Ok(next)
}
pub(super) fn change(
    e: &Editor,
    op: &str,
    v: &Value,
    time: f64,
    media: Option<Value>,
) -> Result<Model, String> {
    let m = e.history.current().as_ref();
    if op == "Video" || op == "Image" {
        return if media.is_some() {
            m.with_webcam_replacement(media, has_pointer(e))
        } else {
            Ok(m.clone())
        };
    }
    let track = Track::read(m)?.ok_or(NO_CAMERA)?;
    if op == "Restore" && m.metadata["Webcam"]["Replacement"].is_object() {
        return m.with_webcam_replacement(None, has_pointer(e));
    }
    let mut next = m.clone();
    let d = &mut Arc::make_mut(&mut next.metadata)["Webcam"];
    let numeric = |lo, hi| -> Result<Value, String> {
        Ok(json!(number(v.as_f64().ok_or("参数无效")?, lo, hi)? as f32))
    };
    let flag = || v.as_bool().map(Value::Bool).ok_or("开关无效");
    match op {
        "Visible" => d[op] = flag()?,
        _ if !track.visible => return Err(NO_CAMERA.into()),
        "Corner" => {
            let n = v.as_u64().filter(|i| *i < 4).ok_or("小窗位置无效")?;
            let p = place(m, &track, time);
            d["Fixed"] = json!(Placement {
                x: (n % 2) as f32,
                y: (n / 2) as f32,
                size: p.size
            })
        }
        "Move" => {
            return moved(
                m,
                serde_json::from_value(v.clone()).map_err(|_| "无效的小窗坐标")?,
                time,
                false,
            );
        }
        "Reset" => {
            d["Fixed"] = Value::Null;
            d["Size"] = Value::Null
        }
        "Mirror" | "PhysicalShadow" => d[op] = flag()?,
        "AvoidCursor" if has_pointer(e) => d[op] = flag()?,
        "Size" => d[op] = numeric(0.15, 0.65)?,
        "Margin" => d[op] = numeric(0., 160.)?,
        "Shrink" => d[op] = numeric(0., 0.8)?,
        "Blur" => d[op] = numeric(0., 2.)?,
        "Shadow" | "Roundness" => d[op] = numeric(0., 1.)?,
        "Softness" => d[op] = numeric(0.1, 2.)?,
        "LightAngle" => d[op] = numeric(0., 360.)?,
        "Border" => d["Outline"]["Enabled"] = flag()?,
        "BorderColor" => {
            d["Outline"]["Color"] = json!(v.as_str().and_then(parse_color).ok_or("无效颜色")?)
        }
        "BorderWidth" => d["Outline"]["Width"] = numeric(0.5, 12.)?,
        "BorderOpacity" => d["Outline"]["Opacity"] = numeric(0., 1.)?,
        _ => return Err("无效的小窗设置".into()),
    }
    Track::read(&next)?;
    Ok(next)
}
fn grip(e: &Editor, point: [f32; 2], time: f64) -> Result<Option<Value>, String> {
    let m = e.history.current();
    let Some(t) = Track::read(m)?.filter(|t| t.visible) else {
        return Ok(None);
    };
    let w = mio_player::aspect(m) as f32;
    let clip = m.clip_webcam(m.timeline.locate(at(m, time)).0);
    let (p, layout, roundness, avoid) = if let Some(c) = clip {
        if c.layout != Mode::Overlay {
            return Ok(None);
        }
        (c.overlay(), c.overlay_layout(w, 1.), c.roundness, false)
    } else {
        let p = place(m, &t, time);
        let source = mio_player::camera_input(&e.automatic.full);
        let progress = Camera::from_model(m, &source)?
            .at(at(m, time), Rect::default())
            .webcam_progress;
        (p, t.layout(w, 1., p, progress), t.roundness, t.avoid_cursor)
    };
    let [x, y, _, _] = layout.bounds(p);
    if !mio_skia::Contour::webcam(layout.side, roundness)?.contains(point[0] * w - x, point[1] - y)
    {
        return Ok(None);
    }
    Ok(Some(
        json!({"origin":[p.x,p.y],"travel":[layout.travel[0]/w,layout.travel[1]],"avoid":avoid}),
    ))
}
pub(crate) fn webcam_grip(
    state: &crate::Shared,
    revision: u64,
    point: [f32; 2],
    time: f64,
) -> Result<Option<Value>, String> {
    let host = state.clone();
    blocking(move || {
        mio_scene::configure_native_assets(host.codecs()?.component_root())?;
        let lock = host.editor.lock().map_err(|_| CHANGED)?;
        let e = lock
            .as_ref()
            .filter(|e| e.revision == revision)
            .ok_or(CHANGED)?;
        grip(e, point, time)
    })
}
pub(crate) fn preview_webcam(
    state: &crate::Shared,
    revision: u64,
    point: Option<[f32; 2]>,
    time: f64,
) -> Result<(), String> {
    let host = state.clone();
    blocking(move || {
        let lock = host.editor.lock().map_err(|_| CHANGED)?;
        let e = lock
            .as_ref()
            .filter(|e| e.revision == revision)
            .ok_or(CHANGED)?;
        let m = e.history.current();
        let next = if let Some(xy) = point {
            Arc::new(moved(m, xy, time, true)?)
        } else {
            m.clone()
        };
        host.preview.draft(revision, next)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Host {
        let h = crate::inspector::tests::fixture();
        let path = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_scene::configure_native_assets(path.parent().unwrap()).unwrap();
        {
            let mut guard = h.editor.lock().unwrap();
            let e = guard.as_mut().unwrap();
            let mut m = e.history.current().as_ref().clone();
            let metadata = Arc::make_mut(&mut m.metadata);
            metadata["Webcam"] = json!({"Path":"recording.mp4","Duration":m.source_duration,
                "Keys":[{"Time":0,"Placement":Placement::default()},{"Time":m.source_duration,"Placement":{"X":1.,"Y":0.,"Size":0.35}}],
                "Roundness":1.,"Mirror":true,"AvoidCursor":true});
            e.commit(m)
        }
        h
    }
    #[test]
    fn legacy_clip_camera_reads_as_overlay_and_rejects_retired_commands() {
        let host = fixture();
        let lock = host.editor.lock().unwrap();
        let mut doc = lock.as_ref().unwrap().history.current().to_document();
        doc["Clips"][0]["Webcam"] = json!({"Layout":"Split","Left":true,"SplitRatio":0.4});
        let m = Model::parse(doc).unwrap();
        let mut info = json!({});
        clip_info(&m, 0, &mut info);
        assert_eq!(info["clipMode"], "Overlay");
        for (key, value) in [("ClipMode", json!("Split")), ("ClipRatio", json!(0.25)), ("ClipLeft", json!(true))] {
            assert!(clip_change(&m, 0, key, &value).is_err());
        }
        let changed = clip_change(&m, 0, "ClipSize", &json!(0.5)).unwrap();
        assert_eq!(changed.clip_webcam(0).unwrap().overlay().size, 0.5);
        assert_eq!(m.to_document()["Clips"][0]["Webcam"]["Layout"], "Split");
    }
    fn edit(h: &Host, op: &str, v: Value) -> Result<Value, String> {
        let rev = h.editor.lock().unwrap().as_ref().unwrap().revision;
        h.inspect_look(rev, "inset", -1, op, &v, 0.35)
            .map(|r| r["settings"].clone())
    }
    #[test]
    #[ignore = "isolated D3D11 native renderer check at 1080p/2160p"]
    fn outline_pixels_1080p_2160p() {
        let path = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_scene::configure_native_assets(path.parent().unwrap()).unwrap();
        let model=Model::parse(json!({"Source":"fixture.mp4","Width":1920,"Height":1080,
            "SourceDuration":4.,"Fps":60.,"Clips":[{"In":0.,"Out":4.}],
            "Scene":{"Background":"solid","Color":"#000000","Shadow":0.,"Padding":0.10,
                "Border":true,"BorderColor":"#FF0000","BorderWidth":1.5,"BorderOpacity":1.},
            "Webcam":{"Path":"inset.mp4","Duration":4.,"Keys":[{"Time":0.,"Placement":Placement::default()}],
                "Fixed":{"X":0.5,"Y":0.5,"Size":0.4},"Shadow":0.,"AvoidCursor":false,"Roundness":0.34,
                "Outline":{"Enabled":true,"Width":1.5,"Opacity":1.,"Color":"#00FF00"}}
        })).unwrap();
        let source = [0u8, 0, 0, 255].repeat(1920 * 1080);
        for scale in [1, 2] {
            let (w, h) = (1920 * scale, 1080 * scale);
            let mut renderer = mio_scene::NativeRenderer::new(
                Arc::new(model.clone()),
                &Default::default(),
                w as u32,
                h as u32,
            )
            .unwrap();
            renderer
                .set_webcam(Some(Arc::new([0u8, 0, 0, 255].repeat(256 * 256))), 256)
                .unwrap();
            let mut pixels = vec![0; w * h * 4];
            renderer
                .render_bgra(1., &source, 1920, 1080, 1920 * 4, &mut pixels, w * 4)
                .unwrap();
            // Black source + black plate + black background. Integrate coverage
            // on one scanline through the centers of both differently colored rims.
            let row = &pixels[w * h * 2..w * h * 2 + w * 4];
            for (name, channel) in [("canvas", 2), ("webcam", 1)] {
                let width =
                    row.chunks_exact(4).map(|p| p[channel] as f32).sum::<f32>() / (2. * 255.);
                println!("{w}x{h} {name} {width:.6} px");
                assert!(
                    (width - 1.5 * scale as f32).abs() < 0.05,
                    "{w} {name} {width}"
                );
            }
        }
    }
    #[test]
    fn webcam_drag_and_undo_match_fresh_native_pixels() {
        let h = fixture();
        let lock = h.editor.lock().unwrap();
        let m = lock.as_ref().unwrap().history.current().clone();
        let at = 0.35;
        let input = [38u8, 56, 90, 255].repeat(640 * 360);
        let tile = Arc::new([12u8, 235, 164, 255].repeat(160 * 160));
        let render = |r: &mut mio_scene::NativeRenderer| {
            r.set_webcam(Some(tile.clone()), 160).unwrap();
            let mut out = vec![0; 640 * 360 * 4];
            r.render_bgra(at, &input, 640, 360, 640 * 4, &mut out, 640 * 4)
                .unwrap();
            out
        };
        // Cargo test runs under release/deps, outside the staged app. Resolve the
        // same Tour wallpaper for both the incremental and cold renderers.
        let tour = std::path::PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap());
        let base = tour.parent().unwrap();
        let mut wallpapers = base.join("Wallpapers");
        if !wallpapers.is_dir() {
            wallpapers = base
                .parent()
                .unwrap()
                .join("src/MioStudio/Assets/Wallpapers");
        }
        let build = |m| {
            let mut renderer =
                mio_scene::NativeRenderer::new(m, &Default::default(), 640, 360).unwrap();
            renderer.set_wallpaper_dir(&wallpapers);
            renderer
        };
        let mut hot = build(m.clone());
        let initial = render(&mut hot);
        for next in [
            Arc::new(moved(&m, [0.2, 0.19], at, true).unwrap()),
            Arc::new(moved(&m, [0.82, 0.62], at, false).unwrap()),
            m.clone(),
        ] {
            assert!(hot.replace_webcam_placement(next.clone()).unwrap());
            let pixels = render(&mut hot);
            assert_eq!(pixels == initial, Arc::ptr_eq(&next, &m));
            assert!(
                pixels == render(&mut build(next)),
                "retained worker changed the composite"
            );
        }
        for (field, value) in [
            ("Size", json!(0.51)),
            ("Margin", json!(140.)),
            ("AvoidCursor", json!(false)),
        ] {
            let mut modified = (*m).clone();
            Arc::make_mut(&mut modified.metadata)["Webcam"][field] = value;
            let next = Arc::new(modified);
            assert!(hot.replace_webcam_placement(next.clone()).unwrap());
            assert!(
                render(&mut hot) == render(&mut build(next)),
                "{field} changed the composite"
            );
            assert!(hot.replace_webcam_placement(m.clone()).unwrap());
            assert!(
                render(&mut hot) == initial,
                "undo {field} differs from original"
            );
        }
        for (field, value) in [
            ("Path", json!("other.mp4")),
            ("Mirror", json!(false)),
            ("Roundness", json!(0.62)),
        ] {
            let mut changed = (*m).clone();
            Arc::make_mut(&mut changed.metadata)["Webcam"][field] = value;
            assert!(!hot.replace_webcam_placement(Arc::new(changed)).unwrap());
        }
        let mut changed = (*m).clone();
        Arc::make_mut(&mut changed.metadata)["Scene"]["Padding"] = json!(0.271);
        assert!(!hot.replace_webcam_placement(Arc::new(changed)).unwrap());
    }
    #[test]
    fn placement_hit_uses_the_project_clock_exact_contour_and_noop_threshold() {
        let h = fixture();
        let lock = h.editor.lock().unwrap();
        let e = lock.as_ref().unwrap();
        let m = e.history.current();
        let t = Track::read(m).unwrap().unwrap();
        let w = mio_player::aspect(m) as f32;
        let input = mio_player::camera_input(&e.automatic.full);
        let camera = Camera::from_model(m, &input).unwrap();
        for at in [0., 0.3, 1., 2., 3., 5.] {
            let p = t.at(m.timeline.locate(at).1);
            let l = t.layout(w, 1., p, camera.at(at, Rect::default()).webcam_progress);
            let [x, y, r, b] = l.bounds(p);
            assert!(grip(e, [x / w, y], at).unwrap().is_none());
            let hit = grip(e, [(x + r) / 2. / w, (y + b) / 2.], at)
                .unwrap()
                .unwrap();
            assert_eq!(hit["origin"], json!([p.x, p.y]));
            let draft = moved(m, [0.54, 0.45], at, true).unwrap();
            assert_eq!(draft.metadata["Webcam"]["AvoidCursor"], false);
            assert_eq!(draft.metadata["Webcam"]["Mirror"], true);
            assert_eq!(m.metadata["Webcam"]["AvoidCursor"], true);
            let still = moved(m, [(p.x + 0.000009).min(1.), p.y], at, false).unwrap();
            assert!(Arc::ptr_eq(&still.metadata, &m.metadata));
            let fixed = moved(m, [0.54, 0.45], at, false).unwrap();
            assert_eq!(fixed.metadata["Webcam"]["AvoidCursor"], true);
            let f = Track::read(&fixed).unwrap().unwrap().at(0.);
            assert_eq!((f.x, f.y, f.size), (0.54, 0.45, p.size));
        }
    }
    #[test]
    fn mirror_keeps_circular_hit_target_and_preset_restores_independent_shadows() {
        let h = fixture();
        let sample = || {
            let lock = h.editor.lock().unwrap();
            let e = lock.as_ref().unwrap();
            let model = e.history.current();
            let track = Track::read(model).unwrap().unwrap();
            let placement = track.at(model.timeline.locate(0.35).1);
            let width = mio_player::aspect(model) as f32;
            let input = mio_player::camera_input(&e.automatic.full);
            let camera = Camera::from_model(model, &input).unwrap();
            let progress = camera.at(0.35, Rect::default()).webcam_progress;
            let layout = track.layout(width, 1., placement, progress);
            let [x, y, r, b] = layout.bounds(placement);
            let hit = |u: f32, v: f32| {
                grip(e, [(x + u * (r - x)) / width, y + v * (b - y)], 0.35).unwrap()
            };
            for (u, v) in [(0.02, 0.02), (0.98, 0.98), (0.98, 0.02), (0.02, 0.98)] {
                assert!(hit(u, v).is_none());
            }
            let middle = hit(0.5, 0.5).unwrap();
            for (u, v) in [(0.1, 0.5), (0.9, 0.5), (0.5, 0.1), (0.5, 0.9)] {
                assert_eq!(hit(u, v).unwrap(), middle);
            }
            (model.clone(), middle)
        };
        let (before, hit) = sample();
        edit(&h, "Mirror", false.into()).unwrap();
        assert_eq!(sample().1, hit);
        for (field, value) in [
            ("PhysicalShadow", true.into()),
            ("Shadow", 0.81.into()),
            ("Softness", 1.5.into()),
            ("LightAngle", 325.into()),
        ] {
            edit(&h, field, value).unwrap();
        }
        let (changed, _) = sample();
        assert_eq!(changed.metadata["Scene"], before.metadata["Scene"]);
        let saved = changed.take_style("inset");
        assert!(saved["Webcam"]["Path"].is_null());
        let restored = before.apply_style(&saved, false).unwrap();
        let reloaded = Model::parse(restored.to_document()).unwrap();
        let t = Track::read(&reloaded).unwrap().unwrap();
        assert!(t.physical_shadow && !t.mirror);
        assert!((t.shadow - 0.81).abs() < 0.0001);
        assert_eq!((t.softness, t.light_angle), (1.5, 325.));
        assert_eq!(
            reloaded.metadata["Webcam"]["Path"],
            before.metadata["Webcam"]["Path"]
        );
    }

    #[test]
    fn bounds_and_outline_are_per_camera_and_keep_defaults_on_reopen() {
        let h = fixture();
        let before = h
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .metadata["Scene"]
            .clone();
        for (field, lo, hi) in [
            ("Size", 0.15, 0.65),
            ("Margin", 0., 160.),
            ("Roundness", 0., 1.),
            ("Shrink", 0., 0.8),
            ("Blur", 0., 2.),
            ("LightAngle", 0., 360.),
            ("Shadow", 0., 1.),
            ("Softness", 0.1, 2.),
            ("BorderWidth", 0.5, 12.),
            ("BorderOpacity", 0., 1.),
        ] {
            edit(&h, field, json!(lo)).unwrap();
            edit(&h, field, json!(hi)).unwrap();
            assert!(edit(&h, field, json!(hi + 0.001)).is_err());
            assert!(edit(&h, field, json!(lo - 0.001)).is_err())
        }
        for n in 0..4 {
            assert_eq!(edit(&h, "Corner", json!(n)).unwrap()["corner"], n)
        }
        edit(&h, "PhysicalShadow", false.into()).unwrap();
        edit(&h, "Border", true.into()).unwrap();
        edit(&h, "BorderColor", "#1234AB".into()).unwrap();
        edit(&h, "BorderWidth", json!(2.5)).unwrap();
        edit(&h, "BorderOpacity", json!(0.25)).unwrap();
        edit(&h, "Border", false.into()).unwrap();
        let s = edit(&h, "Border", true.into()).unwrap();
        assert_eq!(s["BorderColor"], "#1234AB");
        assert_eq!(s["BorderWidth"], json!(2.5));
        assert_eq!(s["BorderOpacity"], json!(0.25));
        edit(&h, "Reset", Value::Null).unwrap();
        let lock = h.editor.lock().unwrap();
        let doc = lock.as_ref().unwrap().history.current();
        assert_eq!(doc.metadata["Scene"], before);
        let reopened = Model::parse(doc.to_document()).unwrap();
        let track = Track::read(&reopened).unwrap().unwrap();
        assert_eq!(track.outline.unwrap().color, "#1234AB");
        assert!(
            track.mirror && !track.physical_shadow && track.fixed.is_none() && track.size.is_none()
        );
        let preset = doc.take_style("webcam");
        let next = reopened.apply_style(&preset, false).unwrap();
        assert_eq!(
            next.metadata["Webcam"]["Outline"],
            reopened.metadata["Webcam"]["Outline"]
        );
    }
    #[test]
    fn real_first_frame_before_commit_and_detached_timeout_cannot_commit() {
        let h = fixture();
        let old = h
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .clone();
        let path = std::path::Path::new(old.metadata["Source"].as_str().unwrap());
        let media = mio_player::webcam::inspect(
            old.clone(),
            &h.codecs().unwrap(),
            path,
            false,
            &Stop::default(),
        )
        .unwrap();
        let image = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/wallpapers/Midnight.jpg")
            .canonicalize()
            .unwrap();
        let still = mio_player::webcam::inspect(
            old.clone(),
            &h.codecs().unwrap(),
            &image,
            true,
            &Stop::default(),
        )
        .unwrap();
        assert_eq!(still["Duration"].as_f64(), Some(0.));
        assert!(
            mio_player::webcam::inspect(
                old.clone(),
                &h.codecs().unwrap(),
                path,
                true,
                &Stop::default()
            )
            .is_err()
        );
        edit(&h, "Visible", false.into()).unwrap();
        let mut guard = h.editor.lock().unwrap();
        let e = guard.as_mut().unwrap();
        for item in [media, still] {
            let next = change(e, "Video", &Value::Null, 0., Some(item)).unwrap();
            assert_eq!(next.metadata["Webcam"]["Visible"], true);
            assert_eq!(next.metadata["Webcam"]["Path"], "recording.mp4");
            e.commit(next);
            let restored = change(e, "Restore", &Value::Null, 0., None).unwrap();
            assert!(restored.metadata["Webcam"]["Replacement"].is_null());
            let saved = e.history.current().clone();
            e.commit(restored);
            e.edit("undo", 0, 0., 0.).unwrap();
            assert!(Arc::ptr_eq(&saved, e.history.current()))
        }
        let rev = e.revision;
        let read = Reader::start().unwrap();
        assert!(Reader::start().is_err());
        let (tx, rx) = mpsc::channel();
        assert_eq!(
            timed(read, Duration::from_millis(25), move |stop| {
                for _ in 0..500 {
                    if stop.cancelled() {
                        tx.send(()).unwrap();
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err("stop not observed".into())
            })
            .unwrap_err(),
            TIMEOUT
        );
        rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(rev, e.revision);
    }
}
