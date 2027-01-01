//! Physical-pixel region selection. The toolbar is restored even if drawing,
//! capture or a display change interrupts the gesture.
use super::{pick_overlay::PickOverlay, *};
use mio_capture::source::{Bounds, Desktop, Display, Source, SystemDesktop, Target};
mod adjust;
use adjust::{Handle, adjust, fit_aspect, hit};

#[cfg(test)]
mod tests;

const CANCEL: u32 = WM_APP + 23;

pub(super) const RATIOS: [(&str, Option<(u32, u32)>); 6] = [
    ("", None),
    ("16:9", Some((16, 9))),
    ("9:16", Some((9, 16))),
    ("4:3", Some((4, 3))),
    ("3:4", Some((3, 4))),
    ("1:1", Some((1, 1))),
];

fn aspect_step((w, h): (u32, u32)) -> Option<(i32, i32)> {
    if w == 0 || h == 0 {
        return None;
    }
    let (mut a, mut b) = (w, h);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    // A reduced aspect has at least one odd component. Both encoder
    // dimensions must be even, so move in multiples of twice that aspect.
    let (w, h) = (w / a, h / a);
    (w <= 8192 && h <= 8192).then(|| (w as i32 * 2, h as i32 * 2))
}

fn selection(
    screen: Bounds,
    origin: (i32, i32),
    pointer: (i32, i32),
    step: Option<(i32, i32)>,
) -> Option<Bounds> {
    if !screen.valid() || !screen.contains(origin.0, origin.1) || pointer == origin {
        return None;
    }
    // Right/bottom are exclusive. Allow a drag to the outermost pixel to
    // include that column or row, in either direction and on negative screens.
    let axis = |a: i32, b: i32, lo: i32, hi: i32| {
        let reverse = b < a || (b == a && a - lo > hi - a);
        let start = if reverse && a == hi - 1 { hi } else { a };
        let end = if !reverse && b >= hi - 1 {
            hi
        } else {
            b.clamp(lo, hi)
        };
        let limit = if reverse { start - lo } else { hi - start };
        (start, (end - start).abs(), limit.min(16384), reverse)
    };
    let (x, dx, max_w, left) = axis(origin.0, pointer.0, screen.left, screen.right);
    let (y, dy, max_h, up) = axis(origin.1, pointer.1, screen.top, screen.bottom);
    let (w, h) = if let Some((sw, sh)) = step {
        // Project the pointer onto the locked diagonal. Clamping its single
        // multiplier keeps the ratio exact at screen edges and reverse drags.
        let norm = i64::from(sw * sw + sh * sh);
        let dot = i64::from(dx) * i64::from(sw) + i64::from(dy) * i64::from(sh);
        let units = ((dot + norm / 2) / norm).min(i64::from((max_w / sw).min(max_h / sh)));
        (sw * units as i32, sh * units as i32)
    } else {
        (dx.min(max_w) & !1, dy.min(max_h) & !1)
    };
    if w < 2 || h < 2 {
        return None;
    }
    let left = if left { x - w } else { x };
    let top = if up { y - h } else { y };
    Some(Bounds {
        left,
        top,
        right: left + w,
        bottom: top + h,
    })
}

unsafe extern "system" fn area_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_CAPTURECHANGED if RELEASING.get() => 0,
        // Mouse movement picks the correct resize handle, grip or crosshair.
        WM_SETCURSOR => 1,
        WM_CLOSE | WM_KILLFOCUS | WM_CANCELMODE | WM_CAPTURECHANGED | WM_DISPLAYCHANGE => {
            // A synchronous notification must also wake the filtered GetMessage.
            unsafe {
                PostMessageW(hwnd, CANCEL, 0, 0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

type Point = (i32, i32);

#[derive(Clone, Copy)]
struct Area<'a> {
    display: &'a Display,
    rect: Bounds,
}

impl Area<'_> {
    fn fitted(mut self, step: Option<Point>) -> Self {
        self.rect = fit_aspect(self.display.screen, self.rect, step);
        self
    }

    fn valid(self) -> bool {
        self.display.screen.contains_region(self.rect)
    }

    fn target(self) -> Result<Option<Target>, String> {
        let source = Source::Region {
            monitor: self.display.handle,
            device: self.display.name.clone(),
            screen: self.display.screen,
            rect: self.rect,
        };
        source.checked_bounds(&SystemDesktop)?;
        Ok(Some(Target {
            name: format!("{} × {}", self.rect.width(), self.rect.height()),
            source,
        }))
    }

    fn show(
        self,
        overlay: &mut PickOverlay,
        hwnd: HWND,
        label: &str,
        editing: bool,
    ) -> Result<(), String> {
        let Bounds {
            left,
            top,
            right,
            bottom,
        } = self.rect;
        overlay.show_area(
            hwnd,
            RECT {
                left,
                top,
                right,
                bottom,
            },
            label,
            [self.rect.width() as u32, self.rect.height() as u32],
            editing,
            self.valid(),
        )
    }
}

// Retain the original rectangle throughout a drag. Rounding each mouse delta
// separately would swallow small movements, especially at a locked aspect.
#[derive(Clone, Copy)]
enum Action<'a> {
    Draw,
    Adjust(Area<'a>, Handle),
    Ratio(usize),
    Button(bool),
}

impl<'a> Action<'a> {
    fn at(overlay: &PickOverlay, area: Option<Area<'a>>, pos: Point) -> Self {
        if let Some(index) = overlay.ratio_at(pos) {
            return Self::Ratio(index);
        }
        if let Some(ok) = overlay.area_action(pos) {
            return Self::Button(ok);
        }
        if let Some(a) = area
            && let Some(h) = hit(a.rect, pos, overlay.area_margin())
        {
            return Self::Adjust(a, h);
        }
        Self::Draw
    }

    fn preview(
        self,
        displays: &'a [Display],
        start: Point,
        pos: Point,
        step: Option<Point>,
    ) -> Option<Area<'a>> {
        match self {
            Self::Draw => {
                let display = displays
                    .iter()
                    .find(|d| d.screen.contains(start.0, start.1))?;
                let rect = selection(display.screen, start, pos, step)?;
                Some(Area { display, rect })
            }
            Self::Adjust(area, handle) => {
                let mut area = area.fitted(step);
                let delta = (pos.0 - start.0, pos.1 - start.1);
                area.rect = adjust(area.display.screen, area.rect, handle, delta, step);
                Some(area)
            }
            Self::Button(_) | Self::Ratio(_) => None,
        }
    }

    fn cursor(self, hwnd: HWND, hands: &mut clip_cursor::Cursors, down: bool) {
        unsafe {
            let id = match self {
                Self::Draw => IDC_CROSS,
                Self::Button(_) | Self::Ratio(_) => IDC_HAND,
                Self::Adjust(_, Handle::Move) => {
                    let hand = hands.hand(hwnd, down);
                    if !hand.is_null() {
                        if GetCursor() != hand {
                            SetCursor(hand);
                        }
                        return;
                    }
                    IDC_SIZEALL
                }
                Self::Adjust(_, Handle::Resize(0, _)) => IDC_SIZENS,
                Self::Adjust(_, Handle::Resize(_, 0)) => IDC_SIZEWE,
                Self::Adjust(_, Handle::Resize(x, y)) if x == y => IDC_SIZENWSE,
                Self::Adjust(_, _) => IDC_SIZENESW,
            };
            let cursor = LoadCursorW(null_mut(), id);
            if GetCursor() != cursor {
                SetCursor(cursor);
            }
        }
    }
}

struct Session {
    hwnd: HWND,
    owner: HWND,
    restore: bool,
}

impl Session {
    fn open(owner: HWND) -> Result<Self, String> {
        let error = || std::io::Error::last_os_error().to_string();
        unsafe {
            if IsWindow(owner) == 0 {
                return Err("录制工具栏不可用".into());
            }
            let class = windows_sys::w!("Recorduo.AreaPicker");
            let instance = GetModuleHandleW(null_mut());
            let cross = LoadCursorW(null_mut(), IDC_CROSS);
            if RegisterClassW(&WNDCLASSW {
                style: CS_DBLCLKS,
                hInstance: instance,
                lpszClassName: class,
                lpfnWndProc: Some(area_proc),
                hCursor: cross,
                hbrBackground: GetStockObject(BLACK_BRUSH),
                ..Default::default()
            }) == 0
                && GetLastError() != ERROR_CLASS_ALREADY_EXISTS
            {
                return Err(error());
            }
            release_pointer(owner);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                class,
                null_mut(),
                WS_POPUP,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(error());
            }
            let mut guard = Self {
                hwnd,
                owner,
                restore: false,
            };
            // Non-zero alpha catches input over the entire virtual desktop.
            // The visible shade, border and badge are independent click-through layers.
            if SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA) == 0 {
                return Err(error());
            }
            ShowWindow(hwnd, SW_SHOW);
            SetFocus(hwnd);
            if GetFocus() != hwnd {
                return Err("无法进入区域选择".into());
            }
            guard.restore = ShowWindow(owner, SW_HIDE) != 0;
            SetCursor(cross);
            Ok(guard)
        }
    }

    fn run(
        &self,
        displays: &[Display],
        [edit_hint, invalid_hint, free, drag_hint, wheel_hint]: [&str; 5],
    ) -> Result<Option<Target>, String> {
        let mut overlay = PickOverlay::area(free);
        overlay.start_area(self.hwnd, drag_hint)?;
        let mut ratio = 0usize;
        let mut wheel = 0i32;
        let mut pointer = (0, 0);
        let mut hands = clip_cursor::Cursors::default();
        // Always refit the last user-drawn rectangle, never a previous ratio's
        // inset. Cycling through portrait and landscape must not shrink it.
        let mut basis: Option<Area> = None;
        let mut pressed = None;
        let mut msg = MSG::default();
        loop {
            // The toolbar remains dormant until this private selection loop exits.
            match unsafe { GetMessageW(&mut msg, self.hwnd, 0, 0) } {
                -1 => return Err(std::io::Error::last_os_error().to_string()),
                0 => {
                    unsafe {
                        PostQuitMessage(msg.wParam as i32);
                    }
                    return Ok(None);
                }
                _ => {}
            }
            if unsafe { GetFocus() != self.hwnd } {
                return Ok(None);
            }
            let step = RATIOS[ratio].1.and_then(aspect_step);
            let selected = basis.map(|a| a.fitted(step));
            match msg.message {
                CANCEL | WM_RBUTTONDOWN | WM_CLOSE => return Ok(None),
                WM_KEYDOWN | WM_SYSKEYDOWN if msg.wParam == VK_ESCAPE as usize => return Ok(None),
                WM_MOUSEWHEEL => {
                    if matches!(pressed, Some((Action::Button(_) | Action::Ratio(_), _))) {
                        continue;
                    }
                    // Keep fractional detents from precision wheels and touchpads.
                    wheel += (msg.wParam >> 16) as i16 as i32;
                    let ticks = wheel / 120;
                    wheel %= 120;
                    if ticks == 0 {
                        continue;
                    }
                    ratio = (ratio as i32 - ticks).rem_euclid(RATIOS.len() as i32) as usize;
                }
                WM_KEYDOWN if pressed.is_none() => {
                    let Some(mut area) = selected else { continue };
                    let delta = match msg.wParam as u16 {
                        VK_RETURN if area.valid() => return area.target(),
                        VK_LEFT => (-1, 0),
                        VK_RIGHT => (1, 0),
                        VK_UP => (0, -1),
                        VK_DOWN => (0, 1),
                        _ => continue,
                    };
                    area.rect = adjust(area.display.screen, area.rect, Handle::Move, delta, step);
                    basis = Some(area);
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MOUSEMOVE | WM_LBUTTONUP => {
                    let (x, y) = signed(msg.lParam);
                    let mut pt = POINT { x, y };
                    if unsafe { ClientToScreen(self.hwnd, &mut pt) } == 0 {
                        return Err(std::io::Error::last_os_error().to_string());
                    }
                    let pos = (pt.x, pt.y);
                    pointer = pos;
                    if pressed.is_none() {
                        let action = Action::at(&overlay, selected, pos);
                        if msg.message == WM_LBUTTONDBLCLK
                            && let Action::Adjust(area, Handle::Move) = action
                            && area.valid()
                        {
                            return area.target();
                        }
                        let down = matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK);
                        action.cursor(self.hwnd, &mut hands, down);
                        if down {
                            unsafe {
                                SetCapture(self.hwnd);
                            }
                            if unsafe { GetCapture() } != self.hwnd {
                                return Ok(None);
                            }
                            pressed = Some((action, pos));
                        }
                        continue;
                    }
                    let Some((action, start)) = pressed else {
                        continue;
                    };
                    if unsafe { GetCapture() } != self.hwnd {
                        return Ok(None);
                    }
                    let up = msg.message == WM_LBUTTONUP;
                    if up {
                        release_pointer(self.hwnd);
                        pressed = None;
                    }
                    match action {
                        Action::Button(ok) => {
                            if up && overlay.area_action(pos) == Some(ok) {
                                if !ok {
                                    return Ok(None);
                                }
                                if let Some(area) = selected.filter(|a| a.valid()) {
                                    return area.target();
                                }
                            }
                            if up {
                                Action::at(&overlay, selected, pos)
                                    .cursor(self.hwnd, &mut hands, false);
                            }
                            continue;
                        }
                        Action::Ratio(index) => {
                            if !up {
                                continue;
                            }
                            if overlay.ratio_at(pos) == Some(index) {
                                ratio = index;
                                wheel = 0;
                            }
                        }
                        Action::Draw | Action::Adjust(..) => {
                            if up && start != pos {
                                basis = action.preview(displays, start, pos, step).or(basis);
                            }
                        }
                    }
                }
                _ => unsafe {
                    DispatchMessageW(&msg);
                    continue;
                },
            }
            overlay.set_aspect(ratio);
            let (name, aspect) = RATIOS[ratio];
            let step = aspect.and_then(aspect_step);
            if let Some((action, start)) = pressed {
                if let Some(area) = action.preview(displays, start, pointer, step) {
                    let name = if aspect.is_none() { free } else { name };
                    let title = format!("{name}  ·  {wheel_hint}");
                    area.show(&mut overlay, self.hwnd, &title, false)?;
                } else {
                    overlay.dim(self.hwnd)?;
                }
            } else {
                let selected = basis.map(|a| a.fitted(step));
                if let Some(area) = selected {
                    let hint = if area.valid() {
                        edit_hint
                    } else {
                        invalid_hint
                    };
                    area.show(&mut overlay, self.hwnd, hint, true)?;
                } else {
                    overlay.start_area(self.hwnd, drag_hint)?;
                }
                Action::at(&overlay, selected, pointer).cursor(self.hwnd, &mut hands, false);
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            let active = GetFocus() == self.hwnd;
            if self.restore && IsWindow(self.owner) != 0 {
                ShowWindow(self.owner, if active { SW_SHOW } else { SW_SHOWNOACTIVATE });
            }
            DestroyWindow(self.hwnd);
            if active {
                SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            }
        }
    }
}

pub(crate) fn pick_area(owner: isize, hints: [&str; 5]) -> Result<Option<Target>, String> {
    let displays = SystemDesktop.displays()?;
    if displays.is_empty() {
        return Err("没有可用的显示器".into());
    }
    Session::open(owner as HWND)?.run(&displays, hints)
}
