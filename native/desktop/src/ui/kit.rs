//! Application-specific command presentation and accessibility. All widget
//! painting, geometry and input curves are shared with MacStyle UI Native.
use super::*;
use macstyle_ui_native::{ButtonSpec, ScrollStyle, Skin};
pub use macstyle_ui_native::{Hit, Motion, Theme, Tween, blend_rgb, curve, effects_enabled, range};
pub(super) type Board<'a> = macstyle_ui_native::Board<'a, Locale>;
#[cfg(test)]
mod controls_tests;
pub(super) mod metrics;

impl Ui {
    pub(super) fn press_feedback(&mut self, id: &str) {
        if self.effects
            && let Some(m) = self.motion.get_mut(id)
        {
            m.tap = true;
            self.dirty = true;
        }
    }
}

pub(super) fn tr(label: &str, lang: impl Into<Locale>) -> &str {
    lang.into().text(label)
}

impl Skin for Locale {
    fn text(self, s: &str) -> &str {
        self.text(s)
    }
    fn wide(self) -> bool {
        self.wide()
    }
    fn listening(self) -> bool {
        access::listening()
    }
    fn accessible(
        self,
        id: &str,
        s: &str,
        tip: &str,
        kind: access::Kind,
    ) -> Option<Box<access::Label>> {
        access::label(id, s, tip, kind, self)
    }
    fn reset_caption(self) -> &'static str {
        self.text("还原|Reset")
    }
    fn spec(self, id: &str, s: &str) -> ButtonSpec {
        metrics::spec(id, s)
    }
    fn slider_motion(self, id: &str) -> bool {
        id.starts_with("slide:")
    }
    fn scroll_style(self, id: &str) -> ScrollStyle {
        match id {
            "scroll:left" | "scroll:right" => ScrollStyle::Inset,
            "scroll:menu" => ScrollStyle::Rows(28.),
            _ => ScrollStyle::Plain,
        }
    }
}
pub fn clock(t: f64) -> String {
    let n = (t.max(0.) * 100.).round() as u64;
    if n >= 360000 {
        format!(
            "{:02}:{:02}:{:02}.{:02}",
            n / 360000,
            n / 6000 % 60,
            n / 100 % 60,
            n % 100
        )
    } else {
        format!("{:02}:{:02}.{:02}", n / 6000, n / 100 % 60, n % 100)
    }
}
pub fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], |v| v.as_slice())
}
pub fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.)
}
pub fn strv(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub fn flag(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}
