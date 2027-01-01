//! Popup geometry and motion. Keep hit testing in final coordinates as the
//! layer scales, including when a menu is dismissed and immediately reopened.
use crate::{Board, Kind, R, Skin, Value};
use std::time::{Duration, Instant};
use windows_numerics::Matrix3x2;
pub fn tooltip_due(entered: Option<Instant>, now: Instant) -> bool {
    entered.is_some_and(|start| now.saturating_duration_since(start) >= Duration::from_millis(400))
}

pub fn transform([x, y]: [f32; 2], scale: f32, dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: scale,
        M22: scale,
        M31: x * (1. - scale) + dx,
        M32: y * (1. - scale) + dy,
        ..Default::default()
    }
}
fn bezier(x: f32, x1: f32, y1: f32, x2: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x;
    }
    let f = |t: f32, a: f32, b: f32| {
        3. * (1. - t).powi(2) * t * a + 3. * (1. - t) * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..12 {
        let t = (lo + hi) * 0.5;
        if f(t, x1, x2) < x { lo = t } else { hi = t }
    }
    f((lo + hi) * 0.5, y1, 1.)
}
pub fn opening(t: f32) -> [f32; 3] {
    opening_from([0., 0.98, 4.], t)
}
fn opening_from([alpha, scale, shift]: [f32; 3], t: f32) -> [f32; 3] {
    let a = bezier(t.clamp(0., 1.), 0.2, 0.75, 0.25);
    [
        alpha + (1. - alpha) * a,
        scale + (1. - scale) * a,
        shift * (1. - a),
    ]
}
pub fn closing(start: [f32; 3], t: f32) -> [f32; 3] {
    let a = 1. - bezier(t.clamp(0., 1.), 0.25, 0.1, 0.25);
    [start[0] * a, 0.985 + (start[1] - 0.985) * a, start[2] * a]
}

// Keep all three values when a direction changes. Reconstructing scale and
// travel from alpha would jump because the two spline endpoints differ.
#[derive(Clone, Copy, Default)]
pub struct CardMotion {
    pub since: Option<Instant>,
    pub from: [f32; 3],
}
impl CardMotion {
    pub fn show(exiting: Option<Self>, now: Instant, effects: bool) -> Self {
        if !effects {
            return Self::default();
        }
        let from = match exiting.map(|previous| previous.sample(now, false, true)) {
            Some((pose, true)) => pose,
            _ => opening(0.),
        };
        Self {
            since: Some(now),
            from,
        }
    }
    pub fn hide(self, now: Instant) -> Self {
        Self {
            since: Some(now),
            from: self.sample(now, true, true).0,
        }
    }
    pub fn sample(self, now: Instant, open: bool, effects: bool) -> ([f32; 3], bool) {
        if effects && let Some(at) = self.since {
            let t =
                now.saturating_duration_since(at).as_secs_f32() / if open { 0.15 } else { 0.10 };
            if t < 1. {
                return (
                    if open {
                        opening_from(self.from, t)
                    } else {
                        closing(self.from, t)
                    },
                    true,
                );
            }
        }
        (if open { [1., 1., 0.] } else { [0., 0.985, 0.] }, false)
    }
}
#[cfg(test)]
#[test]
fn press_menu_key_splines_sampled_at_quarters_and_mid_exit() {
    // Reference keyframes for the two independent PressMenu splines.
    for (ms, a) in [
        (0., 0.),
        (37.5, 0.7219934),
        (75., 0.9294662),
        (112.5, 0.987804),
        (150., 1.),
    ] {
        let [opacity, scale, shift] = opening(ms / 150.);
        assert!((opacity - a).abs() < 0.0004);
        assert!((scale - (0.98 + 0.02 * a)).abs() < 0.00001);
        assert!((shift - (4. - 4. * a)).abs() < 0.002);
    }
    for (ms, a) in [
        (0., 1.),
        (25., 0.5914894),
        (50., 0.1975966),
        (75., 0.039541),
        (100., 0.),
    ] {
        let [opacity, scale, shift] = closing([1., 1., 0.], ms / 100.);
        assert!((opacity - a).abs() < 0.0004);
        assert!((scale - (0.985 + 0.015 * a)).abs() < 0.00001);
        assert_eq!(shift, 0.);
    }
    let [alpha, _, dy] = closing(opening(0.5), 0.5);
    assert!((alpha - 0.18366).abs() < 0.001 && (dy - 0.05575).abs() < 0.002);
}
#[test]
fn rapid_menu_close_keeps_its_current_pose() {
    for p in [0., 0.1, 0.5, 1.] {
        let v = opening(p);
        for (a, b) in v.into_iter().zip(closing(v, 0.)) {
            assert!((a - b).abs() < 1e-6)
        }
        assert_eq!(closing(v, 1.), [0., 0.985, 0.]);
    }
}

pub fn layout(a: R, w: f32, h: f32, natural: f32, n: usize) -> R {
    let width = natural.max(a.2).min(380.).min((w - 16.).max(1.));
    let available = (a.1.max(h - a.bottom()) - 13.).clamp(38., 384.);
    let count = n.min(((available - 10.) / 28.) as usize).max(1);
    let height = 10. + count as f32 * 28.;
    let y = if a.bottom() + height + 13. <= h {
        a.bottom() + 5.
    } else {
        a.1 - height - 5.
    };
    R(
        a.0.clamp(8., (w - width - 8.).max(8.)),
        y.clamp(8., (h - height - 8.).max(8.)),
        width,
        height,
    )
}
pub fn rows(r: R) -> usize {
    (((r.3 - 10.) / 28.).round() as usize).max(1)
}
pub fn reveal(start: usize, index: usize, count: usize, last: usize) -> usize {
    start
        .min(index)
        .max((index + 1).saturating_sub(count))
        .min(last.saturating_sub(count))
}
pub fn scroll(
    lines: u32,
    amount: f32,
    remainder: &mut f32,
    count: usize,
    at: usize,
    len: usize,
) -> usize {
    let steps = if lines == u32::MAX {
        count
    } else {
        lines as usize
    };
    let delta = *remainder - amount * steps as f32;
    *remainder = delta.fract();
    at.saturating_add_signed(delta as isize)
        .min(len.saturating_sub(count))
}

pub fn row(r: R, scroll: bool, i: usize) -> R {
    R(
        r.0 + 5.,
        r.1 + 5. + i as f32 * 28.,
        r.2 - if scroll { 15. } else { 10. },
        28.,
    )
}
pub fn trash(r: R) -> R {
    R(r.right() - 30., r.1, 30., r.3)
}

#[derive(Clone, Copy, Default)]
pub struct MenuRow<'a> {
    /// Optional shortcut separated by a tab.
    pub title: &'a str,
    pub icon: &'static str,
    pub checked: bool,
    pub selected: bool,
    pub gutter: bool,
    pub separator: bool,
    pub delete: bool,
    /// Width reserved after the checkmark column for host-provided artwork.
    pub leading: f32,
}
impl<L: Skin> Board<'_, L> {
    pub fn menu_row(&mut self, rect: R, id: &str, item: MenuRow<'_>) {
        self.menu_item(rect, id, item, Value::Null)
    }
    pub fn menu_item(&mut self, rect: R, id: &str, item: MenuRow<'_>, data: Value) {
        let alpha = self.opacity;
        let selected = item.selected;
        if item.separator {
            self.k.rect(
                R(rect.0 + 7., rect.1 - 0.5, rect.2 - 14., 1.),
                self.t.menu_line,
                alpha,
                0.,
            )
        }
        if selected {
            self.k
                .button_fill(rect.center(rect.2, 24.), self.t.selected, alpha)
        }
        let fg = if selected {
            self.t.on_accent
        } else {
            self.t.text
        };
        let full = self.lang.text(item.title);
        let (title, chord) = full.split_once('\t').unwrap_or((full, ""));
        let inset = if item.gutter || item.checked || !item.icon.is_empty() {
            27.
        } else {
            9.
        } + item.leading;
        let delete = item.delete;
        let tail = if delete {
            30.
        } else if chord.is_empty() {
            0.
        } else {
            (chord.chars().count() as f32 * 7.4 + 10.).min(rect.2 * 0.55)
        };
        if item.checked {
            self.txt(R(rect.0 + 4., rect.1, 16., rect.3), "✓", 12., true, 1, fg)
        } else if !item.icon.is_empty() {
            self.anim(id, None);
            let scale = self.icon_scale(id);
            self.k.icon_scaled(
                item.icon,
                R(rect.0 + 4., rect.1, 18., rect.3),
                14.,
                scale,
                fg,
                alpha,
            )
        }
        if delete {
            self.k.icon(
                "delete",
                trash(rect),
                14.,
                if selected { fg } else { self.t.muted },
                alpha,
            )
        } else if !chord.is_empty() {
            self.txt(
                R(rect.right() - tail - 7., rect.1, tail, rect.3),
                chord,
                12.,
                false,
                2,
                if selected { fg } else { self.t.muted },
            )
        }
        self.txt(
            R(
                rect.0 + inset,
                rect.1,
                (rect.2 - inset - tail - 7.).max(1.),
                rect.3,
            ),
            title,
            13.,
            false,
            0,
            fg,
        );

        if !id.is_empty() {
            self.hit(rect, id, "", data);
            self.name(id, title, Kind::MenuItem);
        }
    }
}

/// Draw the backdrop and anchor the animation to the nearest edge. The guard
/// restores the transform and compositing layer after the last row is painted.
pub fn card(
    k: &crate::Ink,
    theme: crate::Theme,
    r: R,
    anchor: R,
    [alpha, scale, shift]: [f32; 3],
    compact: bool,
) -> crate::ink::PopupPaint<'_> {
    let pivot = anchor.x().clamp(r.0, r.right());
    let (edge, dy) = if r.1 >= anchor.1 {
        (r.1, -shift)
    } else {
        (r.bottom(), shift)
    };
    let surface = k.popup_layer(r, transform([pivot, edge], scale, 0., dy), alpha);
    if compact {
        k.surface(
            r,
            15.,
            Some(theme.menu),
            Some(theme.menu_line),
            surface.alpha,
        );
    } else {
        k.menu_backdrop(r, r, theme.menu, theme.menu_line, theme.dark, surface.alpha);
    }
    surface
}
