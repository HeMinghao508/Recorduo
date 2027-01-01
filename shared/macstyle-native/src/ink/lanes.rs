//! Brushes are scoped to a render target. Reposition them for each visible row.
use super::*;

const COLORS: [(u32, u32, u32, u32, u32); 7] = [
    (0x3767f3, 0x1845d8, 0x1034ac, 0x8cabff, 0x557cff),
    (0x603ff9, 0x5536ef, 0x492de4, 0xa793ff, 0x7453ff),
    (0x3774bc, 0x316bb5, 0x2a62ae, 0xc0ddfe, 0x608bd4),
    (0xc24470, 0xb73a69, 0xab3061, 0xffbbd7, 0xce527c),
    (0x27897b, 0x21786b, 0x1b665b, 0x73dbc6, 0x339988),
    (0x1e6685, 0x164b61, 0x143f54, 0x38bdf8, 0x38bdf8),
    (0x594a8b, 0x403568, 0x342e59, 0xa78bfa, 0xa78bfa),
];
#[derive(Default)]
pub(super) struct Brushes(
    [Option<ID2D1LinearGradientBrush>; 14],
    HashMap<(String, u32, bool), f32>,
);

fn gradient(rt: &ID2D1RenderTarget, k: usize, rim: bool) -> Result<ID2D1LinearGradientBrush> {
    let (top, mid, bottom, light, shade) = COLORS[k];
    let stop = |position, color| D2D1_GRADIENT_STOP {
        position,
        color: rgba(
            color,
            if rim && position == 1. {
                145. / 255.
            } else {
                1.
            },
        ),
    };
    let (a, b) = if rim { (light, shade) } else { (top, bottom) };
    let stops = [stop(0., a), stop(0.5, mid), stop(1., b)];
    let pair = [stops[0], stops[2]];
    let colors: &[_] = if (k == 0 || k >= 5) && !rim {
        &stops
    } else {
        &pair
    };
    unsafe {
        let collection =
            rt.CreateGradientStopCollection(colors, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::default(),
                endPoint: Vector2 { X: 0., Y: 1. },
            },
            None,
            &collection,
        )
    }
}
impl Ink {
    /// Test probe for a previously drawn, centered single-line label.
    #[doc(hidden)]
    pub fn centered_label_trimmed(&self, s: &str) -> bool {
        let cache = self.texts.borrow();
        let layout = cache
            .iter()
            .find(|((label, _, _, _, _, align), _)| label == s && *align == 1)
            .expect("label not drawn")
            .1;
        let mut lines = [DWRITE_LINE_METRICS::default()];
        let mut count = 0;
        let mut trim = DWRITE_TRIMMING::default();
        let mut sign = None;
        unsafe {
            layout.GetLineMetrics(Some(&mut lines), &mut count).unwrap();
            layout.GetTrimming(&mut trim, &mut sign).unwrap();
            assert_eq!(layout.GetWordWrapping(), DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        assert_eq!(count, 1);
        assert_eq!(trim.granularity, DWRITE_TRIMMING_GRANULARITY_CHARACTER);
        assert!(sign.is_some());
        lines[0].isTrimmed.as_bool()
    }
    /// Width of an untrimmed label in DIPs. Bound both the number and size
    /// of cache entries. Long cue text can go directly through DrawTextLayout.
    pub fn text_width(&self, s: &str, size: f32, bold: bool) -> f32 {
        if s.is_empty() {
            return 0.;
        }
        if s.len() > 512 {
            return 8192.;
        }
        let px = (size * 4.).round() as u32;
        let key = (s.to_owned(), px, bold);
        let mut brushes = self.lanes.borrow_mut();
        if let Some(&width) = brushes.1.get(&key) {
            return width;
        }
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let measured = text::layout(self, s, R(0., 0., 8192., 64.), px, bold, 0)
            .and_then(|layout| unsafe { layout.GetMetrics(&mut metrics) });
        if measured.is_err() {
            return s.chars().count() as f32 * size;
        }
        let width = metrics.widthIncludingTrailingWhitespace.ceil();
        if brushes.1.len() >= 384 {
            brushes.1.clear()
        }
        brushes.1.insert(key, width);
        width
    }
    pub fn clip_paint(&self, r: R, k: usize, rim: bool, alpha: f32) {
        if k >= COLORS.len() {
            return;
        }
        let mut brushes = self.lanes.borrow_mut();
        let index = k * 2 + usize::from(rim);
        let brush = &mut brushes.0[index];
        if brush.is_none() {
            *brush = gradient(&self.rt, k, rim).ok()
        }
        let radius = (if k >= 5 { 3.5f32 } else { 8.5 }).min(r.2 * 0.5);
        let Some(fill) = brush else {
            if rim {
                self.edge(r, COLORS[k].3, 0.6 * alpha, radius, 1.)
            } else {
                self.rect(r, COLORS[k].1, alpha, radius)
            }
            return;
        };
        unsafe {
            fill.SetStartPoint(Vector2 { X: r.0, Y: r.1 });
            fill.SetEndPoint(Vector2 {
                X: r.0,
                Y: r.bottom(),
            });
            fill.SetOpacity(if rim { alpha * 0.6 } else { alpha });
            if let Some(geometry) = self.contour(r, radius) {
                if rim {
                    self.rt.DrawGeometry(&geometry, &*fill, 1., None)
                } else {
                    self.rt.FillGeometry(&geometry, &*fill, None);
                }
            } else {
                self.rect(r, COLORS[k].1, alpha, radius)
            }
        }
    }
    /// Keep the hit area independent of the narrow, rounded visual handles.
    /// The two ends track the real clip, never its clipped viewport bounds.
    pub fn clip_tabs(&self, shape: R, bounds: R, selected: bool, hover: Option<&str>, alpha: f32) {
        if alpha <= 0. || (!selected && hover.is_none()) {
            return;
        }
        if !selected && let Some(outline) = self.contour(shape, 8.5) {
            unsafe {
                self.rt.DrawGeometry(&outline, self.pen(0xffffff, 0.72 * alpha), 1., None);
            }
        }
        if bounds.2 < 10. || bounds.3 < 9. {
            return;
        }
        let inset = (bounds.3 * 0.16).clamp(4.5, 6.).min(bounds.2 * 0.22);
        let width = (bounds.3 * 0.067).clamp(2., 3.).min(bounds.2 * 0.17);
        let height = (bounds.3 * 0.64).min(36.);
        for (cx, side) in [(bounds.0 + inset, "left"), (bounds.right() - inset, "right")] {
            if cx + width <= shape.0 || cx - width >= shape.right() {
                continue;
            }
            let w = width + if hover == Some(side) { 0.35 } else { 0. };
            let grip = R(cx - w * 0.5, bounds.y() - height * 0.5, w, height);
            self.rect(grip, 0xffffff, alpha, w * 0.5);
        }
    }
    pub fn clip_selection(&self, r: R, dark: bool, alpha: f32) {
        if let Some(outline) = self.contour(r, 8.5) {
            let color = if dark { 0xffffff } else { 0x19172c };
            unsafe {
                self.rt.DrawGeometry(&outline, self.pen(color, alpha), 1.3, None);
            }
        }
    }
}
