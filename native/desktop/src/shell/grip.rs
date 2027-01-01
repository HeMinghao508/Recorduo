//! The native move loop pauses the app pump. Repaint just the short press
//! animation there, then let Windows move the composed surface on its own.
use super::*;

pub(super) const TIMER: usize = 0x4d47;
thread_local! { static MOVING: Cell<HWND> = const { Cell::new(null_mut()) }; }

pub(super) fn moving(hwnd: HWND) -> bool {
    MOVING.get() == hwnd
}

pub(super) fn hand(hwnd: HWND, closed: bool) {
    let cursor = resize::with_frame(|frame| frame.cursors.hand(hwnd, closed)).unwrap_or(null_mut());
    unsafe {
        let cursor = if cursor.is_null() { LoadCursorW(null_mut(), IDC_HAND) } else { cursor };
        if GetCursor() != cursor { SetCursor(cursor); }
    }
}

pub(super) fn track(hwnd: HWND) {
    let mut event = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as _,
        dwFlags: TME_NONCLIENT | TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe { TrackMouseEvent(&mut event); }
}

pub(super) fn over(hwnd: HWND) -> bool {
    if !(BAR.get() || HUD.get()) || COUNTDOWN.get() { return false }
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt) == 0 || ScreenToClient(hwnd, &mut pt) == 0 { return false }
    }
    let dpi = DPI.get();
    let y = pt.y - if BAR.get() { BAR_Y.get() } else { 0 };
    let height = if BAR.get() { Ui::TOOLBAR_HEIGHT } else { 60. };
    pt.x >= 0 && (pt.x as f32) < 26. * dpi && y >= 0 && (y as f32) < height * dpi
}

pub(super) fn begin(hwnd: HWND) {
    MOVING.set(hwnd);
    hand(hwnd, true);
    if !paint(hwnd) && unsafe { SetTimer(hwnd, TIMER, 15, None) } == 0 {
        end(hwnd);
    }
}

fn paint(hwnd: HWND) -> bool {
    resize::with_frame(|frame| {
        let ui = &mut frame.ui;
        if ui.hwnd() != hwnd || ui.force_reset || !(ui.hud() || ui.compact_home()) { return true }
        let Some(gpu) = frame.gpu.as_mut() else { return true };
        ui.grip_feedback(true, true);
        let size = update(ui);
        if resize::draw(ui, gpu, size, None, false).is_err() {
            ui.force_reset = true;
            return true;
        }
        ui.grip_settled()
    }).unwrap_or(true)
}

pub(super) fn tick(hwnd: HWND) {
    if moving(hwnd) && paint(hwnd) {
        unsafe { KillTimer(hwnd, TIMER); }
    }
}

pub(super) fn end(hwnd: HWND) {
    if !moving(hwnd) { return }
    MOVING.set(null_mut());
    unsafe { KillTimer(hwnd, TIMER); }
    let hover = over(hwnd);
    if hover {
        hand(hwnd, false);
        track(hwnd);
    } else {
        unsafe { SetCursor(LoadCursorW(null_mut(), IDC_ARROW)); }
    }
    resize::with_frame(|frame| frame.ui.grip_feedback(hover, false));
}
