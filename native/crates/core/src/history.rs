use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

/// Each history owns its remembered clock. Pass monotonic elapsed time, never wall time.
pub struct History<T> {
    states: VecDeque<Arc<T>>,
    index: usize,
    merging: Option<String>,
    changed: Duration,
}
impl<T: PartialEq> History<T> {
    pub fn new(initial: T) -> Self {
        Self {
            states: VecDeque::from([Arc::new(initial)]),
            index: 0,
            merging: None,
            changed: Duration::ZERO,
        }
    }
    pub fn current(&self) -> &Arc<T> {
        &self.states[self.index]
    }
    pub fn can_undo(&self) -> bool {
        self.index > 0
    }
    pub fn can_redo(&self) -> bool {
        self.index + 1 < self.states.len()
    }
    pub fn commit(&mut self, value: T, group: Option<&str>, now: Duration) -> bool {
        if &value == self.current().as_ref() {
            return false;
        }
        self.states.truncate(self.index + 1);
        if self.index > 0
            && group.is_some()
            && self.merging.as_deref() == group
            && now
                .checked_sub(self.changed)
                .is_some_and(|d| d < Duration::from_millis(650))
        {
            self.states[self.index] = Arc::new(value);
        } else {
            self.states.push_back(Arc::new(value));
            if self.states.len() > 101 {
                self.states.pop_front();
            } else {
                self.index += 1;
            }
        }
        self.merging = group.map(str::to_owned);
        self.changed = now;
        true
    }
    pub fn undo(&mut self) {
        if self.can_undo() {
            self.index -= 1
        }
        self.merging = None;
    }
    pub fn redo(&mut self) {
        if self.can_redo() {
            self.index += 1
        }
        self.merging = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries_branches_and_limit() {
        let mut h = History::new(0);
        let t = Duration::from_millis;
        assert!(!h.commit(0, None, t(0)));
        h.commit(1, Some("x"), t(0));
        let old = h.current().clone();
        h.commit(2, Some("x"), t(649));
        h.commit(3, Some("x"), t(1299));
        assert_eq!(*old, 1);
        h.undo();
        assert_eq!(**h.current(), 2);
        h.undo();
        assert_eq!(**h.current(), 0);
        h.redo();
        h.commit(4, Some("x"), t(1300));
        assert!(!h.can_redo());
        h.undo();
        assert_eq!(**h.current(), 2);
        for n in 10..220 {
            h.commit(n, None, t(2000));
        }
        for _ in 0..110 {
            h.undo();
        }
        assert_eq!(**h.current(), 119);
        assert!(!h.can_undo());
        for _ in 0..110 {
            h.redo();
        }
        assert_eq!(**h.current(), 219);
        assert!(!h.can_redo());
    }
}
