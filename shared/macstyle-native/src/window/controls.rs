use super::{App, Result};
use crate::{Board, Hit, Motion, Theme, effects_enabled, ink::Ink, range};
use std::{collections::HashMap, time::Instant};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_IBEAM};

/// Input and motion state for one app. Use this directly for offscreen interaction tests.
pub struct Controls {
    pub(super) view: Box<dyn App>,
    hits: Vec<Hit>,
    motion: HashMap<String, Motion>,
    pointer: [f32; 2],
    hot: String,
    focus: String,
    down: Option<(Hit, f32)>,
    start: Instant,
    last: Instant,
    effects: bool,
}

fn slider(hit: &Hit) -> Option<[f64; 4]> {
    if hit.label.as_ref()?.kind != crate::Kind::Slider {
        return None;
    }
    let [a, b, c, d] = hit.meta.as_array()?.as_slice() else {
        return None;
    };
    Some([a.as_f64()?, b.as_f64()?, c.as_f64()?, d.as_f64()?])
}

impl Controls {
    pub fn new(view: impl App) -> Self {
        let start = Instant::now();
        Self {
            view: Box::new(view),
            hits: vec![],
            motion: HashMap::new(),
            pointer: [-1., -1.],
            hot: String::new(),
            focus: String::new(),
            down: None,
            start,
            last: start,
            effects: effects_enabled(),
        }
    }

    /// Render the current frame with WARP and refresh hit regions. The result is
    /// (pixel width, pixel height, row-major RGB bytes).
    pub fn raster(&mut self, scale: f32) -> Result<(u32, u32, Vec<u8>)> {
        super::render::raster(self, scale)
    }
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }
    pub fn light(&self) -> bool {
        self.view.light()
    }

    pub(super) fn draw(
        &mut self,
        k: &Ink,
        size: (u32, u32),
        scale: f32,
        still: bool,
    ) -> Result<bool> {
        let now = Instant::now();
        let animate = !still && self.effects;
        let dt = if animate {
            (now - self.last).as_secs_f32().min(0.25)
        } else {
            1.
        };
        self.last = now;
        let theme = Theme::new(self.view.light());
        let mut b = Board {
            pointer: self.pointer,
            k,
            t: theme,
            dt,
            lang: (),
            focus: &self.focus,
            hot: &self.hot,
            pressed: self.down.as_ref().map_or("", |(hit, _)| hit.id.as_str()),
            hits: std::mem::take(&mut self.hits),
            motion: &mut self.motion,
            more: false,
            clip: None,
            opacity: 1.,
        };
        b.hits.clear();
        let channel = |n: u32| ((theme.base >> n) & 255) as f32 / 255.;
        unsafe {
            k.rt.SetDpi(scale * 96., scale * 96.);
            k.rt.BeginDraw();
            k.rt.Clear(Some(&D2D1_COLOR_F {
                r: channel(16),
                g: channel(8),
                b: channel(0),
                a: 1.,
            }));
        }
        let seconds = if animate {
            (now - self.start).as_secs_f32()
        } else {
            0.
        };
        self.view.draw(
            &mut b,
            size.0 as f32 / scale,
            size.1 as f32 / scale,
            seconds,
        );
        unsafe {
            k.rt.EndDraw(None, None)?;
        }
        k.take_modal_blur();
        self.hits = b.hits;
        let more = b.more && animate;
        self.motion.retain(|_, m| std::mem::take(&mut m.used));
        if !self.focus.is_empty() && !self.hits.iter().any(|h| h.id == self.focus) {
            self.focus.clear();
        }
        let hot = self.hit().map(|h| h.id.clone()).unwrap_or_default();
        let moved = self.hot != hot;
        self.hot = hot;
        Ok(more || moved)
    }

    fn hit(&self) -> Option<&Hit> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.r.contains(self.pointer[0], self.pointer[1]))
    }

    /// Pointer position in device-independent pixels. The initial press retains
    /// its hit geometry and value for the entire slider drag.
    pub fn point(&mut self, p: [f32; 2]) {
        self.pointer = p;
        self.hot = self.hit().map(|h| h.id.clone()).unwrap_or_default();
        if let Some((h, x)) = &self.down
            && let Some(limits) = slider(h)
            && let Some(n) = range::slider_value(h.r, limits, *x, p[0])
        {
            self.view.value(&h.id, n);
        }
    }
    /// Returns true for a control that requests press-and-hold repeats.
    pub fn down(&mut self) -> bool {
        self.focus.clone_from(&self.hot);
        self.down = self.hit().cloned().map(|h| (h, self.pointer[0]));
        if let Some(m) = self.motion.get_mut(&self.hot) {
            m.tap = true
        }
        self.point(self.pointer);
        if self.view.repeat_on_hold(&self.hot) {
            self.view.click(&self.hot);
            return true;
        }
        false
    }
    pub fn up(&mut self) {
        match self.down.take() {
            Some((h, _))
                if h.id == self.hot && slider(&h).is_none() && !self.view.repeat_on_hold(&h.id) =>
            {
                self.view.click(&h.id)
            }
            None if self.hot.is_empty() => self.view.click(""),
            _ => {}
        }
    }
    pub fn repeat(&mut self) -> bool {
        let Some((h, _)) = &self.down else {
            return false;
        };
        if !self.view.repeat_on_hold(&h.id) {
            return false;
        }
        if self.hot == h.id {
            self.view.click(&h.id)
        }
        true
    }
    pub fn cancel(&mut self) {
        self.down = None;
    }
    pub fn leave(&mut self) {
        self.hot.clear();
        self.pointer = [-1., -1.]
    }
    pub fn wheel(&mut self, steps: f32) {
        self.view.wheel(&self.hot, steps);
    }
    pub fn text(&mut self, ch: char) {
        if !ch.is_control() {
            self.view.text(&self.focus, ch);
        }
    }
    pub fn copy_text(&self) -> Option<String> {
        self.view.copy_text(&self.focus)
    }
    pub(super) fn editing(&self) -> bool {
        self.view.is_text(&self.focus)
    }
    pub(super) fn cursor(&self) -> *const u16 {
        if self.view.is_text(&self.hot) {
            IDC_IBEAM
        } else if self.hot.is_empty() {
            IDC_ARROW
        } else {
            IDC_HAND
        }
    }

    /// Dispatch a Windows virtual key, including the default Tab and arrow handlers.
    pub fn key(&mut self, vk: u16, shift: bool, ctrl: bool) {
        if self.view.key(&self.focus, vk, shift, ctrl) {
            return;
        }
        if vk == VK_TAB {
            if !self.hits.is_empty() {
                let n = self.hits.len();
                let index = self.hits.iter().position(|h| h.id == self.focus);
                let next = match index {
                    None if shift => n - 1,
                    None => 0,
                    Some(i) if shift => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                };
                self.focus.clone_from(&self.hits[next].id);
            }
            return;
        }
        let Some(h) = self.hits.iter().find(|h| h.id == self.focus) else {
            return;
        };
        if let Some([lo, hi, step, val]) = slider(h) {
            let delta = if step > 0. { step } else { (hi - lo) / 100. };
            let raw = match vk {
                VK_LEFT | VK_DOWN => val - delta,
                VK_RIGHT | VK_UP => val + delta,
                VK_HOME => lo,
                VK_END => hi,
                _ => return,
            };
            if let Some(value) = range::snap(raw, lo, hi, step) {
                self.view.value(&h.id, value);
            }
        } else if matches!(vk, VK_SPACE | VK_RETURN) && !self.editing() {
            if let Some(m) = self.motion.get_mut(&h.id) {
                m.tap = true;
            }
            self.view.click(&h.id);
        }
    }
}
