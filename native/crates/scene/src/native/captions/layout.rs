use super::*;
use std::sync::Arc;
fn wrap(font: &Font, text: &str, max_width: f32) -> (Vec<String>, f32) {
    let mut lines = vec![];
    let mut width = 0f32;
    for paragraph in text.replace('\r', "").split('\n') {
        let mut rest = paragraph;
        if rest.is_empty() {
            lines.push(String::new());
        }
        while !rest.is_empty() {
            let mut count = font.break_text(rest, max_width).min(rest.len());
            count = rest.floor_char_boundary(count);
            if count == 0 {
                count = rest.chars().next().unwrap().len_utf8();
            }
            if count < rest.len() {
                let prefix = &rest[..count];
                if let Some(pos) = prefix.rfind(' ')
                    && prefix[..pos].encode_utf16().count() > prefix.encode_utf16().count() / 2
                {
                    count = pos;
                }
            }
            let line = rest[..count].trim_end();
            width = width.max(font.width(line));
            lines.push(line.to_owned());
            rest = rest[count..].trim_start();
        }
    }
    (lines, width)
}
#[derive(Debug, PartialEq)]
pub(in crate::native) struct Block {
    pub lines: Vec<String>,
    pub size: f32,
    pub width: f32,
    pub height: f32,
    pub step: f32,
    pub baseline: f32,
}
struct Cached {
    text: String,
    size: f32,
    width: i32,
    height: i32,
    block: Arc<Block>,
}
pub(in crate::native) struct Regular {
    font: Font,
    cache: Vec<Cached>,
    last: Option<(FrameSize, Vec<usize>, f32)>,
}
impl Regular {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            font: Font::bold()?,
            cache: vec![],
            last: None,
        })
    }
    fn layout(&mut self, text: &str, size: f32, width: i32, height: i32) -> Arc<Block> {
        if let Some(key) = self
            .cache
            .iter()
            .find(|k| k.size == size && k.width == width && k.height == height && k.text == text)
        {
            return key.block.clone();
        }
        self.font.size(size);
        let (lines, w) = wrap(&self.font, text, width as f32);
        let (ascent, descent) = self.font.ascent_descent();
        let line_height = descent - ascent;
        let step = line_height + size * 0.06;
        let h = line_height + (lines.len() - 1) as f32 * step;
        let fit = 1f32
            .min(height as f32 / h.max(1.))
            .min(width as f32 / w.max(1.));
        let block = Arc::new(Block {
            lines,
            size: size * fit,
            width: w * fit,
            height: h * fit,
            step: step * fit,
            baseline: -ascent * fit,
        });
        if self.cache.len() >= 24 {
            self.cache.clear();
        }
        self.cache.push(Cached {
            text: text.into(),
            size,
            width,
            height,
            block: block.clone(),
        });
        block
    }
    pub fn measure(
        &mut self,
        text: &str,
        size: f32,
        r: Rect,
        width: f32,
        height: f32,
    ) -> (Arc<Block>, Rect) {
        let block = self.layout(
            text,
            size.clamp(4., 320.),
            ((r.right - r.left) as i32).max(4),
            ((r.bottom - r.top) as i32).max(4),
        );
        let w = width.min(block.width + block.size * 1.15);
        let h = height.min(block.height + block.size * 0.48);
        let x = ((r.left + r.right) * 0.5).clamp(w * 0.5, width - w * 0.5);
        let y = ((r.top + r.bottom) * 0.5).clamp(h * 0.5, height - h * 0.5);
        (block, Rect::from_xywh(x - w * 0.5, y - h * 0.5, w, h))
    }
    fn paint(
        &mut self,
        c: &mut Canvas<'_>,
        style: &Look,
        block: &Block,
        r: Rect,
    ) -> Result<(), String> {
        if style.fill[3] > 0 {
            c.paint(style.fill, 0., 0.)?;
            c.contour(corners(r), block.size * 0.35, 0., false)?;
        }
        self.ink(c, block, r, style.ink, style.shadow)
    }
    pub fn ink(
        &mut self,
        c: &mut Canvas<'_>,
        block: &Block,
        r: Rect,
        mut ink: [u8; 4],
        shadow: u8,
    ) -> Result<(), String> {
        let x = (r.left + r.right) * 0.5;
        let y = (r.top + r.bottom) * 0.5;
        let mut baseline = y - block.height * 0.5 + block.baseline;
        self.font.size(block.size);
        ink[3] = 255;
        for line in &block.lines {
            if shadow > 0 {
                c.paint([0, 0, 0, shadow], 0., 0.)?;
                c.text(line, &self.font, x, baseline + block.size * 0.046);
            }
            c.paint(ink, 0., 0.)?;
            c.text(line, &self.font, x, baseline);
            baseline += block.step;
        }
        Ok(())
    }
    pub(super) fn draw(
        &mut self,
        gpu: &mut GpuCanvas,
        raster: &mut Raster,
        style: &Look,
        model: &Model,
        visible: &[usize],
        v: View,
    ) -> Result<f32, String> {
        let mut hotkey = v.h * 0.84;
        if visible.is_empty() {
            return Ok(hotkey);
        }
        if let Some((size, indices, prior)) = &self.last
            && *size == v.size
            && indices == visible
        {
            raster.repeat(gpu)?;
            return Ok(*prior);
        }
        self.last = None;
        let bounds = Rect::from_xywh(v.w * 0.065, v.h * (style.y - 0.375), v.w * 0.87, v.h * 0.75);
        let mut items = Vec::new();
        for &i in visible {
            let line = model.visual[1][i].detail["Text"].as_str().unwrap_or("");
            if line.trim().is_empty() {
                continue;
            }
            let (block, r) = self.measure(line, style.size, bounds, v.w, v.h);
            hotkey = safe(hotkey, r, 92.);
            items.push((block, r));
        }
        let region = items
            .iter()
            .map(|(block, r)| inflate(*r, block.size, block.size))
            .reduce(union);
        if let Some(area) = region {
            raster.rounded(gpu, area, v.size, v.u, |c| {
                for (block, r) in &items {
                    self.paint(c, style, block, *r)?;
                }
                Ok(())
            })?;
            self.last = Some((v.size, visible.to_vec(), hotkey));
        }
        Ok(hotkey)
    }
}
