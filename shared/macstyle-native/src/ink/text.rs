//! Native panel labels use the original English family first and explicitly
//! select the CJK family for Han runs. DWrite still handles other scripts.
use super::*;
use std::sync::OnceLock;
use windows::core::HSTRING;

const LATIN: &[&str] = &[
    "Segoe UI Variable Text",
    "Segoe UI Variable",
    "Segoe UI",
    "Arial",
];
const HAN: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "DengXian",
    "Noto Sans CJK SC",
    "SimSun",
];

const ICON_FAMILIES: [&str; 2] = ["Segoe Fluent Icons", "Segoe MDL2 Assets"];
// Restrict font overrides to the timeline and shell controls. Preserve other
// private-use text in captions and filenames, as well as complete emoji runs.
const CONTROL_ICONS: &[char] = &[
    '\u{e8b2}', '\u{e8a3}', '\u{e7f0}', '\u{e70f}', '\u{e8d6}', '\u{e767}', '\u{e993}', '\u{e89f}',
    '\u{e720}', '\u{e74f}', '\u{e70e}', '\u{e70d}', '\u{e710}', '\u{e721}', '\u{e962}', '\u{ec49}',
    '\u{e923}', '\u{e922}', '\u{e921}', '\u{e8bb}', '\u{e713}', '\u{e8e5}', '\u{e7a7}', '\u{e7a6}',
    '\u{e91b}', '\u{e72b}', '\u{e7a8}', '\u{e8b7}', '\u{e74e}', '\u{e792}', '\u{e8a5}', '\u{e735}',
    '\u{e898}', '\u{e8b9}', '\u{e71b}', '\u{e945}', '\u{e8c8}', '\u{e74d}', '\u{e8c6}', '\u{e768}',
    '\u{e769}', '\u{e892}', '\u{e893}', '\u{e71f}', '\u{e9a6}', '\u{e71a}', '\u{e76f}', '\u{ea3a}',
    '\u{e765}', '\u{e774}', '\u{e823}', '\u{e787}', '\u{e7ba}', '\u{e76c}', '\u{e8f2}', '\u{e714}',
    '\u{e916}', '\u{e718}', '\u{e712}', '\u{e72c}', '\u{e790}', '\u{eb9f}',
];

struct Families {
    icons: Vec<(char, HSTRING)>,
    latin: HSTRING,
    han: Option<HSTRING>,
}

fn installed(fonts: &IDWriteFontCollection, names: &[&str], sample: char) -> Option<HSTRING> {
    names.iter().find_map(|&name| unsafe {
        let name = HSTRING::from(name);
        let mut index = 0;
        let mut exists = Default::default();
        fonts.FindFamilyName(&name, &mut index, &mut exists).ok()?;
        if !exists.as_bool() {
            return None;
        }
        let font = fonts
            .GetFontFamily(index)
            .ok()?
            .GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )
            .ok()?;
        font.HasCharacter(sample as u32)
            .ok()?
            .as_bool()
            .then_some(name)
    })
}

// Only immutable names are shared. No font collection, device or layouts
// survive a renderer rebuild through this lookup.
fn families(write: &IDWriteFactory) -> &'static Families {
    static NAMES: OnceLock<Families> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut system = None;
        let _ = unsafe { write.GetSystemFontCollection(&mut system, false) };
        Families {
            icons: CONTROL_ICONS
                .iter()
                .filter_map(|&symbol| {
                    Some((symbol, installed(system.as_ref()?, &ICON_FAMILIES, symbol)?))
                })
                .collect(),
            latin: system
                .as_ref()
                .and_then(|fonts| installed(fonts, LATIN, 'A'))
                .unwrap_or_else(|| HSTRING::from("Segoe UI")),
            han: system
                .as_ref()
                .and_then(|fonts| installed(fonts, HAN, '中')),
        }
    })
}

fn chinese(c: char) -> bool {
    matches!(c as u32,
        0x2e80..=0x2fdf | 0x3000..=0x303f | 0x3100..=0x312f | 0x31a0..=0x31ef |
        0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0xfe30..=0xfe4f |
        0xff01..=0xff60 | 0x20000..=0x2fa1f | 0x30000..=0x323af)
}

fn apply_han(layout: &IDWriteTextLayout, family: Option<&HSTRING>, s: &str) -> Result<()> {
    if s.is_ascii() {
        return Ok(());
    }
    let mut start = None;
    let mut unit = 0;
    for c in s.chars().chain(std::iter::once('\0')) {
        // DWrite ranges count UTF-16 code units. Keep ideographic variation
        // selectors with their base, without disturbing emoji sequences.
        if chinese(c) {
            start.get_or_insert(unit);
        } else if !matches!(c as u32,0xfe00..=0xfe0f|0xe0100..=0xe01ef)
            && let Some(first) = start.take()
        {
            let range = DWRITE_TEXT_RANGE {
                startPosition: first,
                length: unit - first,
            };
            unsafe {
                layout.SetLocaleName(w!("zh-CN"), range)?;
                if let Some(name) = family {
                    layout.SetFontFamilyName(name, range)?
                }
            }
        }
        unit += c.len_utf16() as u32;
    }
    Ok(())
}

pub(super) fn snap(r: R, dx: f32, dy: f32) -> R {
    let axis = |a: f32, b: f32, dpi: f32| {
        let d = if dpi > 0. { dpi / 96. } else { 1. };
        let start = (a * d).round();
        (start / d, ((b * d).round() - start) / d)
    };
    let (x, w) = axis(r.0, r.right(), dx);
    let (y, h) = axis(r.1, r.bottom(), dy);
    R(x, y, w, h)
}

pub(super) fn layout(
    ink: &Ink,
    s: &str,
    r: R,
    px: u32,
    bold: bool,
    align: u8,
) -> Result<IDWriteTextLayout> {
    let names = families(&ink.write);
    let mut formats = ink.formats.borrow_mut();
    unsafe {
        if formats.len() >= 64 && !formats.contains_key(&(px, bold)) {
            formats.clear()
        }
        if let std::collections::hash_map::Entry::Vacant(entry) = formats.entry((px, bold)) {
            let weight = if bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let format = ink.write.CreateTextFormat(
                &names.latin,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                px as f32 / 4.,
                w!("en-US"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let sign = ink.write.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &sign,
            )?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            entry.insert(format);
        }
        let layout = ink.write.CreateTextLayout(
            &s.encode_utf16().collect::<Vec<_>>(),
            &formats[&(px, bold)],
            r.2,
            r.3,
        )?;
        apply_han(&layout, names.han.as_ref(), s)?;
        if !s.is_ascii() {
            let mut unit = 0;
            for c in s.chars() {
                if ('\u{e000}'..='\u{f8ff}').contains(&c)
                    && let Some((_, name)) = names.icons.iter().find(|(symbol, _)| *symbol == c)
                {
                    let range = DWRITE_TEXT_RANGE {
                        startPosition: unit,
                        length: 1,
                    };
                    layout.SetFontFamilyName(name, range)?;
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT_NORMAL, range)?;
                }
                unit += c.len_utf16() as u32;
            }
        }
        layout.SetTextAlignment(match align {
            1 => DWRITE_TEXT_ALIGNMENT_CENTER,
            2 => DWRITE_TEXT_ALIGNMENT_TRAILING,
            _ => DWRITE_TEXT_ALIGNMENT_LEADING,
        })?;
        Ok(layout)
    }
}

// Tooltips share the bounded layouts cache. This tag distinguishes wrapping
// labels from the three single-line alignments (leading, center, trailing).
const TIP: u8 = 255;
impl Ink {
    fn wrapping(&self, s: &str, width: f32, height: f32, px: u32) -> Result<IDWriteTextLayout> {
        let key = (
            s.to_owned(),
            px,
            width.to_bits(),
            height.to_bits(),
            false,
            TIP,
        );
        let mut cache = self.texts.borrow_mut();
        if let Some(label) = cache.get(&key) {
            return Ok(label.clone());
        }
        let label = layout(self, s, R(0., 0., width, height), px, false, 0)?;
        unsafe {
            label.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            label.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            if px == 48 {
                label.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20., 14.)?
            }
        }
        if s.len() <= 8192 {
            if cache.len() >= 384 {
                cache.clear()
            }
            cache.insert(key, label.clone());
        }
        Ok(label)
    }
    pub fn note(&self, s: &str, r: R, color: u32, alpha: f32) -> Result<f32> {
        let text = self.wrapping(s, r.2.max(1.), r.3, 48)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            text.GetMetrics(&mut metrics)?;
            self.rt.DrawTextLayout(
                Vector2 { X: r.0, Y: r.1 },
                &text,
                self.pen(color, alpha),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        Ok(metrics.height.min(r.3))
    }
    pub fn tooltip(
        &self,
        s: &str,
        [x, y]: [f32; 2],
        [w, h]: [f32; 2],
        [fill, line, fg]: [u32; 3],
        alpha: f32,
    ) -> Result<Option<R>> {
        // 5 DIP window inset, 1 DIP edge, 9 x 6 DIP interior padding.
        let (mw, mh) = ((w - 30.).min(400.).floor(), (h - 24.).floor());
        if s.is_empty() || mw < 16. || mh < 20. {
            return Ok(None);
        }
        let label = self.wrapping(s, mw, mh, 52)?;
        unsafe {
            let mut m = DWRITE_TEXT_METRICS::default();
            label.GetMetrics(&mut m)?;
            let tw = m.width.ceil().min(mw) + 20.;
            let th = m.height.ceil().min(mh) + 14.;
            let left = x.clamp(5., (w - 5. - tw).max(5.));
            let top = if y + 21. + th <= h - 5. {
                y + 21.
            } else {
                y - 8. - th
            };
            let r = R(left, top.clamp(5., (h - 5. - th).max(5.)), tw, th);
            let _fade = self.opacity_layer(r.pad(-1.), alpha);
            self.surface(r, 7., Some(fill), Some(line), 1.);
            self.clip(r.pad(1.));
            self.rt.DrawTextLayout(
                Vector2 {
                    X: r.0 + 10.,
                    Y: r.1 + 7.,
                },
                &label,
                self.pen(fg, 1.),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            self.pop();
            Ok(Some(r))
        }
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
