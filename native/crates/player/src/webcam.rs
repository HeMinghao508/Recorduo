//! Decode a camera inset on the main source clock. No inset audio is opened.
use super::{Decoder, Grid, Model, Result, Spec, Stop};
use mio_core::model::webcam::Mode;
use mio_media::Codecs;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[path = "still.rs"]
mod still;

/// Validate an actual first frame before attaching a replacement to history.
/// Returns the PascalCase WebcamReplacement used in the original document.
pub fn inspect(
    model: Arc<Model>,
    codecs: &Codecs,
    path: &Path,
    image: bool,
    stop: &Stop,
) -> Result<Value> {
    stop.check()?;
    let _resolved = still::local(path)?;
    let (duration, fps) = if image {
        still::read(path, 160, true, stop, stop)?;
        (0., 0.)
    } else {
        let info = codecs.probe_cancellable(path, &stop.media())?;
        if info.width == 0
            || info.height == 0
            || info.duration <= 0.
            || !info.duration.is_finite()
            || !(1.0..=240.).contains(&info.fps)
        {
            return Err("没有可解码的摄像头视频".into());
        }
        let grid = Grid::new(720, 720, 160, info.fps, info.duration, false, true)?;
        let mut decoder = Decoder::open(model, codecs.clone(), grid, 0, stop.clone(), path.into())?;
        decoder.frame(0., false)?;
        (info.duration, info.fps)
    };
    stop.check()?;
    Ok(json!({"Path":path,"Duration":duration,"Fps":fps}))
}

#[derive(Clone, PartialEq)]
struct Key {
    original: Option<PathBuf>,
    duration: f64,
    replacement: Option<(PathBuf, f64, f64)>,
    preserve_aspect: bool,
}
impl Key {
    fn from(m: &Model) -> Result<Option<Self>> {
        let v = &m.metadata["Webcam"];
        if v.is_null() || v["Visible"] == false {
            return Ok(None);
        }
        let original = v["Path"].as_str().map(PathBuf::from);
        let r = &v["Replacement"];
        let replacement = if r.is_null() {
            None
        } else {
            Some((
                PathBuf::from(r["Path"].as_str().ok_or("缺少替换素材路径")?),
                r["Duration"].as_f64().unwrap_or(0.),
                r["Fps"].as_f64().unwrap_or(0.),
            ))
        };
        Ok(Some(Self {
            original,
            duration: v["Duration"].as_f64().ok_or("缺少摄像头时长")?,
            preserve_aspect: m.timeline.has_clip_webcam(),
            replacement,
        }))
    }
    fn image(&self) -> Option<&Path> {
        self.replacement
            .as_ref()
            .filter(|(_, d, _)| *d == 0.)
            .map(|(path, _, _)| path.as_path())
    }
}
/// Bound both axes for portrait and landscape material. Never upscale a small source.
fn fit(width: u32, height: u32, limit: u32) -> (u32, u32) {
    let scale = (limit as f64 / width.max(height) as f64).min(1.);
    let axis = |n: u32| (n as f64 * scale).round_ties_even().max(1.) as u32;
    (axis(width), axis(height))
}

fn needs_camera(m: &Model, t: f64) -> bool {
    let timeline = &m.timeline;
    if !timeline.has_clip_webcam() {
        return true;
    }
    let screen_only = |i| {
        timeline
            .clip_webcam(i)
            .is_some_and(|s| s.layout == Mode::Screen)
    };
    let (i, _) = timeline.locate(t);
    if !screen_only(i) {
        return true;
    }
    // Keep both sides of a transition available, including on random seeks.
    const HANDLE: f64 = 0.5;
    (i > 0 && t - timeline.start_of(i as isize) <= HANDLE && !screen_only(i - 1))
        || (i + 1 < timeline.clips().len()
            && timeline.start_of(i as isize + 1) - t <= HANDLE
            && !screen_only(i + 1))
}

enum Loaded {
    Image((u32, u32), Arc<Vec<u8>>),
    Video(Box<Decoder>),
}
pub struct WebcamSource {
    model: Arc<Model>,
    codecs: Codecs,
    limit: u32,
    frame_limit: u32,
    output: u32,
    stop: Stop,
    key: Option<Key>,
    loaded: Option<Loaded>,
    dimensions: (u32, u32),
}
impl WebcamSource {
    pub(super) fn for_output(
        model: Arc<Model>,
        codecs: Codecs,
        spec: Spec,
        stop: Stop,
    ) -> Result<Self> {
        let mut source = Self::new(model, codecs, spec.camera_edge, spec.fps, stop)?;
        source.frame_limit = spec.width.max(spec.height);
        Ok(source)
    }
    pub fn new(
        model: Arc<Model>,
        codecs: Codecs,
        max_width: u32,
        output_fps: u32,
        stop: Stop,
    ) -> Result<Self> {
        if !(1..=16384).contains(&max_width) {
            return Err("摄像头尺寸无效".into());
        }
        let key = Key::from(&model)?;
        Ok(Self {
            model,
            codecs,
            limit: max_width,
            frame_limit: max_width,
            output: output_fps,
            stop,
            key,
            loaded: None,
            dimensions: (0, 0),
        })
    }
    pub fn update(&mut self, model: Arc<Model>) -> Result<()> {
        if Arc::ptr_eq(&self.model.metadata, &model.metadata)
            && std::ptr::eq(self.model.timeline.clips(), model.timeline.clips())
            && self.model.timeline.has_clip_webcam() == model.timeline.has_clip_webcam()
        {
            self.model = model;
            return Ok(());
        }
        let key = Key::from(&model)?;
        let changed = self.key != key
            || (key.as_ref().is_some_and(|k| k.image().is_none())
                && !std::ptr::eq(self.model.timeline.clips(), model.timeline.clips()));
        if changed || key.is_none() {
            self.loaded = None;
            self.dimensions = (0, 0);
        }
        self.key = key;
        self.model = model;
        Ok(())
    }
    /// Square edge for callers displaying the legacy inset.
    pub fn edge(&self) -> u32 {
        self.dimensions.0
    }
    pub fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }
    pub fn frame(&mut self, t: f64, playing: bool) -> Result<Option<Arc<Vec<u8>>>> {
        self.frame_cancellable(t, playing, &Stop::default())
    }
    pub fn frame_cancellable(
        &mut self,
        t: f64,
        playing: bool,
        request: &Stop,
    ) -> Result<Option<Arc<Vec<u8>>>> {
        self.stop.check()?;
        request.check()?;
        let Some(key) = self.key.as_ref() else {
            return Ok(None);
        };
        if !t.is_finite() {
            return Err("无效的成片时间".into());
        }
        if !needs_camera(&self.model, t) {
            self.dimensions = (0, 0);
            return Ok(None);
        }
        if self.loaded.is_none() {
            let limit = if key.preserve_aspect {
                self.frame_limit
            } else {
                self.limit
            };
            self.loaded = Some(if let Some(photo) = key.image() {
                let (size, pixels) =
                    still::read(photo, limit, !key.preserve_aspect, &self.stop, request)?;
                Loaded::Image(size, Arc::new(pixels))
            } else {
                let (path, fps, duration, repeat) = if let Some((path, d, fps)) = &key.replacement {
                    (path, *fps, *d, true)
                } else {
                    (
                        key.original.as_ref().ok_or("缺少摄像头视频")?,
                        30.,
                        key.duration,
                        false,
                    )
                };
                let grid = if key.preserve_aspect {
                    let info = self.codecs.probe_cancellable(path, &self.stop.media())?;
                    request.check()?;
                    if info.width == 0 || info.height == 0 {
                        return Err("无效的摄像头视频尺寸".into());
                    }
                    let (w, h) = fit(info.width, info.height, limit);
                    let mut grid = Grid::new(w, h, limit, fps, duration, false, false)?;
                    grid.downscale = w < info.width || h < info.height;
                    grid.repeat = repeat;
                    grid
                } else {
                    // Legacy overlays always display the centre square, including
                    // new widescreen recordings. Only replacement videos loop.
                    let mut grid = Grid::new(720, 720, limit, fps, duration, false, true)?;
                    grid.repeat = repeat;
                    grid
                };
                let decoder = Decoder::open(
                    self.model.clone(),
                    self.codecs.clone(),
                    grid,
                    self.output,
                    self.stop.clone(),
                    path.clone(),
                )?;
                Loaded::Video(Box::new(decoder))
            });
        }
        match self.loaded.as_mut().unwrap() {
            Loaded::Image(size, image) => {
                self.dimensions = *size;
                Ok(Some(image.clone()))
            }
            Loaded::Video(video) => {
                let pixels = video.frame_cancellable(t, playing, request)?;
                let grid = video.grid();
                self.dimensions = (grid.width, grid.height);
                Ok(Some(pixels))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mio_core::{clock::Clip, model::webcam::ClipWebcam};

    #[test]
    fn clip_webcam_preserves_video_aspect_and_loop_clock() {
        assert_eq!(fit(3840, 2160, 1920), (1920, 1080));
        assert_eq!(fit(1080, 1920, 960), (540, 960));
        assert_eq!(fit(320, 180, 1280), (320, 180));
        let mut grid = Grid::new(320, 180, 320, 30., 1., false, false).unwrap();
        let clip = Clip {
            input: 0.,
            out: 4.,
            speed: 1.,
        };
        assert_eq!(grid.index(clip, 2.5), 29);
        grid.repeat = true;
        assert_eq!(grid.index(clip, 2.5) % grid.total, 15);
        assert_eq!(grid.index(clip, 4.) % grid.total, 29);
    }

    #[test]
    fn clip_webcam_skips_screen_interiors_and_keeps_transitions() {
        let m = Model::parse(json!({
            "Source":"s.mp4","Width":1920,"Height":1080,"Fps":30,"SourceDuration":6,
            "Clips":[{"In":0,"Out":2},{"In":2,"Out":4},{"In":4,"Out":6}]
        }))
        .unwrap()
        .with_webcam_replacement(
            Some(json!({"Path":"clip.mp4","Duration":1,"Fps":30})),
            false,
        )
        .unwrap();
        let screen = Some(ClipWebcam {
            layout: Mode::Screen,
            ..Default::default()
        });
        let cut = m.with_clip_webcam(1, screen).unwrap();
        assert!(!Key::from(&m).unwrap().unwrap().preserve_aspect);
        assert!(Key::from(&cut).unwrap().unwrap().preserve_aspect);
        for t in [0., 2., 2.5, 3.5, 4., 5.] {
            assert!(needs_camera(&cut, t));
        }
        assert!(!needs_camera(&cut, 3.));
        let ends = m
            .with_clip_webcam(0, screen)
            .unwrap()
            .with_clip_webcam(2, screen)
            .unwrap();
        assert!(!needs_camera(&ends, 0.) && !needs_camera(&ends, 6.));
        assert!(needs_camera(&ends, 1.9) && needs_camera(&ends, 4.1));
    }
}
