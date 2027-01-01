//! Sliding choice drawers, keyboard navigation and appearance selectors.
use crate::{Board, Kind, R, Skin, Theme, Tween, blend_rgb};
use serde_json::Value;
use std::time::Instant;

fn preview<L: Skin>(b: &Board<'_, L>, r: R, mode: &str, alpha: f32) {
    if r.3 < 24. {
        return;
    }
    for light in [true, false] {
        if mode == "system" {
            b.k.clip(R(if light { r.0 } else { r.x() }, r.1, r.2 * 0.5, r.3));
        } else if light != (mode == "light") {
            continue;
        }
        let t = Theme::new(light);
        b.k.surface(r, 7., Some(t.base), Some(t.edge), alpha);
        b.k.rect(
            R(r.0 + 7., r.1 + 5., r.2 * 0.2, 2.),
            t.text,
            alpha * 0.65,
            1.,
        );
        b.k.rect(R(r.0 + 1., r.1 + 11., r.2 - 2., 1.), t.edge, alpha, 0.);
        let split = r.0 + (r.2 * 0.32).round();
        b.k.rect(R(split, r.1 + 12., 1., r.3 - 13.), t.edge, alpha, 0.);
        for i in 0..3 {
            let y = r.1 + 19. + 8. * i as f32;
            if y + 4. < r.bottom() {
                let line = R(r.0 + 7., y, (split - r.0 - 14.).max(1.), 2.5);
                let (ink, opacity) = if i == 0 { (t.selected, 1.) } else { (t.muted, 0.5) };
                b.k.rect(line, ink, alpha * opacity, 1.25);
            }
        }
        let stage = R(split + 7., r.1 + 18., r.right() - split - 13., r.3 - 24.);
        if stage.3 >= 14. {
            b.k.rect(stage, t.panel, alpha, 3.);
            b.k.icon("play", stage, 12., t.muted, alpha);
        }
        if mode == "system" {
            b.k.pop();
        }
    }
}

// Leave selection state explicit for UI Automation even during the transition.
pub fn choice_tile<L: Skin>(
    b: &mut Board<'_, L>,
    r: R,
    id: &str,
    title: &str,
    selected: bool,
) -> (u32, f32) {
    b.button(r, id, "", if selected { 2 } else { 1 }, "", Value::Null);
    b.name(id, title, Kind::Choice);
    if let Some(h) = b.hits.last_mut().filter(|h| h.id == id) {
        h.checked = selected;
    }
    let (_, press, on) = b.phase(id);
    let alpha = b.opacity * (1. - 0.32 * press);
    if on > 0. {
        let y = if r.3 < 59. { r.y() } else { r.bottom() - 15. };
        let mark = R(r.right() - 24., y - 8., 16., 16.);
        b.k.circle(mark.x(), mark.y(), 7., b.t.on_accent, alpha * on);
        let _ = b.k.text("✓", mark, 10., true, 1, b.t.selected, alpha * on);
    }
    (blend_rgb(b.t.text, b.t.on_accent, on), alpha)
}

/// Display an unboxed preview with a fixed caption and animated selection dot.
/// Modes are "light", "dark" and "system" (split preview).
pub fn theme_tile<L: Skin>(
    b: &mut Board<'_, L>,
    r: R,
    id: &str,
    title: &str,
    mode: &str,
    selected: bool,
) {
    b.hit(r, id, "", Value::Null);
    b.name(id, title, Kind::Choice);
    if let Some(hit) = b.hits.last_mut().filter(|h| h.id == id) {
        hit.checked = selected;
    }
    let (hover, press, on) = b.anim(id, Some(selected));
    let hot = if b.focus == id { 1. } else { hover };
    let alpha = b.opacity * (1. - 0.22 * press);
    let y = if r.3 < 59. {
        b.k.button_fill(r, b.t.text, alpha * hot * 0.06);
        r.y()
    } else {
        let frame = R(r.0, r.1, r.2, r.3 - 28.).pad(press);
        preview(b, frame, mode, alpha);
        if hot > 0. {
            b.k.surface(frame, 7., None, Some(b.t.muted), 0.7 * hot * alpha);
        }
        r.bottom() - 13.
    };
    let label = b.lang.text(title);
    let caption = R(r.0 + 12., y - 12., (r.2 - 24.).max(1.), 24.);
    let fg = blend_rgb(b.t.text, b.t.blue, on);
    let _ = b.k.text(label, caption, 13., false, 1, fg, alpha);
    if on > 0. {
        let width = b.k.text_width(label, 13., false).min(caption.2);
        b.k.circle(r.x() - width * 0.5 - 8., y, 2.5, b.t.blue, alpha * on);
    }
}

/// Set the timestamp to the input event's time when the target changes.
/// This includes the cost of preparing the first frame in the transition.
pub fn advance(
    slide: &mut Tween,
    tick: &mut Option<Instant>,
    open: bool,
    effects: bool,
) -> (f32, bool) {
    let now = Instant::now();
    let dt = if effects {
        tick.map_or(1., |at| now.duration_since(at).as_secs_f32())
    } else {
        1.
    };
    let (amount, more) = slide.update(open, dt, if open { 0.20 } else { 0.16 }, 3);
    *tick = more.then_some(now);
    (amount, more)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Navigation<'a> {
    Back,
    Focus(String),
    Choose(&'a str),
    Consumed,
    Ignored,
}

/// Each item holds a stable value and its display name. The row hit ID
/// concatenates the prefix and the stable value.
pub struct Drawer<'a> {
    pub opener: &'a str,
    pub back: &'a str,
    pub prefix: &'a str,
    pub title: &'a str,
    pub items: &'a [(&'a str, &'a str)],
}
impl<'a> Drawer<'a> {
    /// Navigate using a Win32 virtual key. The host handles Escape or Tab.
    pub fn key(&self, key: u32, focus: &str) -> Navigation<'a> {
        let n = self.items.len();
        if key == 37 {
            return Navigation::Back;
        }
        if key == 39 {
            return Navigation::Consumed;
        }
        if n == 0 {
            return Navigation::Ignored;
        }
        let at = focus
            .strip_prefix(self.prefix)
            .and_then(|code| self.items.iter().position(|v| v.0 == code));
        let index = match key {
            36 => 0,
            35 => n - 1,
            38 => at.map_or(n - 1, |i| (i + n - 1) % n),
            40 => at.map_or(0, |i| (i + 1) % n),
            13 | 32 => {
                return at.map_or(Navigation::Ignored, |i| Navigation::Choose(self.items[i].0));
            }
            _ => return Navigation::Ignored,
        };
        Navigation::Focus(format!("{}{}", self.prefix, self.items[index].0))
    }

    /// Draw on top of the parent panel. Return the visible bounds for outside clicks.
    /// The icon callback receives the slot, item value and the current row opacity.
    pub fn draw<L: Skin>(
        &self,
        b: &mut Board<'_, L>,
        r: R,
        t: f32,
        open: bool,
        current: &str,
        focus_visible: bool,
        mut icon: impl FnMut(&Board<'_, L>, R, &str, f32),
    ) -> Option<R> {
        if !open && t == 0. {
            return None;
        }

        // Closing can be reversed from the language row. Keep other
        // controls shielded until the sheet no longer covers the dialog.
        b.hits.retain(|h| !open && h.id == self.opener);
        let parent_hits = b.hits.len();
        let viewport = r.pad(7.);
        let width = 238_f32.min(viewport.2);
        let panel = R(viewport.right() - width * t, viewport.1, width, viewport.3);
        let bounds = panel.intersect(viewport);
        b.k.surface(
            r,
            17.,
            Some(0),
            None,
            t * if b.t.dark { 0.42 } else { 0.20 },
        );
        let previous = b.clip.replace(viewport);
        b.k.clip(viewport);
        for (spread, alpha) in [(9., 0.025), (6., 0.04), (3., 0.07)] {
            b.k.rect(panel.pad(-spread), 0, alpha * t, 12. + spread);
        }
        let fill = if b.t.dark { b.t.menu } else { b.t.base };
        b.k.surface(panel, 12., Some(fill), Some(b.t.edge), b.opacity);
        let back = R(panel.0 + 10., panel.1 + 10., 32., 32.);
        b.button(
            back,
            self.back,
            "\u{e72b}",
            0,
            b.lang.prompt("关闭|Close"),
            Value::Null,
        );
        b.txt(
            R(back.right() + 4., back.1, panel.2 - 62., 32.),
            self.title,
            15.,
            true,
            0,
            b.t.text,
        );
        b.divider(panel.0 + 15., panel.1 + 51., panel.2 - 30.);

        let step = (panel.3 - 69.) / self.items.len().max(1) as f32;

        for (i, &(code, title)) in self.items.iter().enumerate() {
            let row = R(
                panel.0 + 10.,
                panel.1 + 59. + i as f32 * step,
                panel.2 - 20.,
                step,
            )
            .snap();
            let id = format!("{}{code}", self.prefix);
            let selected = code == current;
            b.hit(row, &id, "", Value::Null);
            b.name(&id, title, Kind::Choice);
            if let Some(h) = b.hits.last_mut().filter(|h| h.id == id) {
                h.checked = selected;
            }
            let (hover, press, _) = b.anim(&id, None);
            let focus = focus_visible && b.focus == id;
            let a = b.opacity * (1. - 0.22 * press);
            let tile = row.center(row.2, (step - 4.).min(36.));
            if selected {
                b.k.button_fill(tile, b.t.selected, a);
            } else {
                let hot = if focus { 1. } else { hover };
                b.k.button_fill(tile, b.t.control, hot * a);
            }
            icon(b, R(row.0 + 10., row.y() - 8., 24., 16.), code, a);
            let fg = if selected { b.t.on_accent } else { b.t.text };
            let _ = b.k.text(
                title,
                R(row.0 + 46., row.1, row.2 - 78., row.3),
                13.,
                selected,
                0,
                fg,
                a,
            );
            if selected {
                let (x, y) = (row.right() - 18., row.y());
                b.k.line(x - 5., y, x - 1., y + 4., 1.8, fg, a);
                b.k.line(x - 1., y + 4., x + 5., y - 4., 1.8, fg, a);
            }
        }
        b.k.pop();
        b.clip = previous;
        if !open {
            b.hits.truncate(parent_hits);
        }
        Some(bounds)
    }
}

pub enum Leading<'a> {
    Symbol(&'a str),
    Icon(&'static str),
}

/// Entry in a settings group. The optional detail reserves room for an image
/// and the current value, with a disclosure arrow at the trailing edge.
pub fn entry<L: Skin>(
    b: &mut Board<'_, L>,
    row: R,
    id: &str,
    title: &str,
    leading: Leading<'_>,
    focus_visible: bool,
    detail: Option<&str>,
    icon: impl FnOnce(&Board<'_, L>, R, f32),
) {
    b.hit(row, id, "", Value::Null);
    if let Some(name) = detail {
        b.name(
            id,
            &format!("{} · {name}", b.lang.text(title)),
            Kind::Button,
        );
    } else {
        b.name(id, title, Kind::Button);
    }
    let (hot, press, _) = b.anim(id, None);
    let focus = b.focus == id && focus_visible;
    let over = if focus { 1. } else { hot };
    b.k.button_fill(row.pad(3.), b.t.text, 0.06 * over + 0.05 * press);
    let slot = R(row.0 + 12., row.1, 21., row.3);
    let scale = b.icon_scale(id);
    match leading {
        Leading::Symbol(s) => b.txt(slot, s, 15., false, 1, b.t.muted),
        Leading::Icon(name) => b.k.icon_scaled(name, slot, 19., scale, b.t.muted, b.opacity),
    }
    if let Some(name) = detail {
        let label_width = b.k.text_width(name, 13., false).ceil() + 2.;
        let start = row.right() - 34. - label_width;
        icon(b, R(start - 29., row.y() - 7., 21., 14.), b.opacity);
        b.txt(
            R(start, row.1, label_width, row.3),
            name,
            13.,
            false,
            2,
            b.t.muted,
        );
    }
    b.label(
        R(
            row.0 + 43.,
            row.1,
            row.2 - if detail.is_some() { 174. } else { 75. },
            row.3,
        ),
        title,
    );
    b.k.symbol_scaled('\u{e76c}', R(row.right() - 28., row.1, 18., row.3), 11., scale, b.t.muted, b.opacity);
}

pub fn selector<L: Skin>(
    b: &mut Board<'_, L>,
    r: R,
    id: &str,
    title: &str,
    icon: impl FnOnce(&Board<'_, L>, R, f32),
) {
    b.button(r, id, "", 1, "", Value::Null);
    b.name(id, title, Kind::Button);
    let alpha = b.opacity * (1. - 0.32 * b.phase(id).1);
    icon(b, R(r.0 + 7., r.y() - 7., 21., 14.), alpha);
    let _ = b.k.text(
        title,
        R(r.0 + 34., r.1, r.2 - 53., r.3),
        13.,
        false,
        0,
        b.t.text,
        alpha,
    );
    let scale = b.icon_scale(id);
    b.k.symbol_scaled('\u{e70d}', R(r.right() - 18., r.1, 12., r.3), 10., scale, b.t.muted, alpha);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drawer_scope_wrap_and_commit() {
        let d = Drawer {
            opener: "open",
            back: "close",
            prefix: "row:",
            title: "Items",
            items: &[("a", "A"), ("b", "B")],
        };
        assert_eq!(d.key(38, "row:a"), Navigation::Focus("row:b".into()));
        assert_eq!(d.key(40, "row:b"), Navigation::Focus("row:a".into()));
        assert_eq!(d.key(32, "row:b"), Navigation::Choose("b"));
        assert_eq!(d.key(13, "other:a"), Navigation::Ignored);
        assert_eq!(d.key(37, "close"), Navigation::Back);
        let empty = Drawer { items: &[], ..d };
        assert_eq!(empty.key(35, ""), Navigation::Ignored);
    }
}
