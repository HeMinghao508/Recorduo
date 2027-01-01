//! Reusable MacStyle controls. All state lives with the caller, including
//! the edit cursor. IDs are supplied by the host and do not select a style.
use crate::{Board, ButtonSpec, R, Skin, access::Kind, blend_rgb};

/// Presentation for a single-line entry. Passwords are masked before measuring
/// or rendering, so the glyph cache and hit tree never receive the secret.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Search,
    Password,
}

/// Single-line UTF-8 edit buffer. Feed committed characters (including IME
/// results) to insert, and editing keys to key. The caret is a byte boundary.
#[derive(Default)]
pub struct Entry {
    text: String,
    caret: usize,
    all: bool,
}
impl From<&str> for Entry {
    fn from(s: &str) -> Self {
        let text: String = s.chars().filter(|c| !c.is_control()).collect();
        Self {
            caret: text.len(),
            text,
            all: false,
        }
    }
}
impl Entry {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.all = false
    }
    pub fn select_all(&mut self) {
        self.all = !self.text.is_empty();
        self.caret = self.text.len()
    }
    pub fn has_selection(&self) -> bool {
        self.all
    }
    /// Limit input by Unicode scalar count, not by UTF-8 storage length.
    pub fn insert(&mut self, ch: char, limit: usize) {
        if ch.is_control() || limit == 0 {
            return;
        }
        if self.all {
            self.clear()
        }
        if self.text.chars().count() < limit {
            self.text.insert(self.caret, ch);
            self.caret += ch.len_utf8();
        }
    }
    /// Windows virtual keys. Pass Ctrl+A to select_all separately.
    pub fn key(&mut self, key: u16) -> bool {
        let before = self.text[..self.caret]
            .chars()
            .next_back()
            .map_or(0, char::len_utf8);
        let after = self.text[self.caret..]
            .chars()
            .next()
            .map_or(0, char::len_utf8);
        match key {
            8 | 46 if self.all => self.clear(),
            8 => {
                self.text.replace_range(self.caret - before..self.caret, "");
                self.caret -= before
            }
            46 => self.text.replace_range(self.caret..self.caret + after, ""),
            36 => self.caret = 0,
            35 => self.caret = self.text.len(),
            37 => self.caret = if self.all { 0 } else { self.caret - before },
            39 => {
                self.caret = if self.all {
                    self.text.len()
                } else {
                    self.caret + after
                }
            }
            _ => return false,
        }
        self.all = false;
        true
    }
}

impl<L: Skin> Board<'_, L> {
    /// A segmented choice, sharing the standard button press and selection curves.
    pub fn segmented(&mut self, r: R, items: &[(&str, &str)], selected: usize) {
        if items.is_empty() {
            return;
        }
        self.k
            .button_fill(r.center(r.2, 24.), self.t.control, self.opacity);
        let w = r.2 / items.len() as f32;
        for (i, &(id, label)) in items.iter().enumerate() {
            self.styled(
                R(r.0 + w * i as f32, r.1, w, r.3),
                id,
                label,
                if i == selected { 2 } else { 0 },
                ButtonSpec {
                    choice: true,
                    segment: true,
                    ..Default::default()
                },
            );
        }
    }
    pub fn badge(&self, r: R, title: &str) {
        let face = r.center(r.2, 20.);
        self.k.rect(face, self.t.tint, self.opacity, 10.);
        self.txt(face, title, 11.5, true, 1, self.t.bright);
    }
    pub fn help_button(&mut self, r: R, id: &str, tip: &str) {
        let r = r.center(28., 28.);
        self.hit(r, id, tip, Default::default());
        self.name(id, tip, Kind::Button);
        let (hot, press, _) = self.anim(id, None);
        let alpha = self.opacity
            * if id.is_empty() {
                0.34
            } else {
                1. - 0.32 * press
            };
        let hover = if !id.is_empty() && self.focus == id {
            1.
        } else {
            hot
        };
        self.k.circle(
            r.x(),
            r.y(),
            12.,
            blend_rgb(self.t.control, self.t.dim, 0.18 * hover),
            alpha,
        );
        let _ = self.k.text("?", r, 15., true, 1, self.t.text, alpha);
    }
    pub fn checkbox(&mut self, r: R, id: &str, label: &str, on: bool) {
        self.mark(r, id, label, on, false)
    }
    /// A radio group is a set of buttons bound to the same selected value.
    pub fn radio(&mut self, r: R, id: &str, label: &str, on: bool) {
        self.mark(r, id, label, on, true)
    }
    fn mark(&mut self, r: R, id: &str, label: &str, on: bool, radio: bool) {
        self.hit(r, id, "", (!on || radio).into());
        self.name(id, label, if radio { Kind::Choice } else { Kind::Switch });
        if let Some(hit) = self.hits.last_mut().filter(|h| h.id == id) {
            hit.checked = on
        }
        let (over, press, v) = self.anim(id, Some(on));
        let hot = if !id.is_empty() && self.focus == id {
            1.
        } else {
            over
        };
        let a = self.opacity
            * if id.is_empty() {
                0.34
            } else {
                1. - press * 0.32
            };
        let bg = blend_rgb(
            blend_rgb(self.t.track, self.t.dim, 0.2 * hot),
            self.t.selected,
            v,
        );
        let x = r.0 + 8.;
        let y = r.y();
        if radio {
            self.k.circle(x, y, 8., bg, a);
            self.k.circle(x, y, 2.6, self.t.on_accent, v * a);
        } else {
            self.k
                .surface(R(x - 8., y - 8., 16., 16.), 4.5, Some(bg), None, a);
            let fg = self.t.on_accent;
            self.k.line(x - 4., y, x - 1., y + 3., 2., fg, v * a);
            self.k.line(x - 1., y + 3., x + 4., y - 3.5, 2., fg, v * a);
        }
        self.txt(
            R(r.0 + 22., r.1, r.2 - 22., r.3),
            label,
            13.,
            false,
            0,
            if id.is_empty() {
                self.t.dim
            } else {
                self.t.text
            },
        );
    }
    /// Upper and lower actions are independent. An empty id disables one direction.
    pub fn stepper(&mut self, r: R, up: &str, down: &str) {
        self.k
            .surface(r, 5., Some(self.t.control), None, self.opacity);
        self.divider(r.0 + 3., r.y() - 0.5, r.2 - 6.);
        for (id, sign, title) in [(up, -1., "+"), (down, 1., "−")] {
            let y = r.y() + sign * r.3 * 0.25;
            let row = R(r.0, y - r.3 * 0.25, r.2, r.3 * 0.5);
            self.hit(row, id, title, Default::default());
            self.name(id, title, Kind::Button);
            let (over, press, _) = self.anim(id, None);
            let over = if !id.is_empty() && self.focus == id {
                1.
            } else {
                over
            };
            self.k.rect(row, self.t.dim, 0.13 * self.opacity * over, 4.);
            let a = if id.is_empty() {
                0.28
            } else {
                1. - 0.38 * press
            };
            for dx in [-4., 4.] {
                self.k.line(
                    r.x() + dx,
                    y - sign * 1.8,
                    r.x(),
                    y + sign * 1.8,
                    1.75,
                    self.t.blue,
                    a * self.opacity,
                )
            }
        }
    }
    pub fn text_field(&mut self, r: R, id: &str, entry: &Entry, hint: &str, kind: FieldKind) {
        self.hit(r, id, hint, Default::default());
        self.name(id, hint, Kind::Text);
        let (over, _, amount) = self.anim(id, Some(!id.is_empty() && self.focus == id));
        let active = !id.is_empty() && self.focus == id;
        let a = self.opacity * if id.is_empty() { 0.4 } else { 1. };
        let edge = blend_rgb(
            blend_rgb(self.t.edge, self.t.dim, over * 0.45),
            self.t.blue,
            amount,
        );
        self.k.surface(r, 6., Some(self.t.field), Some(edge), a);
        let pad = if kind == FieldKind::Search {
            self.k.icon(
                "searchShelf",
                R(r.0 + 5., r.1, 18., r.3),
                15.,
                self.t.dim,
                a,
            );
            26.
        } else {
            9.
        };
        let area = R(r.0 + pad, r.1, (r.2 - pad - 8.).max(1.), r.3);
        let mask;
        let (text, prefix) = if kind == FieldKind::Password {
            mask = "•".repeat(entry.text.chars().count());
            (
                mask.as_str(),
                &mask[..entry.text[..entry.caret].chars().count() * '•'.len_utf8()],
            )
        } else {
            (entry.text.as_str(), &entry.text[..entry.caret])
        };
        self.k.clip(area);
        let px = if active {
            self.k.text_width(prefix, 13., false)
        } else {
            0.
        };
        let x = area.0 - (px + 2. - area.2).max(0.);
        let width = self.k.text_width(text, 13., false) + 4.;
        let selected = entry.all && active;
        if selected {
            self.k
                .rect(R(x, area.y() - 9., width, 18.), self.t.tint, a, 2.)
        }
        let (label, fg) = if text.is_empty() {
            (hint, self.t.dim)
        } else {
            (text, self.t.text)
        };
        let _ = self.k.text(
            label,
            R(x, area.1, width.max(area.2), area.3),
            13.,
            false,
            0,
            fg,
            a,
        );
        if active && !selected {
            self.k
                .rect(R(x + px, area.y() - 8., 1.2, 16.), self.t.blue, a, 0.)
        }
        self.k.pop();
    }
    /// None shows the moving 40% capsule. Set animate=false for reduced motion.
    /// The track rectangle is the painted area (normally 8 DIP tall).
    pub fn progress(&mut self, track: R, value: Option<f32>, animate: bool, seconds: f32) {
        let radius = track.3 * 0.5;
        self.k.rect(track, self.t.control, self.opacity, radius);
        let (x, w) = if let Some(p) = value {
            (track.0, track.2 * p.clamp(0., 1.))
        } else {
            self.more |= animate;
            let offset = if animate {
                pending_offset(seconds)
            } else {
                0.5
            };
            (track.0 + track.2 * 0.6 * offset, track.2 * 0.4)
        };
        if w > 0. {
            self.k.rect(
                R(x, track.1, w, track.3),
                self.t.selected,
                self.opacity,
                radius,
            )
        }
    }
}

// The MacStyle pending capsule covers 40% and alternates each 1.2 seconds.
// Resolve the CSS ease-in-out x curve before evaluating y.
pub fn pending_offset(seconds: f32) -> f32 {
    let phase = (seconds / 1.2).rem_euclid(2.);
    let t = 1. - (phase - 1.).abs();
    if t == 0. || t == 1. {
        return t;
    }
    let (mut a, mut b) = (0., 1.);
    for _ in 0..14 {
        let u = (a + b) * 0.5;
        let x = u * (1.26 + u * (-0.78 + 0.52 * u));
        if x < t { a = u } else { b = u }
    }
    let u = (a + b) * 0.5;
    u * u * (3. - 2. * u)
}

#[cfg(test)]
mod tests {
    use super::Entry;
    #[test]
    fn field_respects_unicode_boundaries_and_replaces_selection() {
        let mut value = Entry::from("你好👋");
        value.key(37);
        value.key(8);
        value.insert('们', 3);
        assert_eq!(value.text(), "你们👋");
        value.key(46);
        assert_eq!(value.text(), "你们");
        value.select_all();
        value.insert('A', 1);
        value.insert('B', 1);
        assert_eq!(value.text(), "A");
    }
}
