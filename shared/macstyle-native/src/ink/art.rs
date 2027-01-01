//! Native vector symbols, rasterized at the requested DPI and cached by target.
use super::*;
/// Optional 24-unit stroke artwork for named icons and explicit control
/// symbols. Text layouts, including private-use characters, stay untouched.
pub struct IconSet {
    pub path: fn(&str) -> Option<&'static str>,
    pub glyph: fn(char) -> Option<&'static str>,
}
mod dashed;
#[cfg(test)]
mod tests;
#[derive(Default)]
pub(super) struct Artwork {
    pages: HashMap<(&'static str, u32, u32, u32, u32), ID2D1Bitmap>,
    bytes: usize,
}
macro_rules! vector_symbols {
    ($($symbol:literal => $path:literal,)*) => {
        /// Names accepted by [Ink::icon]. The dashed border has a DPI-specific path.
        pub const ICONS: &[&str] = &[$($symbol,)* "dashed"];

        fn shape(id: &str) -> &'static str {
            match id {
                $($symbol => $path,)*
                _ => "",
            }
        }
    };
}

vector_symbols! {
        "fast"=>"M1 3 L6 8 1 13 M8 3 L13 8 8 13",
        "smooth"=>"M1 13 C11 13 5 3 15 3 M1 10 V13 H4 M12 3 H15 V6",
        "responsive"=>"M1 9 H4 L6 3 10 14 12 7 H15",
        "crop"=>"M6 2V16Q6 18 8 18H22M2 6H16Q18 6 18 8V22M14 10L21 3",
        "hotspot"=>"M4 12a8 8 0 1 0 16 0 8 8 0 1 0-16 0M12 1v7M12 16v7M1 12h7M16 12h7",
        "timelinePointer"=>"M3,2.2 L3.7,8.1 5.1,6.5 6.65,9 7.9,8.25 6.4,5.8 8.7,5.45 Z",
        "railPointer"=>"M2 2 L15 8 L9 9 L7 15 Z",
        "cursor"=>"M4 3L19 13L13 14L17 21L13 23L9 15L4 19Z",
        "presets"=>"M4 3h6v6H4zM14 3h6v6h-6zM4 13h6v6H4zM17 12v9M12.5 16.5h9",
        "webcamIcon"=>"M5 6H13Q15 6 15 8V16Q15 18 13 18H5Q3 18 3 16V8Q3 6 5 6Z M15 10L21 7V17L15 14",
        "speech"=>"M9 5A3 3 0 0 1 15 5V12A3 3 0 0 1 9 12Z M5 11A7 7 0 0 0 19 11 M12 18V22M9 22H15",
        "micIcon"=>"M9 5A3 3 0 0 1 15 5V12A3 3 0 0 1 9 12Z M5 11A7 7 0 0 0 19 11 M12 18V22M9 22H15",
        "timerIcon"=>"M12 3A9 9 0 1 0 21 12A9 9 0 0 0 12 3 M12 7V12L16 14",
        "keysIcon"=>"M2 5H22V19H2Z M6 9h.2M10 9h.2M14 9h.2M18 9h.2M6 12h.2M10 12h.2M14 12h.2M18 12h.2M9 15h6",
        "searchShelf"=>"M10 3a7 7 0 1 0 .01 0 M15 15l6 6",
        "itemMenu"=>"M5 12h.2 M12 12h.2 M19 12h.2",
        "home"=>"M3 10L12 3L21 10V21H15V15H9V21H3Z",
        "play"=>"M6 4L19 12L6 20Z",
        "pause"=>"M6 4H10V20H6ZM14 4H18V20H14Z",
        "export"=>"M12 15V2M7 7L12 2L17 7 M5 10H3V21H21V10H19",
        "mute"=>"M3 9H7L12 4V20L7 15H3ZM16 9L22 15M22 9L16 15",
        "quiet"=>"M3 9H7L12 4V20L7 15H3ZM16 8Q20 12 16 16",
        "soundLow"=>"M3 9H7L12 4V20L7 15H3ZM16 8Q20 12 16 16",
        "soundOn"=>"M3 9H7L12 4V20L7 15H3ZM16 8Q20 12 16 16M19 5Q26 12 19 19",
        "folder"=>"M2.5 18V6a2 2 0 0 1 2-2H10l2 2h7.5a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2ZM3 10h18",
        "demo"=>"M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2Z M10 8l6 4-6 4Z",
        "undo"=>"M4 4v6h6 M4 10Q10 1 17 6a7 7 0 0 1-5 13",
        "restartTake"=>"M13 1.5L9 5.5L13 9.5M9.5 5.5H12A8 8 0 1 1 4 13.5",
        "redo"=>"M20 4v6h-6 M20 10Q14 1 7 6a7 7 0 0 0 5 13",
        "save"=>"M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h12l4 4v4M7 3v6h9V3M8 21v-7h4 M13 21l1-4 6-6 3 3-6 6Z",
        "panel"=>"M4 4h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2V6q0-2 2-2Z M15 4v16M7 8h4M7 12h4",
        "scene"=>"M3 4h18v16H3z M4 17l6-6 4 4 3-3 4 4 M18 8a2 2 0 1 1-4 0 2 2 0 1 1 4 0",
        "clip"=>"M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4",
        "layers"=>"M2 8 12 3 22 8 12 13Z M2 12l10 5 10-5M2 16l10 5 10-5",
        "snap"=>"M4 3h5v10a3 3 0 0 0 6 0V3h5v10a8 8 0 1 1-16 0ZM4 8h5m6 0h5",
        "suggest"=>"M5 5h12v14H3V5h2ZM17 10l5-3v10l-5-3ZM10 8l1.2 3 3 1-3 1-1.2 3-1.2-3-3-1 3-1Z",
        "prefs"=>"M3 7h3m5 0h10M3 17h10m5 0h3M11 7a2.5 2.5 0 1 0-5 0 2.5 2.5 0 1 0 5 0ZM18 17a2.5 2.5 0 1 0-5 0 2.5 2.5 0 1 0 5 0Z",
        "split"=>"M4 3 16 16 M20 3 8 16 M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM21 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z",
        "duplicate"=>"M5 15H4V4h11v1M9 9h11v11H9Z",
        "delete"=>"M3 6h18M9 5V3h6v2M5 6l1 15h12l1-15M10 10v7M14 10v7",
        "trimLeft"=>"M12 3v18M3 8h6v8H3m13-8h5v8h-5",
        "trimRight"=>"M12 3v18M8 8H3v8h5m13-8h-6v8h6",
        "first"=>"M5 5v14M18 5 8 12l10 7z",
        "last"=>"M19 5v14M6 5l10 7-10 7z",
        "prev"=>"M15 5l-7 7 7 7",
        "next"=>"M9 5l7 7-7 7",
        "minus"=>"M16.5 9.5a7 7 0 1 1-14 0 7 7 0 1 1 14 0ZM15 15l6 6M6.5 9.5h6",
        "addLayer"=>"M4 12h16M12 4v16",
        "plus"=>"M16.5 9.5a7 7 0 1 1-14 0 7 7 0 1 1 14 0ZM15 15l6 6M6.5 9.5h6M9.5 6.5v6",
        "fit"=>"M8 4H3v5M16 4h5v5M8 20H3v-5M16 20h5v-5M7 8h10v8H7Z",
        "close"=>"M6 6l12 12M6 18 18 6",
        "doc"=>"M5 3h9l5 5v13H5ZM14 3v5h5M9 13h6M9 17h4",
        "pen"=>"M3 21l4-1 14-14-3-3L4 17zM14 7l3 3",
        "caption"=>"M4 5h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7q0-2 2-2ZM6 11h4m3 0h5M6 15h8",
        "sound"=>"M8 17V6l12-3v11M8 17a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM20 14a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z",
        "arrow"=>"M2 14 L14 2 M5 2 H14 V11",
        "line"=>"M2 14 L14 2",
        "rect"=>"M4 2 H13 Q15 2 15 4 V12 Q15 14 13 14 H4 Q2 14 2 12 V4 Q2 2 4 2 Z",
        "ellipse"=>"M1 8 A7 7 0 1 0 15 8 A7 7 0 1 0 1 8 Z",
        "text"=>"M4 8V4h16v4m-8-4v16m-4 0h8",
        "blur"=>"M2 5 V2 H5 M11 2 H14 V5 M14 11 V14 H11 M5 14 H2 V11 M4 9 L9 4 M7 12 L12 7",
        "spotlight"=>"M1 8 A7 7 0 1 0 15 8 A7 7 0 1 0 1 8 Z M4 8 A4 4 0 0 1 8 4 M7 8 A1 1 0 1 0 9 8 A1 1 0 1 0 7 8 Z",
        "loupe"=>"M12 6.6 A5.4 5.4 0 1 1 1.2 6.6 A5.4 5.4 0 1 1 12 6.6 Z M10.5 10.5 L15 15 M3.7 6.4 A3.1 3.1 0 0 1 6.5 3.7",
        "time"=>"M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 6v6l4 2",
        "contact"=>"M3 10a7 7 0 1 0 14 0a7 7 0 1 0-14 0ZM9 7a2 2 0 1 1 3 2L10 11M10 14h.2 M18 8Q24 13 20 18L21 22L16 20Q12 21 9 18",
}
// Kit.ToolIcon uses uniform stretch within the stroke inset. The remaining
// Controls artwork uses a fixed 24-unit view box with built-in margins.
fn raster(id: &str, w: u32, h: u32, c: u32, d: f32) -> std::result::Result<Vec<u8>, String> {
    render(id, w, h, c, d, None)
}
fn render(id: &str, w: u32, h: u32, c: u32, d: f32, custom: Option<&str>) -> std::result::Result<Vec<u8>, String> {
    let mut pixels = vec![0; (w * h * 4) as usize];
    let mut canvas = macstyle_skia::Canvas::new(&mut pixels, w as _, h as _)?;
    let rgba = [c as u8, (c >> 8) as u8, (c >> 16) as u8, 255];
    if let Some(svg) = custom {
        let scale = w.min(h) as f32 / 24.;
        let pen = (1.72 * scale).clamp(1.15 * d, 1.4 * d);
        canvas.scale(scale, scale);
        canvas.round_pen();
        canvas.paint(rgba, pen / scale, 0.)?;
        canvas.path(&macstyle_skia::Contour::svg(svg)?);
        drop(canvas);
        return Ok(pixels);
    }
    let bounds = match id {
        "rect" | "dashed" => Some([2., 2., 13., 12.]),
        "line" | "arrow" | "blur" => Some([2., 2., 12., 12.]),
        "railPointer" => Some([2., 2., 13., 13.]),
        "fast" => Some([1., 3., 12., 10.]),
        "smooth" => Some([1., 3., 14., 10.]),
        "responsive" => Some([1., 3., 14., 11.]),
        "loupe" => Some([1.2, 1.2, 13.8, 13.8]),
        "ellipse" | "spotlight" => Some([1., 1., 14., 14.]),
        _ => None,
    };
    let stroke = 1.35 * d;
    let scale = if let Some([l, t, bw, bh]) = bounds {
        let s = ((w as f32 - stroke) / bw)
            .min((h as f32 - stroke) / bh)
            .max(0.01);
        canvas.translate(
            (w as f32 - bw * s) * 0.5 - l * s,
            (h as f32 - bh * s) * 0.5 - t * s,
        );
        s
    } else if id == "timelinePointer" {
        w as f32 / 11.
    } else {
        w as f32 / 24.
    };
    canvas.scale(scale, scale);
    let path = if id == "dashed" {
        macstyle_skia::Contour::svg(&dashed::outline((2. * stroke / scale).max(0.1)))?
    } else {
        canvas.round_pen();
        macstyle_skia::Contour::svg(shape(id))?
    };
    canvas.paint(
        rgba,
        if matches!(id, "timelinePointer" | "railPointer") {
            0.
        } else {
            stroke / scale
        },
        0.,
    )?;
    canvas.path(&path);
    drop(canvas);
    Ok(pixels)
}
impl Ink {
    pub fn with_icons(mut self, icons: &'static IconSet) -> Self {
        self.icons = Some(icons);
        self.art = RefCell::default();
        self
    }
    pub fn symbol(&self, code: char, area: R, size: f32, color: u32, alpha: f32) {
        self.symbol_scaled(code, area, size, 1., color, alpha);
    }
    pub fn symbol_scaled(&self, code: char, area: R, size: f32, scale: f32, color: u32, alpha: f32) {
        if let Some(id) = self.icons.and_then(|set| (set.glyph)(code)) {
            let side = (size * 1.18).min(area.2 + 1.).min(area.3);
            self.icon_scaled(id, area, side, scale, color, alpha);
        } else {
            let _ = self.text(code.encode_utf8(&mut [0; 4]), area, size, false, 1, color, alpha);
        }
    }
    pub fn icon(&self, id: &'static str, area: R, side: f32, c: u32, a: f32) {
        self.icon_scaled(id, area, side, 1., c, a);
    }
    pub fn icon_scaled(&self, id: &'static str, area: R, side: f32, scale: f32, c: u32, a: f32) {
        if a <= 0. || side <= 0. || scale <= 0. { return; }
        let _ = self.sprite(id, area.center(side, side), scale, c, a);
    }
    pub fn button_fill(&self, r: R, c: u32, a: f32) {
        self.rect(r, c, a, 6.)
    }
    fn sprite(&self, id: &'static str, r: R, scale: f32, c: u32, a: f32) -> std::result::Result<(), String> {
        let mut dpi = 96.;
        unsafe {
            self.rt.GetDpi(&mut dpi, &mut 0.);
        }
        let d = dpi / 96.;
        let (w, h) = (
            (r.2 * d).round().max(1.) as u32,
            (r.3 * d).round().max(1.) as u32,
        );
        if w > 2048 || h > 512 {
            return Err("invalid widget size".into());
        }
        // Equal rounded pixel extents can require different DIP strokes.
        let key = (id, w, h, c, d.to_bits());
        let mut atlas = self.art.borrow_mut();
        if !atlas.pages.contains_key(&key) {
            let pixels = match self.icons.and_then(|set| (set.path)(id)) {
                Some(path) => render(id, w, h, c, d, Some(path))?,
                None => raster(id, w, h, c, d)?,
            };
            let bitmap = unsafe {
                self.rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    Some(pixels.as_ptr().cast()),
                    w * 4,
                    &D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.,
                        dpiY: 96.,
                    },
                )
            }
            .map_err(|e| e.to_string())?;
            if atlas.bytes + pixels.len() > 4 * 1024 * 1024 || atlas.pages.len() >= 160 {
                atlas.pages.clear();
                atlas.bytes = 0;
            }
            atlas.pages.insert(key, bitmap);
            atlas.bytes += pixels.len();
        }
        // Snap only the resting sprite. Interpolate around that fixed center
        // without rounding animated edges or adding frames to the atlas.
        let base = R(
            (r.0 * d).round() / d,
            (r.1 * d).round() / d,
            w as f32 / d,
            h as f32 / d,
        );
        let dst = base.center(base.2 * scale, base.3 * scale);
        unsafe {
            self.rt.DrawBitmap(
                &atlas.pages[&key],
                Some(&rect(dst)),
                a,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        Ok(())
    }
}
