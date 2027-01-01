//! Deterministic driver events. No WinMM, real endpoint or wall-clock sleeps.
use super::*;
use std::cell::Cell;

const STEP: i64 = 100_000; // one 10 ms event wait
const TAIL: usize = 576;
struct Output<'a> {
    shared: &'a Shared,
    at: &'a Cell<i64>,
    waits: [u32; 4],
    returned: usize,
    submitted: usize,
    stop_at: Option<usize>,
}
impl Device for Output<'_> {
    fn available(&mut self, slot: usize) -> Result<bool> {
        assert_eq!(slot, self.returned % DEVICE_BUFFERS);
        if self.waits[self.returned] != 0 {
            return Ok(false);
        }
        self.returned += 1;
        Ok(true)
    }
    fn position(&mut self) -> Option<u32> {
        assert!(self.shared.clock.try_lock().is_ok(), "video clock held during driver call");
        if self.stop_at == Some(self.submitted) {
            self.shared.stopping.store(true, Ordering::Release);
            self.shared.interrupt();
        }
        Some((self.returned * BLOCK * mio_audio::FRAME_BYTES) as u32)
    }
    fn submit(&mut self, slot: usize, data: &[Stereo]) -> Result<()> {
        assert!(!self.shared.stopped(), "stale audio after seek");
        assert_eq!(slot, self.submitted % DEVICE_BUFFERS);
        assert_eq!(data.len(), if self.submitted < 3 { BLOCK } else { TAIL });
        if self.submitted == 0 {
            self.at.set(self.at.get() + 25 * STEP);
            // First waveOutWrite is still pending. Video must remain parked.
            assert_eq!(self.shared.clock.try_lock().unwrap().time(self.at.get()), Some(2.));
        }
        if self.submitted == 1 {
            let clock = self.shared.clock.lock().unwrap();
            assert_eq!(clock.time(self.at.get()), Some(2.));
            assert_eq!(clock.time(self.at.get() + STEP), Some(2.01));
        }
        self.submitted += 1;
        Ok(())
    }
    fn wait(&mut self) -> Result<()> {
        self.waits[self.returned] -= 1;
        self.at.set(self.at.get() + STEP);
        Ok(())
    }
}

fn run(waits: [u32; 4], stop_at: Option<usize>) -> (Result<()>, usize, usize) {
    let shared = Shared::new(2., 8., 1.);
    let mut remaining = 3 * BLOCK + TAIL;
    let result = shared.ring.produce(|out| {
        let n = remaining.min(out.len());
        remaining -= n;
        out[..n].fill([0.1, -0.1]);
        Ok((n, 0.1))
    });
    shared.ring.finish(result);
    assert!(shared.ring.prime().unwrap());
    let at = Cell::new(120 * STEP); // priming and open already took 1.2 s
    let mut device = Output {
        shared: &shared, at: &at, waits, returned: 0, submitted: 0, stop_at,
    };
    let result = play(&shared, &mut device, || at.get());
    (result, device.submitted, device.returned)
}

#[test]
fn first_write_parks_video_and_seek_during_position_query_never_submits_old_audio() {
    for n in 0..4 {
        let (result, submitted, _) = run([0; 4], Some(n));
        result.unwrap();
        assert_eq!(submitted, n);
    }
}

#[test]
fn full_queue_grace_resets_on_progress_and_stalled_first_refill_or_tail_fails() {
    // 120 ms queue plus 2 s before the first return, then 350 ms per return.
    assert_eq!(run([212, 47, 47, 47], None), (Ok(()), 4, 4));
    for stalled in [0, 1, 3] {
        let mut waits = [0; 4];
        waits[stalled] = 300;
        let (result, submitted, returned) = run(waits, None);
        assert!(result.unwrap_err().contains("播放缓冲区"));
        assert_eq!(returned, stalled);
        assert_eq!(submitted, if stalled == 0 { 3 } else { 4 });
    }
}
