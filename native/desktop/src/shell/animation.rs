//! Local, one-shot animation deadlines. Input, decoder notifications and
//! capture polling still wake the window immediately. No timer runs at rest.
use super::*;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    time::Duration,
};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer, TIMER_ALL_ACCESS,
};

fn period(hz: u32) -> Duration {
    let hz = if (30..=1000).contains(&hz) { hz } else { 60 };
    // Use whole refresh intervals even on high refresh panels.
    Duration::from_secs_f64(hz.div_ceil(144) as f64 / hz as f64)
}

#[derive(Default)]
pub(super) struct Clock {
    monitor: HMONITOR,
    interval: Duration,
    deadline: Option<Instant>,
    timer: Option<OwnedHandle>,
}

impl Clock {
    pub(super) fn invalidate(&mut self) {
        self.monitor = null_mut();
    }

    fn refresh(&mut self, hwnd: HWND) {
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if self.monitor == monitor && !self.interval.is_zero() { return }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        let hz = unsafe {
            if GetMonitorInfoW(monitor, &mut info.monitorInfo) != 0
                && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 {
                mode.dmDisplayFrequency
            } else { 60 }
        };
        if self.interval.is_zero() {
            let handle = unsafe { CreateWaitableTimerExW(null(), null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS) };
            if !handle.is_null() {
                self.timer = Some(unsafe { OwnedHandle::from_raw_handle(handle) });
            }
        }
        self.monitor = monitor;
        self.interval = period(hz);
    }

    pub(super) fn due(&self) -> bool {
        self.deadline.is_none_or(|at| Instant::now() >= at)
    }

    pub(super) fn after_draw(&mut self, hwnd: HWND, started: Instant, moving: bool) {
        if !moving {
            self.deadline = None;
            return
        }
        self.refresh(hwnd);
        // Account for draw time. Pin-only commits never restart this clock.
        let step = self.interval;
        let base = self.deadline.filter(|&d| d <= started && started - d < step / 2).unwrap_or(started);
        let mut next = base + step;
        let now = Instant::now();
        if now >= next {
            // Missed slots are skipped rather than replayed in a burst.
            next += step * (1 + ((now - next).as_nanos() / step.as_nanos()) as u32);
        }
        self.deadline = Some(next);
    }

    pub(super) fn wait(&mut self, ms: u32, visible: bool) {
        if !visible { self.deadline = None }
        let mut timeout = ms;
        if let Some(at) = self.deadline {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() { return }
            let millis = left.as_millis().saturating_add(1).min(u32::MAX as u128) as u32;
            if let Some(timer) = &self.timer {
                let handle = timer.as_raw_handle();
                let due = -(left.as_nanos().div_ceil(100) as i64);
                unsafe {
                    if SetWaitableTimer(handle, &due, 0, None, null(), 0) != 0
                        && MsgWaitForMultipleObjectsEx(1, &handle, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) != WAIT_FAILED {
                        return
                    }
                }
            }
            timeout = timeout.min(millis);
        }
        unsafe { MsgWaitForMultipleObjectsEx(0, null(), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn animation_cadence_tracks_refresh_and_stops_at_rest() {
        assert_eq!(period(0), period(60));
        assert_eq!(period(1), period(60));
        assert_eq!(period(240), period(120));
        assert_eq!(period(180), period(90));
        assert!(period(144) < period(120) && period(120) < period(60));
        let mut clock = Clock::default();
        clock.after_draw(null_mut(), Instant::now(), false);
        assert!(clock.deadline.is_none() && clock.timer.is_none());
    }
}
