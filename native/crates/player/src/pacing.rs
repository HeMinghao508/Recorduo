//! One deadline per frame, anchored to media time. No process-wide changes
//! to timer granularity. Only the rendering worker calls wait_until.
mod cores;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::*;

/// The UI, decoder and exporter keep their own priorities. A media thread
/// already configured by its caller is left untouched. Never transfer the
/// guard, because GetCurrentThread() is a thread-relative pseudo-handle.
#[must_use]
pub struct PreviewThread {
    raised: bool,
    speed: Option<THREAD_POWER_THROTTLING_STATE>,
    cpu_sets: Option<Vec<u32>>,
    local: std::marker::PhantomData<*mut ()>,
}

impl PreviewThread {
    pub fn enter() -> Self {
        // SAFETY: the handle is borrowed only for calls on the current thread.
        let raised = unsafe {
            let thread = GetCurrentThread();
            GetThreadPriority(thread) == THREAD_PRIORITY_NORMAL
                && SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL) != 0
        };
        Self {
            raised,
            speed: cores::playback_speed(),
            cpu_sets: cores::choose(),
            local: std::marker::PhantomData,
        }
    }
}
impl Drop for PreviewThread {
    fn drop(&mut self) {
        if let Some(ids) = self.cpu_sets.as_deref() {
            cores::restore(ids)
        }
        if let Some(speed) = &self.speed {
            cores::restore_speed(speed);
        }
        if self.raised {
            unsafe {
                let thread = GetCurrentThread();
                if GetThreadPriority(thread) == THREAD_PRIORITY_ABOVE_NORMAL {
                    SetThreadPriority(thread, THREAD_PRIORITY_NORMAL);
                }
            }
        }
    }
}

pub struct Deadline {
    timer: Option<OwnedHandle>,
    interrupt: Option<OwnedHandle>,
}

impl Default for Deadline {
    fn default() -> Self {
        unsafe {
            let mut t = CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            if t.is_null() {
                t = CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS);
            }
            let e = CreateEventW(null(), 0, 0, null());
            Self {
                timer: (!t.is_null()).then(|| OwnedHandle::from_raw_handle(t)),
                interrupt: (!e.is_null()).then(|| OwnedHandle::from_raw_handle(e)),
            }
        }
    }
}
impl Deadline {
    pub fn interrupt(&self) {
        if let Some(e) = &self.interrupt {
            unsafe {
                SetEvent(e.as_raw_handle());
            }
        }
    }
    // Wake events may belong to an older request. Check the sequence again
    // after each signal, including one arriving between the check and wait.
    pub fn wait_until(&self, at: Instant, current: impl Fn() -> bool) -> bool {
        loop {
            if !current() {
                return false;
            }
            let Some(delay) = at.checked_duration_since(Instant::now()) else {
                return true;
            };
            if let (Some(t), Some(e)) = (&self.timer, &self.interrupt) {
                let handles = [e.as_raw_handle(), t.as_raw_handle()];
                let due = -(delay.as_nanos().div_ceil(100).clamp(1, i64::MAX as u128) as i64);
                // SAFETY: two live owned handles, no callbacks or retained pointers.
                unsafe {
                    if SetWaitableTimer(handles[1], &due, 0, None, null(), 0) != 0
                        && WaitForMultipleObjects(2, handles.as_ptr(), 0, 1000) != u32::MAX
                    {
                        continue;
                    }
                }
            }
            std::thread::sleep(delay.min(Duration::from_millis(2)))
        }
    }
}

/// Preserve the original cadence after a transient stall. The newest
/// request at the time of the last presentation is the earliest useful one.
pub fn next_frame(at: Instant, now: Instant, period: Duration) -> Instant {
    let steps = (now.saturating_duration_since(at).as_nanos() / period.as_nanos()).max(1);
    at + period * steps.min(u32::MAX as u128) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    #[test]
    fn thread_priority_is_scoped() {
        let priority = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let initial = priority();
        {
            let first = PreviewThread::enter();
            let changed = priority();
            if first.raised {
                assert_eq!(changed, THREAD_PRIORITY_ABOVE_NORMAL)
            }
            drop(PreviewThread::enter());
            assert_eq!(priority(), changed);
        }
        assert_eq!(priority(), initial);
    }
    #[test]
    fn steady_and_late() {
        let t = Instant::now();
        let dt = Duration::from_nanos(16666667);
        for (elapsed, due) in [(0, 1), (1, 1), (2, 2), (11, 11)] {
            assert_eq!(next_frame(t, t + dt * elapsed, dt), t + dt * due);
        }
    }
    #[test]
    fn wait_or_interrupt() {
        let alarm = Arc::new(Deadline::default());
        alarm.interrupt();
        let at = Instant::now() + Duration::from_millis(8);
        assert!(alarm.wait_until(at, || true));
        assert!(Instant::now() >= at);
        let valid = Arc::new(AtomicBool::new(true));
        let (job, token) = (alarm.clone(), valid.clone());
        let t = Instant::now();
        let worker = std::thread::spawn(move || {
            job.wait_until(t + Duration::from_secs(3), || token.load(Ordering::Acquire))
        });
        std::thread::sleep(Duration::from_millis(10));
        valid.store(false, Ordering::Release);
        alarm.interrupt();
        assert!(!worker.join().unwrap());
        assert!(t.elapsed() < Duration::from_secs(2));
    }
}
