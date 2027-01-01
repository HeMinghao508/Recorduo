//! Stateful Silero framing, thresholding, source regions and edited pauses.
use super::{Cancel, Result, Span, check, sample, seconds};
use mio_core::preferences::Preferences;
pub const FRAME: usize = 512;
pub const CONTEXT: usize = 64;

pub trait Detector {
    /// input [1,576], state and next [2,1,128], sr scalar 16000, output [1,1].
    fn evaluate(
        &mut self,
        input: &[f32; CONTEXT + FRAME],
        state: &[f32; 256],
        next: &mut [f32; 256],
    ) -> Result<f32>;
}

#[derive(Default)]
pub struct Activity {
    offset: u64,
    start: u64,
    tentative: u64,
    run: u64,
    active: bool,
    speech: bool,
}
impl Activity {
    /// One transition may end at most one interval. All indices are absolute.
    pub fn add(&mut self, probability: f32, count: usize) -> Result<Option<(u64, u64)>> {
        if !(0.0..=1.).contains(&probability) || !(1..=FRAME).contains(&count) {
            return Err("无效的人声概率或分块长度".into());
        }
        let voice = probability >= if self.active { 0.35 } else { 0.5 };
        let mut segment = None;
        if voice {
            if !self.active {
                self.start = self
                    .tentative
                    .max(self.offset.saturating_sub((2 * FRAME) as u64));
            }
            self.run += count as u64;
            self.speech |= self.run >= (FRAME * 3) as u64;
        } else {
            if self.active {
                segment = Some((self.start, self.offset));
            }
            self.run = 0;
            if self.active || probability < 0.2 {
                self.tentative = self.offset + count as u64;
            }
        }
        self.active = voice;
        self.offset += count as u64;
        Ok(segment)
    }
    pub fn end(&self) -> Option<(u64, u64)> {
        self.active.then_some((self.start, self.offset))
    }
    pub fn offset(&self) -> u64 {
        self.offset
    }
    pub fn has_speech(&self) -> bool {
        self.speech
    }
}
#[derive(Default)]
pub struct Regions {
    activity: Activity,
    regions: Vec<Span>,
}
impl Regions {
    fn push(&mut self, (first, last): (u64, u64)) -> Result<()> {
        if self.regions.len() >= 200_000 {
            return Err("人声区域过多".into());
        }
        self.regions.push((seconds(first), seconds(last)));
        Ok(())
    }
    pub fn add(&mut self, p: f32, n: usize) -> Result<()> {
        if let Some(span) = self.activity.add(p, n)? {
            self.push(span)?;
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<Vec<Span>> {
        if let Some(span) = self.activity.end() {
            self.push(span)?;
        }
        Ok(if self.activity.has_speech() {
            self.regions
        } else {
            vec![]
        })
    }
}
#[derive(Debug, PartialEq)]
pub struct PauseResult {
    pub has_speech: bool,
    pub cuts: Vec<Span>,
}
pub struct Pauses {
    minimum: u64,
    keep: u64,
    activity: Activity,
    last: u64,
    cuts: Vec<Span>,
}
impl Pauses {
    pub fn new(minimum: f64, keep: f64) -> Result<Self> {
        if !(0.30..=3.).contains(&minimum)
            || !(0.12..=0.6).contains(&keep)
            || keep > Preferences::gap_limit(minimum)
        {
            return Err("停顿或保留间隔超出范围".into());
        }
        Ok(Self {
            minimum: sample(minimum)?,
            keep: sample(keep)?,
            activity: Activity::default(),
            last: 0,
            cuts: vec![],
        })
    }
    fn voiced(&mut self, (a, b): (u64, u64)) {
        if a - self.last >= self.minimum {
            let left = if self.last == 0 { 0 } else { self.keep / 2 };
            self.cuts
                .push((seconds(self.last + left), seconds(a - (self.keep - left))));
        }
        self.last = b;
    }
    pub fn add(&mut self, p: f32, n: usize) -> Result<()> {
        if let Some(span) = self.activity.add(p, n)? {
            self.voiced(span);
        }
        Ok(())
    }
    pub fn finish(mut self) -> PauseResult {
        if let Some(span) = self.activity.end() {
            self.voiced(span);
        }
        if !self.activity.has_speech() {
            return PauseResult {
                has_speech: false,
                cuts: vec![],
            };
        }
        if self.activity.offset() - self.last >= self.minimum {
            self.cuts.push((
                seconds(self.last + self.keep),
                seconds(self.activity.offset()),
            ));
        }
        PauseResult {
            has_speech: true,
            cuts: self.cuts,
        }
    }
}

/// Streaming input can cross clip and decoder block boundaries. State is
/// advanced only after a valid inference result and successful consumption.
pub struct Analyzer<D, F, P> {
    detector: D,
    consume: F,
    progress: P,
    input: [f32; CONTEXT + FRAME],
    state: [f32; 256],
    next: [f32; 256],
    buffered: usize,
    total: u64,
    processed: u64,
    last: Option<u64>,
    cancel: Cancel,
}
impl<D: Detector, F: FnMut(f32, usize) -> Result<()>, P: FnMut(f64)> Analyzer<D, F, P> {
    pub fn new(detector: D, total: u64, cancel: Cancel, consume: F, progress: P) -> Self {
        Self {
            detector,
            consume,
            progress,
            input: [0.; CONTEXT + FRAME],
            state: [0.; 256],
            next: [0.; 256],
            buffered: 0,
            total,
            processed: 0,
            last: None,
            cancel,
        }
    }
    fn evaluate(&mut self) -> Result<()> {
        check(&self.cancel)?;
        let p = self
            .detector
            .evaluate(&self.input, &self.state, &mut self.next)?;
        check(&self.cancel)?;
        if !(0.0..=1.).contains(&p) {
            return Err("无效的人声概率".into());
        }
        (self.consume)(p, self.buffered)?;
        std::mem::swap(&mut self.state, &mut self.next);
        self.input.copy_within(FRAME.., 0);
        self.processed += self.buffered as u64;
        self.buffered = 0;
        let percent = (self.processed as u128 * 100 / self.total.max(1) as u128) as u64;
        if Some(percent) > self.last {
            self.last = Some(percent);
            (self.progress)(percent as f64 / 100.);
        }
        check(&self.cancel)
    }
    pub fn feed(&mut self, mut block: &[f32]) -> Result<()> {
        check(&self.cancel)?;
        if self.processed + self.buffered as u64 + block.len() as u64 > self.total {
            return Err("语音分析收到多余样点".into());
        }
        while !block.is_empty() {
            let n = block.len().min(FRAME - self.buffered);
            let at = CONTEXT + self.buffered;
            self.input[at..at + n].copy_from_slice(&block[..n]);
            self.buffered += n;
            block = &block[n..];
            if self.buffered == FRAME {
                self.evaluate()?;
            }
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<()> {
        check(&self.cancel)?;
        if self.buffered > 0 {
            self.input[CONTEXT + self.buffered..].fill(0.);
            self.evaluate()?;
        }
        if self.processed != self.total {
            return Err("语音样点不完整".into());
        }
        Ok(())
    }
}
