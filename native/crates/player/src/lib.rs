mod child;
pub mod pacing;
mod compat;
mod decoder;
mod hardware;
mod planar;
pub use child::Stop;
pub use compat::{Bridge, Spec};
pub use decoder::{Decoder, Grid, preview_time};
use mio_core::model::Model;
use std::sync::Arc;
pub type Result<T> = std::result::Result<T, String>;
pub fn aspect(m: &Model) -> f64 {
    m.metadata["Scene"]["Aspect"]
        .as_f64()
        .filter(|n| *n > 0.)
        .unwrap_or(m.width as f64 / m.height as f64)
}
pub fn preview_size(m: &Model, long: u32) -> (u32, u32) {
    let ratio = aspect(m);
    mio_core::clock::output_size(
        ratio,
        (long as f64 * ratio.min(1. / ratio))
            .round_ties_even()
            .max(2.) as u32,
    )
}
pub fn camera_input(p: &mio_pointer::PointerTrack) -> mio_core::camera::PointerTrack {
    use mio_core::camera::*;
    PointerTrack {
        samples: p
            .samples
            .iter()
            .map(|s| Sample {
                time: s.time,
                x: s.x,
                y: s.y,
                shape: match s.shape.as_ref() {
                    "text" => Shape::Text,
                    "hidden" => Shape::Hidden,
                    _ => Shape::Other,
                },
                down: s.down,
            })
            .collect(),
        clicks: p
            .clicks
            .iter()
            .map(|c| Click {
                time: c.time,
                x: c.x,
                y: c.y,
                button: c.button,
            })
            .collect(),
        taps: p.taps.clone(),
        typing: p.typing.as_ref().map(|points| {
            points
                .iter()
                .map(|t| TypingPoint {
                    time: t.time,
                    x: t.x,
                    y: t.y,
                })
                .collect()
        }),
        keys: p.keys.iter().map(|k| Key { time: k.time }).collect(),
    }
}
pub fn pointer(m: &Model) -> Result<Arc<mio_pointer::PointerTrack>> {
    let Some(file) = m.metadata["PointerPath"].as_str() else {
        return Ok(Arc::default());
    };
    mio_pointer::load(std::path::Path::new(file), m.source_duration).map(Arc::new)
}
mod pipeline;
pub mod present;
#[cfg(test)]
mod tests;
pub use pipeline::{Engine, Output};

pub mod webcam;
