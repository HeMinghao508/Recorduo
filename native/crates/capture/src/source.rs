//! Physical desktop geometry. Enumeration is explicit, and all later decisions
//! use the window handle and owner pair rather than a possibly duplicate title.
use super::Result;
use serde::{Deserialize, Serialize};
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Bounds {
    pub fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }
    pub fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn valid(self) -> bool {
        self.width() >= 2 && self.height() >= 2
    }
    /// Keep codec alignment inside the selection. Never round a crop outwards.
    pub fn contains_region(self, rect: Self) -> bool {
        let (w, h) = (rect.width(), rect.height());
        // A successful take must also be a valid input to the editor.
        (2..=16_384).contains(&w) && (2..=16_384).contains(&h)
            && w % 2 == 0 && h % 2 == 0
            && w <= 20 * h && h <= 20 * w && w * h <= 67_108_864
            && self.left <= rect.left && rect.right <= self.right
            && self.top <= rect.top && rect.bottom <= self.bottom
    }
}
#[derive(Clone, Debug)]
pub struct Display {
    pub handle: isize,
    pub name: String,
    pub primary: bool,
    pub screen: Bounds,
    pub work: Bounds,
}
#[derive(Clone, Debug)]
pub struct Window {
    pub handle: isize,
    pub owner: u32,
    pub title: String,
    pub visible: bool,
    pub minimized: bool,
}
pub trait Desktop {
    fn process(&self) -> u32;
    fn displays(&self) -> Result<Vec<Display>>;
    fn windows(&self) -> Result<Vec<Window>>;
    fn owner(&self, window: isize) -> u32;
    fn visible(&self, window: isize) -> bool;
    fn visible_frame(&self, window: isize) -> Option<Bounds>;
    fn window_rect(&self, window: isize) -> Option<Bounds>;
    fn monitor(&self, window: isize, nearest: bool) -> isize;
    fn display(&self, monitor: isize) -> Option<Display>;
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Source {
    Display {
        device: String,
        monitor: isize,
        screen: Bounds,
    },
    /// Both bounds are absolute physical desktop coordinates, not logical DIPs.
    Region {
        device: String,
        monitor: isize,
        screen: Bounds,
        rect: Bounds,
    },
    Window {
        handle: isize,
        owner: u32,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub name: String,
    pub source: Source,
}
impl Target {
    fn from_window(w: Window, process: u32) -> Option<Self> {
        if w.handle == 0
            || w.owner == 0
            || w.owner == process
            || !w.visible
            || w.minimized
            || w.title.trim().is_empty()
        {
            return None;
        }
        Some(Self {
            name: w.title,
            source: Source::Window {
                handle: w.handle,
                owner: w.owner,
            },
        })
    }

    pub fn enumerate(d: &impl Desktop) -> Result<Vec<Self>> {
        let mut displays = d.displays()?;
        displays.sort_by_key(|x| !x.primary);
        let mut targets = Vec::with_capacity(displays.len());
        for m in displays {
            targets.push(Self {
                name: format!(
                    "{}  ·  {} × {}",
                    m.name.replace(r"\\.\DISPLAY", "Display "),
                    m.screen.width(),
                    m.screen.height()
                ),
                source: Source::Display {
                    device: m.name,
                    monitor: m.handle,
                    screen: m.screen,
                },
            });
        }
        let process = d.process();
        targets.extend(
            d.windows()?
                .into_iter()
                .filter_map(|w| Self::from_window(w, process)),
        );
        Ok(targets)
    }
}
pub const OFFSCREEN_WINDOW: &str = "所选窗口完全位于屏幕外，请将窗口移回屏幕后再录制。";
impl Source {
    pub fn available(&self, d: &impl Desktop) -> bool {
        match self {
            Self::Window { handle, owner } => {
                *handle != 0 && *owner != 0 && d.owner(*handle) == *owner && d.visible(*handle)
            }
            Self::Display {
                device, monitor, ..
            } => d.display(*monitor).is_some_and(|m| m.name == *device),
            Self::Region { device, monitor, screen, rect } => {
                *monitor != 0 && screen.contains_region(*rect)
                    && d.display(*monitor).is_some_and(|m| m.name == *device && m.screen == *screen)
            }
        }
    }
    pub fn bounds(&self, d: &impl Desktop) -> Option<Bounds> {
        match self {
            Self::Display { screen, .. } => Some(*screen),
            Self::Region { screen, rect, .. } => screen.contains_region(*rect).then_some(*rect),
            Self::Window { handle, .. } => {
                d.visible_frame(*handle).or_else(|| d.window_rect(*handle))
            }
        }
    }
    pub fn includes_window(&self, d: &impl Desktop, hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        let pid = d.owner(hwnd);
        pid != 0
            && match self {
                Self::Window { handle, owner } => hwnd == *handle && pid == *owner,
                Self::Display { .. } | Self::Region { .. } => pid != d.process(),
            }
    }
    pub fn includes_commands(&self, d: &impl Desktop, foreground: isize) -> bool {
        self.includes_window(d, foreground)
            && match self {
                Self::Window { .. } => true,
                Self::Display { monitor, .. } => d.monitor(foreground, false) == *monitor,
                Self::Region { rect, .. } => d.visible_frame(foreground)
                    .or_else(|| d.window_rect(foreground))
                    .is_some_and(|r| r.valid() && r.left < rect.right && rect.left < r.right
                        && r.top < rect.bottom && rect.top < r.bottom),
            }
    }
    pub fn checked_bounds(&self, d: &impl Desktop) -> Result<Bounds> {
        if !self.available(d) {
            return Err("所选窗口或显示器不可用".into());
        }
        // WS_VISIBLE can remain set on a completely off-screen window.
        // WGC then may return black frames without ever reporting a failure.
        // Check at session startup and again when the worker resolves it,
        // not on each frame of a drag across monitors.
        if let Self::Window { handle, .. } = self
            && d.monitor(*handle, false) == 0
        {
            return Err(OFFSCREEN_WINDOW.into());
        }
        self.bounds(d)
            .filter(|b| b.valid())
            .ok_or_else(|| "录制区域过小或不可用".into())
    }
}
pub fn target_display(d: &impl Desktop, window: isize, source: Option<&Source>) -> Option<Display> {
    let primary = match source {
        Some(Source::Display { monitor, .. } | Source::Region { monitor, .. }) => *monitor,
        Some(Source::Window { handle, .. }) => d.monitor(*handle, true),
        None => d.monitor(window, true),
    };
    d.display(primary)
        .or_else(|| d.display(d.monitor(window, true)))
}

pub fn work_area(d: &impl Desktop, window: isize, source: Option<&Source>) -> Bounds {
    target_display(d, window, source)
        .map(|m| m.work)
        .unwrap_or_default()
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::*,
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    };
    pub struct SystemDesktop;
    struct Dpi(DPI_AWARENESS_CONTEXT);
    impl Dpi {
        fn physical() -> Self {
            Self(unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            })
        }
    }
    impl Drop for Dpi {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }
    impl From<RECT> for Bounds {
        fn from(r: RECT) -> Self {
            Self {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            }
        }
    }
    fn monitor_info(handle: HMONITOR) -> Option<Display> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) } == 0 {
            return None;
        }
        let end = info
            .szDevice
            .iter()
            .position(|&u| u == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..end]);
        Some(Display {
            handle: handle as isize,
            name,
            primary: info.monitorInfo.dwFlags & 1 == 1,
            screen: info.monitorInfo.rcMonitor.into(),
            work: info.monitorInfo.rcWork.into(),
        })
    }
    unsafe extern "system" fn display_callback(
        h: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: isize,
    ) -> i32 {
        if let Some(m) = monitor_info(h) {
            unsafe { &mut *(data as *mut Vec<Display>) }.push(m);
        }
        1
    }
    fn window_info(h: HWND) -> Option<Window> {
        let handle = h as isize;
        let owner = SystemDesktop.owner(handle);
        if owner == 0 || owner == std::process::id() || !SystemDesktop.visible(handle) {
            return None;
        }
        let mut hidden = 0i32;
        unsafe {
            DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&raw mut hidden).cast(), 4);
        }
        if hidden != 0 {
            return None;
        }
        let n = unsafe { GetWindowTextLengthW(h) }.clamp(0, 32767);
        if n == 0 {
            return None;
        }
        let mut text = vec![0; n as usize + 1];
        let count = unsafe { GetWindowTextW(h, text.as_mut_ptr(), n + 1) };
        if count <= 0 {
            return None;
        }
        let title = String::from_utf16_lossy(&text[..count as usize]);
        Some(Window {
            handle,
            owner,
            title,
            visible: true,
            minimized: false,
        })
    }
    unsafe extern "system" fn window_callback(h: HWND, data: isize) -> i32 {
        if let Some(window) = window_info(h) {
            unsafe { &mut *(data as *mut Vec<Window>) }.push(window);
        }
        1
    }
    fn shell_class(name: &[u16]) -> bool {
        ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"]
            .iter()
            .any(|s| name.iter().copied().eq(s.encode_utf16()))
    }
    impl SystemDesktop {
        /// Resolve just the topmost window at a physical desktop point. The
        /// picker's layered, mouse-transparent outline is skipped by User32.
        pub fn window_at(&self, x: i32, y: i32) -> Option<(Target, Bounds)> {
            let _dpi = Dpi::physical();
            let h = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
            if h.is_null() || unsafe { h == GetDesktopWindow() || h == GetShellWindow() } {
                return None;
            }
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(h, class.as_mut_ptr(), class.len() as i32) };
            if n <= 0 || shell_class(&class[..n as usize]) {
                return None;
            }
            let mut affinity = WDA_NONE;
            if unsafe { GetWindowDisplayAffinity(h, &mut affinity) } != 0 && affinity != WDA_NONE {
                return None;
            }
            let target = Target::from_window(window_info(h)?, self.process())?;
            let bounds = target.source.checked_bounds(self).ok()?;
            bounds.contains(x, y).then_some((target, bounds))
        }
    }
    #[test]
    fn picker_excludes_shell_surfaces_but_not_explorer_windows() {
        let excluded = |name: &str| shell_class(&name.encode_utf16().collect::<Vec<_>>());
        assert!(excluded("Progman") && excluded("WorkerW"));
        assert!(excluded("Shell_TrayWnd") && excluded("Shell_SecondaryTrayWnd"));
        assert!(!excluded("CabinetWClass") && !excluded("WorkerWindow"));
    }
    impl Desktop for SystemDesktop {
        fn process(&self) -> u32 {
            std::process::id()
        }
        fn displays(&self) -> Result<Vec<Display>> {
            let _dpi = Dpi::physical();
            let mut out = Vec::new();
            // Both enumeration APIs invoke the callback synchronously.
            if unsafe {
                EnumDisplayMonitors(
                    null_mut(),
                    null(),
                    Some(display_callback),
                    (&raw mut out) as isize,
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(out)
        }
        fn windows(&self) -> Result<Vec<Window>> {
            let mut out = Vec::new();
            if unsafe { EnumWindows(Some(window_callback), (&raw mut out) as isize) } == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(out)
        }
        fn owner(&self, window: isize) -> u32 {
            let mut owner = 0;
            if unsafe { GetWindowThreadProcessId(window as HWND, &mut owner) } == 0 {
                0
            } else {
                owner
            }
        }
        fn visible(&self, window: isize) -> bool {
            window != 0
                && unsafe { IsWindowVisible(window as HWND) != 0 && IsIconic(window as HWND) == 0 }
        }
        fn visible_frame(&self, window: isize) -> Option<Bounds> {
            let mut b = RECT::default();
            (unsafe {
                DwmGetWindowAttribute(
                    window as HWND,
                    DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                    (&raw mut b).cast(),
                    size_of::<RECT>() as u32,
                )
            } >= 0)
                .then(|| b.into())
        }
        fn window_rect(&self, window: isize) -> Option<Bounds> {
            let _dpi = Dpi::physical();
            let mut b = RECT::default();
            (unsafe { GetWindowRect(window as HWND, &mut b) } != 0).then(|| b.into())
        }
        fn monitor(&self, window: isize, nearest: bool) -> isize {
            unsafe {
                MonitorFromWindow(
                    window as HWND,
                    if nearest {
                        MONITOR_DEFAULTTONEAREST
                    } else {
                        MONITOR_DEFAULTTONULL
                    },
                ) as isize
            }
        }
        fn display(&self, monitor: isize) -> Option<Display> {
            let _dpi = Dpi::physical();
            monitor_info(monitor as HMONITOR)
        }
    }
    pub fn exclude_from_capture(hwnd: isize) -> Result<()> {
        if hwnd == 0 || SystemDesktop.owner(hwnd) != std::process::id() {
            return Err("仅能排除本进程控制窗口".into());
        }
        if unsafe { SetWindowDisplayAffinity(hwnd as HWND, WDA_EXCLUDEFROMCAPTURE) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}
#[cfg(windows)]
pub use native::{SystemDesktop, exclude_from_capture};
