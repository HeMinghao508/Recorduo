use super::*;

const SAMPLE: Duration = Duration::from_millis(45);
pub(super) const CAMERA: Duration = Duration::from_millis(33);
fn until(now: Instant, previous: Instant, interval: Duration) -> u32 {
    let dt = (previous + interval).saturating_duration_since(now);
    dt.as_micros().div_ceil(1000).clamp(1, u32::MAX as u128) as u32
}
impl Lobby {
    pub(super) fn sample_meters(
        &mut self,
        now: Instant,
        visible: bool,
        read: impl FnOnce() -> Value,
    ) -> bool {
        if !visible
            || !sample_needed(&self.chosen, &self.levels)
            || self
                .last_meter
                .is_some_and(|t| now.saturating_duration_since(t) < SAMPLE)
        {
            return false;
        }
        self.last_meter = Some(now);
        let previous = std::mem::replace(&mut self.levels, read());
        let mut dirty = false;
        for (i, k) in ["speakers", "microphone"].iter().enumerate() {
            let old = self.meters[i];
            self.previous_meters[i] = old;
            meter_history(&mut self.meters[i], &self.levels[k]);
            dirty |= old != self.meters[i] || previous[k]["state"] != self.levels[k]["state"];
        }
        dirty
    }
}
impl Ui {
    pub(super) fn home_visible(&self) -> bool {
        let window = self.hwnd();
        unsafe { IsIconic(window) == 0 && IsWindowVisible(window) != 0 }
    }
    pub(crate) fn home_wait(&self) -> u32 {
        self.next_home_tick(Instant::now(), self.home_visible())
    }
    pub(super) fn next_home_tick(&self, now: Instant, visible: bool) -> u32 {
        let mut delay = if visible && self.gesture_pending() { 12 } else { 120 };
        let l = &self.lobby;
        if self.hud() {
            delay = delay.min(until(now, self.poll, Duration::from_millis(150)))
        } else if !l.started {
            if l.chosen["camera"].is_object() {
                delay = delay.min(until(now, self.poll, CAMERA))
            }
            if visible && sample_needed(&l.chosen, &l.levels) {
                delay = delay.min(l.last_meter.map_or(1, |time| until(now, time, SAMPLE)));
            }
        }
        if let Some(t) = self.pt.entered {
            delay = delay.min(until(now, t, Duration::from_millis(400)))
        }
        if let Some(t) = self.pop.until {
            delay = delay.min(until(now, t, Duration::ZERO))
        }
        delay
    }
}
