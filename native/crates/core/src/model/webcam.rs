//! Flat on disk, typed immutable view when rendering. Only inspected media
//! descriptions enter the edit operation. File IO belongs to the player.
use super::{Model, validation};
use crate::preferences::Placement;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Overlay,
    Fullscreen,
    Split,
    Screen,
}

/// A clip may override the composition without replacing the shared camera media.
/// The project-level placement keys remain available when the override is removed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ClipWebcam {
    pub layout: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
    pub split_ratio: f64,
    pub left: bool,
    pub margin: f32,
    pub roundness: f32,
}
impl Default for ClipWebcam {
    fn default() -> Self {
        Self {
            layout: Mode::Overlay,
            placement: None,
            split_ratio: 0.28,
            left: false,
            margin: 30.,
            roundness: 0.34,
        }
    }
}
impl ClipWebcam {
    pub fn overlay(self) -> Placement {
        self.placement.unwrap_or(Placement {
            x: 1.,
            y: 1.,
            size: 0.4,
        })
    }
    /// Clip overlays stay fixed during zoom. Used by both painting and hit testing.
    pub fn overlay_layout(self, width: f32, height: f32) -> Layout {
        let short = width.min(height);
        Layout::new(
            width,
            height,
            short * self.overlay().size,
            short * self.margin / 1080.,
        )
    }
    pub(crate) fn validate(self) -> Result<(), String> {
        if !(0.2..=0.5).contains(&self.split_ratio) {
            return Err("无效的摄像头分屏比例".into());
        }
        if !(0.0..=160.0).contains(&self.margin) || !(0.0..=1.0).contains(&self.roundness) {
            return Err("无效的摄像头边距或圆角".into());
        }
        if let Some(p) = self.placement
            && (!(0.0..=1.0).contains(&p.x)
                || !(0.0..=1.0).contains(&p.y)
                || !(0.15..=0.65).contains(&p.size))
        {
            return Err("无效的片段摄像头位置或大小".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Key {
    #[serde(default)]
    pub time: f64,
    pub placement: Placement,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Outline {
    pub enabled: bool,
    pub color: String,
    pub width: f32,
    pub opacity: f32,
}
impl Default for Outline {
    fn default() -> Self {
        Self {
            enabled: false,
            color: "#67676B".into(),
            width: 1.5,
            opacity: 1.,
        }
    }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Track {
    pub visible: bool,
    pub keys: Vec<Key>,
    pub margin: f32,
    pub roundness: f32,
    pub outline: Option<Outline>,
    pub mirror: bool,
    pub physical_shadow: bool,
    pub avoid_cursor: bool,
    pub shrink: f32,
    pub blur: f32,
    pub light_angle: f32,
    pub softness: f32,
    pub shadow: f32,
    pub fixed: Option<Placement>,
    pub size: Option<f32>,
}
impl Default for Track {
    fn default() -> Self {
        Self {
            visible: true,
            keys: vec![Key {
                time: 0.,
                placement: Placement::default(),
            }],
            margin: 60.,
            roundness: 0.34,
            outline: None,
            mirror: false,
            physical_shadow: true,
            avoid_cursor: false,
            shrink: 0.2,
            blur: 1.,
            light_angle: 325.,
            softness: 1.,
            shadow: 0.5,
            fixed: None,
            size: None,
        }
    }
}
impl Track {
    pub fn style(value: &Value) -> Result<Self, String> {
        validation::webcam_style(value)?;
        Self::deserialize(value).map_err(|e| e.to_string())
    }
    pub fn read(m: &Model) -> Result<Option<Self>, String> {
        let data = &m.metadata["Webcam"];
        if data.is_null() {
            return Ok(None);
        }
        validation::webcam(data)?;
        Self::deserialize(data).map(Some).map_err(|e| e.to_string())
    }
    pub fn at(&self, t: f64) -> Placement {
        let mut p = self.fixed.unwrap_or_else(|| {
            let n = self.keys.partition_point(|x| x.time <= t);
            let Some(a) = self.keys.get(n.saturating_sub(1)) else {
                return Placement::default();
            };
            let mut place = a.placement;
            if n > 0
                && let Some(b) = self.keys.get(n)
            {
                let u = ((t - a.time) / (b.time - a.time)) as f32;
                let lerp = |a: f32, b: f32| a * (1. - u) + b * u;
                place.x = lerp(place.x, b.placement.x);
                place.y = lerp(place.y, b.placement.y);
                place.size = lerp(place.size, b.placement.size);
            }
            place
        });
        if let Some(size) = self.size {
            p.size = size
        }
        p
    }
    pub fn layout(&self, width: f32, height: f32, p: Placement, progress: f32) -> Layout {
        let short = width.min(height);
        let side = short * p.size * (1. - self.shrink * progress);
        let u = progress * (self.shrink / 0.2).min(1.);
        let margin = short * (self.margin * (1. - u) + self.margin * (32. / 60.) * u) / 1080.;
        Layout::new(width, height, side, margin)
    }
}
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub side: f32,
    pub margin: f32,
    pub travel: [f32; 2],
}
impl Layout {
    fn new(width: f32, height: f32, side: f32, margin: f32) -> Self {
        Self {
            side,
            margin,
            travel: [width - side - 2. * margin, height - side - 2. * margin],
        }
    }
    pub fn bounds(self, p: Placement) -> [f32; 4] {
        let x = self.margin + self.travel[0] * p.x;
        let y = self.margin + self.travel[1] * p.y;
        [x, y, x + self.side, y + self.side]
    }
    pub fn place(self, left: f32, top: f32, size: f32) -> Placement {
        Placement {
            x: ((left - self.margin) / self.travel[0]).clamp(0., 1.),
            y: ((top - self.margin) / self.travel[1]).clamp(0., 1.),
            size,
        }
    }
}
pub fn import_style(no_padding: bool) -> Value {
    json!({"Fixed":Placement::default(),"Size":0.3,"Margin":35.,"Roundness":if no_padding{0.45}else{1.},
        "Outline":{"Enabled":true,"Color":"#FFFFFF","Width":1.,"Opacity":0.1},
        "Mirror":false,"AvoidCursor":true,"Shrink":0.3,"Blur":2.,"PhysicalShadow":true,
        "LightAngle":325.,"Softness":1.,"Shadow":0.5})
}
impl Model {
    /// Editing, hit testing and compositing share the effective layout. Keep
    /// the original descriptor on the timeline for lossless legacy round trips.
    pub fn clip_webcam(&self, index: usize) -> Option<ClipWebcam> {
        self.timeline.clip_webcam(index).map(|mut camera| {
            if camera.layout == Mode::Split {
                camera.layout = Mode::Overlay;
            }
            camera
        })
    }
    /// Passing None restores the project-level camera, including animated placement.
    pub fn with_clip_webcam(
        &self,
        index: usize,
        style: Option<ClipWebcam>,
    ) -> Result<Self, String> {
        let mut next = self.clone();
        next.timeline.set_clip_webcam(index, style)?;
        Ok(next)
    }

    pub fn with_webcam_style(&self, style: &Value, automatic: bool) -> Result<Self, String> {
        validation::webcam_style(style)?;
        let mut next = self.clone();
        let d = Arc::make_mut(&mut next.metadata);
        if d["Webcam"].is_null() {
            d["PendingWebcamStyle"] = style.clone()
        } else {
            let old = &d["Webcam"];
            let mut updated = style.clone();
            for k in ["Path", "Duration", "Keys", "Replacement", "Visible"] {
                if let Some(v) = old.get(k) {
                    updated[k] = v.clone()
                }
            }
            if automatic {
                for k in ["Fixed", "Size"] {
                    updated[k] = old[k].clone()
                }
            }
            validation::webcam(&updated)?;
            d["Webcam"] = updated;
        }
        Ok(next)
    }
    pub fn with_webcam_replacement(
        &self,
        media: Option<Value>,
        has_pointer: bool,
    ) -> Result<Self, String> {
        let mut next = self.clone();
        let d = Arc::make_mut(&mut next.metadata);
        if let Some(media) = media {
            if d["Webcam"].is_null() {
                let mut v = if d["PendingWebcamStyle"].is_null() {
                    json!({"AvoidCursor":has_pointer})
                } else {
                    d["PendingWebcamStyle"].clone()
                };
                v["Path"] = Value::Null;
                v["Duration"] = self.source_duration.into();
                v["Keys"] = json!([{"Time":0.,"Placement":Placement::default()}]);
                d["Webcam"] = v;
            }
            d["Webcam"]["Replacement"] = media;
            d["Webcam"]["Visible"] = true.into();
            d.as_object_mut().unwrap().remove("PendingWebcamStyle");
        } else if d["Webcam"]["Path"].is_null() {
            d["Webcam"] = Value::Null
        } else {
            d["Webcam"]["Replacement"] = Value::Null
        }
        if !d["Webcam"].is_null() {
            validation::webcam(&d["Webcam"])?
        }
        Ok(next)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> Model {
        Model::parse(json!({"Source":"test.mp4","Width":1920,"Height":1080,"SourceDuration":4.,"Fps":60.,"Clips":[{"In":0.,"Out":4.}]})).unwrap()
    }
    #[test]
    fn clip_webcam_fixed_overlay_shares_the_drag_coordinates() {
        let style = ClipWebcam::default();
        let placement = style.overlay();
        let layout = style.overlay_layout(1920., 1080.);
        let [x, y, right, bottom] = layout.bounds(placement);
        assert_eq!([x, y, right, bottom], [1458., 618., 1890., 1050.]);
        assert_eq!(layout.place(x, y, placement.size), placement);
    }
    #[test]
    fn clip_webcam_roundtrip_history_and_inheritance() {
        use crate::history::History;
        let old = base()
            .with_webcam_replacement(
                Some(json!({"Path":"cam.png","Duration":0.,"Fps":0.})),
                false,
            )
            .unwrap()
            .split(2.)
            .unwrap();
        let camera = ClipWebcam {
            layout: Mode::Split,
            placement: Some(Placement {
                x: 0.25,
                y: 0.5,
                size: 0.4,
            }),
            left: true,
            split_ratio: 0.45,
            margin: 50.,
            roundness: 0.8,
        };
        let edited = old.with_clip_webcam(0, Some(camera)).unwrap();
        assert!(std::ptr::eq(old.timeline.clips(), edited.timeline.clips()));
        assert!(Arc::ptr_eq(&old.metadata, &edited.metadata));
        assert!(!old.timeline.has_clip_webcam());
        let doc = edited.to_document();
        assert_eq!(doc["Clips"][0]["Webcam"]["Layout"], "Split");
        assert!(doc["Clips"][1].get("Webcam").is_none());
        let reopened = Model::decode(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(reopened.timeline.clip_webcam(0), Some(camera));
        assert_eq!(
            reopened.clip_webcam(reopened.timeline.locate(1.99).0),
            Some(ClipWebcam { layout: Mode::Overlay, ..camera })
        );
        assert_eq!(reopened.to_document()["Clips"][0]["Webcam"], doc["Clips"][0]["Webcam"]);
        assert_eq!(reopened.clip_webcam(reopened.timeline.locate(2.).0), None);
        assert_eq!(reopened.with_clip_webcam(0, None).unwrap(), old);
        let mut history = History::new(old.clone());
        assert!(history.commit(edited, None, std::time::Duration::ZERO));
        history.undo();
        assert_eq!(history.current().as_ref(), &old);
        history.redo();
        assert_eq!(history.current().as_ref(), &reopened);
    }
    #[test]
    fn clip_webcam_follows_video_edits_even_for_identical_source_ranges() {
        let mode = |layout| {
            Some(ClipWebcam {
                layout,
                ..Default::default()
            })
        };
        let first = base().with_clip_webcam(0, mode(Mode::Overlay)).unwrap();
        let halves = first.split(2.).unwrap();
        assert_eq!(halves.clip_webcam(1), mode(Mode::Overlay));
        let halves = halves.with_clip_webcam(1, mode(Mode::Screen)).unwrap();
        let copies = halves
            .duplicate(0)
            .unwrap()
            .with_clip_webcam(0, mode(Mode::Fullscreen))
            .unwrap();
        assert_eq!(copies.clip_webcam(1), mode(Mode::Overlay));
        let moved = copies.reorder(&[2], 0).unwrap();
        assert_eq!(moved.clip_webcam(1), mode(Mode::Fullscreen));
        let trimmed = moved
            .delete(&[1])
            .unwrap()
            .trim(1, false, -0.25)
            .unwrap()
            .speed(0, 2.)
            .unwrap();
        let (cut, _) = trimmed.remove_ranges(&[(1.25, 1.5)], 0.).unwrap();
        assert_eq!(cut.timeline.clips().len(), 3);
        assert_eq!(cut.clip_webcam(0), mode(Mode::Screen));
        assert_eq!(cut.clip_webcam(1), mode(Mode::Overlay));
        assert_eq!(cut.clip_webcam(2), mode(Mode::Overlay));
    }
    #[test]
    fn clip_webcam_rejects_invalid_fields_before_edit_and_on_load() {
        let m = base();
        assert!(m.with_clip_webcam(1, None).is_err());
        let invalid = ClipWebcam {
            split_ratio: f64::NAN,
            ..Default::default()
        };
        assert!(m.with_clip_webcam(0, Some(invalid)).is_err());
        for style in [
            json!({"Layout":"Typo"}),
            json!({"SplitRatio":0.51}),
            json!({"Margin":-1}),
            json!({"Roundness":1.1}),
            json!({"Placement":{"X":1.2,"Size":0.2}}),
            json!({"Placement":{"Size":0.08}}),
        ] {
            let mut doc = m.to_document();
            doc["Clips"][0]["Webcam"] = style;
            assert!(Model::parse(doc).is_err());
        }
    }
    #[test]
    fn camera_replacement_is_non_destructive() {
        let m = base();
        let image = json!({"Path":"square.png","Duration":0.,"Fps":0.});
        let video = json!({"Path":"square.mp4","Duration":1.,"Fps":240.});
        let m1 = m
            .with_webcam_replacement(Some(image.clone()), true)
            .unwrap();
        let t = Track::read(&m1).unwrap().unwrap();
        assert!(t.avoid_cursor && t.visible && t.physical_shadow && !t.mirror);
        assert_eq!(
            (
                t.margin,
                t.roundness,
                t.shrink,
                t.blur,
                t.light_angle,
                t.softness,
                t.shadow
            ),
            (60., 0.34, 0.2, 1., 325., 1., 0.5)
        );
        assert!(m.metadata["Webcam"].is_null());
        let gone = m1.with_webcam_replacement(None, true).unwrap();
        assert!(Track::read(&gone).unwrap().is_none());
        let mut doc = m1.to_document();
        doc["Webcam"]["Path"] = "original.mp4".into();
        doc["Webcam"]["Keys"] = json!([{"Time":0.,"Placement":{"X":0.,"Y":1.,"Size":0.36}},{"Time":2.,"Placement":{"X":1.,"Y":0.,"Size":0.54}}]);
        doc["Webcam"]["Visible"] = false.into();
        let old = Model::parse(doc).unwrap();
        let next = old.with_webcam_replacement(Some(video), false).unwrap();
        let cleared = next.with_webcam_replacement(None, false).unwrap();
        assert_eq!(
            cleared.metadata["Webcam"]["Keys"],
            old.metadata["Webcam"]["Keys"]
        );
        assert_eq!(cleared.metadata["Webcam"]["Path"], "original.mp4");
        let t = Track::read(&cleared).unwrap().unwrap();
        assert!(t.visible);
        assert_eq!(
            (t.at(-2.).x, t.at(1.).x, t.at(1.).y, t.at(12.).x),
            (0., 0.5, 0.5, 1.)
        );
        let auto = old.with_webcam_style(&import_style(true), true).unwrap();
        let a = Track::read(&auto).unwrap().unwrap();
        assert_eq!((a.roundness, a.at(1.).x), (0.45, 0.5));
        let set = old.with_webcam_style(&import_style(false), false).unwrap();
        let b = Track::read(&set).unwrap().unwrap();
        assert_eq!((b.at(2.).x, b.at(2.).y, b.at(2.).size), (0., 1., 0.3));
        let pending = m
            .with_webcam_style(&import_style(false), true)
            .unwrap()
            .with_webcam_replacement(Some(image), false)
            .unwrap();
        assert!(pending.metadata["PendingWebcamStyle"].is_null());
        assert_eq!(Track::read(&pending).unwrap().unwrap().at(1.).size, 0.3);
        assert!(
            m.with_webcam_replacement(
                Some(json!({"Path":"broken","Duration":0.,"Fps":240.})),
                true
            )
            .is_err()
        );
    }
    #[test]
    fn normalized_free_travel() {
        for shrink in [0., 0.1, 0.2, 0.8] {
            for progress in [0., 0.25, 0.5, 0.9, 1.] {
                for (w, h) in [(360., 640.), (1920., 1080.), (2160., 3840.)] {
                    for x in [0., 0.5, 1.] {
                        for y in [0., 0.5, 1.] {
                            let p = Placement { x, y, size: 0.35 };
                            let t = Track {
                                shrink,
                                ..Default::default()
                            };
                            let layout = t.layout(w, h, p, progress);
                            let [l, u, r, b] = layout.bounds(p);
                            let q = layout.place(l, u, p.size);
                            assert!((q.x - x).abs() <= 1e-6 && (q.y - y).abs() <= 1e-6);
                            if shrink == 0. {
                                assert_eq!(layout.side, w.min(h) * p.size);
                                assert!((layout.margin - w.min(h) / 18.).abs() < 1e-4)
                            }
                            if x == 0.5 {
                                assert!((l + r - w).abs() < 0.001)
                            }
                            if y == 0.5 {
                                assert!((u + b - h).abs() < 0.001)
                            }
                        }
                    }
                }
            }
        }
    }
}
