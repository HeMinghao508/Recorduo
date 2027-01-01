//! One Windows message loop. Only live transitions and a held stepper arm timers.
mod controls;
mod render;

use crate::Board;
pub use controls::Controls;
use render::Screen;
use std::{
    cell::RefCell,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        DataExchange::*,
        LibraryLoader::GetModuleHandleW,
        Memory::*,
        Ole::CF_UNICODETEXT,
    },
    UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const FRAME: usize = 1;
const REPEAT: usize = 2;
/// Errors from the native renderer, the window system, or PNG encoding.
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Application callbacks for a single native window. All dimensions and hit
/// regions use DIPs. Only draw is required. IDs belong to the application.
pub trait App: 'static {
    fn draw(&mut self, board: &mut Board<'_>, width: f32, height: f32, seconds: f32);
    fn title(&self) -> &str {
        "MacStyle UI Native"
    }
    fn size(&self) -> (u32, u32) {
        (960, 640)
    }
    fn min_size(&self) -> (u32, u32) {
        (320, 240)
    }
    fn light(&self) -> bool {
        true
    }
    /// Called when released over the same control, or on keyboard activation.
    /// An empty ID means the user clicked outside all controls.
    fn click(&mut self, _id: &str) {}
    /// The built-in slider returns a snapped value on drag or arrow keys.
    fn value(&mut self, _id: &str, _value: f64) {}
    fn wheel(&mut self, _id: &str, _steps: f32) {}
    /// Return true to consume a virtual key before the default navigation.
    fn key(&mut self, _id: &str, _vk: u16, _shift: bool, _ctrl: bool) -> bool {
        false
    }
    fn text(&mut self, _id: &str, _ch: char) {}
    /// Text controls use an I-beam cursor, accept paste and keep space for input.
    fn is_text(&self, _id: &str) -> bool {
        false
    }
    fn copy_text(&self, _id: &str) -> Option<String> {
        None
    }
    /// Steppers can click on press and repeat after the initial hold delay.
    fn repeat_on_hold(&self, _id: &str) -> bool {
        false
    }
}

struct Apartment(bool);
impl Apartment {
    fn enter() -> Self {
        Self(unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

struct Session {
    class: WNDCLASSW,
    dpi: DPI_AWARENESS_CONTEXT,
    hwnd: HWND,
}
impl Drop for Session {
    fn drop(&mut self) {
        WINDOW.with(|cell| cell.take());
        unsafe {
            if !self.hwnd.is_null() && IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
            if !self.dpi.is_null() {
                SetThreadDpiAwarenessContext(self.dpi);
            }
            UnregisterClassW(self.class.lpszClassName, self.class.hInstance);
        }
    }
}

struct Window {
    min_size: (u32, u32),
    controls: Controls,
    screen: Option<Screen>,
    title_dark: Option<bool>,
    frame_pending: bool,
    surrogate: Option<u16>,
    failure: Option<Box<dyn std::error::Error>>,
}

// A single window owns all COM objects on the thread where they were created.
// Re-entrant system messages are delegated to DefWindowProc during a paint.
thread_local! {
    static WINDOW: RefCell<Option<Window>> = const {RefCell::new(None)};
}

/// Write a PNG from the same draw callback using a private WARP texture.
pub fn snapshot(view: impl App, scale: f32, path: impl AsRef<Path>) -> Result<()> {
    render::snapshot(&mut Controls::new(view), scale, path.as_ref())
}

fn client(hwnd: HWND, min: (u32, u32)) -> ((u32, u32), f32) {
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd, &mut r) };
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let scale = (dpi as f32 / 96.).min(r.right as f32 / min.0 as f32).min(r.bottom as f32 / min.1 as f32);
    ((r.right as u32, r.bottom as u32), scale.max(0.1))
}

fn outer(size: (u32, u32), dpi: u32) -> (i32, i32) {
    let mut rect =
        RECT { right: (size.0 * dpi / 96) as _, bottom: (size.1 * dpi / 96) as _, ..Default::default() };
    unsafe { AdjustWindowRectExForDpi(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0, dpi) };
    (rect.right - rect.left, rect.bottom - rect.top)
}

/// Run a native D3D11 window on the current thread until it closes.
/// This owns the thread's message loop. Demand-driven rendering sleeps
/// between input events unless the app requests another frame via Board.more.
pub fn open(view: impl App) -> Result<()> {
    if WINDOW.with(|cell| cell.try_borrow().map_or(true, |s| s.is_some())) {
        return Err("This thread already owns a MacStyle window".into());
    }
    let size = view.size();
    let min_size = view.min_size();
    if [size.0, size.1, min_size.0, min_size.1].iter().any(|v| !(1..=16384).contains(v)) {
        return Err("Window dimensions must be between 1 and 16384 DIPs".into());
    }
    let title: Vec<_> = view.title().encode_utf16().chain([0]).collect();
    let _apartment = Apartment::enter();
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: windows_sys::w!("MacStyleNativeWindow"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut session = Session {
            class,
            hwnd: null_mut(),
            dpi: SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2),
        };
        let mut area = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0);
        let (w, h) = outer((size.0.max(min_size.0), size.1.max(min_size.1)), GetDpiForSystem());
        let w = w.min((area.right - area.left - 16).max(640));
        let h = h.min((area.bottom - area.top - 16).max(480));
        let hwnd = CreateWindowExW(
            0,
            class.lpszClassName,
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            area.left + (area.right - area.left - w) / 2,
            area.top + (area.bottom - area.top - h) / 2,
            w,
            h,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        session.hwnd = hwnd;
        WINDOW.with(|cell| {
            cell.replace(Some(Window {
                min_size,
                controls: Controls::new(view),
                screen: None,
                title_dark: None,
                frame_pending: false,
                surrogate: None,
                failure: None,
            }))
        });
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(std::io::Error::last_os_error().into()),
                0 => break,
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        let failure = WINDOW.with(|cell| cell.take().and_then(|w| w.failure));
        if let Some(err) = failure {
            return Err(err);
        }
        Ok(())
    }
}

unsafe extern "system" fn wnd_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return 1,
            WM_DESTROY => {
                if WINDOW.with(|cell| cell.try_borrow().is_ok_and(|v| v.is_some())) {
                    PostQuitMessage(0);
                }
                return 0;
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(l as *mut MINMAXINFO);
                let minimum = WINDOW.with(|cell| cell.try_borrow().ok()?.as_ref().map(|w| w.min_size));
                let Some(minimum) = minimum else { return DefWindowProcW(h, msg, w, l) };
                let (x, y) = outer(minimum, GetDpiForWindow(h).max(96));
                mm.ptMinTrackSize =
                    POINT { x: x.min(mm.ptMaxSize.x.max(640)), y: y.min(mm.ptMaxSize.y.max(480)) };
                return 0;
            }
            WM_DPICHANGED => {
                let r = &*(l as *const RECT);
                SetWindowPos(
                    h,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(h, null(), 0);
                return 0;
            }
            _ => {}
        }
        let handled = WINDOW.with(|cell| {
            let mut win = cell.try_borrow_mut().ok()?;
            let win = win.as_mut()?;
            match msg {
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(h, &mut ps);
                    if let Err(e) = win.paint(h) {
                        win.failure = Some(e);
                        PostQuitMessage(1);
                    }
                    EndPaint(h, &ps);
                }
                WM_SETCURSOR if l as u16 == HTCLIENT as u16 => {
                    SetCursor(LoadCursorW(null_mut(), win.controls.cursor()));
                    return Some(1);
                }
                _ if win.handle(h, msg, w, l) => {
                    InvalidateRect(h, null(), 0);
                }
                _ => return None,
            }
            Some(0)
        });
        handled.unwrap_or_else(|| DefWindowProcW(h, msg, w, l))
    }
}

impl Window {
    fn draw(&mut self, h: HWND, size: (u32, u32), scale: f32) -> Result<bool> {
        if self.screen.is_none() {
            self.screen = Some(Screen::new(windows::Win32::Foundation::HWND(h), size)?);
        }
        self.screen.as_mut().unwrap().draw(&mut self.controls, size, scale)
    }

    fn paint(&mut self, h: HWND) -> Result<()> {
        let (size, scale) = client(h, self.min_size);
        if size.0 == 0 || size.1 == 0 || unsafe { IsIconic(h) } != 0 {
            return Ok(());
        }
        let dark = !self.controls.view.light();
        if self.title_dark != Some(dark) {
            let flag = i32::from(dark);
            unsafe {
                DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE as _, (&flag as *const i32).cast(), 4);
            }
            self.title_dark = Some(dark);
        }
        let more = self.draw(h, size, scale).or_else(|_| {
            self.screen = None;
            self.draw(h, size, scale)
        })?;
        if more != self.frame_pending {
            self.frame_pending = more;
            unsafe {
                if more {
                    SetTimer(h, FRAME, 10, None);
                } else {
                    KillTimer(h, FRAME);
                }
            }
        }
        Ok(())
    }
    fn handle(&mut self, h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let controls = &mut self.controls;
        unsafe {
            match msg {
                WM_SIZE => {
                    if w == SIZE_MINIMIZED as usize {
                        KillTimer(h, FRAME);
                        self.frame_pending = false;
                    }
                }
                WM_TIMER if w == FRAME => {}
                WM_TIMER if w == REPEAT => {
                    if controls.repeat() {
                        SetTimer(h, REPEAT, 65, None);
                    } else {
                        KillTimer(h, REPEAT);
                    }
                }
                WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_MOUSEWHEEL => {
                    let mut p = POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
                    if msg == WM_MOUSEWHEEL {
                        ScreenToClient(h, &mut p);
                    }
                    let scale = client(h, self.min_size).1;
                    controls.point([p.x as f32 / scale, p.y as f32 / scale]);
                    match msg {
                        WM_LBUTTONDOWN => {
                            SetCapture(h);
                            if controls.down() {
                                SetTimer(h, REPEAT, 400, None);
                            }
                        }
                        WM_LBUTTONUP => {
                            KillTimer(h, REPEAT);
                            controls.up();
                            if GetCapture() == h {
                                ReleaseCapture();
                            }
                        }
                        WM_MOUSEWHEEL => controls.wheel((w >> 16) as i16 as f32 / 120.),
                        _ => {
                            TrackMouseEvent(&mut TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                                dwFlags: TME_LEAVE,
                                hwndTrack: h,
                                dwHoverTime: 0,
                            });
                        }
                    }
                }
                WM_MOUSELEAVE => controls.leave(),
                WM_CAPTURECHANGED | WM_KILLFOCUS | WM_CANCELMODE => {
                    controls.cancel();
                    KillTimer(h, REPEAT);
                    self.surrogate = None;
                }
                WM_KEYDOWN => {
                    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                    if ctrl && w as u16 == VK_C {
                        if let Some(text) = controls.copy_text() {
                            copy(h, &text);
                        }
                    } else if ctrl && w as u16 == VK_V && controls.editing() {
                        paste(h, controls);
                    } else {
                        controls.key(w as u16, GetKeyState(VK_SHIFT as i32) < 0, ctrl);
                    }
                }
                WM_CHAR => {
                    let c = w as u16;
                    if (0xd800..=0xdbff).contains(&c) {
                        self.surrogate = Some(c);
                    } else {
                        for ch in char::decode_utf16(self.surrogate.take().into_iter().chain([c])).flatten() {
                            controls.text(ch);
                        }
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

fn copy(hwnd: HWND, text: &str) {
    if text.is_empty() {
        return;
    }
    let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if handle.is_null() {
            return;
        }
        let p = GlobalLock(handle).cast::<u16>();
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            GlobalUnlock(handle);
            if OpenClipboard(hwnd) != 0 {
                let sent = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT as _, handle).is_null();
                CloseClipboard();
                if sent {
                    return;
                } // Windows owns handle after a successful write.
            }
        }
        GlobalFree(handle);
    }
}

fn paste(hwnd: HWND, controls: &mut Controls) {
    // Bound the clipboard read. Applications can apply a shorter field limit.
    let mut buffer = [0u16; 4096];
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        let handle = GetClipboardData(CF_UNICODETEXT as _);
        if !handle.is_null() {
            let size = (GlobalSize(handle) / 2).min(buffer.len());
            let p = GlobalLock(handle).cast::<u16>();
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(p, buffer.as_mut_ptr(), size);
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
    }
    for ch in char::decode_utf16(buffer.into_iter().take_while(|c| *c != 0)).flatten() {
        controls.text(ch);
    }
}
