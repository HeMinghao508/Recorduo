//! Projection stays in DIPs until the GPU draw. Keep moving feedback separate
//! from the film and waveform caches, including when dragging over another span.
use super::*;

// Only hovered controls need a timeline tween. Never ease a drag, nor wake
// the chrome during a scrub just to finish an earlier hover.
pub(super) fn emphasis(b: &mut Board, id: &str) -> f32 {
    if !b.pressed.is_empty() {
        return u8::from(b.pressed == id) as f32;
    }
    if b.hot != id && !b.motion.contains_key(id) {
        return 0.;
    }
    let over = b.anim(id, None).0;
    if over == 0. && b.hot != id {
        b.motion.remove(id);
    }
    over
}

pub(super) fn button_hover(b: &mut Board, rect: R, id: &str) {
    let over = emphasis(b, id);
    if over > 0. {
        b.k.button_fill(rect, b.t.hover & 0xffffff, over * (b.t.hover >> 24) as f32 / 255.);
    }
}

pub(super) fn ruler(b: &Board, rail: R, pps: f64, rate: f64, origin: f64) {
    let (step, parts) = rows::ruler(pps, rate);
    let first = (origin / step).floor();
    let dark = b.t.dark;
    b.k.clip(R(rail.0 - 1., rail.1, rail.2 + 3., rail.3));
    for i in 0..((rail.2 / 40.) as usize + 5) {
        let sec = (first + i as f64) * step;
        let x = rail.0 + ((sec - origin) * pps) as f32;
        if x > rail.right() + 2. {
            break;
        }
        if x >= rail.0 && x < rail.right() {
            let text = if pps > 164. {
                labels::frames(sec, rate)
            } else {
                labels::seconds(sec as u64)
            };
            let width = b.k.text_width(&text, 10.5, false);
            let left = (x - width / 2.).max(rail.0 + 4.);
            if left + width <= rail.right() {
                b.txt(
                    // Allow for pixel rounding at fractional DPI without shifting the tick.
                    R(left, rail.1, width + 2., 22.),
                    &text,
                    10.5,
                    false,
                    0,
                    b.t.muted,
                )
            }
        }
        b.k.circle(x, rail.1 + 23., 1.8, b.t.dim, 1.);
        for j in 1..parts {
            let mx = x + (step * pps * j as f64 / parts as f64) as f32;
            b.k.circle(
                mx,
                rail.1 + 23.,
                0.95,
                if dark { 0x4b4b51 } else { 0xb2b2ba },
                1.,
            );
        }
    }
    b.k.pop()
}

const ROW_TITLE: [&str; 5] = [
    "视频|Video",
    "镜头|Zoom",
    "字幕|CC",
    "标注|Mark",
    "音频|Audio",
];
pub(super) fn row_name(k: usize, i: usize, lang: Locale) -> String {
    let name = tr(ROW_TITLE[k], lang);
    if i > 0 { format!("{name} {}", i + 1) } else { name.into() }
}
pub(super) fn title(b: &mut Board, k: usize, i: usize, rect: R) {
    let name = row_name(k, i, b.lang);
    let tip = if k == 0 { name.clone() } else {
        format!("{name} · {}", tr("拖动调整轨道顺序|Drag to reorder track", b.lang))
    };
    let id = format!("row:{k}:{i}");
    b.hit(rect, &id, &tip, json!(k));
    b.name(&id, &name, access::Kind::Button);
    if k == 0 { return }
    let over = emphasis(b, &id);
    if over > 0. {
        let visible = b.clip.map_or(rect, |clip| rect.intersect(clip));
        let height = (visible.3 - 10.).min(14.);
        if height > 2. {
            b.k.rect(visible.center(2.5, height), b.t.muted, 0.85 * over, 1.25);
        }
    }
}

pub(super) fn hint(b: &Board, area: R, x: f32, text: &str) {
    let width = (14. + 7.9 * text.chars().count() as f32).max(74.);
    let left = (x + 10.).clamp(area.0 + 2., (area.right() - width - 2.).max(area.0 + 2.));
    let tip = R(left, area.1 + 44., width, 21.);
    b.k.rect(tip, 0x292a2e, 236. / 255., 5.);
    b.k.edge(tip, 0xffffff, 71. / 255., 5., 1.);
    b.txt(
        R(left + 8., tip.1, width - 11., tip.3),
        text,
        11.,
        false,
        0,
        0xffffff,
    );
}
pub(super) fn bounds(x: f32, end: f32, y: f32, h: f32) -> R {
    R(x + 0.5, y + 2., (end - x - 1.6).max(1.5), h - 4.)
}
pub(super) fn clip_meta(lane: usize, index: usize, rect: R) -> Value {
    json!({"lane":lane,"index":index,"left":rect.0,"right":rect.right()})
}
fn visible_shape(rect: R, viewport: R) -> R {
    let edge = rect.0.max(viewport.0 - 16.);
    R(
        edge,
        rect.1,
        rect.right().min(viewport.right() + 16.) - edge,
        rect.3,
    )
}
// Retain one fading highlight, not a motion entry per visible subtitle.
// A new clip replaces the old target, and all geometry comes from this pass.
pub(super) fn hover_clip(b: &Board) -> String {
    if !b.pressed.is_empty() { return String::new() }
    if b.hot.starts_with("clip:") { return b.hot.to_owned() }
    b.motion.keys().find(|id| id.starts_with("clip:")).cloned().unwrap_or_default()
}
pub(super) struct Hover {
    shape: R,
    bounds: R,
    selected: bool,
    side: &'static str,
    video: bool,
    amount: f32,
}
impl Hover {
    pub(super) fn draw(self, b: &Board, tracks: R, body: R) {
        let top = if self.video { tracks.1 } else { body.1 };
        b.k.clip(R(
            tracks.0 - 1.,
            top,
            tracks.2 + 2.,
            (tracks.bottom() - top).max(0.),
        ));
        // Fade both handles together, above the review range.
        b.k.clip_tabs(self.shape, self.bounds, self.selected, Some(self.side), self.amount);
        b.k.pop()
    }
}
pub(super) struct Clip<'a> {
    pub(super) k: usize,
    pub(super) i: usize,
    pub(super) c: &'a Value,
    pub(super) rect: R,
    pub(super) shift: [f64; 2],
    pub(super) selected: bool,
}
impl Clip<'_> {
    pub(super) fn show(
        &self,
        t: &mut LaneState,
        b: &mut Board,
        viewport: R,
        source: f64,
        ghost: Option<f32>,
        hover_id: &str,
    ) -> Option<Hover> {
        let Clip {
            k,
            i,
            c,
            rect,
            shift,
            selected,
        } = *self;
        let duration = num(&c["end"]) - num(&c["start"]) + (shift[1] - shift[0]);
        let r = rect.intersect(viewport);
        if r.2 <= 0. || r.3 <= 0. {
            return None;
        }
        let video = k == 0;
        let shape = visible_shape(rect, viewport);
        let alpha = ghost.unwrap_or(1.);
        b.k.clip_paint(shape, k, false, alpha);
        b.k.clip(r);
        let mut content = rect;
        let mut backing = false;
        if ghost.is_none() {
            if video {
                if !t.mini && !t.atlas.is_empty() {
                    t.film(b.k, rect, r, c, source);
                    backing = true;
                }
                // Only the label needs to clear the waveform. The image
                // continues behind it, even with separate channels visible.
                content.3 -= t.recorded_wave(b, rect, r, c, source);
            } else if k == 4 {
                t.music_wave(b, i, rect, r, c, shift);
                backing = t.index["music"][i]["id"]
                    .as_u64()
                    .is_some_and(|id| t.waves.contains_key(&id));
            }
        }
        labels::clip_label(b,k,i,c,content.intersect(viewport),duration,backing,alpha);
        b.k.pop();
        let id = format!("clip:{k}:{i}");
        if selected {
            b.k.clip_selection(shape, b.t.dark, alpha)
        } else {
            b.k.clip_paint(shape, k, true, alpha)
        }
        if ghost.is_none() {
            b.hit(r, &id, "", clip_meta(k, i, rect));
            if access::listening() {
                let name = format!(
                    "{} {} · {} {}",
                    tr(ROW_TITLE[k], b.lang),
                    i + 1,
                    super::labels::concise(duration),
                    tr("秒|seconds", b.lang)
                );
                b.name(&id, &name, access::Kind::Button);
            }
        }
        if b.pressed == id {
            // Keep the hover value at full strength through capture. Releasing
            // can then fade from the visible position without a one-frame blink.
            b.motion.entry(id).or_default().advance(true, false, None, false, 1.);
            b.k.clip_tabs(shape, rect, selected, Some("body"), alpha);
            return None;
        }
        if id != hover_id { return None }
        let side = if b.hot == id {
            if !r.contains(b.pointer[0], b.pointer[1]) { return None }
            grip(b.pointer[0], rect.0, rect.right())
        } else { "body" };
        let amount = emphasis(b, &id);
        (amount > 0.).then_some(Hover {
            shape,
            bounds: rect,
            selected,
            side,
            video,
            amount,
        })
    }
    pub(super) fn shade(&self, b: &Board, viewport: R, alpha: f32) {
        let shape = visible_shape(self.rect, viewport);
        if shape.2 > 0. {
            b.k.rect(shape, 0x101012, 159. / 255. * alpha, 8.5)
        }
    }
}
