//! Live sampling exists only for a running take and an explicit recording HUD.
//! No input hook, text translation, IME contents or clipboard access.
mod archive;
mod keys;
use super::{
    Result,
    source::{Bounds, Desktop, Source, SystemDesktop},
};
use mio_pointer::{ClickEvent, PointerSample, PointerTrack, TypingPoint};
use std::{
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::ClientToScreen,
    UI::{HiDpi::*, Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
};

pub fn map(original: Bounds, rect: Bounds, x: i32, y: i32) -> Option<(f32, f32)> {
    if original.width() <= 0 || original.height() <= 0 || !rect.contains(x, y) {
        return None;
    }
    let scale = (original.width() as f32 / rect.width() as f32)
        .min(original.height() as f32 / rect.height() as f32);
    let u = 0.5
        + ((x - rect.left) as f32 - rect.width() as f32 * 0.5) * scale / original.width() as f32;
    let v = 0.5
        + ((y - rect.top) as f32 - rect.height() as f32 * 0.5) * scale / original.height() as f32;
    Some((u.clamp(0., 1.), v.clamp(0., 1.)))
}
#[derive(Default)]
struct Cadence {
    held: u8,
    next: f64,
    ignored: u8,
    captured: u8,
}
impl Cadence {
    fn edge(&mut self, t: f64, buttons: u8) -> Option<u8> {
        let pressed = buttons & !self.held;
        if t < self.next && buttons == self.held {
            return None;
        }
        self.held = buttons;
        self.next = t + 0.007;
        Some(pressed)
    }
    fn hit(&mut self, over: bool, inside: bool, allowed: bool, pressed: u8) -> (bool, u8, bool) {
        self.ignored &= self.held & !pressed;
        if over {
            self.ignored |= pressed;
        }
        let visible = inside && allowed;
        let clicks = if visible && !over { pressed } else { 0 };
        // Only an in-target press can continue through a hidden sample.
        // Another button held outside must not extend the original drag.
        self.captured = (self.captured & self.held & !pressed) | clicks;
        let down = if visible {
            self.held & !self.ignored
        } else {
            self.captured
        };
        (visible, clicks, down != 0)
    }
}
fn store(samples: &mut Vec<PointerSample>, sample: PointerSample) {
    let n = samples.len();
    let same = |s: &PointerSample| {
        s.x == sample.x
            && s.y == sample.y
            && s.down == sample.down
            && s.asset == sample.asset
            && s.shape == sample.shape
    };
    if n >= 2 && same(&samples[n - 1]) && same(&samples[n - 2]) {
        samples[n - 1] = sample;
    } else {
        samples.push(sample);
    }
}
fn pressed(code: usize) -> bool {
    unsafe { GetAsyncKeyState(code as i32) < 0 }
}
fn buttons() -> u8 {
    u8::from(pressed(1)) | (u8::from(pressed(2)) << 1) | (u8::from(pressed(4)) << 2)
}
fn caret(time: f64, foreground: HWND, target: &Source, original: Bounds) -> Option<TypingPoint> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let sampled = unsafe { GetGUIThreadInfo(0, &mut info) != 0 };
    caret_point(time, foreground, target, original, sampled.then_some(info))
}
// A window can span the crop boundary. A known caret outside the crop is
// authoritative. For apps with no native caret, require the pointer over
// the active window inside the crop before sampling anonymous taps or keys.
fn region_input(point: Option<TypingPoint>, pointer_inside: bool) -> bool {
    point.is_some_and(|p| p.x.is_some() || pointer_inside)
}
pub(crate) fn caret_point(
    time: f64,
    foreground: HWND,
    target: &Source,
    original: Bounds,
    info: Option<GUITHREADINFO>,
) -> Option<TypingPoint> {
    let anonymous = Some(TypingPoint {
        time,
        ..Default::default()
    });
    let Some(info) = info else {
        return anonymous;
    };
    unsafe {
        if info.hwndActive != foreground || info.flags & 0x1e != 0 {
            return None;
        }
        let rect = Bounds::from(info.rcCaret);
        let hwnd = info.hwndCaret;
        if hwnd.is_null()
            || rect.height() <= 0
            || rect.width() < 0
            || GetAncestor(hwnd, GA_ROOT) != foreground
            || !SystemDesktop.visible(hwnd as isize)
        {
            return anonymous;
        }
        let mut p = POINT {
            x: rect.left + rect.width() / 2,
            y: rect.top + rect.height() / 2,
        };
        let old = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd));
        if old.is_null() {
            return anonymous;
        }
        let ok = ClientToScreen(hwnd, &mut p) != 0
            && LogicalToPhysicalPointForPerMonitorDPI(hwnd, &mut p) != 0;
        SetThreadDpiAwarenessContext(old);
        if !ok {
            return anonymous;
        }
        let (x, y) = map(original, target.bounds(&SystemDesktop)?, p.x, p.y)?;
        Some(TypingPoint {
            time,
            x: Some(x),
            y: Some(y),
        })
    }
}
struct Live {
    source: Source,
    original: Bounds,
    controls: isize,
    track: PointerTrack,
    cadence: Cadence,
    keys: keys::Commands,
    archive: archive::Archive,
    duration: Duration,
    start: Option<Instant>,
    closed: bool,
}
impl Live {
    fn running(&mut self, active: bool) {
        if self.closed || self.start.is_some() == active {
            return;
        }
        if active {
            self.archive.invalidate();
            self.cadence.next = 0.;
            self.cadence.held = buttons();
            self.cadence.captured = 0;
            self.keys.leave();
            self.start = Some(Instant::now());
        } else if let Some(start) = self.start.take() {
            self.duration += start.elapsed();
            if let Some(previous) = self.track.samples.last().cloned() {
                store(
                    &mut self.track.samples,
                    PointerSample {
                        time: self.duration.as_secs_f64(),
                        ..previous
                    },
                );
            }
        }
    }
    fn tick(&mut self) {
        let Some(start) = self.start else {
            return;
        };
        let mut time = (self.duration + start.elapsed()).as_secs_f64();
        let Some(edge) = self.cadence.edge(time, buttons()) else {
            return;
        };
        if self.track.samples.is_empty() {
            time = 0.;
        }
        let mut cursor = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let available = unsafe { GetCursorInfo(&mut cursor) } != 0;
        let p = cursor.ptScreenPos;
        let position = if available {
            self.source
                .bounds(&SystemDesktop)
                .and_then(|rect| map(self.original, rect, p.x, p.y))
        } else {
            None
        };
        let hit = if available && (position.is_some() || edge != 0) {
            unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) as isize }
        } else {
            0
        };
        let over = hit == self.controls;
        let allowed = if over {
            self.source.available(&SystemDesktop)
        } else {
            self.source.includes_window(&SystemDesktop, hit)
        };
        let (visible, clicks, down) = self.cadence.hit(over, position.is_some(), allowed, edge);
        let sample = if let Some((x, y)) = position.filter(|_| visible) {
            let handle = if cursor.flags == CURSOR_SHOWING {
                cursor.hCursor as isize
            } else {
                0
            };
            let (shape, asset) = self.archive.observe(handle, over, time);
            for button in 0..3 {
                if clicks & (1 << button) != 0 {
                    self.track.clicks.push(ClickEvent { time, x, y, button });
                }
            }
            PointerSample {
                time,
                x,
                y,
                shape: shape.into(),
                down,
                asset,
            }
        } else {
            let (x, y) = self.track.samples.last().map_or((0.5, 0.5), |s| (s.x, s.y));
            PointerSample {
                time,
                x,
                y,
                shape: "hidden".into(),
                down,
                ..Default::default()
            }
        };
        store(&mut self.track.samples, sample);
        let foreground = unsafe { GetForegroundWindow() };
        let source = &self.source;
        let in_target = || {
            source.includes_commands(&SystemDesktop, foreground as isize)
                && (!matches!(source, Source::Region { .. })
                    || region_input(
                        caret(time, foreground, source, self.original),
                        position.is_some() && hit == foreground as isize,
                    ))
        };
        if foreground as isize == self.controls
            || !SystemDesktop.visible(foreground as isize)
            || !in_target()
        {
            self.keys.leave();
            return;
        }
        let controls = self.controls;
        let visible = || {
            SystemDesktop.visible(controls) && SystemDesktop.owner(controls) == std::process::id()
        };
        let showing = self.track.display_keys.is_some() && visible();
        if self
            .keys
            .sample_if(&mut self.track, time, showing, pressed, || {
                (unsafe { GetForegroundWindow() } == foreground)
                    && SystemDesktop.visible(foreground as isize)
                    && in_target()
                    && (!showing || visible())
            })
            && let Some(point) = caret(time, foreground, &self.source, self.original)
        {
            self.track.typing.as_mut().unwrap().push(point);
        }
    }
}
pub struct Sampler {
    live: Arc<(Mutex<Live>, Condvar)>,
    reader: Option<JoinHandle<()>>,
}
impl Sampler {
    /// A recording controller owned by this process must be present.
    pub fn start(source: Source, controls: isize, display: bool) -> Result<Self> {
        let original = source.checked_bounds(&SystemDesktop)?;
        if controls == 0 || SystemDesktop.owner(controls) != std::process::id() {
            return Err("需要有效的录制控制窗口".into());
        }
        let live = Arc::new((
            Mutex::new(Live {
                source,
                original,
                controls,
                track: PointerTrack {
                    typing: Some(vec![]),
                    display_keys: display.then(Vec::new),
                    ..Default::default()
                },
                cadence: Default::default(),
                keys: Default::default(),
                archive: archive::Archive::new(),
                duration: Duration::ZERO,
                start: None,
                closed: false,
            }),
            Condvar::new(),
        ));
        let owner = live.clone();
        let reader = thread::Builder::new()
            .name("capture-pointer".into())
            .spawn(move || {
                let mut data = owner.0.lock().unwrap();
                while !data.closed {
                    if data.start.is_some() {
                        data.tick();
                        data = owner
                            .1
                            .wait_timeout(data, Duration::from_millis(2))
                            .unwrap()
                            .0;
                    } else {
                        data = owner.1.wait(data).unwrap();
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            live,
            reader: Some(reader),
        })
    }
    pub fn running(&self, active: bool) {
        self.live.0.lock().unwrap().running(active);
        self.live.1.notify_all();
    }
    fn close(&mut self) {
        if let Some(reader) = self.reader.take() {
            {
                let mut v = self.live.0.lock().unwrap();
                v.running(false);
                v.closed = true;
                self.live.1.notify_all();
            }
            let _ = reader.join();
        }
    }
    pub fn finish(mut self) -> PointerTrack {
        self.close();
        let mut live = self.live.0.lock().unwrap();
        let mut track = std::mem::take(&mut live.track);
        track.assets = std::mem::take(&mut live.archive.assets);
        track
    }
}
impl Drop for Sampler {
    fn drop(&mut self) {
        self.close();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn region_commands_respect_the_caret_or_require_an_in_bounds_pointer() {
        assert!(!region_input(None, true));
        assert!(!region_input(Some(TypingPoint::default()), false));
        assert!(region_input(Some(TypingPoint::default()), true));
        assert!(region_input(Some(TypingPoint {
            time: 0., x: Some(0.2), y: Some(0.4),
        }), false));
    }
    #[test]
    fn hidden_samples_continue_only_the_same_in_target_press() {
        let mut cadence = Cadence::default();
        let mut sample = |t, buttons, inside, allowed| {
            let edge = cadence.edge(t, buttons).unwrap();
            cadence.hit(false, inside, allowed, edge)
        };
        assert_eq!(sample(0., 1, true, true), (true, 1, true));
        assert_eq!(sample(0.01, 1, false, false), (false, 0, true));
        assert_eq!(sample(0.02, 1, true, true), (true, 0, true));
        assert_eq!(sample(0.03, 3, true, false), (false, 0, true));
        assert_eq!(sample(0.04, 2, false, false), (false, 0, false));
        assert_eq!(sample(0.05, 3, false, true), (false, 0, false));
        assert_eq!(sample(0.06, 0, true, true), (true, 0, false));
    }

    #[test]
    fn cadence_filter_fit_and_idle() {
        let mut c = Cadence::default();
        assert_eq!(c.edge(0., 0), Some(0));
        assert_eq!(c.edge(0.006, 0), None);
        assert_eq!(c.edge(0.007, 0), Some(0));
        assert_eq!(c.edge(0.008, 1), Some(1));
        assert_eq!(c.hit(true, true, true, 1), (true, 0, false));
        assert_eq!(c.hit(false, false, false, 0), (false, 0, false));
        assert_eq!(c.hit(false, true, true, 0), (true, 0, false));
        assert_eq!(c.edge(0.009, 0), Some(0));
        assert_eq!(c.edge(0.01, 4), Some(4));
        assert_eq!(c.hit(false, true, true, 4), (true, 4, true));
        assert_eq!(c.hit(true, true, true, 0), (true, 0, true));
        assert_eq!(c.hit(false, true, false, 0), (false, 0, true));
        let orig = Bounds {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        let b = Bounds {
            left: -500,
            top: -100,
            right: 1100,
            bottom: 500,
        };
        assert_eq!(map(orig, b, -500, -100), Some((0., 0.25)));
        assert_eq!(map(orig, b, 300, 200), Some((0.5, 0.5)));
        assert_eq!(map(orig, b, 1100, 100), None);
        assert_eq!(map(orig, b, 1, 500), None);
        let mut v = vec![];
        for n in 0..1000 {
            store(
                &mut v,
                PointerSample {
                    time: n as f64,
                    ..Default::default()
                },
            );
        }
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].time, 999.);
    }
}
