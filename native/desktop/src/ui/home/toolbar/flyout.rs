//! Menus keep the existing pointer, keyboard and animation code. Only the
//! visible rounded regions are part of the topmost HWND.
use super::*;
impl Ui {
    fn toolbar_hint(&self) -> Option<&str> {
        if self.pop.until.is_some() {
            return Some(&self.pop.toast);
        }
        if self.pt.entered.is_some() || !self.drag().is_empty() || self.busy {
            return None;
        }
        self.hits
            .iter()
            .find(|h| h.id == self.pt.hover && !h.tip.is_empty() && h.r.contains(self.pt.x, self.pt.y))
            .map(|h| h.tip.as_str())
    }
    // Reserve ten menu rows and their margins while docked. The HWND origin
    // and drawing surface stay fixed as menus and tooltips come and go.
    pub(crate) const TOOLBAR_SPACE: f32 = 28. + 10. * 28.;
    fn hint_bounds(&self, w: f32) -> Option<R> {
        let text = self.toolbar_hint()?;
        let width = (text.chars().map(|c| if c.is_ascii() { 7.5 } else { 13. }).sum::<f32>() + 24.)
            .clamp(64., w - 16.);
        let x = if self.pop.until.is_some() {
            w * 0.5
        } else {
            self.hits.iter().find(|h| h.id == self.pt.hover).map_or(self.pt.x, |h| h.r.x())
        };
        let y = if self.lobby.bar_y > 0. { self.lobby.bar_y - 40. } else { Self::TOOLBAR_HEIGHT + 8. };
        Some(R((x - width / 2.).clamp(8., w - width - 8.), y, width, 32.))
    }
    pub(in crate::ui) fn toolbar_hint_view(&self, b: &mut Board) {
        if let Some(r) = self.hint_bounds(self.w)
            && let Some(text) = self.toolbar_hint()
        {
            let alpha = self.hint_alpha(b, self.pop.until.is_some());
            let _fade = b.k.opacity_layer(r.pad(-1.), alpha);
            b.k.surface(r, 9., Some(b.t.menu), Some(b.t.menu_line), 1.);
            b.txt(r.pad(5.), text, 12., false, 1, b.t.text);
        }
    }
    pub(crate) fn toolbar_leave_pointer(&mut self) {
        if self.drag().is_empty() && !self.pt.hover.is_empty() {
            self.pt.hover.clear();
            self.pt.entered = None;
            self.dirty = true;
        }
    }
    pub(crate) fn position_toolbar(&mut self, w: f32, h: f32, y: f32) -> Option<R> {
        let dy = y - self.lobby.bar_y;
        if dy != 0. {
            self.lobby.bar_y = y;
            self.pt.y += dy;
            self.pt.origin[1] += dy;
            if let Some(held) = &mut self.pt.down {
                held.r.1 += dy;
            }
            self.pop.anchor.1 += dy;
            for hit in self.hits.iter_mut().chain(&mut self.pop.under_menu) {
                hit.r.1 += dy;
            }
            self.dirty = true;
        }
        let lang = self.locale();
        let p = &mut self.pop;
        let items = if p.menu.is_empty() { &p.exit_menu } else { &p.menu };
        if items.is_empty() {
            return self.hint_bounds(w);
        }
        let anchor = R(p.anchor.0, y, p.anchor.2, Self::TOOLBAR_HEIGHT);
        let rect = popup::menu::layout(anchor, w, h, items, lang);
        if rect != p.rect {
            p.rect = rect;
            if !p.menu.is_empty() {
                self.reveal_option();
            }
        }
        Some(rect)
    }
}
