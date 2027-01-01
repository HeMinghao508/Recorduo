//! Immediate-mode controls. All coordinates are logical device-independent pixels.
#[path = "digits.rs"]
mod digits;
use crate::{Ink, Kind, Label, R, access, range};
use serde_json::{Value, json};
use std::collections::HashMap;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
};
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub base: u32,
    pub stage: u32,
    pub hover: u32,
    pub panel: u32,
    pub control: u32,
    pub field: u32,
    pub text: u32,
    pub muted: u32,
    pub edge: u32,
    pub blue: u32,
    pub selected: u32,
    pub on_accent: u32,
    pub menu: u32,
    pub track: u32,
    pub tint: u32,
    pub bright: u32,
    pub menu_line: u32,
    pub dim: u32,
    pub red: u32,
    pub timeline: u32,
}
impl Theme {
    // Keep the saturated primary fill separate from the quiet selection on cards.
    const PRIMARY: u32 = 0x3478f6;
    const SEGMENT: u32 = 0x3375f0;
    pub fn new(light: bool) -> Self {
        if light {
            Self {
                dark: false,
                base: 0xffffff,
                stage: 0xf6f6f6,
                hover: 0x11000000,
                panel: 0xf7f7f7,
                control: 0xe5e5e5,
                field: 0xffffff,
                text: 0x262626,
                muted: 0x606064,
                edge: 0xe5e5e5,
                blue: Self::PRIMARY,
                selected: Self::PRIMARY,
                on_accent: 0xffffff,
                menu: 0xf9f9f9,
                track: 0xeaeaea,
                tint: 0xe2edff,
                bright: 0x164eaf,
                menu_line: 0xd4d4d4,
                dim: 0x747479,
                red: 0xdf3f38,
                timeline: 0xf2f2f3,
            }
        } else {
            Self {
                dark: true,
                base: 0x101010,
                stage: 0x0d0d0d,
                hover: 0x18ffffff,
                panel: 0x1b1b1b,
                control: 0x303032,
                field: 0x141416,
                text: 0xf1f1f1,
                muted: 0xbdbdbd,
                edge: 0x343434,
                blue: 0x72a6ff,
                selected: Self::PRIMARY,
                on_accent: 0xffffff,
                menu: 0x1e1e1e,
                track: 0x383838,
                tint: 0x213658,
                bright: 0xc6dbff,
                menu_line: 0x3b3b3b,
                dim: 0x929299,
                red: 0xff695e,
                timeline: 0x121213,
            }
        }
    }
}
#[derive(Clone, Default, Debug)]
pub struct Hit {
    pub id: String,
    pub r: R,
    pub tip: String,
    pub meta: Value,
    pub checked: bool,
    pub label: Option<Box<access::Label>>,
}
#[derive(Default)]
pub struct Motion {
    reading: Option<Box<digits::Reading>>,
    over: Tween,
    press: Tween,
    icon_offset: f32,
    icon_speed: f32,
    icon_dt: f32,
    tween: Option<Tween>,
    reveal: Option<Tween>,
    base: u8,
    accent: u8,
    pub tap: bool,
    pub used: bool,
}
#[derive(Default)]
pub struct Tween {
    origin: f32,
    target: f32,
    elapsed: f32,
    value: f32,
}
impl Tween {
    pub fn at(on: bool) -> Self {
        let value = u8::from(on) as f32;
        Self {
            origin: value,
            target: value,
            elapsed: 1.,
            value,
        }
    }
    pub fn update(&mut self, on: bool, dt: f32, duration: f32, power: i32) -> (f32, bool) {
        let target = u8::from(on) as f32;
        if self.value == target || dt >= 1. || duration <= 0. {
            if self.target != target || self.value != target {
                *self = Self::at(on);
            }
            return (target, false);
        }
        if target != self.target {
            self.origin = self.value;
            self.elapsed = 0.;
            self.target = target;
        }
        self.elapsed += dt.max(0.);
        if self.elapsed >= duration {
            *self = Self::at(on);
            return (target, false);
        }
        if self.elapsed > 0. {
            let remaining = 1. - self.elapsed / duration;
            self.value = target + (self.origin - target) * remaining.powi(power);
        }
        (self.value, self.value != target)
    }

    // A new target was observed this frame. Don't charge it for the preceding
    // idle interval. In-flight motion still catches up after a missed frame.
    fn step(&mut self, on: bool, dt: f32, duration: f32, power: i32, more: &mut bool) {
        let dt = if dt < 1. && on != (self.target == 1.) {
            dt.min(1. / 60.)
        } else {
            dt
        };
        *more |= self.update(on, dt, duration, power).1;
    }
}
impl Motion {
    // Closed-form critically damped response. A reversal changes only the
    // destination, so both position and velocity survive pointer jitter.
    fn icon_scale(&mut self, more: &mut bool) -> f32 {
        let dt = std::mem::take(&mut self.icon_dt);
        let target = -0.06 * self.press.target;
        if dt >= 1. {
            self.icon_offset = 0.;
            self.icon_speed = 0.;
        } else if dt > 0. && (self.icon_offset != target || self.icon_speed != 0.) {
            let w = 34.;
            let decay = (-w * dt).exp();
            let delta = self.icon_offset - target;
            let travel = (self.icon_speed + w * delta) * dt;
            self.icon_offset = target + (delta + travel) * decay;
            self.icon_speed = (self.icon_speed - w * travel) * decay;
            if (self.icon_offset - target).abs() < 0.0005 && self.icon_speed.abs() < 0.015 {
                self.icon_offset = target;
                self.icon_speed = 0.;
            } else {
                *more = true;
            }
        }
        1. + self.icon_offset
    }

    pub fn phase(&self) -> (f32, f32, f32) {
        (
            self.over.value,
            self.press.value,
            self.tween.as_ref().map_or(0., |t| t.value),
        )
    }

    pub fn advance(
        &mut self,
        hot: bool,
        down: bool,
        active: Option<bool>,
        slider: bool,
        dt: f32,
    ) -> bool {
        // Several views can expose the same command in one paint pass.
        if self.used && dt < 1. {
            return false;
        }
        self.used = true;
        let mut more = false;
        self.over
            .step(hot, dt, if hot { 0.10 } else { 0.16 }, 1, &mut more);
        // Press and release may both arrive before this paint. In that case
        // finish a short attack, then let the normal release take over.
        self.tap &= !down && dt < 1.;
        let pressing = down || self.tap;
        // Hover affects color only. Moving across the edge during a release
        // must not restart or slow the icon's return to its original size.
        let changed = pressing != (self.press.target > 0.);
        self.icon_dt = if changed && dt < 1. { dt.min(1. / 60.) } else { dt };
        let duration = match (slider, pressing) {
            (true, true) => 0.10,
            (true, false) => 0.15,
            (false, true) => 0.065,
            (false, false) => 0.115,
        };
        self.press.step(pressing, dt, duration, 2, &mut more);
        if self.tap && (self.press.value >= 0.65 || self.press.elapsed >= 0.033) {
            self.tap = false;
            more = true;
        }
        if let Some(on) = active {
            self.tween
                .get_or_insert_with(|| Tween::at(on))
                .step(on, dt, 0.135, 3, &mut more)
        }
        more
    }
}

pub fn blend_rgb(from: u32, to: u32, amount: f32) -> u32 {
    if amount <= 0. || from == to {
        return from;
    }
    if amount >= 1. {
        return to;
    }
    let channel = |shift: u32| {
        let a = ((from >> shift) & 255) as f32;
        let b = ((to >> shift) & 255) as f32;
        ((a + (b - a) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}
pub fn effects_enabled() -> bool {
    let mut on: i32 = 1;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut on as *mut i32).cast(),
            0,
        );
    }
    on != 0
}
pub fn curve(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

/// Per-button presentation. Defaults are a standard text button with a
/// 24 DIP face and 28 DIP hit target. No command names are reserved.
#[derive(Clone, Copy, Debug)]
pub struct ButtonSpec {
    pub choice: bool,
    pub segment: bool,
    pub field: bool,
    pub promotional: bool,
    pub compact: bool,
    pub tight: bool,
    pub blank: bool,
    pub full_row: bool,
    pub chrome: bool,
    pub close: bool,
    pub menu: bool,
    pub symbol_size: f32,
    pub padding: (f32, f32),
    pub glyph: &'static str,
    pub leading: &'static str,
    pub suffix: &'static str,
}
impl Default for ButtonSpec {
    fn default() -> Self {
        Self {
            choice: false,
            segment: false,
            field: false,
            promotional: false,
            compact: false,
            tight: false,
            blank: false,
            full_row: true,
            chrome: false,
            close: false,
            menu: false,
            symbol_size: 14.,
            padding: (9., 4.),
            glyph: "",
            leading: "",
            suffix: "",
        }
    }
}
pub fn inset(r: R, x: f32, y: f32) -> R {
    let x = x.min((r.2 - 1.).max(0.) * 0.5);
    let y = y.min((r.3 - 1.).max(0.) * 0.5);
    R(r.0 + x, r.1 + y, r.2 - 2. * x, r.3 - 2. * y)
}
impl ButtonSpec {
    pub fn bounds(&self, r: R, s: &str) -> R {
        if r.3 >= 28. || s.is_empty() || self.tight {
            r
        } else {
            r.center(r.2, 28.)
        }
    }
    pub fn face(&self, r: R, s: &str) -> R {
        if r.3 > 40. || (self.full_row && s.is_empty() && r.3 > 32.) {
            r
        } else {
            r.center(r.2, r.3.min(24.))
        }
    }
    pub fn content(&self, r: R, s: &str) -> R {
        if s.chars().count() == 1 {
            r
        } else {
            inset(r, self.padding.0, self.padding.1)
        }
    }
}

/// Hosts can supply translations, semantic labels and per-command presentation.
/// The default skin () shows text literally and never interprets an ID.
pub trait Skin: Copy {
    /// Localized built-in prompt, independent of arbitrary user text.
    fn prompt(self, label: &str) -> &str {
        label
    }
    fn text(self, label: &str) -> &str {
        label
    }
    fn wide(self) -> bool {
        false
    }
    fn spec(self, _id: &str, _s: &str) -> ButtonSpec {
        ButtonSpec::default()
    }
    fn listening(self) -> bool {
        true
    }
    fn accessible(self, _id: &str, s: &str, tip: &str, kind: Kind) -> Option<Box<Label>> {
        let name = if s.is_empty() { tip } else { s };
        Some(Box::new(Label {
            name: self.text(name).to_owned(),
            kind,
        }))
    }
    fn reset_caption(self) -> &'static str {
        "Reset"
    }
    fn disclosure_amount(self, _id: &str, _on: bool, _elapsed: f32, amount: f32) -> f32 {
        amount
    }
    fn slider_motion(self, _id: &str) -> bool {
        false
    }
    fn scroll_style(self, _id: &str) -> ScrollStyle {
        ScrollStyle::Plain
    }
}
impl Skin for () {
    fn prompt(self, label: &str) -> &str {
        label.split_once('|').map_or(label, |(name, _)| name)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollStyle {
    Plain,
    Inset,
    Rows(f32),
}
pub struct Board<'a, L: Skin = ()> {
    pub pointer: [f32; 2],
    pub k: &'a Ink,
    pub t: Theme,
    pub dt: f32,
    pub lang: L,
    pub focus: &'a str,
    pub hot: &'a str,
    pub pressed: &'a str,
    pub hits: Vec<Hit>,
    pub motion: &'a mut HashMap<String, Motion>,
    pub more: bool,
    pub clip: Option<R>,
    pub opacity: f32,
}
impl<L: Skin> Board<'_, L> {
    pub fn txt(&self, r: R, s: &str, size: f32, bold: bool, align: u8, c: u32) {
        let _ = self
            .k
            .text(self.lang.text(s), r, size, bold, align, c, self.opacity);
    }
    pub fn label(&self, r: R, s: &str) {
        self.txt(r, s, 13., false, 0, self.t.text)
    }
    pub fn sub(&self, r: R, s: &str) {
        self.txt(r, s, 12., false, 0, self.t.muted)
    }
    pub fn card(&self, r: R) {
        self.k
            .surface(r, 14., Some(self.t.panel), Some(self.t.edge), 1.)
    }
    pub fn divider(&self, x: f32, y: f32, w: f32) {
        self.k
            .rect(R(x, y, w, 1.), self.t.edge, 0.84 * self.opacity, 0.)
    }
    pub fn spinner(&mut self, x: f32, y: f32, animate: bool, seconds: f32) {
        // Cross-fade successive spokes continuously, including on fast displays.
        let phase = if animate {
            (seconds * 12.).rem_euclid(8.)
        } else {
            0.
        };
        for i in 0..8 {
            let (dx, dy) = (std::f32::consts::FRAC_PI_4 * i as f32).sin_cos();
            let at = (i as f32 - phase.floor()).rem_euclid(8.);
            let next = (at - 1.).rem_euclid(8.);
            let alpha = self.opacity * (0.18 + 0.11 * (at + (next - at) * phase.fract()));
            self.k.line(
                x + dx * 4.,
                y - dy * 4.,
                x + dx * 8.,
                y - dy * 8.,
                2.,
                self.t.muted,
                alpha,
            );
        }
        self.more |= animate;
    }
    pub fn hit(&mut self, r: R, id: &str, tip: &str, meta: Value) {
        if id.is_empty() {
            return;
        }
        let r = if let Some(c) = self.clip {
            r.intersect(c)
        } else {
            r
        };
        if r.2 > 0. && r.3 > 0. {
            self.hits.push(Hit {
                r,
                id: id.into(),
                tip: self.lang.text(tip).into(),
                meta,
                checked: false,
                label: None,
            })
        }
    }
    pub fn reset_label(&mut self, r: R, id: &str, label: &str, tip: &str, value: Value) {
        self.hit(r, id, tip, value);
        if self.lang.listening() {
            let name = format!("{} {}", self.lang.reset_caption(), self.lang.text(label));
            self.name(id, &name, access::Kind::Button)
        }
    }
    pub fn name(&mut self, id: &str, label: &str, kind: access::Kind) {
        if !id.is_empty()
            && self.lang.listening()
            && let Some(hit) = self.hits.last_mut().filter(|h| h.id == id)
        {
            hit.label = self.lang.accessible(id, label, &hit.tip, kind);
        }
    }
    pub fn phase(&self, id: &str) -> (f32, f32, f32) {
        self.motion
            .get(id)
            .filter(|m| m.used)
            .map_or((0., 0., 0.), Motion::phase)
    }
    /// Call after anim/control. All artwork for a command shares one step.
    pub fn icon_scale(&mut self, id: &str) -> f32 {
        self.motion.get_mut(id).filter(|m| m.used)
            .map_or(1., |m| m.icon_scale(&mut self.more))
    }
    fn animate(
        &mut self,
        id: &str,
        hot: bool,
        active: Option<bool>,
        slider: bool,
    ) -> (f32, f32, f32) {
        if id.is_empty() {
            // Disabled controls share an empty ID but may have opposite
            // values. Never retarget one animation back and forth for them.
            return (0., 0., u8::from(active == Some(true)) as f32);
        }
        let m = match self.motion.get_mut(id) {
            Some(m) => m,
            None => self.motion.entry(id.to_owned()).or_default(),
        };
        self.more |= m.advance(hot, self.pressed == id, active, slider, self.dt);
        m.phase()
    }
    pub fn anim(&mut self, id: &str, active: Option<bool>) -> (f32, f32, f32) {
        self.animate(id, self.hot == id, active, self.lang.slider_motion(id))
    }
    pub fn disclosure(&mut self, r: R, id: &str, label: &str, on: bool) -> f32 {
        self.button(r, id, "", 0, "", json!(!on));
        self.name(id, label, access::Kind::Button);
        let mut disabled = Tween::at(on);
        let tween = match self.motion.get_mut(id) {
            Some(m) => m.reveal.get_or_insert_with(|| Tween::at(on)),
            None => &mut disabled,
        };
        let (amount, more) = tween.update(on, self.dt, 0.26, 4);
        let details = self.lang.disclosure_amount(id, on, tween.elapsed, amount);
        self.more |= more;
        let (sin, cos) = (amount * std::f32::consts::FRAC_PI_2).sin_cos();
        let x = r.0 + 12.;
        let y = r.y();
        for sign in [-1., 1.] {
            self.k.line(
                x - 2. * cos + sign * 4. * sin,
                y - 2. * sin - sign * 4. * cos,
                x + 2. * cos,
                y + 2. * sin,
                1.5,
                self.t.muted,
                self.opacity,
            )
        }
        self.txt(
            R(x + 13., r.1, r.2 - 26., r.3),
            label,
            13.,
            true,
            0,
            self.t.text,
        );
        details
    }
    pub fn btn(&mut self, r: R, id: &str, s: &str, style: u8) {
        self.button(r, id, s, style, "", Value::Null)
    }
    pub fn button(&mut self, r: R, id: &str, s: &str, style: u8, tip: &str, data: Value) {
        self.control(r, id, s, style, tip, data, self.lang.spec(id, s))
    }
    pub fn styled(&mut self, r: R, id: &str, s: &str, style: u8, spec: ButtonSpec) {
        self.control(r, id, s, style, "", Value::Null, spec)
    }
    pub fn control(
        &mut self,
        r: R,
        id: &str,
        s: &str,
        style: u8,
        tip: &str,
        data: Value,
        spec: ButtonSpec,
    ) {
        let r = spec.bounds(r, s);
        self.hit(r, id, tip, data);
        let choice = spec.choice;
        self.name(
            id,
            s,
            if choice {
                access::Kind::Choice
            } else {
                access::Kind::Button
            },
        );
        let selected = matches!(style, 2 | 5);
        if choice && let Some(last) = self.hits.last_mut().filter(|h| h.id == id) {
            last.checked = selected;
        }
        let (mut over, press, on) = self.anim(id, Some(selected));
        // The same accent can fade into a transparent rail tile or an
        // opaque option. Keep both paint styles across a reversal.
        let (base, accent) = if let Some(m) = self.motion.get_mut(id) {
            if selected {
                m.accent = style
            } else {
                m.base = style
            }
            (m.base, m.accent)
        } else {
            (style, style)
        };
        if self.focus == id && !id.is_empty() {
            over = over.max(0.85)
        }
        let alpha = (if id.is_empty() {
            0.34
        } else {
            1. - 0.32 * press
        }) * self.opacity;
        let layer = self.k.opacity_layer(r.pad(-1.), alpha);
        let a = if layer.is_some() { 1. } else { alpha };
        let p = spec.face(r, s);
        let field = base == 1 && spec.field;
        let offer = spec.promotional && accent == 5;
        let fill = |c, alpha| self.k.button_fill(p, c, alpha);
        let fg = if style == 3 {
            fill(self.t.red, a);
            self.t.on_accent
        } else if on > 0. {
            let (color, label) = if offer {
                if self.t.dark {
                    (0x443673, 0xf1edff)
                } else {
                    (0xe5deff, 0x4527ac)
                }
            } else if accent == 2 {
                let segment = spec.segment || choice;
                (
                    if segment {
                        Theme::SEGMENT
                    } else {
                        self.t.selected
                    },
                    self.t.on_accent,
                )
            } else {
                (self.t.tint, self.t.bright)
            };
            if base == 0 {
                fill(color, a * on)
            } else {
                fill(blend_rgb(self.t.control, color, on), a)
            }
            blend_rgb(self.t.text, label, on)
        } else {
            if field {
                self.k.surface(
                    p,
                    6.,
                    Some(self.t.field),
                    Some(blend_rgb(self.t.edge, self.t.dim, over * 0.45)),
                    a,
                );
            } else if base != 0 {
                fill(self.t.control, a)
            }
            self.t.text
        };
        if over > 0. && !field {
            let hover = if spec.close { 0xffd63238 } else { self.t.hover };
            fill(hover & 0xffffff, a * over * (hover >> 24) as f32 / 255.);
        }
        if s.is_empty() && spec.blank {
            return;
        }
        if !spec.suffix.is_empty() {
            let label = self.k.text_width(s, 13., true).min((p.2 - 102.).max(20.));
            let ext = self.k.text_width(spec.suffix, 11., false);
            let x = p.x() - (17. + label + 4. + ext) * 0.5;
            let scale = self.icon_scale(id);
            self.k.symbol_scaled('\u{e8a5}', R(x, p.1, 11., p.3), 11., scale, self.t.muted, a);
            for (text, offset, width, px, bold, color) in [
                (s, 17., label, 13., true, fg),
                (spec.suffix, 21. + label, ext, 11., false, self.t.dim),
            ] {
                let _ = self
                    .k
                    .text(text, R(x + offset, p.1, width, p.3), px, bold, 1, color, a);
            }
            return;
        }
        // Keep the disclosure arrow on a separate baseline.
        let secondary = if accent == 2 {
            blend_rgb(self.t.muted, self.t.on_accent, on)
        } else {
            self.t.muted
        };
        let label = self.lang.text(s);
        if let Some(value) = label.strip_suffix('⌄') {
            let compact = spec.compact;
            let inset = if compact { 7. } else { 9. };
            let size = if compact { 12. } else { 13. };
            let _ = self.k.text(
                value.trim_end(),
                R(p.0 + inset, p.1, p.2 - inset - 19., p.3),
                size,
                false,
                0,
                fg,
                a,
            );
            // A paired disclosure denotes a pop-up choice, distinct from a command menu.
            let x = p.right() - 11.;
            for sign in [-1., 1.] {
                let y = p.y() + sign * 1.5;
                for dx in [-2.8, 2.8] {
                    self.k.line(x + dx, y, x, y + sign * 2.7, 1.45, fg, a);
                }
            }
            return;
        }
        if let Some(symbol @ '\u{e000}'..='\u{f8ff}') = s.chars().next() {
            let scale = self.icon_scale(id);
            let chrome = spec.chrome;
            let text = self.lang.text(&s[symbol.len_utf8()..]);
            let menu = spec.menu && !text.is_empty();
            let text = text.trim_end_matches('\u{e70d}').trim_end();
            if menu {
                self.k.symbol_scaled(symbol, R(p.0 + 8., p.1, 17., p.3), 15., scale, secondary, a);
                let _ = self.k.text(
                    text,
                    R(p.0 + 30., p.1, p.2 - 51., p.3),
                    if self.lang.wide() { 12. } else { 13. },
                    false,
                    0,
                    fg,
                    a,
                );
                self.k.symbol('\u{e70d}', R(p.right() - 20., p.1 + 0.5, 12., p.3), 10., secondary, a);
                return;
            }
            if offer && style == 5 && !text.is_empty() {
                self.k.symbol_scaled(symbol, R(p.0, p.1, 31., p.3), 15., scale, fg, a);
                let _ = self
                    .k
                    .text(text, R(p.0 + 30., p.1, p.2 - 40., p.3), 12., true, 0, fg, a);
                return;
            }
            let size = spec.symbol_size;
            let text_w = self
                .k
                .text_width(text, 13., style == 2)
                .min((p.2 - 24.).max(0.));
            let group = if text.is_empty() {
                size
            } else {
                size + 6. + text_w
            };
            let x = p.x() - group * 0.5;
            self.k.symbol_scaled(
                symbol,
                R(x - 1., p.1, size + 2., p.3),
                size,
                scale,
                if chrome { self.t.muted } else { fg },
                a,
            );
            if !text.is_empty() {
                let _ = self.k.text(
                    text,
                    R(x + size + 6., p.1, text_w, p.3),
                    13.,
                    style == 2,
                    1,
                    fg,
                    a,
                );
            }
            return;
        }
        let glyph = spec.glyph;
        if !glyph.is_empty() {
            let scale = self.icon_scale(id);
            self.k.icon_scaled(glyph, p, 16., scale, fg, a);
            return;
        }
        let combo = spec.leading;
        if !combo.is_empty() {
            let text = self
                .lang
                .text(s)
                .trim_start_matches(['▱', '⇧', '⊞', '＋', ' ']);
            let scale = self.icon_scale(id);
            self.k.icon_scaled(combo, R(p.0 + 4., p.1, 19., p.3), 14., scale, fg, a);
            let _ = self.k.text(
                text,
                R(p.0 + 23., p.1, p.2 - 26., p.3),
                12.5,
                style == 2,
                1,
                fg,
                a,
            );
            return;
        }
        let _ = self.k.text(
            &self.lang.text(s).replace(['\r', '\n'], " "),
            spec.content(r, self.lang.text(s)),
            if s.chars().count() == 1 {
                16.
            } else if r.3 < 25. {
                11.5
            } else {
                13.
            },
            matches!(style, 2 | 3),
            1,
            fg,
            a,
        );
    }
    pub fn toggle(&mut self, r: R, id: &str, s: &str, on: bool) {
        self.hit(r, id, "", json!(!on));
        self.name(id, s, access::Kind::Switch);
        let (o, p, v) = self.anim(id, Some(on));
        let rr = R(r.right() - 33., r.y() - 9.5, 33., 19.);
        self.txt(R(r.0, r.1, r.2 - 40., r.3), s, 12., false, 0, self.t.text);
        let opacity = self.opacity * if id.is_empty() { 0.34 } else { 1. - p * 0.32 };
        let layer = self.k.opacity_layer(rr.pad(-1.), opacity);
        let a = if layer.is_some() { 1. } else { opacity };
        let over = if !id.is_empty() && self.focus == id {
            o.max(0.85)
        } else {
            o
        };
        if over > 0. {
            self.k.button_fill(
                R(rr.0, r.1, rr.2, r.3),
                self.t.hover & 0xffffff,
                a * over * (self.t.hover >> 24) as f32 / 255.,
            )
        }
        self.k
            .rect(rr, blend_rgb(self.t.track, self.t.selected, v), a, 9.5);
        let cx = rr.0 + 9.5 + v * 14.;
        self.k.circle(cx, rr.y() + 0.65, 8., 0, 0.1 * a);
        self.k.circle(cx, rr.y(), 7.5, 0xffffff, a);
    }
    pub fn slider(&mut self, r: R, id: &str, val: f64, lo: f64, hi: f64, step: f64) {
        let enabled = !id.is_empty() && hi > lo && val.is_finite() && r.2 > 38.;
        let at = if enabled {
            ((val - lo) / (hi - lo)).clamp(0., 1.) as f32
        } else {
            0.
        };
        let grip = range::thumb(r, at);
        let hot = enabled && self.hot == id && grip.contains(self.pointer[0], self.pointer[1]);
        let (over, press, _) = self.animate(if enabled { id } else { "" }, hot, None, true);
        let alpha = self.opacity * if enabled { 1. } else { 0.45 };
        let layer = self.k.opacity_layer(r.pad(-1.), alpha);
        let alpha = if layer.is_some() { 1. } else { alpha };
        // The thumb grows inside its fixed 38 DIP grab area. Changing the
        // painted width must never change the value under a captured pointer.
        let track = R(r.0 + 8., r.y() - 4., (r.2 - 16.).max(1.), 8.);
        self.k.rect(track, self.t.track, alpha, 4.);
        self.k.rect(
            R(track.0, track.1, grip.x() - track.0, 8.),
            self.t.selected,
            alpha,
            4.,
        );
        let thumb = grip.center(35. + press * 3., 22. + press * 2.);
        let radius = thumb.3 * 0.5;
        // A diffuse, centred shadow keeps the white thumb legible on light
        // panels without a stroke or a second, offset silhouette.
        for (spread, opacity) in [
            (5., 0.008),
            (3.25, 0.004),
            (2., 0.008),
            (1.25, 0.012),
            (0.75, 0.016),
        ] {
            self.k
                .rect(thumb.pad(-spread), 0, alpha * opacity, radius + spread);
        }
        self.k.slider_face(thumb, alpha, over >= 1., radius);
        if over > 0. && over < 1. {
            self.k.rect(thumb, 0xffffff, alpha * over, radius)
        }
        if enabled {
            self.hit(r, id, "", json!([lo, hi, step, val]));
            self.name(id, "", access::Kind::Slider);
        }
    }
    pub fn scroll_bar(&mut self, r: R, total: f32, at: f32, id: &str) {
        if total <= r.3 || r.3 <= 1. {
            return;
        }
        // Inset scrollbars draw over the right padding. The viewport still
        // determines the document range, independent of the inset track.
        let style = self.lang.scroll_style(id);
        let inspector = style == ScrollStyle::Inset;
        let grip = if inspector && r.3 > 18. {
            R(r.right() - 10., r.1 + 5., 8., r.3 - 17.)
        } else {
            R(r.right() - 8., r.1, 8., r.3)
        };
        let ratio = (r.3 / total).max(20. / grip.3).min(0.98);
        let max = if let ScrollStyle::Rows(height) = style {
            (total - r.3) / height.max(1.)
        } else {
            total - r.3
        };
        let at = at.clamp(0., max);
        let thumb = R(
            grip.0 + 2.,
            grip.1 + grip.3 * (1. - ratio) * at / max,
            4.,
            grip.3 * ratio,
        );
        if inspector {
            self.k.rect(thumb, self.t.track, self.opacity, 3.)
        } else {
            self.k.rect(
                thumb,
                if self.hot == id || self.pressed == id {
                    self.t.muted
                } else {
                    self.t.dim
                },
                self.opacity * 0.68,
                3.,
            )
        }
        self.hit(grip, id, "", json!([ratio, max, at]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(v: f32, expected: f32) {
        assert!((v - expected).abs() < 0.0001, "{v} != {expected}")
    }

    #[test]
    fn control_motion_limits_first_frame_reverses_and_settles_after_a_short_click() {
        let mut m = Motion::default();
        assert!(!m.advance(false, false, Some(false), false, 1.));
        m.used = false;
        m.tap = true; // The pointer queue delivered both edges before this draw.
        assert!(m.advance(true, false, Some(true), false, 0.50));
        let first = m.phase();
        near(first.0, 1. / 6.);
        assert!(first.1 > 0. && first.1 < 0.5 && first.2 > 0. && first.2 < 0.4);
        assert!(!m.advance(true, false, Some(true), false, 0.02));
        assert_eq!(m.phase(), first);
        m.used = false;
        assert!(m.advance(false, false, Some(false), false, 0.));
        assert_eq!(m.phase(), first);
        m.used = false;
        assert!(m.advance(false, false, Some(false), false, 1. / 60.));
        assert!(m.phase().0 < first.0 && m.phase().1 > first.1 && m.phase().2 < first.2);
        assert!(!m.tap);
        for _ in 0..16 {
            m.used = false;
            m.advance(false, false, Some(false), false, 1. / 60.);
        }
        assert_eq!(m.phase(), (0., 0., 0.));
        m.used = false;
        assert!(!m.advance(false, false, Some(false), false, 0.01));
        m.tap = true;
        assert!(!m.advance(true, false, Some(true), false, 1.));
        assert_eq!(m.phase(), (1., 0., 1.));
        assert!(!m.tap);
        assert_eq!(blend_rgb(0x0044ff, 0x804401, 0.5), 0x404480);
    }

    #[test]
    fn default_host_has_no_reserved_action_names() {
        for id in [
            "close",
            "export",
            "history_grid",
            "number:zoom",
            "slide:x",
            "option:fr",
        ] {
            let spec = ().spec(id, "Label");
            assert!(!spec.close && !spec.segment && !spec.field && !spec.choice);
            assert!(!().slider_motion(id));
            assert_eq!(spec.leading, "");
            assert_eq!(spec.bounds(R(1., 2., 96., 26.), "Label").3, 28.);
        }
    }
}
