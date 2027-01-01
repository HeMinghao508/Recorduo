//! HSV color picker with an inline or popup presentation.
//! The host owns the active color and keeps the two gradient bitmaps between frames.
use crate::{Board, Hit, R, Skin, picture::Picture};
use serde_json::json;

pub type Hsv = [f32; 3];
pub const SHADES: [u32; 8] = [
    0xffffff, 0x19191b, 0xff655f, 0xffce53, 0x4fd6a5, 0x649dff, 0xad82fa, 0xff93c2,
];
pub fn fade(seconds: f32) -> f32 {
    0.45 + 0.55 * (seconds / 0.140).clamp(0., 1.)
}

// Kit.Selection uses Accent for an active sample and Line for the others.
// Both borders are inside the 21 DIP disc. The whole cell stays clickable.
pub fn swatch<L: Skin>(b: &mut Board<'_, L>, r: R, id: &str, code: u32, active: bool) {
    let value = format!("#{code:06X}");
    b.button(r, id, "", 0, &value, json!(value));
    if let Some(hit) = b.hits.last_mut().filter(|h| h.id == id) {
        hit.checked = active;
    }
    b.k.circle(
        r.x(),
        r.y(),
        10.5,
        if active { b.t.selected } else { b.t.edge },
        b.opacity,
    );
    b.k.circle(
        r.x(),
        r.y(),
        if active { 7.5 } else { 9.5 },
        code,
        b.opacity,
    );
}

/// A row of equal, fully clickable cells. The application supplies its own action IDs.
pub fn shade_row<L: Skin>(
    b: &mut Board<'_, L>,
    row: R,
    codes: &[u32],
    value: &str,
    mut id: impl FnMut(usize, u32) -> String,
) {
    if codes.is_empty() {
        return;
    }
    let width = row.2 / codes.len() as f32;
    let current = hex(value);
    for (i, &code) in codes.iter().enumerate() {
        let r = R(row.0 + i as f32 * width, row.1, width, row.3);
        swatch(b, r, &id(i, code), code, current == Some(code));
    }
}
const PICKER_H: f32 = 192.;
pub fn picker_scroll(area: R, anchor: R, old: f32) -> Option<f32> {
    if area.2 < 1. {
        return None;
    }
    let scale = (area.2 / 268.).min(1.);
    let top = area.1 + 38. * scale;
    let bottom = area.bottom() - 8. * scale;
    if bottom - top < (PICKER_H + 34.) * scale {
        return None;
    }
    let visible_top = (anchor.y() - top) / scale - 14.;
    let visible_end = (anchor.y() - bottom) / scale + 18. + PICKER_H;
    Some((old + visible_top.min(0.) + visible_end.max(0.)).max(0.))
}
// The marker extends beyond the paint. Keep its overhang in the hit target
// while mapping only the gradient itself to the full [0,1] interval.
fn normalized(p: f32, len: f32, extra: f32) -> f32 {
    ((p * (len + 2. * extra) - extra) / len.max(1.)).clamp(0., 1.)
}
pub fn point(hit: &Hit, x: f32, y: f32) -> [f32; 2] {
    let [u, v] = hit.r.uv(x, y);
    [
        normalized(
            u,
            hit.meta[0].as_f64().unwrap_or(0.) as f32,
            if hit.id == "sat" { 7. } else { 12. },
        ),
        normalized(v, hit.meta[1].as_f64().unwrap_or(0.) as f32, 7.),
    ]
}
pub fn hex(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    (s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}
pub fn hsv(rgb: u32, prev: f32) -> Hsv {
    let [_, r, g, b] = rgb.to_be_bytes().map(|v| v as f32 / 255.);
    let v = r.max(g).max(b);
    let d = v - r.min(g).min(b);
    if d < 1e-7 {
        return [prev, 0., v];
    }
    let h = if v == r {
        (g - b) / d
    } else if v == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    [h.rem_euclid(6.) / 6., d / v, v]
}
pub fn rgb([h, s, v]: Hsv) -> u32 {
    let c = |n: f32| {
        let k = (n + h * 6.) % 6.;
        (v * (1. - s * (k.min(4. - k)).clamp(0., 1.)) * 255.).round() as u8
    };
    u32::from_be_bytes([0, c(5.), c(3.), c(1.)])
}
fn image(w: u32, h: u32, calc: impl Fn(f32, f32) -> Hsv) -> Picture {
    let mut data = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            let mut p = rgb(calc(
                x as f32 / (w - 1) as f32,
                y as f32 / (h - 1).max(1) as f32,
            ))
            .to_le_bytes();
            p[3] = 255;
            data.extend(p)
        }
    }
    Picture::new((w, h, data))
}

pub fn saturation_plane(hue: f32) -> Picture {
    image(308, 112, |x, y| [hue, x, 1. - y])
}
pub fn hue_strip() -> Picture {
    image(361, 1, |x, _| [x, 1., 1.])
}

/// Apply a normalized pointer position from [point] to the selected channel.
pub fn pick(hsv: &mut Hsv, id: &str, [x, y]: [f32; 2]) {
    match id {
        "hue" => hsv[0] = x,
        "sat" => {
            hsv[1] = x;
            hsv[2] = 1. - y;
        }
        _ => {}
    }
}

/// One active picker per focus scope. Hit IDs are `sat` and `hue` for dragging,
/// `ok` and `cancel` inline, or `hex` and `swatch:<rgb>` in popup mode.
pub struct Picker<'a> {
    pub hsv: Hsv,
    pub plane: Option<&'a Picture>,
    pub hue: Option<&'a Picture>,
}
impl Picker<'_> {
    pub fn gradients<L: Skin>(&self, b: &mut Board<'_, L>, x: f32, y: f32, w: f32) {
        let sv = R(x + 6., y, w - 12., 112.);
        let hue = R(x + 12., y + 125., w - 24., 14.);
        if let Some(pic) = self.plane {
            pic.show(b.k, sv)
        }
        if let Some(pic) = self.hue {
            pic.show(b.k, hue)
        }
        let [h, s, v] = self.hsv;
        b.hit(
            sv.pad(-7.),
            "sat",
            b.lang.prompt("饱和度与亮度|Saturation and brightness"),
            json!([sv.2, sv.3]),
        );
        b.hit(
            R(x, hue.1 - 7., w, 28.),
            "hue",
            b.lang.prompt("色相|Hue"),
            json!([hue.2, hue.3]),
        );
        let cx = sv.0 + sv.2 * s;
        let cy = sv.1 + sv.3 * (1. - v);
        b.k.circle(cx, cy, 8., 0, 0.4);
        b.k.circle(cx, cy, 6.5, 0xffffff, 1.);
        b.k.circle(cx, cy, 4.5, rgb(self.hsv), 1.);
        let thumb = R(hue.0 + h * hue.2 - 12., hue.y() - 7., 24., 14.);
        b.k.rect(thumb.pad(-1.), 0, 0.4, 7.);
        b.k.rect(thumb, 0xffffff, 1., 6.);
        b.k.rect(thumb.pad(2.5), rgb([h, 1., 1.]), 1., 4.);
    }
    pub fn inline<L: Skin>(&self, b: &mut Board<'_, L>, x: f32, y: f32, w: f32) -> f32 {
        if b.clip
            .is_none_or(|clip| clip.1 > y + 4. || clip.bottom() < y + PICKER_H)
        {
            return 0.;
        }
        self.gradients(b, x, y + 10., w);
        b.btn(
            R(x + w - 140., y + 160., 66., 28.),
            "cancel",
            b.lang.prompt("取消|Cancel"),
            1,
        );
        b.btn(
            R(x + w - 66., y + 160., 66., 28.),
            "ok",
            b.lang.prompt("确定|OK"),
            2,
        );
        PICKER_H
    }
    pub fn popup<L: Skin>(
        &self,
        b: &mut Board<'_, L>,
        x: f32,
        y: f32,
        w: f32,
        codes: &[u32],
        value: &str,
    ) {
        self.gradients(b, x, y, w);
        for (i, code) in codes.iter().enumerate() {
            let tile = R(
                x + (i % 9) as f32 * w / 9.,
                y + 158. + (i / 9) as f32 * 32.,
                w / 9.,
                30.,
            );
            swatch(
                b,
                tile,
                &format!("swatch:{code}"),
                *code,
                *code == rgb(self.hsv),
            );
        }
        let footer = y + 229. + 32. * codes.len().div_ceil(9).saturating_sub(2) as f32;
        b.k.rect(R(x, footer, w * 0.46, 29.), rgb(self.hsv), 1., 7.);
        b.btn(R(x + w * 0.5, footer, w * 0.5, 29.), "hex", value, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hsv_marker_endpoints_follow_panel_scale() {
        for scale in [1., 0.85, 0.5] {
            let hit = Hit {
                id: "hue".into(),
                r: R(30., 60., 224. * scale, 28. * scale),
                meta: json!([200., 14.]),
                ..Default::default()
            };
            for (x, value) in [
                (-40., 0.),
                (0., 0.),
                (12., 0.),
                (112., 0.5),
                (212., 1.),
                (224., 1.),
                (400., 1.),
            ] {
                assert!((point(&hit, 30. + x * scale, 60.)[0] - value).abs() < 0.00001);
            }
        }
        assert_eq!(normalized(-0.1, 112., 7.), 0.);
        assert_eq!(normalized(0.5, 112., 7.), 0.5);
        assert_eq!(normalized(1.1, 112., 7.), 1.);
    }
    #[test]
    fn picker_reveals_controls_or_uses_compact_fallback() {
        let area = R(0., 20., 268., 400.);
        assert_eq!(picker_scroll(area, R(5., 96., 23., 20.), 40.), Some(40.));
        assert_eq!(picker_scroll(area, R(5., 386., 23., 20.), 40.), Some(234.));
        assert_eq!(picker_scroll(R(0., 0., 268., 200.), area, 40.), None);
    }
    #[test]
    fn hue_and_hex_roundtrip() {
        for c in (0..=0xffffffu32).step_by(2017) {
            assert_eq!(rgb(hsv(c, 0.17)), c)
        }
        assert_eq!(hsv(0x333333, 0.52)[0], 0.52);
        assert_eq!(hex("#abc000"), Some(0xabc000));
        assert_eq!(hex("00FeFF"), Some(0xfeff));
        assert!(hex("1AB").is_none());
        assert!(hex("#FFFFGG").is_none());
    }
}
