use super::{FRAME_BYTES, RATE, Stereo, lerp};

/// The device counter wraps every 2^32 bytes. Host timestamps are 100 ns
/// monotonic ticks, so long captures retain sample precision.
pub struct PlaybackClock {
    start: f64,
    end: f64,
    stamp: i64,
    bytes: u64,
    position: f64,
    rate: f64,
    available: bool,
}
impl PlaybackClock {
    pub fn new(start: f64, end: f64, opened: i64) -> Self {
        Self {
            start,
            end,
            stamp: opened,
            bytes: 0,
            position: 0.,
            rate: 0.,
            available: true,
        }
    }
    fn elapsed(&self, now: i64) -> f64 {
        now.saturating_sub(self.stamp).max(0) as f64 / 10_000_000.
    }
    pub fn unavailable(&mut self) {
        self.available = false;
    }
    pub fn time(&self, now: i64) -> Option<f64> {
        if !self.available {
            return None;
        }
        let elapsed = self.elapsed(now);
        if self.rate == 0. {
            return (elapsed <= 2.).then_some(self.start);
        }
        (elapsed <= 0.35).then_some(
            self.end
                .min(self.start + self.position + self.rate * elapsed),
        )
    }
    pub fn observe(&mut self, device_bytes: u32, now: i64) {
        let delta = device_bytes.wrapping_sub(self.bytes as u32);
        if delta > i32::MAX as u32 || (delta == 0 && self.rate != 0.) {
            return;
        }
        self.bytes += u64::from(delta);
        self.position += self.rate * self.elapsed(now);
        self.stamp = now;
        let error = self.bytes as f64 / (RATE as usize * FRAME_BYTES) as f64 - self.position;
        self.rate = 1. + (error / 0.30).clamp(-0.04, 0.04);
    }
}

/// Operates on a playback copy only, downstream of the shared mix.
pub struct Monitor {
    last: f32,
    target: f32,
}
impl Default for Monitor {
    fn default() -> Self {
        Self {
            last: 1.,
            target: 1.,
        }
    }
}
impl Monitor {
    pub fn new(gain: f32) -> Self {
        let mut m = Self::default();
        m.set_gain(gain);
        m.last = m.target;
        m
    }
    pub fn set_gain(&mut self, to: f32) {
        if to.is_finite() {
            self.target = to.clamp(0., 1.)
        }
    }
    pub fn peak(&self, source_peak: f32) -> f32 {
        source_peak * self.target
    }
    pub fn apply(&mut self, data: &mut [Stereo]) {
        if data.is_empty() {
            return;
        }
        let from = std::mem::replace(&mut self.last, self.target);
        if self.target == from && from == 1. {
            return;
        }
        if self.target == from && from == 0. {
            data.fill([0.; 2]);
            return;
        }
        let ramp = data.len().min((RATE / 200) as usize);
        for (i, pair) in data.iter_mut().enumerate() {
            let g = if i < ramp {
                lerp(from, self.target, (i + 1) as f32 / ramp as f32)
            } else {
                self.target
            };
            pair[0] *= g;
            pair[1] *= g;
        }
    }
}
