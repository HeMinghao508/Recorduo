use mio_core::{
    camera::*,
    model::{Cue, Model},
};
use std::sync::Arc;
pub struct Automatic {
    track: PointerTrack,
    pub full: Arc<mio_pointer::PointerTrack>,
}
impl Automatic {
    pub fn read(model: &Model) -> Result<Self, String> {
        let doc = &model.metadata;
        mio_pointer::validate_library(doc)?;
        let full = mio_player::pointer(model)?;
        let track = mio_player::camera_input(&full);
        Rect::crop_from_model(model)?;
        Settings::from_model(model)?;
        Ok(Self { track, full })
    }
    fn typing_focus(&self, model: &Model, lens: ZoomClip) -> Result<Option<Point>, String> {
        Ok(Input::from_model(model, &self.track)?.first_typing(lens.start, lens.end))
    }

    pub fn can_follow(&self, model: &Model, lens: ZoomClip) -> Result<bool, String> {
        Ok(!self.track.samples.is_empty() || self.typing_focus(model, lens)?.is_some())
    }

    // New lenses and the inspector must agree on the start position, even
    // after cuts or speed changes. Reuse the loaded sidecar projection.
    pub fn frame_lens(
        &self,
        model: &Model,
        mut lens: ZoomClip,
        auto: bool,
    ) -> Result<ZoomClip, String> {
        let has_pointer = !self.track.samples.is_empty();
        let pointer = if auto && has_pointer {
            mio_core::cursor::EditedPointer::from_model(model, &self.track)?
                .visible_position(lens.start)
                .map(|(p, _)| p)
        } else {
            None
        };
        let focus = if auto && pointer.is_none() {
            self.typing_focus(model, lens)?
        } else {
            pointer
        };
        lens.follow = auto && (has_pointer || focus.is_some());
        [lens.x, lens.y] = match focus {
            Some(point) => point,
            None => {
                let crop = Rect::crop_from_model(model)?;
                [
                    (crop.left + crop.right) * 0.5,
                    (crop.top + crop.bottom) * 0.5,
                ]
            }
        };
        Ok(lens)
    }

    pub fn available(&self, model: &Model) -> bool {
        model.visual[0].is_empty()
            && Input::from_model(model, &self.track).is_ok_and(|i| i.can_suggest())
    }
    pub fn suggest(&self, model: &Model) -> Result<Model, String> {
        if !model.visual[0].is_empty() {
            return Err("镜头轨已有内容".into());
        }
        let input = Input::from_model(model, &self.track)?;
        let mut result = model.clone();
        let mut cues = Vec::new();
        for z in input.suggest(Settings::from_model(model)?) {
            let mut value = serde_json::to_value(z).map_err(|e| e.to_string())?;
            value.as_object_mut().unwrap().remove("Start");
            value.as_object_mut().unwrap().remove("End");
            cues.push(Cue {
                start: z.start,
                end: z.end,
                detail: Arc::new(value),
            });
        }
        if cues.is_empty() {
            return Err("没有保留的点击或输入轨迹".into());
        }
        result.visual[0] = cues.into();
        Ok(result)
    }
}
