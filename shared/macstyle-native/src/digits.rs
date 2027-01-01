//! Column-based transitions. The value applied by the control is always
//! the current value. Only its readout has temporal state.
use super::*;
use std::ops::Range;

const BLANK: u8 = 10;
const ROLL: f32 = 0.29;
const REFLOW: f32 = 0.24;

// Fraction of displacement left. Zero velocity at both ends, with the
// fastest part early enough to leave a longer, softer landing.
fn tail(left: f32) -> f32 {
    left.powi(4) * (5. - 4. * left)
}

#[derive(Clone, Copy, Debug)]
struct Glyph {
    number: u8,
    y: f32,
    alpha: f32,
}
impl Glyph {
    fn settled(number: u8) -> Self {
        Self {
            number,
            y: 0.,
            alpha: 1.,
        }
    }
    fn toward(&mut self, y: f32, alpha: f32, t: f32) {
        self.y += (y - self.y) * t;
        self.alpha += (alpha - self.alpha) * t;
    }
}

#[derive(Clone, Copy, Debug)]
struct Column {
    // Order of the number in the label, then its base-ten place.
    key: (u8, i8),
    x: f32,
    target: Glyph,
    previous: Glyph,
    exit: f32,
    remaining: f32,
    age: f32,
    delay: f32,
}
impl Column {
    fn settled(key: (u8, i8), x: f32, digit: u8) -> Self {
        Self {
            key,
            x,
            target: Glyph::settled(digit),
            previous: Glyph {
                number: BLANK,
                y: 0.,
                alpha: 0.,
            },
            exit: 0.,
            remaining: 0.,
            age: 1.,
            delay: 0.,
        }
    }
    fn change(&mut self, digit: u8, dir: f32) {
        if self.target.number == digit {
            return;
        }
        // Shorten both travel and settling time during a continuous sweep.
        // Retarget directly, even if several steps arrived in the same frame.
        let speed = (self.age / 0.15).clamp(0., 1.);
        let distance = 0.28 + 0.48 * speed;
        let duration = (self.age * 1.9).clamp(0.010, ROLL);
        self.delay = 0.;
        if self.remaining > 0. && self.previous.number == digit {
            // On reversal both silhouettes resume exactly where they were.
            std::mem::swap(&mut self.target, &mut self.previous);
            self.remaining = duration.min(0.10 + 0.12 * (1. - self.target.alpha));
        } else {
            // Keep the most visible outgoing glyph and discard stale targets.
            if self.target.alpha >= self.previous.alpha {
                self.previous = self.target
            }
            self.target = Glyph {
                number: digit,
                y: distance * dir,
                alpha: 0.,
            };
            self.remaining = duration;
        }
        // A quick reversal can catch the old digit farther out than the
        // shortened sweep distance. Let it keep travelling away from center.
        self.exit = -dir * distance.max(-dir * self.previous.y + 0.06);
        self.age = 0.;
    }
    fn step(&mut self, dt: f32) -> bool {
        let mut dt = if self.age == 0. { dt.min(1. / 60.) } else { dt };
        if self.delay > 0. {
            let wait = dt.min(self.delay);
            self.delay -= wait;
            dt -= wait;
        }
        let duration = self.remaining + self.age;
        self.age = (self.age + dt).min(1.);
        if self.remaining == 0. {
            return false;
        }
        if dt >= self.remaining {
            *self = Self {
                age: self.age,
                ..Self::settled(self.key, self.x, self.target.number)
            };
            return false;
        }
        // Integrate from this frame's actual pose, also when reversing.
        let before = self.remaining / duration;
        self.remaining -= dt;
        let t = (1. - tail(self.remaining / duration) / tail(before)).clamp(0., 1.);
        self.target.toward(0., 1., t);
        self.previous.toward(self.exit, 0., t);
        true
    }
}

struct Literal {
    range: Range<usize>,
    x: f32,
    width: f32,
}
#[derive(Default)]
pub(super) struct Reading {
    text: String,
    value: f64,
    size: f32,
    bold: bool,
    width: f32,
    reflow: f32,
    reflow_left: f32,
    columns: Vec<Column>,
    literals: Vec<Literal>,
}
impl Reading {
    fn update(
        &mut self,
        text: &str,
        value: f64,
        size: f32,
        bold: bool,
        instant: bool,
        measure: impl Fn(&str) -> f32,
    ) {
        let reset = self.text.is_empty() || instant || self.size != size || self.bold != bold;
        if self.text == text
            && self.size == size
            && self.bold == bold
            && (!instant || (self.reflow_left == 0. && self.columns.iter().all(|c| c.remaining == 0.)))
        {
            return;
        }
        let sign = if value < self.value { -1. } else { 1. };
        let old_width = self.width;
        self.value = value;
        self.size = size;
        self.bold = bold;
        self.text.clear();
        self.text.push_str(text);
        self.literals.clear();
        self.width = 0.;
        let advance = measure("0123456789") / 10.;
        let bytes = text.as_bytes();
        let mut run = 0u8;
        let mut pos = 0;
        let mut count = 0;
        while pos < bytes.len() {
            let start = pos;
            let digits = bytes[pos].is_ascii_digit();
            while pos < bytes.len() && bytes[pos].is_ascii_digit() == digits {
                pos += 1
            }
            if !digits {
                let width = measure(&text[start..pos]);
                self.literals.push(Literal {
                    range: start..pos,
                    x: self.width,
                    width,
                });
                self.width += width;
                continue;
            }
            let fraction = start >= 2
                && matches!(bytes[start - 1], b'.' | b',')
                && bytes[start - 2].is_ascii_digit();
            if !fraction {
                run += 1
            }
            for (i, &n) in bytes[start..pos].iter().enumerate() {
                let key = (
                    run,
                    if fraction {
                        -(i as i8) - 1
                    } else {
                        (pos - start - i - 1) as i8
                    },
                );
                let x = self.width + advance * 0.5;
                let digit = n - b'0';
                let found = self.columns[count..].iter().position(|c| c.key == key);
                if let Some(index) = found {
                    self.columns.swap(count, index + count);
                } else {
                    self.columns.insert(count, Column::settled(key, x, BLANK));
                }
                let wheel = &mut self.columns[count];
                if reset {
                    *wheel = Column::settled(key, x, digit);
                } else {
                    wheel.x = x;
                    wheel.change(digit, sign);
                }
                count += 1;
                self.width += advance;
            }
        }
        if reset {
            self.columns.truncate(count);
            self.reflow = 0.;
            self.reflow_left = 0.;
        } else {
            // Retire a lost leading place in its own slot (100 → 99).
            // Anchor on the units column while the whole label recentres.
            let delta = self.width - old_width;
            if delta.abs() > 0.01 {
                self.reflow = (self.reflow - delta).clamp(-3. * advance, 3. * advance);
                self.reflow_left = REFLOW;
            }
            for column in &mut self.columns[count..] {
                column.x += delta;
                column.change(BLANK, sign);
            }
            // A small lead for the first changing place on discrete edits.
            // Skip the cascade entirely on drags and interrupted transitions.
            let mut delay: f32 = 0.;
            for column in &mut self.columns[..count] {
                if column.remaining == ROLL && column.age == 0. {
                    column.delay = delay;
                    delay = (delay + 0.011).min(0.024);
                }
            }
        }
    }
    fn advance(&mut self, dt: f32) -> bool {
        let mut more = false;
        self.columns.retain_mut(|c| {
            let moving = c.step(dt);
            more |= moving;
            moving || c.target.number != BLANK
        });
        if self.reflow_left > 0. {
            let before = self.reflow_left / REFLOW;
            self.reflow_left = (self.reflow_left - dt).max(0.);
            self.reflow *= tail(self.reflow_left / REFLOW) / tail(before);
            more |= self.reflow_left > 0.;
        }
        more
    }
}

impl<L: Skin> Board<'_, L> {
    /// Animate an already formatted numeric label. Give each label a stable
    /// id distinct from its input. The raw value determines carry direction
    /// across e.g. 99 → 100. Units and punctuation do not roll.
    pub fn rolling_text(
        &mut self,
        id: &str,
        r: R,
        text: &str,
        value: f64,
        size: f32,
        bold: bool,
        align: u8,
        color: u32,
    ) {
        let text = self.lang.text(text);
        if id.is_empty()
            || !value.is_finite()
            || text.len() > 96
            || !(6.0..=96.).contains(&size)
            || !text.as_bytes().iter().any(u8::is_ascii_digit)
        {
            let _ = self.k.text(text, r, size, bold, align, color, self.opacity);
            return;
        }
        let motion = match self.motion.get_mut(id) {
            Some(m) => m,
            None => self.motion.entry(id.to_owned()).or_default(),
        };
        let dt = if motion.used { 0. } else { self.dt.max(0.) };
        motion.used = true;
        let state = motion.reading.get_or_insert_with(Default::default);
        state.update(text, value, size, bold, self.dt >= 1., |s| {
            self.k.text_width(s, size, bold)
        });
        self.more |= state.advance(dt);
        if r.2 <= 0. || r.3 <= 0. || self.opacity <= 0. {
            return;
        }
        if state.width > r.2 + 1. {
            let _ = self.k.text(text, r, size, bold, align, color, self.opacity);
            return;
        }
        let anchor = match align {
            1 => 0.5,
            2 => 1.,
            _ => 0.,
        };
        let start = r.0 + (r.2 - state.width) * anchor;
        let shift = (1. - anchor) * state.reflow;
        self.k.clip(r);
        for mark in &state.literals {
            let s = &text[mark.range.clone()];
            if s.trim().is_empty() {
                continue;
            }
            let area = R(start + shift + mark.x, r.1, mark.width + 2., r.3);
            let _ = self.k.text(s, area, size, bold, 0, color, self.opacity);
        }
        for c in &state.columns {
            for glyph in [c.previous, c.target] {
                if glyph.number == BLANK || glyph.alpha <= 0.002 {
                    continue;
                }
                let blur = (glyph.y.abs() * 2.).min(1.) * 0.90;
                self.k.digit(
                    glyph.number,
                    [start + c.x, r.y()],
                    [shift, glyph.y * size],
                    size,
                    bold,
                    color,
                    self.opacity * glyph.alpha,
                    blur,
                )
            }
        }
        self.k.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(r: &mut Reading, s: &str, value: f64) {
        r.update(s, value, 12., false, false, |s| {
            s.chars().count() as f32 * 7.
        });
    }
    #[test]
    fn rolling_digit_carry_centers_continuously_and_reverses_without_a_queue() {
        let mut r = Reading::default();
        set(&mut r, "99.5%", 99.5);
        let center = |r: &Reading| {
            r.columns.iter().find(|c| c.key == (1, -1)).unwrap().x
                + 0.5 * (r.reflow - r.width)
        };
        let initial = center(&r);
        set(&mut r, "100.5%", 100.5);
        assert_eq!(center(&r), initial);
        assert_eq!(r.columns[3].remaining, 0.);
        assert!(r.columns[2].delay > r.columns[0].delay);
        for _ in 0..5 { assert!(r.advance(1. / 60.)); }
        let during = center(&r);
        assert!(during > initial && during < initial + 3.5);
        set(&mut r, "99.5%", 99.5);
        assert!((center(&r) - during).abs() < 0.001);
        for _ in 0..24 { r.advance(1. / 60.); }
        assert!(!r.advance(0.));
        assert_eq!(r.columns.len(), 3);
        assert_eq!(center(&r), initial);
    }
    #[test]
    fn rolling_digit_eases_and_tracks_the_same_pose_at_different_refresh_rates() {
        let sample = |hz: u32, frames: u32| {
            let mut c = Column::settled((1, 0), 0., 7);
            c.change(8, 1.);
            for _ in 0..frames { c.step(1. / hz as f32); }
            c.target.alpha
        };
        let start = sample(60, 1);
        let middle = sample(60, 6);
        assert!(start > 0. && start < 0.05 && middle > 0.5);
        assert!((sample(120, 12) - middle).abs() < 0.0001);
        assert_eq!(sample(60, 19), 1.);
    }
    #[test]
    fn rolling_digit_changes_only_the_right_place_and_its_direction() {
        let mut r = Reading::default();
        set(&mut r, "19% · 0.22 s", 19.);
        set(&mut r, "20% · 0.23 s", 20.);
        assert_eq!(r.columns.len(), 5);
        assert_eq!(
            r.columns
                .iter()
                .map(|d| d.target.number)
                .collect::<Vec<_>>(),
            [2, 0, 0, 2, 3]
        );
        assert_eq!(
            r.columns
                .iter()
                .map(|d| d.remaining > 0.)
                .collect::<Vec<_>>(),
            [true, true, false, false, true]
        );
        assert!(r.columns[1].target.y > 0.);
        let x = r.columns[3].x;
        set(&mut r, "20% · 0.235 s", 20.1);
        assert_eq!(r.columns[3].x, x);
        assert_eq!(r.columns[3].remaining, 0.);
        for c in &mut r.columns {
            c.step(0.02);
            c.step(0.25);
        }
        set(&mut r, "19% · 0.22 s", 19.);
        assert!(r.columns[1].target.y < 0.);
        assert_eq!(r.columns[3].remaining, 0.);
    }
    #[test]
    fn rolling_digit_reverses_continuously_and_drops_intermediate_steps() {
        let mut c = Column::settled((0, 0), 0., 5);
        c.change(6, 1.);
        c.step(1. / 60.);
        c.step(1. / 60.);
        let peak = c.target;
        let old = c.previous;
        c.change(5, -1.);
        assert_eq!((c.target.y, c.target.alpha), (old.y, old.alpha));
        assert_eq!((c.previous.y, c.previous.alpha), (peak.y, peak.alpha));
        c.step(1. / 120.);
        assert!(c.target.y > old.y && c.previous.y > peak.y);
        for n in 0u32..300 {
            c.change((n % 10) as u8, 1.);
            c.step(1. / 144.);
            assert_eq!(c.target.number, (n % 10) as u8);
            if n > 4 {
                assert!(c.target.alpha > 0.72)
            }
        }
        assert!(!c.step(0.04));
        assert_eq!(c.target.number, 9);
        assert_eq!((c.target.alpha, c.target.y), (1., 0.));
        assert_eq!(c.previous.alpha, 0.);
    }
    #[test]
    fn rolling_digit_carries_keep_units_and_disabled_motion_snaps() {
        let mut r = Reading::default();
        set(&mut r, "9.5×", 9.5);
        set(&mut r, "19.5×", 19.5);
        assert!(r.columns[0].remaining > 0.);
        assert!(r.columns[1..].iter().all(|c| c.remaining == 0.));
        for c in &mut r.columns {
            c.step(0.015);
            c.step(0.2);
        }
        set(&mut r, "9.5×", 9.5);
        let exiting = r.columns.last().unwrap();
        assert_eq!((exiting.target.number, exiting.previous.number), (BLANK, 1));
        assert!(exiting.remaining > 0.);
        r.update("20.0×", 20., 12., false, true, |_| 10.);
        assert!(
            r.columns
                .iter()
                .all(|c| c.remaining == 0. && c.target.alpha == 1.)
        );
    }
}
