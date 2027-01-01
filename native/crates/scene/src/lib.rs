//! Project-time evaluation shared by preview and export workers.
pub mod layers;
use layers::LayerIndex;
use mio_core::{
    camera::{Camera, PointerTrack, Pose, Rect, Settings},
    model::Model,
};
use mio_gpu::{CameraPose, ExposurePlan, FrameSize};
use std::sync::Arc;

pub struct Scene {
    model: Arc<Model>,
    camera: Arc<Camera>,
    blur: f32,
    captions: LayerIndex,
    marks: LayerIndex,
}
pub struct Frame<'a> {
    pub clip: usize,
    pub source_time: f64,
    pub pose: Pose,
    pub exposure: Option<ExposurePlan>,
    pub captions: &'a [usize],
    pub marks: &'a [usize],
}
impl Scene {
    pub fn compile(model: Arc<Model>, pointer: &PointerTrack) -> Result<Self, String> {
        let camera = Camera::from_model(&model, pointer)?;
        let blur = Settings::from_model(&model)?.blur;
        Ok(Self {
            camera: Arc::new(camera),
            model,
            blur,
            captions: LayerIndex::default(),
            marks: LayerIndex::default(),
        })
    }
    pub fn model(&self) -> &Arc<Model> {
        &self.model
    }
    pub fn at(&mut self, time: f64, size: FrameSize) -> Result<Frame<'_>, String> {
        self.evaluate(time, size, self.blur)
    }
    /// Override blur only at the calling boundary (paused preview or diagnostics).
    pub fn evaluate(&mut self, time: f64, size: FrameSize, blur: f32) -> Result<Frame<'_>, String> {
        if !time.is_finite() {
            return Err("无效的成片时间".into());
        }
        let (clip, source_time) = self.model.timeline.locate(time);
        let frame = Rect::frame_from_model(&self.model, size.width() as u32, size.height() as u32)?;
        let pose = self.camera.at(time, frame);
        let exposure = ExposurePlan::camera(size, time, blur, |t| {
            let p = if t == time {
                pose
            } else {
                self.camera.at(t, frame)
            };
            CameraPose {
                scale: p.scale,
                offset: p.offset,
            }
        })
        .map_err(|e| e.to_string())?;
        let captions = self.captions.visible(&self.model.visual[1], time);
        let marks = self.marks.visible(&self.model.visual[2], time);
        Ok(Frame {
            clip,
            source_time,
            pose,
            exposure,
            captions,
            marks,
        })
    }
}

pub mod native;
pub use native::NativeRenderer;
pub mod optics;
pub use mio_skia::set_home as configure_native_assets;
