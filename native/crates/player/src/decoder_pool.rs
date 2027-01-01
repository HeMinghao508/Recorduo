//! A single spare shared by current and speculative readers.
//! The public view stays Arc<Vec<u8>>. A retired allocation can be checked
//! out only after the final external view has gone away, including on another
//! thread. Decoder shutdown releases the pool's reference immediately.
use std::sync::{Arc, Mutex};
#[derive(Default)]
struct State {
    closed: bool,
    spare: Option<Arc<Vec<u8>>>,
}
pub(super) struct Pool {
    bytes: usize,
    state: Mutex<State>,
}
impl Pool {
    pub(super) fn new(bytes: usize) -> Self {
        Self {
            bytes,
            state: Mutex::default(),
        }
    }
    fn eligible(&self) -> bool {
        (4 * 1024 * 1024..=32 * 1024 * 1024).contains(&self.bytes)
    }
    pub(super) fn rent(&self) -> Vec<u8> {
        if self.eligible() {
            let mut state = self.state.lock().unwrap();
            if state
                .spare
                .as_ref()
                .is_some_and(|s| Arc::strong_count(s) == 1)
            {
                let old = state.spare.take().unwrap();
                match Arc::try_unwrap(old) {
                    Ok(pixels) => return pixels,
                    Err(still_exposed) => state.spare = Some(still_exposed),
                }
            }
        }
        vec![0; self.bytes]
    }
    pub(super) fn retire(&self, pixels: Arc<Vec<u8>>) {
        if !self.eligible() || pixels.len() != self.bytes {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if !state.closed
            && state
                .spare
                .as_ref()
                .is_none_or(|s| Arc::strong_count(s) > 1)
        {
            state.spare = Some(pixels);
        }
    }
    pub(super) fn trim(&self) { self.state.lock().unwrap().spare.take(); }
    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.spare = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_spare_return_and_shutdown() {
        for (size, allowed) in [
            (4194303, false),
            (4194304, true),
            (33554432, true),
            (33554433, false),
        ] {
            let p = Pool::new(size);
            let old = Arc::new(p.rent());
            let view = old.clone();
            let address = old.as_ptr();
            p.retire(old);
            assert_eq!(p.state.lock().unwrap().spare.is_some(), allowed);
            let mut second = p.rent();
            second[0] = 88;
            assert_ne!(second.as_ptr(), address);
            assert_eq!(view[0], 0);
            std::thread::spawn(move || drop(view)).join().unwrap();
            if allowed {
                let reused = p.rent();
                assert_eq!(reused.as_ptr(), address);
                p.retire(Arc::new(reused));
                let another = Arc::new(second);
                let weak = Arc::downgrade(&another);
                p.retire(another);
                assert!(weak.upgrade().is_none());
            }
            let last = Arc::new(p.rent());
            let weak = Arc::downgrade(&last);
            p.close();
            p.retire(last);
            assert!(weak.upgrade().is_none() && p.state.lock().unwrap().spare.is_none());
        }
    }
}
