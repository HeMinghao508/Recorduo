//! StageEditing.BeginCanvas, DragCanvas and AddMark. Draft geometry stays
//! in unzoomed scene coordinates and only a release can enter history.
use super::{Cue, Host, Model};
use mio_core::{
    camera::{Camera, Pose, Rect},
    cursor::EditedPointer,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub kind: String,
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub screen: [f64; 2],
    pub long_edge: u32,
    pub shift: bool,
    #[serde(default)]
    pub dark: bool,
    pub text: String,
    #[serde(default)]
    pub size: Option<[f32; 2]>,
}

// Both inputs are normalized f32 stage coordinates. Test displacement before
// undoing the camera transform and tolerate one rounding step at the boundary.
// Creation, tool-size memory and edits must agree on exactly three DIPs.
pub(super) fn dragged(from: [f64; 2], to: [f64; 2], screen: [f64; 2]) -> bool {
    (0..2).any(|i| (to[i] - from[i]).abs() > 3. / screen[i] + f32::EPSILON as f64)
}
impl Draft {
    fn dragged(&self) -> bool {
        dragged(self.from.map(f64::from), self.to.map(f64::from), self.screen)
    }
}

fn gesture(d: &Draft, pose: Pose, aspect: f64) -> ([f32; 2], [f32; 2], [bool; 2]) {
    let a = pose.to_scene(d.from);
    let b = pose.to_scene(d.to);
    let mut dx = b[0] as f64 - a[0] as f64;
    let mut dy = b[1] as f64 - a[1] as f64;
    if !d.dragged() {
        return (
            a,
            d.size.unwrap_or([0.25 / pose.scale, 0.18 / pose.scale]),
            [false; 2],
        );
    }
    let constrained = d.shift && matches!(d.kind.as_str(), "rect" | "dashed" | "ellipse" | "blur");
    if constrained {
        let x = a[0] as f64;
        let y = a[1] as f64;
        let room_x = if dx < 0. { x } else { 1. - x };
        let room_y = if dy < 0. { y } else { 1. - y };
        let side = (dx.abs() * aspect)
            .max(dy.abs())
            .min(room_x * aspect)
            .min(room_y);
        dx = (side / aspect).copysign(dx);
        dy = side.copysign(dy);
    }
    let minimum = if constrained || matches!(d.kind.as_str(), "line" | "arrow") {
        1e-6
    } else {
        0.008
    };
    (
        [
            (a[0] as f64 + dx / 2.) as f32,
            (a[1] as f64 + dy / 2.) as f32,
        ],
        [
            (dx.abs() as f32).max(minimum),
            (dy.abs() as f32).max(minimum),
        ],
        [dx < 0., dy > 0.],
    )
}

fn cue(
    m: &Model,
    pointer: &mio_pointer::PointerTrack,
    time: f64,
    d: &Draft,
    preview: bool,
) -> Result<Cue, String> {
    let kind = d.kind.as_str();
    let styled = matches!(
        kind,
        "text" | "arrow" | "line" | "rect" | "ellipse" | "dashed"
    );
    if !(styled || matches!(kind, "blur" | "spotlight" | "loupe"))
        || !time.is_finite()
        || !(160..=4096).contains(&d.long_edge)
        || d.from.iter().chain(&d.to).any(|x| !(0.0..=1.).contains(x))
        || d.screen.iter().any(|x| !(1.0..=65536.).contains(x))
        || d.size
            .is_some_and(|[w, h]| !(1e-6..=1.).contains(&w) || !(1e-6..=20.).contains(&h))
        || d.text.len() > 262144
    {
        return Err("标注参数无效".into());
    }
    let duration = m.timeline.duration();
    let start = time.clamp(0., (duration - 0.3).max(0.));
    let stage = time.clamp(0., (duration - 0.0001).max(0.));
    let (w, h) = mio_player::preview_size(m, d.long_edge);
    let aspect = mio_player::aspect(m);
    let input = mio_player::camera_input(pointer);
    let camera = Camera::from_model(m, &input)?;
    let frame = Rect::frame_from_model(m, w, h)?;
    let pose = camera.at(stage, frame);
    let (mut center, mut size, reverse) = gesture(d, pose, aspect);
    let mut detail = mio_core::preferences::drawing::fresh(kind);
    if kind == "text" {
        detail["Text"] = json!(d.text)
    }
    detail["Animate"] = json!(!preview);
    detail["ReverseX"] = json!(reverse[0]);
    detail["ReverseY"] = json!(reverse[1]);
    if kind == "spotlight" || kind == "loupe" {
        center = pose.to_scene([0.5, 0.5]);
        if kind == "spotlight" {
            let width = 0.25 / pose.scale;
            size = [width, (width * aspect as f32).min(1.)];
            detail["Spot"] = json!({"Shape":"circle","Follow":!input.samples.is_empty(),"Darkness":0.7,"Feather":0.22,"Speed":1});
        } else {
            let crop = pose.crop;
            if let Some((p, _)) = EditedPointer::from_model(m, &input)?.visible_position(stage)
                && crop.contains(p)
            {
                let point = [
                    frame.left + (p[0] - crop.left) / crop.width() * frame.width(),
                    frame.top + (p[1] - crop.top) / crop.height() * frame.height(),
                ];
                if Rect::default().contains(pose.to_screen(point)) {
                    center = point
                }
            }
            let width = 0.8 * (1. / aspect as f32).min(1.) / pose.scale;
            size = [width, width * aspect as f32];
            detail["Loupe"] = json!({"Follow":false,"Zoom":2,"Refraction":0.72,"Shadow":0.48});
        }
    }
    if center.iter().any(|x| !x.is_finite()) || size.iter().any(|s| !s.is_finite() || *s <= 0.) {
        return Err("标注尺寸无效".into());
    }
    detail["X"] = json!(center[0].clamp(0., 1.));
    detail["Y"] = json!(center[1].clamp(0., 1.));
    detail["Width"] = json!(size[0].min(1.));
    detail["Height"] = json!(size[1].min(20.));
    Ok(Cue {
        start,
        end: (start + 3.).min(duration),
        detail: Arc::new(detail),
    })
}

impl Host {
    pub(super) fn stage_mark(
        &self,
        revision: u64,
        time: f64,
        draft: Option<Draft>,
        preview: bool,
    ) -> Result<Value, String> {
        // Do not hold the editor lock while building camera/pointer indexes.
        let (project, pointer) = {
            let guard = self.editor.lock().map_err(|_| "工程忙")?;
            let ed = guard
                .as_ref()
                .filter(|ed| ed.revision == revision)
                .ok_or("标注已过期")?;
            (ed.history.current().clone(), ed.automatic.full.clone())
        };
        let Some(d) = draft else {
            if !preview {
                return Err("缺少标注参数".into());
            }
            self.preview.draft(revision, project)?;
            return Ok(Value::Null);
        };
        let mut mark = cue(&project, &pointer, time, &d, preview)?;
        let resized = d.dragged();
        let defaults = self.tool_defaults(&d.kind)?;
        let detail = Arc::make_mut(&mut mark.detail);
        mio_core::preferences::drawing::reuse(
            detail,
            &defaults,
            resized,
            !pointer.samples.is_empty(),
            mio_player::aspect(&project),
        );
        if preview {
            detail["Animate"] = json!(false);
        }
        let mut next = (*project).clone();
        let mut items = next.visual[2].to_vec();
        let index = items.len();
        let dimensions = json!([mark.detail["Width"], mark.detail["Height"]]);
        items.push(mark);
        next.visual[2] = items.into();
        if preview {
            let guides = super::stage::new_outline(&next, &pointer, time, &d, index)?;
            self.preview
                .stage(revision, Arc::new(next), Some((time, d.long_edge)), guides,true)?;
            return Ok(Value::Null);
        }
        let mut guard = self.editor.lock().map_err(|_| "工程忙")?;
        let ed = guard
            .as_mut()
            .filter(|ed| ed.revision == revision)
            .ok_or("标注已过期")?;
        if resized {
            self.remember_mark(
                &next.visual[2][index].detail,
                true,
                !pointer.samples.is_empty(),
            )?
        }
        ed.commit(next);
        self.stop_frame();
        let mut response = ed.session();
        response["selection"] = json!([{"lane":3,"index":index}]);
        response["size"] = dimensions;
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(kind: &str) -> Draft {
        Draft {
            kind: kind.to_owned(),
            from: [0.5, 0.5],
            to: [0.5, 0.5],
            screen: [1600., 1000.],
            long_edge: 1280,
            shift: false,
            dark: true,
            text: "添加文字".into(),
            size: None,
        }
    }
    #[test]
    fn three_dips_survive_fractional_scale_zoom_and_tool_memory() {
        let mut d = sample("rect");
        d.size=Some([0.32,0.17]);
        let pose = Pose { scale: 3.17, offset: [-1.2,-1.07], frame: Rect::default(), crop: Rect::default(), webcam_progress: 0. };
        for width in [640., 966.4, 1024., 1600., 3840.] {
            d.screen = [width, width * 0.625];
            for axis in 0..2 {
                for signed in [-3.25,-3.,-2.9,2.9,3.,3.25] {
                    d.to=d.from;
                    d.to[axis] += (signed/d.screen[axis]) as f32;
                    let moved=signed.abs()>3.;
                    assert_eq!(d.dragged(),moved);
                    assert_eq!(gesture(&d,pose,1.6).1!=d.size.unwrap(),moved);
                }
            }
        }
    }
    #[test]
    fn drawing_shift_corners_and_thresholds() {
        let pose = Pose {
            scale: 2.,
            offset: [-0.5, -0.5],
            frame: Rect::default(),
            crop: Rect::default(),
            webcam_progress: 0.,
        };
        let mut d = sample("rect");
        d.to = [0.501, 0.501];
        assert_eq!(
            gesture(&d, pose, 1.6),
            ([0.5, 0.5], [0.125, 0.09], [false, false])
        );
        d.to = [0.5, 0.55];
        assert_eq!(gesture(&d, pose, 1.6).1[0], 0.008);
        d.kind = "arrow".into();
        assert_eq!(gesture(&d, pose, 1.6).1[0], 1e-6);
        d.shift = true;
        for kind in ["rect", "dashed", "ellipse", "blur"] {
            d.kind = kind.into();
            for x in [0.1, 0.9] {
                for y in [0.25, 0.75] {
                    d.to = [x, y];
                    let (center, [w, h], rev) = gesture(&d, pose, 1.6);
                    assert!((w * 1.6 - h).abs() < 1e-6);
                    assert!(((center[0] - 0.5).abs() * 2. - w).abs() < 1e-6);
                    assert!(((center[1] - 0.5).abs() * 2. - h).abs() < 1e-6);
                    assert_eq!(rev, [x < 0.5, y > 0.5]);
                }
            }
        }
    }
    #[test]
    fn draws_all_tools_with_original_defaults_and_undo() {
        let host = super::super::tests::fixture();
        let (model, pointer) = {
            let guard = host.editor.lock().unwrap();
            let ed = guard.as_ref().unwrap();
            (ed.history.current().clone(), ed.automatic.full.clone())
        };
        let duration = model.timeline.duration();
        assert!(cue(&model, &pointer, 0., &sample("unknown"), false).is_err());
        for kind in [
            "text",
            "arrow",
            "line",
            "rect",
            "ellipse",
            "dashed",
            "blur",
            "spotlight",
            "loupe",
        ] {
            let d = sample(kind);
            let temp = cue(&model, &pointer, 0., &d, true).unwrap();
            assert_eq!(temp.start, 0.);
            assert_eq!(temp.end, 3.);
            assert_eq!(temp.detail["Animate"], false);
            let fresh = cue(&model, &pointer, duration, &d, false).unwrap();
            assert_eq!(fresh.start, duration - 0.3);
            assert_eq!(fresh.end, duration);
            assert_eq!(fresh.detail["Animate"], true);
            if kind == "text" {
                assert_eq!(fresh.detail["Text"], "添加文字");
                assert_eq!(fresh.detail["Size"], 56);
            }
            if kind == "loupe" {
                assert_eq!(fresh.detail["Loupe"]["Follow"], false);
                assert_eq!(fresh.detail["Loupe"]["Zoom"], 2);
            }
            if kind == "spotlight" {
                assert_eq!(fresh.detail["Spot"]["Follow"], !pointer.samples.is_empty());
            }
            let mut m = (*model).clone();
            m.visual[2] = Arc::from([fresh]);
            Model::parse(m.to_document()).unwrap();
        }
        let result = host
            .stage_mark(1, 1., Some(sample("arrow")), false)
            .unwrap();
        assert_eq!(result["selection"][0]["index"], model.visual[2].len());
        assert_eq!(result["revision"], 2);
        assert!(
            host.stage_mark(1, 1., Some(sample("arrow")), false)
                .is_err()
        );
        let mut guard = host.editor.lock().unwrap();
        let ed = guard.as_mut().unwrap();
        ed.edit("undo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(&model, ed.history.current()));
    }
}
