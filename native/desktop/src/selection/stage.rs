//! Paused stage manipulation. The authored project and its history never own
//! a Viewfinder, a forced Animate=false value or an omitted manual camera.
mod geometry;
use super::{Cue, Host, Model, ZoomClip, blocking};
use geometry::{Handle, Mark, Point, lens_center, lens_rect};
use mio_core::{
    camera::{Camera, Pose, Rect, Settings},
    cursor::EditedPointer,
};
use mio_player::present::{Guides, Outline};
use mio_pointer::PointerTrack;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    revision: u64,
    time: f64,
    long_edge: u32,
    screen: Point,
    dark: bool,
    safe: bool,
    lane: usize,
    index: usize,
}
#[derive(Clone, Copy, Deserialize)]
pub struct Drag {
    from: Point,
    to: Point,
    handle: Handle,
    shift: bool,
}
#[derive(Default)]
pub(crate) struct Cache(Option<Arc<Projection>>);
struct Projection {
    key: (u64, f64, u32),
    pose: Pose,
    marks: Vec<(usize, Mark)>,
    // Only the viewfinder moves. Keep one immutable scene for this projection
    // so the renderer can retain its compiled camera, cursor and layer state.
    without_zoom: OnceLock<Arc<Model>>,
}
fn visible(cue: &Cue, at: f64) -> bool {
    cue.start <= at && at < cue.end
}
fn project(m: &Model, pointer: &PointerTrack, v: View) -> Result<Projection, String> {
    let t = v.time.min((m.timeline.duration() - 0.0001).max(0.));
    let (w, h) = mio_player::preview_size(m, v.long_edge);
    let input = mio_player::camera_input(pointer);
    let pose = Camera::from_model(m, &input)?.at(t, Rect::frame_from_model(m, w, h)?);
    let mut path = None;
    let mut marks = vec![];
    for (index, cue) in m.visual[2]
        .iter()
        .enumerate()
        .filter(|(_, c)| visible(c, t))
    {
        let d = &cue.detail;
        let mut shape = Mark::read(d, mio_player::aspect(m));
        let speed = match shape.kind {
            Outline::Loupe if d["Loupe"]["Follow"] == true => Some(1.65),
            Outline::Spot if d["Spot"].is_object() && d["Spot"]["Follow"] != false => {
                Some(d["Spot"]["Speed"].as_f64().unwrap_or(1.) as f32)
            }
            _ => None,
        };
        if let Some(speed) = speed {
            if path.is_none() {
                path = Some(EditedPointer::from_model(m, &input)?);
            }
            if let Some([x, y]) = path.as_ref().unwrap().follow(t, speed) {
                let (f, c) = (pose.frame, pose.crop);
                shape.center = [
                    (f.left + (x - c.left) * f.width() / c.width()).clamp(f.left, f.right),
                    (f.top + (y - c.top) * f.height() / c.height()).clamp(f.top, f.bottom),
                ];
            }
        }
        marks.push((index, shape))
    }
    Ok(Projection {
        key: (v.revision, v.time, v.long_edge),
        pose,
        marks,
        without_zoom: OnceLock::new(),
    })
}
impl View {
    fn verify(self) -> Result<(), String> {
        if !self.time.is_finite()
            || self.time < 0.
            || !(160..=4096).contains(&self.long_edge)
            || self.screen.iter().any(|v| !(1.0..=65536.).contains(v))
            || !matches!(self.lane, 0 | 1 | 3)
        {
            Err("无效的预览参数".into())
        } else {
            Ok(())
        }
    }
    fn guides(
        self,
        m: &Model,
        pose: Pose,
        lens: Option<ZoomClip>,
        mark: Option<Mark>,
    ) -> Result<Option<Guides>, String> {
        let frame = lens.map(|z| {
            let r = lens_rect(z, pose);
            std::array::from_fn(|i| (r[i] * self.screen[i % 2]) as f32)
        });
        let display = self.screen.map(|n| n as f32);
        let safe = if self.safe {
            let [l, t, r, b] = frame.unwrap_or([0., 0., display[0], display[1]]);
            let area = Settings::from_model(m)?.area();
            let dx = (r - l) * (1. - pose.frame.width() * area) * 0.5;
            let dy = (b - t) * (1. - pose.frame.height() * area) * 0.5;
            Some([l + dx, t + dy, r - dx, b - dy])
        } else {
            None
        };
        let outline = mark.map(|a| (a.kind, a.screen(pose, self.screen)));
        Ok(
            (safe.is_some() || frame.is_some() || outline.is_some()).then_some(Guides {
                display,
                dark: self.dark,
                frame,
                safe,
                outline,
            }),
        )
    }
}

fn replace(m: &Model, lane: usize, index: usize, d: Value) -> Model {
    let mut next = m.clone();
    Arc::make_mut(&mut next.visual[lane])[index].detail = Arc::new(d);
    next
}
impl Projection {
    fn temporary(&self, m: &Arc<Model>, lens: Option<ZoomClip>, mark: Option<Mark>, v: View) -> Arc<Model> {
        if lens.is_some() {
            self.without_zoom.get_or_init(|| {
                let mut next = m.as_ref().clone();
                next.visual[0] = Arc::from([]);
                Arc::new(next)
            }).clone()
        } else if mark.is_some() && m.visual[2][v.index].detail["Animate"] != false {
            let mut d = m.visual[2][v.index].detail.as_ref().clone();
            d["Animate"] = false.into();
            Arc::new(replace(m, 2, v.index, d))
        } else {
            m.clone()
        }
    }
}
fn change(
    m: &Model,
    pose: Pose,
    v: View,
    z: &mut Option<ZoomClip>,
    mark: &mut Option<Mark>,
    d: Drag,
    commit: bool,
) -> Result<Option<Model>, String> {
    if d.from.iter().chain(&d.to).any(|n| !(0.0..=1.).contains(n)) {
        return Err("无效的画布坐标".into());
    }
    if let Some(z) = z {
        let p = lens_center(*z, pose, d.from, d.to);
        if [z.x, z.y] == p {
            return Ok(None);
        }
        [z.x, z.y] = p;
        // The paused guide uses the new center directly. Only publication to
        // the edit history needs a copy of the authored zoom track.
        if !commit {
            return Ok(None);
        }
        let mut a = m.visual[0][v.index].detail.as_ref().clone();
        a["X"] = json!(z.x);
        a["Y"] = json!(z.y);
        return Ok(Some(replace(m, 0, v.index, a)));
    }
    let shape = mark.as_mut().ok_or("当前画面未选中可编辑的图层")?;
    let [from, to] = [d.from, d.to].map(|p| pose.to_scene(p.map(|n| n as f32)));
    let delta: Point = std::array::from_fn(|i| to[i] as f64 - from[i] as f64);
    if !super::mark::dragged(d.from, d.to, v.screen) {
        return Ok(None);
    }
    shape.apply(d.handle, delta, mio_player::aspect(m), d.shift)?;
    let mut a = m.visual[2][v.index].detail.as_ref().clone();
    for key in ["Spot", "Loupe"] {
        if a[key]["Follow"] == true
            || key == "Spot" && a[key].is_object() && a[key]["Follow"].is_null()
        {
            a[key]["Follow"] = false.into()
        }
    }
    for i in 0..2 {
        a[["X", "Y"][i]] = json!(shape.center[i]);
        a[["Width", "Height"][i]] = json!(shape.size[i]);
        if shape.kind == Outline::Line {
            a[["ReverseX", "ReverseY"][i]] = json!(shape.reverse[i]);
        }
    }
    Ok(Some(replace(m, 2, v.index, a)))
}

impl Host {
    fn stage_edit(
        &self,
        v: View,
        drag: Option<Drag>,
        commit: bool,
        clear: bool,
    ) -> Result<Value, String> {
        v.verify()?;
        let (m, pointer, cache) = {
            let lock = self.editor.lock().map_err(|_| "工程忙")?;
            let e = lock
                .as_ref()
                .filter(|e| e.revision == v.revision)
                .ok_or("已切换工程")?;
            (
                e.history.current().clone(),
                e.automatic.full.clone(),
                e.stage.0.clone(),
            )
        };
        if clear {
            self.preview
                .stage(v.revision, m, Some((v.time, v.long_edge)), None,false)?;
            return Ok(Value::Null);
        }
        let p = if let Some(p) = cache.filter(|p| p.key == (v.revision, v.time, v.long_edge)) {
            p
        } else {
            let p = Arc::new(project(&m, &pointer, v)?);
            let mut lock = self.editor.lock().map_err(|_| "工程忙")?;
            let e = lock
                .as_mut()
                .filter(|e| e.revision == v.revision)
                .ok_or("已切换工程")?;
            e.stage.0 = Some(p.clone());
            p
        };
        let at = v.time.min((m.timeline.duration() - 0.0001).max(0.));
        let mut lens = if v.lane == 1 {
            m.visual[0]
                .get(v.index)
                .filter(|c| visible(c, at))
                .map(|c| ZoomClip::deserialize(c.detail.as_ref()))
                .transpose()
                .map_err(|e| e.to_string())?
                .filter(|z| !z.follow)
        } else {
            None
        };
        let mut mark = if v.lane == 3 {
            p.marks.iter().find(|(i, _)| *i == v.index).map(|(_, a)| *a)
        } else {
            None
        };
        let before = mark;
        let next = drag
            .map(|d| change(&m, p.pose, v, &mut lens, &mut mark, d, commit))
            .transpose()?
            .flatten()
            .map(Arc::new);
        if commit {
            let Some(next) = next else {
                return Ok(Value::Null);
            };
            let mut lock = self.editor.lock().map_err(|_| "工程忙")?;
            let e = lock
                .as_mut()
                .filter(|e| e.revision == v.revision)
                .ok_or("图层已变化")?;
            let mut size = Value::Null;
            if let (Some(old), Some(new)) = (before, mark)
                && old.size != new.size
            {
                let mut memory = next.visual[2][v.index].detail.as_ref().clone();
                for key in ["Spot", "Loupe"] {
                    if let Some(style) = m.visual[2][v.index].detail.get(key) {
                        memory[key] = style.clone()
                    }
                }
                self.remember_mark(&memory, true, !pointer.samples.is_empty())?;
                size = json!(new.size)
            }
            e.commit(Arc::unwrap_or_clone(next));
            if e.revision == v.revision {
                return Ok(Value::Null);
            }
            e.stage.0 = None;
            self.stop_frame();
            return Ok(json!({"session":e.session(),"size":size}));
        }
        let guides = v.guides(&m, p.pose, lens, mark)?;
        let temp = p.temporary(next.as_ref().unwrap_or(&m), lens, mark, v);
        self.preview
            .stage(v.revision, temp, Some((v.time, v.long_edge)), guides,drag.is_some())?;
        if drag.is_some() {
            return Ok(Value::Null);
        }
        let hits=p.marks.iter().map(|(index,a)|{
            let kind=match a.kind{
                Outline::Box=>"box",Outline::Line=>"line",Outline::Loupe=>"ellipse",
                Outline::Spot if a.ellipse=>"ellipse",Outline::Spot=>"spot",
            };
            json!({"index":index,"rect":a.screen(p.pose,v.screen),"kind":kind,"stroke":a.stroke})
        }).collect::<Vec<_>>();
        Ok(json!({"lens":lens.is_some(),"selected":mark.map(|_|v.index),"marks":hits}))
    }
}
pub(crate) fn stage_view(
    state: &crate::Shared,
    view: View,
    clear: bool,
) -> Result<Value, String> {
    let h = state.clone();
    blocking(move || h.stage_edit(view, None, false, clear))
}
pub(crate) fn stage_move(
    state: &crate::Shared,
    view: View,
    drag: Drag,
    commit: bool,
) -> Result<Value, String> {
    let h = state.clone();
    blocking(move || h.stage_edit(view, Some(drag), commit, false))
}

pub(super) fn new_outline(
    m: &Model,
    pointer: &PointerTrack,
    time: f64,
    d: &super::mark::Draft,
    index: usize,
) -> Result<Option<Guides>, String> {
    let v = View {
        revision: 0,
        time,
        screen: d.screen,
        long_edge: d.long_edge,
        dark: d.dark,
        lane: 3,
        index,
        safe: false,
    };
    let p = project(m, pointer, v)?;
    let shape = p.marks.iter().find(|(i, _)| *i == index).map(|(_, a)| *a);
    v.guides(m, p.pose, None, shape)
}
#[cfg(test)]
mod tests;
