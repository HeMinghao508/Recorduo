//! Project-time shortcut sequence. All poses, repeats and exposure taps are
//! recomputed from the immutable snapshot, including after backward seeks.
mod island;
mod worker;
use std::sync::Arc;
pub(super) mod raster;
use mio_core::{cursor::Style, model::Model, preferences::Shortcuts};
use mio_gpu::{FrameSize, GpuCanvas, Rect};
use mio_pointer::PointerTrack;
use mio_skia::{Canvas, Font};
use raster::Raster;

#[derive(Debug)]
struct Chord {
    time: f64,
    run: usize,
    text: String,
    count: usize,
    began: f64,
    label: String,
}
struct Track {
    chords: Arc<Vec<Chord>>,
    cuts: Arc<Vec<f64>>,
    style: Shortcuts,
    font: Font,
}
pub(super) struct Keys {
    track: Track,
    raster: Raster,
    worker: Option<worker::Worker>,
}

fn unit(value: f64) -> f32 {
    value.clamp(0., 1.) as f32
}
fn smooth(value: f64) -> f32 {
    let x = unit(value);
    x * x * (3. - 2. * x)
}
struct Layout<'a> {
    position: &'a str,
    scale: f32,
    y: f32,
    width: f32,
    u: f32,
}
impl Track {
    fn prepare(model: &Model, source: &PointerTrack, style: Shortcuts) -> Result<Self, String> {
        let show_all = model.metadata["ShowAllKeys"] == true;
        let display = show_all && source.display_keys.as_ref().is_some_and(|v| !v.is_empty());
        let keys = source.displayed_keys(show_all);
        let clips = model.timeline.clips();
        let mut cuts = vec![0.];
        for i in 1..clips.len() {
            if (clips[i - 1].out - clips[i].input).abs() > 1e-6 {
                cuts.push(model.timeline.start_of(i as isize));
            }
        }
        let mut chords = Vec::<Chord>::new();
        let mut run = 0;
        let mut storage = 0usize;
        for (time, index, _) in model.timeline.events(keys, |k| k.time) {
            while run + 1 < cuts.len() && cuts[run + 1] <= time {
                run += 1;
            }
            let text = &keys[index].text;
            let prev = chords
                .last()
                .filter(|k| k.run == run && time - k.time <= style.hold as f64);
            let repeated = prev.filter(|k| k.text == *text);
            if !display && repeated.is_some_and(|k| time - k.time < 0.1) {
                continue;
            }
            let count = repeated.map_or(1, |k| k.count + 1);
            let began = prev.map_or(time, |k| k.began);
            let label = if count > 1 {
                format!("{text}  ×{count}")
            } else {
                text.clone()
            };
            storage += std::mem::size_of::<Chord>() + text.len() + label.len();
            if storage > 128 * 1024 * 1024 {
                return Err("快捷键展开超过本地缓存上限".into());
            }
            chords.push(Chord {
                time,
                run,
                text: text.clone(),
                count,
                began,
                label,
            });
        }
        let mut font = Font::bold()?;
        font.size(if style.animation == "island" {
            36.
        } else {
            50.
        });
        Ok(Self {
            chords: Arc::new(chords),
            cuts: Arc::new(cuts),
            style,
            font,
        })
    }
    fn layout(&self, size: FrameSize, safe_y: Option<f32>) -> Layout<'_> {
        let u = size.width().min(size.height()) as f32 / 1080.;
        let width = size.width() as f32 / u;
        let height = size.height() as f32 / u;
        let position = match self.style.position.as_str() {
            "auto" if self.style.animation == "island" => "top",
            "auto" => "left",
            other => other,
        };
        let scale = (width / 1920.).min(height / 900.) * self.style.size;
        let mut y = if position == "top" {
            94. * scale
        } else {
            height - 59. * scale
        };
        if position == "center" {
            y = y.min(safe_y.unwrap_or(height * 0.84));
        }
        Layout {
            position,
            y,
            width,
            scale,
            u,
        }
    }
    fn index(&self, time: f64) -> Option<usize> {
        self.chords
            .partition_point(|k| k.time <= time)
            .checked_sub(1)
    }
    fn active(&self, time: f64) -> Option<usize> {
        let i = self.index(time)?;
        let k = &self.chords[i];
        if time - k.time >= (self.style.hold + 1.) as f64
            || self.cuts.partition_point(|t| *t <= time) != k.run + 1
        {
            return None;
        }
        Some(i)
    }
    fn labels(&self, i: usize, time: f64, layout: &Layout<'_>) -> Vec<Label> {
        let plain = matches!(self.style.animation.as_str(), "fade" | "elastic");
        let slide = self.style.animation == "slide";
        let enter = if plain {
            0.14
        } else if slide {
            0.375
        } else {
            0.
        };
        let lifetime = enter + self.style.hold as f64 + if plain { 0.22 } else { 0.5 };
        let mut next = 0.;
        let mut result = Vec::with_capacity(4);
        for n in (i.saturating_sub(3)..=i).rev() {
            let key = &self.chords[n];
            let elapsed = time - key.time;
            if key.run != self.chords[i].run || elapsed >= lifetime {
                break;
            }
            let fade = if plain {
                0.
            } else {
                unit((elapsed - enter - self.style.hold as f64) / 0.5)
            };
            let mut alpha = if plain {
                smooth(elapsed / enter)
                    * (1. - smooth((elapsed - enter - self.style.hold as f64) / 0.22))
            } else {
                unit(elapsed / 0.07)
            };
            let mut sx = 1.;
            let travel = 1. - unit(elapsed / lifetime);
            let mut rise = if plain {
                0.
            } else {
                200. * (1. - travel * travel)
            };
            if slide {
                let t = 1. - unit(elapsed / 0.375);
                sx = 1. - 0.72 * t * t * t;
                rise -= 110. * t * t * t;
                alpha = smooth(alpha as f64);
            }
            alpha *= 1. - fade;
            if n < i {
                let age = time - self.chords[n + 1].time;
                if plain {
                    alpha *= 1. - smooth(age / enter);
                    if alpha <= 0.001 || n + 1 < i {
                        break;
                    }
                } else {
                    let gain = smooth(age / 0.13);
                    rise = rise * (1. - gain) + rise.max(next + 70.) * gain;
                }
            }
            next = rise;
            let margin = 38. * layout.scale;
            let text_width = self.font.width(&key.text).max(1.);
            let scale = layout
                .scale
                .min((layout.width - 2. * margin) / (text_width * 1.20));
            let half = text_width * scale * sx * 0.5;
            let x = match layout.position {
                "left" => margin + half,
                "right" => layout.width - margin - half,
                _ => layout.width * 0.5,
            };
            let y = layout.y + rise * scale * if layout.position == "top" { 1. } else { -1. };
            result.push(Label {
                n,
                alpha,
                fade,
                x,
                y,
                half,
                scale: sx * scale,
            });
        }
        result
    }

    fn text(
        &self,
        c: &mut Canvas<'_>,
        text: &str,
        baseline: f32,
        color: u8,
        opacity: f32,
        blur: f32,
    ) -> Result<(), String> {
        if opacity <= 0.001 {
            return Ok(());
        }
        c.paint(
            [color, color, color, (255. * opacity.clamp(0., 1.)) as u8],
            0.,
            if blur > 0.15 { blur } else { 0. },
        )?;
        c.text(text, &self.font, 0., baseline);
        Ok(())
    }
}

struct Label {
    n: usize,
    alpha: f32,
    fade: f32,
    x: f32,
    y: f32,
    half: f32,
    scale: f32,
}
impl Label {
    fn bounds(&self) -> Rect {
        // Include glyph overhang and the complete filtered mask (3 sigmas plus margins).
        let pad = (96. + (19. + 40. * self.fade) * 3.5) * self.scale;
        Rect {
            left: self.x - self.half - pad,
            top: self.y - pad,
            right: self.x + self.half + pad,
            bottom: self.y + pad,
        }
    }
}
impl Keys {
    pub fn new(model: &Model, source: Option<&PointerTrack>) -> Result<Option<Self>, String> {
        let Some(source) = source else {
            return Ok(None);
        };
        if !Style::from_model(model)?.show_keys
            || source
                .displayed_keys(model.metadata["ShowAllKeys"] == true)
                .is_empty()
        {
            return Ok(None);
        }
        let style = Shortcuts::from_model(model)?;
        if !style.valid() {
            return Err("快捷键样式无效".into());
        }
        Ok(Some(Self {
            track: Track::prepare(model, source, style)?,
            raster: Raster::default(),
            worker: None,
        }))
    }
    pub fn draw(
        &mut self,
        gpu: &mut GpuCanvas,
        time: f64,
        size: FrameSize,
        safe_y: Option<f32>,
        suppress_blur: bool,
        pending: Option<worker::Pending>,
    ) -> Result<(), String> {
        if let Some(result) = pending.and_then(worker::Pending::finish) {
            let (layer, pixels) = result?;
            self.raster.bytes = pixels;
            if let Some(layer) = layer {
                layer.submit(&mut self.raster, gpu)?;
            }
            return Ok(());
        }
        let track = &self.track;
        let Some(i) = track.active(time) else {
            return Ok(());
        };
        let layout = track.layout(size, safe_y);
        if track.style.animation == "island" {
            if let Some(layer) = track.island(
                &mut self.raster.bytes,
                i,
                time,
                size,
                &layout,
                suppress_blur,
            )? {
                layer.submit(&mut self.raster, gpu)?;
            }
            return Ok(());
        }
        let labels = track.labels(i, time, &layout);
        let Some(bounds) = labels.iter().map(Label::bounds).reduce(raster::union) else {
            return Ok(());
        };
        self.raster.monochrome(gpu, bounds, size, layout.u, |c| {
            for k in &labels {
                let restore = c.save();
                c.translate(k.x, k.y);
                c.scale(k.scale, k.scale);
                let text = &track.chords[k.n].text;
                track.text(c, text, 21., 0, k.alpha * 0.96, 19. + k.fade * 40.)?;
                track.text(c, text, 19., 0, k.alpha * 0.78, 3.2 + k.fade * 40.)?;
                track.text(c, text, 17., 255, k.alpha, 53. * k.fade)?;
                c.restore(restore);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
