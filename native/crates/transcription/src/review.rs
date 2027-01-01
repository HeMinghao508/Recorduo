//! Immutable review source plus local choices. No history mutations during audition.
use super::{Cancel, Result, Span, check};
use mio_core::{clock::Timeline, history::History, model::Model};
use mio_pointer::PointerTrack;
use std::{sync::Arc, time::Duration};

pub struct Review {
    timeline: Timeline,
    pointer: Arc<PointerTrack>,
    source: String,
    mic: Option<String>,
    actions: Vec<bool>,
    trim: Vec<bool>,
    cuts: Vec<Span>,
    count: usize,
    protected: usize,
    removed: f64,
}
fn mic(model: &Model) -> Option<&str> {
    model.metadata["Microphone"]["Path"].as_str()
}
fn held(t: &Timeline, track: &PointerTrack, (start, end): Span) -> bool {
    let samples = &track.samples;
    if samples.is_empty() {
        return false;
    }
    for (i, c) in t.clips().iter().enumerate().skip(t.locate(start).0) {
        let at = t.start_of(i as isize);
        if at >= end {
            break;
        }
        let a = c.input + (start - at).max(0.) * c.speed;
        let b = c.out.min(c.input + (end - at) * c.speed);
        let lo = samples.partition_point(|s| s.time <= a);
        if (lo > 0 && samples[lo - 1].down)
            || samples[lo..]
                .iter()
                .take_while(|s| s.time < b)
                .any(|s| s.down)
        {
            return true;
        }
    }
    false
}
impl Review {
    pub fn new(
        p: &Model,
        pointer: Arc<PointerTrack>,
        cuts: Vec<Span>,
        cancel: &Cancel,
    ) -> Result<Self> {
        check(cancel)?;
        let t = &p.timeline;
        let n = cuts.len();
        let mut last = 0.;
        for &(a, b) in &cuts {
            if !(a >= last && b > a && b <= t.duration() + 0.5 / 16_000.) {
                return Err("无效的停顿区间".into());
            }
            last = b;
        }
        let mut actions = vec![false; n];
        let mut protect = |events: &mut dyn Iterator<Item = (f64, usize, usize)>| -> Result<()> {
            let mut i = 0;
            for (time, _, _) in events {
                check(cancel)?;
                while i < n && time >= cuts[i].1 {
                    i += 1;
                }
                if i == n {
                    break;
                }
                if time >= cuts[i].0 {
                    actions[i] = true;
                }
            }
            Ok(())
        };
        if n > 0 {
            protect(&mut t.events(&pointer.clicks, |e| e.time))?;
            protect(&mut t.events(&pointer.taps, |&e| e))?;
            protect(&mut t.events(&pointer.keys, |e| e.time))?;
        }
        let mut review = Self {
            timeline: t.clone(),
            pointer,
            source: p.metadata["Source"].as_str().unwrap_or_default().to_owned(),
            mic: mic(p).map(str::to_owned),
            actions,
            trim: vec![false; n],
            cuts,
            count: 0,
            protected: 0,
            removed: 0.,
        };
        for i in 0..n {
            check(cancel)?;
            review.actions[i] |= held(t, &review.pointer, review.cuts[i]);
            if review.actions[i] {
                review.protected += 1;
            } else {
                review.select(i, true)?;
            }
        }
        Ok(review)
    }
    pub fn matches(&self, p: &Model, pointer: &Arc<PointerTrack>) -> bool {
        std::ptr::eq(self.timeline.clips(), p.timeline.clips())
            && Arc::ptr_eq(&self.pointer, pointer)
            && p.metadata["Source"] == self.source
            && mic(p) == self.mic.as_deref()
    }
    pub fn cuts(&self) -> &[Span] {
        &self.cuts
    }
    pub fn actions(&self) -> &[bool] {
        &self.actions
    }
    pub fn trims(&self) -> &[bool] {
        &self.trim
    }
    pub fn count(&self) -> usize {
        self.count
    }
    pub fn protected(&self) -> usize {
        self.protected
    }
    pub fn removed(&self) -> f64 {
        self.removed
    }
    pub fn select(&mut self, i: usize, remove: bool) -> Result<()> {
        if i >= self.cuts.len() {
            return Err("停顿编号越界".into());
        }
        if self.trim[i] != remove {
            self.trim[i] = remove;
            let sign = if remove { 1 } else { -1 };
            self.count = self.count.saturating_add_signed(sign);
            if self.actions[i] {
                self.protected = self.protected.saturating_add_signed(-sign);
            }
            self.removed += sign as f64 * (self.cuts[i].1 - self.cuts[i].0);
        }
        Ok(())
    }
    pub fn chosen(&self) -> Vec<Span> {
        self.including(None)
    }
    fn including(&self, index: Option<usize>) -> Vec<Span> {
        self.cuts
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| (self.trim[i] || Some(i) == index).then_some(v))
            .collect()
    }
    pub fn listen(
        &self,
        p: &Model,
        pointer: &Arc<PointerTrack>,
        index: Option<usize>,
        after: bool,
    ) -> Result<Audition> {
        if !self.matches(p, pointer) {
            return Err("停顿计划已过期".into());
        }
        let (start, end) = match index {
            None => (0., p.timeline.duration()),
            Some(i) => *self.cuts.get(i).ok_or("停顿编号越界")?,
        };
        const CONTEXT: f64 = 1.25;
        if !after {
            return Ok(Audition {
                model: p.clone(),
                start: (start - CONTEXT).max(0.),
                end: (end + CONTEXT).min(p.timeline.duration()),
                joins: vec![],
            });
        }
        let cuts = self.including(index);
        let (model, join) = p.remove_ranges(&cuts, start)?;
        let mut removed = 0.;
        let joins = cuts
            .iter()
            .map(|&(a, b)| {
                let at = a - removed;
                removed += b - a;
                (at, removed)
            })
            .collect();
        let end = if index.is_none() {
            model.timeline.duration()
        } else {
            (join + CONTEXT).min(model.timeline.duration())
        };
        Ok(Audition {
            model,
            start: (join - CONTEXT).max(0.),
            end,
            joins,
        })
    }
    pub fn apply(
        &self,
        h: &mut History<Model>,
        pointer: &Arc<PointerTrack>,
        head: f64,
    ) -> Result<f64> {
        if !self.matches(h.current(), pointer) {
            return Err("停顿计划已过期".into());
        }
        if self.count == 0 {
            return Ok(head);
        }
        let (result, new_head) = h.current().remove_ranges(&self.chosen(), head)?;
        h.commit(result, None, Duration::ZERO);
        Ok(new_head)
    }
}
pub struct Audition {
    pub model: Model,
    pub start: f64,
    pub end: f64,
    joins: Vec<Span>,
}
impl Audition {
    pub fn original_time(&self, position: f64) -> f64 {
        let n = self.joins.partition_point(|&(at, _)| position >= at - 1e-9);
        if n > 0 {
            position + self.joins[n - 1].1
        } else {
            position
        }
    }
}
