//! The toolbar keeps mouse capture. Hit-test physical desktop coordinates
//! without changing the active recording source until a valid drop.
use super::{*, pick_overlay::PickOverlay};
use mio_capture::source::SystemDesktop;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct WindowPicker {
    overlay: PickOverlay,
    last: Option<(i32, i32, Instant)>,
}

impl WindowPicker {
    fn clear(&mut self) {
        if self.last.take().is_some() {
            self.overlay.hide();
        }
    }

    pub(super) fn cancel(&mut self, ui: &mut Ui) {
        self.clear();
        ui.finish_window_pick(None);
        release_pointer(ui.hwnd());
        CURSOR.set(null_mut());
        unsafe { SetCursor(LoadCursorW(null_mut(), IDC_ARROW)); }
    }

    pub(super) fn refresh(&mut self, ui: &mut Ui) {
        if !ui.window_pressed() {
            self.clear();
            return;
        }
        let owner = ui.hwnd();
        if !ui.compact_home() || ui.busy || unsafe { GetCapture() != owner || IsIconic(owner) != 0 } {
            self.cancel(ui);
            return;
        }
        if !ui.picking_window() || ui.host.smoke { return }
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) } == 0 {
            self.clear();
            return;
        }
        let (x, y) = (point.x, point.y);
        // A stationary window can still move, close or change its title.
        if let Some((px, py, last)) = self.last
            && last.elapsed().as_millis() < if (x, y) == (px, py) { 100 } else { 8 } {
            return;
        }
        self.last = Some((x, y, Instant::now()));
        let result = if let Some((target, b)) = SystemDesktop.window_at(x, y) {
            let rect = RECT { left:b.left, top:b.top, right:b.right, bottom:b.bottom };
            self.overlay.show(owner, rect, &target.name, [b.width() as u32, b.height() as u32])
        } else {
            self.overlay.dim(owner)
        };
        if let Err(reason) = result {
            self.cancel(ui);
            ui.hud_error(&reason);
        }
    }

    pub(super) fn release(&mut self, ui: &mut Ui, (x, y): (i32, i32)) {
        self.clear();
        let mut point = POINT { x, y };
        let owner = ui.hwnd();
        let valid = !ui.host.smoke && unsafe {
            GetCapture() == owner && ClientToScreen(owner, &mut point) != 0
        };
        let target = if valid { SystemDesktop.window_at(point.x, point.y).map(|(t, _)| t) } else { None };
        ui.finish_window_pick(target);
    }
}
