//! Native planar path for short, ordered forward cuts. Suppress discarded
//! decoded frames *after* the original FPS filter. No extra process seeks at
//! the cuts and no interpolation. The public grid is always source time.
use super::{Grid, Model};
#[derive(Clone, Default)]
pub(super) struct Spans {
    holes: Vec<(u64, u64)>,
}
impl Spans {
    pub fn plan(g: Grid, m: &Model) -> Self {
        let clips = m.timeline.clips();
        if g.recording
            || g.square
            || !(2..=129).contains(&clips.len())
            || clips.iter().any(|c| c.speed > 4.)
        {
            return Self::default();
        }
        let mut holes = vec![];
        for pair in clips.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let end = g.index(a, a.out);
            let start = g.index(b, b.input);
            if b.input < a.out
                || end > start
                || start.saturating_sub(end + 1) as f64 > g.rate * 0.55
            {
                return Self::default();
            }
            if start > end + 1 {
                holes.push((end + 1, start));
            }
        }
        Self { holes }
    }
    pub fn gaps(&self) -> &[(u64, u64)] {
        &self.holes
    }
    pub fn continuous(&self) -> bool {
        !self.holes.is_empty()
    }
    pub fn ordinal(&self, index: u64) -> u64 {
        let mut value = index;
        for &(lo, hi) in &self.holes {
            if index < hi {
                break;
            }
            value -= hi - lo;
        }
        value
    }
    pub fn original(&self, frame: u64) -> u64 {
        let mut value = frame;
        for &(lo, hi) in &self.holes {
            if value < lo {
                break;
            }
            value += hi - lo;
        }
        value
    }
    pub fn depth(&self, g: Grid) -> usize {
        if !self.continuous() {
            return 2;
        }
        // Bounded separately from the single spare. Ready slots cover decoding
        // discarded interframes before a cut and are never visible out of order.
        let bytes = (g.bytes() / 8 * 3).max(1);
        (80 * 1024 * 1024 / bytes)
            .min((g.rate * 0.55) as usize)
            .clamp(2, 12)
    }
}
