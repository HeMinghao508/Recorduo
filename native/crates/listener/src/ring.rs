use super::{BLOCK, CAPACITY, DEVICE_BUFFERS, Result, Stereo};
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex},
};

struct Block {
    samples: Box<[Stereo]>,
    length: usize,
    peak: f32,
}
struct State {
    free: Vec<Block>,
    filled: VecDeque<Block>,
    terminal: Option<Result<()>>,
    stopped: bool,
}

pub(super) struct Ring {
    state: Mutex<State>,
    changed: Condvar,
}
impl Ring {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State {
                free: (0..CAPACITY)
                    .map(|_| Block {
                        samples: vec![[0.; 2]; BLOCK].into_boxed_slice(),
                        length: 0,
                        peak: 0.,
                    })
                    .collect(),
                filled: VecDeque::with_capacity(CAPACITY),
                terminal: None,
                stopped: false,
            }),
            changed: Condvar::new(),
        }
    }
    /// The lock is never held across decoding, channel conversion, or a device call.
    pub fn produce(
        &self,
        mut next: impl FnMut(&mut [Stereo]) -> Result<(usize, f32)>,
    ) -> Result<()> {
        loop {
            let mut block = {
                let state = self.state.lock().unwrap();
                let mut state = self
                    .changed
                    .wait_while(state, |s| s.free.is_empty() && !s.stopped)
                    .unwrap();
                if state.stopped {
                    return Ok(());
                }
                state.free.pop().unwrap()
            };
            let (length, peak) = next(&mut block.samples)?;
            if length == 0 {
                return Ok(());
            }
            if length > BLOCK {
                return Err("音频块超限".into());
            }
            block.length = length;
            block.peak = peak;
            let mut state = self.state.lock().unwrap();
            if state.stopped {
                return Ok(());
            }
            state.filled.push_back(block);
            self.changed.notify_all();
        }
    }
    pub fn finish(&self, status: Result<()>) {
        self.state.lock().unwrap().terminal = Some(status);
        self.changed.notify_all();
    }
    pub fn prime(&self) -> Result<bool> {
        let state = self.state.lock().unwrap();
        let state = self
            .changed
            .wait_while(state, |s| {
                s.filled.len() < DEVICE_BUFFERS && !s.stopped && s.terminal.is_none()
            })
            .unwrap();
        if state.stopped {
            return Ok(false);
        }
        if state.filled.is_empty() {
            if let Some(Err(e)) = &state.terminal {
                return Err(e.clone());
            }
            return Ok(false);
        }
        Ok(true)
    }
    pub fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        state.filled.clear();
        self.changed.notify_all();
    }
    fn take(&self) -> Result<Option<Block>> {
        let state = self.state.lock().unwrap();
        let mut state = self
            .changed
            .wait_while(state, |s| {
                s.filled.is_empty() && s.terminal.is_none() && !s.stopped
            })
            .unwrap();
        if state.stopped {
            return Ok(None);
        }
        if let Some(data) = state.filled.pop_front() {
            return Ok(Some(data));
        }
        if let Some(Err(e)) = &state.terminal {
            return Err(e.clone());
        }
        Ok(None)
    }
    fn recycle(&self, item: Block) {
        self.state.lock().unwrap().free.push(item);
        self.changed.notify_all();
    }
}

pub(super) struct Reader<'a> {
    ring: &'a Ring,
    buffer: Option<Block>,
    offset: usize,
    peak: f32,
}
impl<'a> Reader<'a> {
    pub fn new(ring: &'a Ring) -> Self {
        Self {
            ring,
            buffer: None,
            offset: 0,
            peak: 0.,
        }
    }
    pub fn peak(&self) -> f32 {
        self.peak
    }
    pub fn read(&mut self, output: &mut [Stereo]) -> Result<usize> {
        let mut copied = 0;
        while copied < output.len() {
            if self.ring.state.lock().unwrap().stopped {
                self.buffer = None;
                return Ok(0);
            }
            if self.buffer.is_none() {
                let Some(b) = self.ring.take()? else {
                    break;
                };
                self.peak = b.peak;
                self.offset = 0;
                self.buffer = Some(b);
            }
            let block = self.buffer.as_ref().unwrap();
            let n = (block.length - self.offset).min(output.len() - copied);
            output[copied..copied + n]
                .copy_from_slice(&block.samples[self.offset..self.offset + n]);
            copied += n;
            self.offset += n;
            if self.offset == block.length {
                self.ring.recycle(self.buffer.take().unwrap());
            }
        }
        Ok(if self.ring.state.lock().unwrap().stopped {
            0
        } else {
            copied
        })
    }
}
