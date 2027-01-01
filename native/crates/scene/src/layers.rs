use mio_core::model::Cue;
use std::sync::Arc;

/// One worker, one lane. Indices refer to the source array, including on the
/// first frame of a transient snapshot. Never retain more than one snapshot.
#[derive(Default)]
pub struct LayerIndex {
    source: Option<Arc<[Cue]>>,
    order: Vec<usize>,
    latest: Vec<f64>,
    visible: Vec<usize>,
}
impl LayerIndex {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn visible(&mut self, cues: &Arc<[Cue]>, time: f64) -> &[usize] {
        let fresh = self
            .source
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, cues));
        if fresh {
            self.clear();
            self.source = Some(cues.clone());
        }
        self.visible.clear();
        if fresh || cues.len() < 32 {
            self.visible.extend(
                cues.iter()
                    .enumerate()
                    .filter_map(|(i, c)| (c.start <= time && time < c.end).then_some(i)),
            );
        } else if time.is_finite() {
            if self.latest.is_empty() {
                if !cues.windows(2).all(|w| w[0].start <= w[1].start) {
                    self.order.extend(0..cues.len());
                    self.order
                        .sort_unstable_by(|&a, &b| cues[a].start.total_cmp(&cues[b].start));
                }
                self.latest.resize(cues.len(), 0.);
                self.fill(cues, 0, cues.len());
            }
            self.visit(cues, time, 0, cues.len());
            if !self.order.is_empty() {
                self.visible.sort_unstable();
            }
        }
        &self.visible
    }
    fn fill(&mut self, cues: &[Cue], lo: usize, hi: usize) -> f64 {
        if lo >= hi {
            return f64::NEG_INFINITY;
        }
        let mid = lo + (hi - lo) / 2;
        let i = self.order.get(mid).copied().unwrap_or(mid);
        let last = cues[i]
            .end
            .max(self.fill(cues, lo, mid))
            .max(self.fill(cues, mid + 1, hi));
        self.latest[mid] = last;
        last
    }
    fn visit(&mut self, cues: &[Cue], t: f64, lo: usize, hi: usize) {
        if lo >= hi {
            return;
        }
        let mid = lo + (hi - lo) / 2;
        if t >= self.latest[mid] {
            return;
        }
        self.visit(cues, t, lo, mid);
        let i = self.order.get(mid).copied().unwrap_or(mid);
        if t < cues[i].start {
            return;
        }
        if t < cues[i].end {
            self.visible.push(i)
        }
        self.visit(cues, t, mid + 1, hi);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    fn track(len: usize, shuffled: bool) -> Arc<[Cue]> {
        let detail = Arc::new(Value::Null);
        let mut v = (0..len)
            .map(|i| {
                let start = (i / 4) as f64;
                let end = if i == 0 {
                    len as f64
                } else {
                    start + ((i * 73) % 30 + 1) as f64 * 0.125
                };
                Cue {
                    start,
                    end,
                    detail: detail.clone(),
                }
            })
            .collect::<Vec<_>>();
        if shuffled {
            for i in 0..len {
                v.swap(i, (i * 323 + 123) % len)
            }
        }
        v.into()
    }
    #[test]
    fn direct_then_indexed_and_undo() {
        let mut cache = LayerIndex::default();
        let mut count = 0;
        for n in [0, 1, 31, 32, 513, 24000] {
            let sorted = track(n, false);
            let shuffled = track(n, true);
            for lane in [&sorted, &shuffled, &sorted] {
                for i in 0..=400 {
                    let t = match i {
                        0 => 1.,
                        1 => 0.,
                        2 => 0.125,
                        3 => n as f64,
                        4 => -0.01,
                        _ => ((i * 7919 + 13) % (2 * n + 32)) as f64 * 0.125,
                    };
                    let expected = lane
                        .iter()
                        .enumerate()
                        .filter_map(|(j, c)| (c.start <= t && t < c.end).then_some(j))
                        .collect::<Vec<_>>();
                    assert_eq!(cache.visible(lane, t), expected);
                    assert_eq!(cache.latest.is_empty(), i == 0 || n < 32);
                    count += 1;
                }
            }
        }
        assert_eq!(count, 7218);
    }
    #[test]
    fn release_and_replace() {
        let a = track(2048, true);
        let b = track(2048, true);
        let mut cache = LayerIndex::default();
        cache.visible(&a, 0.);
        cache.visible(&a, 2.);
        let weak = Arc::downgrade(&a);
        drop(a);
        cache.visible(&b, 1.);
        assert!(weak.upgrade().is_none());
        cache.visible(&b, 5.);
        assert_eq!(Arc::strong_count(&b), 2);
        cache.clear();
        assert_eq!(Arc::strong_count(&b), 1);
        assert_eq!(
            cache.latest.capacity() + cache.visible.capacity() + cache.order.capacity(),
            0
        );
    }
}
