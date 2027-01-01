use super::RATE;
use std::{
    collections::VecDeque,
    io::{self, Write},
};

pub fn qpc_frame(ticks: i64) -> i64 {
    (ticks as f64 * RATE as f64 / 10_000_000.).round_ties_even() as i64
}

/// Timestamp repair for a borrowed WASAPI packet. The caller owns device access.
pub fn packet_start(qpc: i64, now: i64, next: i64, count: usize, timestamp_error: bool) -> i64 {
    let first = qpc_frame(qpc);
    let len = count as i64;
    if timestamp_error || first < now - RATE || first + len > now {
        let estimate = now - len;
        if next > 0 && next.abs_diff(estimate) < (RATE / 20) as u64 {
            next.min(estimate)
        } else {
            estimate
        }
    } else {
        first
    }
}

/// Feed the worker's chronological transport acknowledgements before the
/// packet crossing them. Only the consumer can write to the FLAC input.
#[derive(Default)]
pub struct MicrophoneTimeline {
    changes: VecDeque<(i64, bool)>,
    opened: i64,
    completed: i64,
    written: i64,
    // Active-time end of the newest packet. A soft clock correction may
    // overrun this point by at most 5 ms. Keep only that excess reversible.
    through: i64,
    pending: Vec<i16>,
    active: bool,
}

impl MicrophoneTimeline {
    pub fn transition(&mut self, at: i64, running: bool) -> io::Result<()> {
        if self.changes.len() >= 1024 || at < self.changes.back().map_or(self.opened, |e| e.0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid microphone transition",
            ));
        }
        self.changes.push_back((at, running));
        Ok(())
    }
    pub fn written(&self) -> i64 {
        self.written
    }
    pub fn write(&mut self, to: &mut impl Write, first: i64, packet: &[i16]) -> io::Result<()> {
        self.write_packet(to, first, packet, false)
    }
    pub fn write_packet(
        &mut self,
        to: &mut impl Write,
        first: i64,
        packet: &[i16],
        discontinuity: bool,
    ) -> io::Result<()> {
        let end = first
            .checked_add(packet.len() as i64)
            .ok_or(io::ErrorKind::InvalidInput)?;
        while let Some(&(at, running)) = self.changes.front().filter(|c| c.0 <= end) {
            self.changes.pop_front();
            if self.active {
                self.window(to, first, packet, at, discontinuity)?;
                self.completed += at - self.opened;
                self.settle(to, self.completed)?;
            }
            self.active = running;
            self.opened = at;
        }
        if self.active {
            self.window(to, first, packet, end, discontinuity)?;
        }
        Ok(())
    }
    /// Preserve a partial recording when the endpoint disappears.
    pub fn finish_packet(&mut self, to: &mut impl Write) -> io::Result<()> {
        self.settle(to, self.through)
    }
    fn settle(&mut self, to: &mut impl Write, boundary: i64) -> io::Result<()> {
        self.release(to, boundary)?;
        self.pending.clear();
        self.through = boundary;
        self.pad(to, boundary)
    }
    fn window(
        &mut self,
        to: &mut impl Write,
        first: i64,
        packet: &[i16],
        end: i64,
        discontinuity: bool,
    ) -> io::Result<()> {
        let start = first.max(self.opened);
        if start >= end {
            return Ok(());
        }
        let target = self.completed + (start - self.opened);
        let mut data = &packet[(start - first) as usize..(end - first) as usize];
        let limit = target + data.len() as i64;
        if limit <= self.through {
            return Ok(());
        }
        let gap = target - self.written - self.pending.len() as i64;
        let hard = discontinuity || gap.abs() > RATE / 200 || self.written == self.completed;
        if hard {
            // A true packet loss or replay has a known position. Never move
            // the missing samples to the end of the recording.
            self.settle(to, self.through)?;
            self.pad(to, target)?;
            data = &data[((self.written - target) as usize).min(data.len())..];
        } else {
            self.release(to, limit)?;
        }
        self.through = limit;
        if !hard && gap.abs() > RATE / 1000 && data.len() > 1 {
            let i = data
                .iter()
                .enumerate()
                .min_by_key(|(_, x)| x.unsigned_abs())
                .unwrap()
                .0;
            self.output(to, &data[..i + usize::from(gap > 0)])?;
            data = &data[i + usize::from(gap < 0)..];
        }
        self.output(to, data)
    }
    fn release(&mut self, to: &mut impl Write, limit: i64) -> io::Result<()> {
        let n = self.pending.len().min((limit - self.written).max(0) as usize);
        if n != 0 {
            Self::send(to, &self.pending[..n])?;
            self.written += n as i64;
            self.pending.drain(..n);
        }
        Ok(())
    }
    fn output(&mut self, to: &mut impl Write, data: &[i16]) -> io::Result<()> {
        let n = data.len().min((self.through - self.written) as usize);
        Self::send(to, &data[..n])?;
        self.written += n as i64;
        self.pending.extend_from_slice(&data[n..]);
        debug_assert!(self.pending.len() <= (RATE / 200) as usize);
        Ok(())
    }
    fn send(to: &mut impl Write, data: &[i16]) -> io::Result<()> {
        let mut buffer = [0u8; 8192];
        for block in data.chunks(4096) {
            for (pair, x) in buffer.chunks_exact_mut(2).zip(block) {
                pair.copy_from_slice(&x.to_le_bytes());
            }
            to.write_all(&buffer[..block.len() * 2])?;
        }
        Ok(())
    }
    fn pad(&mut self, to: &mut impl Write, until: i64) -> io::Result<()> {
        const SILENCE: [u8; 8192] = [0; 8192];
        while self.written < until {
            let n = (until - self.written).min(4096);
            to.write_all(&SILENCE[..2 * n as usize])?;
            self.written += n;
        }
        Ok(())
    }
}
