//! Sample-exact speech chunks and ordered decoder callbacks. The native
//! adapter must drain callbacks before returning from each span.
use super::{Cancel, RATE, Result, check, seconds, wave::Wave};
use mio_captions::{Caption, segment};
use mio_core::{history::History, model::Model};
use mio_pointer::PointerTrack;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const STEP: usize = RATE / 10;
pub const MAX_CHUNK: usize = RATE * 240;
pub fn quiet_boundary(input: &[f32]) -> usize {
    let count = input.len();
    let mut best = count;
    let mut lowest = f64::MAX;
    for win in (1..=50.min(count / STEP)).map(|i| count - i * STEP) {
        let energy: f64 = input[win..win + STEP].iter().map(|x| (x * x) as f64).sum();
        if energy < lowest {
            lowest = energy;
            best = win + STEP / 2;
        }
    }
    best
}
pub fn audible_spans(samples: &[f32]) -> Vec<(usize, usize)> {
    let mut start = None;
    let mut end = 0;
    let mut spans = Vec::new();
    for (k, block) in samples.chunks(STEP).enumerate() {
        let i = k * STEP;
        if block.iter().any(|x| x.abs() > 0.001) {
            start.get_or_insert(i.saturating_sub(3 * STEP));
            end = samples.len().min(i + 4 * STEP);
        } else if i >= end + 2 * RATE
            && let Some(a) = start.take()
        {
            spans.push((a, end - a));
        }
    }
    if let Some(a) = start {
        spans.push((a, end - a));
    }
    spans
}
#[derive(Debug)]
pub struct Options {
    pub language: &'static str,
    pub threads: usize,
    pub token_timestamps: bool,
    pub max_length: usize,
    pub split_on_word: bool,
    pub beam_size: usize,
}
impl Options {
    pub fn new(language: &str) -> Result<Self> {
        let language = match language {
            "auto" => "auto",
            "zh" => "zh",
            "en" => "en",
            _ => return Err("识别语言无效".into()),
        };
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        Ok(Self {
            language,
            threads: (cores / 2).clamp(1, 6),
            token_timestamps: true,
            max_length: 48,
            split_on_word: true,
            beam_size: 4,
        })
    }
}
#[derive(Clone)]
pub struct Token {
    pub text: String,
    pub start: i64,
    pub end: i64,
}
pub enum Event {
    Percent(i32),
    Segment {
        text: String,
        start: f64,
        end: f64,
        tokens: Vec<Token>,
    },
}
pub trait Recognizer {
    fn process(
        &mut self,
        samples: &[f32],
        options: &Options,
        cancel: &Cancel,
        emit: &mut dyn FnMut(Event) -> Result<()>,
    ) -> Result<()>;
}
struct Progress<'a> {
    total: f64,
    last: f64,
    cancel: &'a Cancel,
    report: &'a mut dyn FnMut(f64),
}
impl Progress<'_> {
    fn advance(&mut self, n: f64) -> Result<()> {
        check(self.cancel)?;
        if n > self.last && n < self.total {
            self.last = n;
            (self.report)(n / self.total);
        }
        check(self.cancel)
    }
}
pub fn transcribe(
    path: &Path,
    language: &str,
    decoder: &mut impl Recognizer,
    cancel: &Cancel,
    mut progress: impl FnMut(f64),
) -> Result<Vec<Caption>> {
    check(cancel)?;
    let mut wave = Wave::open(path)?;
    let options = Options::new(language)?;
    let total = wave.total;
    progress(0.);
    check(cancel)?;
    let mut position = Progress {
        total: total as f64,
        last: 0.,
        cancel,
        report: &mut progress,
    };
    let mut out = Vec::new();
    let mut buffer = vec![0f32; total.min(MAX_CHUNK as u64) as usize];
    let mut offset = 0u64;
    while offset < total {
        check(cancel)?;
        let mut count = (total - offset).min(buffer.len() as u64) as usize;
        wave.read(offset, &mut buffer[..count])?;
        if offset + (count as u64) < total {
            count = quiet_boundary(&buffer[..count]);
        }
        for (from, length) in audible_spans(&buffer[..count]) {
            let base = offset + from as u64;
            let origin = seconds(base);
            position.advance(base as f64)?;
            decoder.process(
                &buffer[from..from + length],
                &options,
                cancel,
                &mut |event| {
                    check(cancel)?;
                    let decoded = match event {
                        Event::Percent(percent) => length as f64 * (percent as f64 / 100.),
                        Event::Segment {
                            text,
                            start,
                            end,
                            tokens,
                        } => {
                            if !start.is_finite() || !end.is_finite() {
                                return Err("识别时间无效".into());
                            }
                            let mut recognized = end * RATE as f64;
                            let mut words = Vec::with_capacity(tokens.len());
                            for t in tokens {
                                let time = if t.start < 0 || t.end < t.start {
                                    f64::NAN
                                } else {
                                    let frame = t.end as f64 * (RATE as f64 / 100.);
                                    if frame < length as f64
                                        && (recognized >= length as f64 || frame > recognized)
                                    {
                                        recognized = frame;
                                    }
                                    origin + t.start as f64 / 100.
                                };
                                words.push((t.text, time));
                            }
                            out.extend(segment(
                                &text,
                                origin + start,
                                origin + end.min(seconds(length as u64)),
                                &words,
                            ));
                            recognized
                        }
                    };
                    if decoded > 0. && decoded < length as f64 {
                        position.advance(base as f64 + decoded)?;
                    }
                    Ok(())
                },
            )?;
            position.advance((base + length as u64) as f64)?;
        }
        offset += count as u64;
        position.advance(offset as f64)?;
    }
    check(cancel)?;
    progress(1.);
    check(cancel)?;
    Ok(out)
}
struct TempWave(PathBuf);
impl Drop for TempWave {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub fn mixed(
    p: &Model,
    pointer: &PointerTrack,
    dir: &Path,
    language: &str,
    decoder: &mut impl Recognizer,
    cancel: &Cancel,
    mut progress: impl FnMut(f64),
) -> Result<Vec<Caption>> {
    Options::new(language)?;
    let tmp =
        TempWave(std::env::temp_dir().join(format!("mio-speech-{}.wav", uuid::Uuid::new_v4())));
    mio_export::mix_wave(p, pointer, dir, &tmp.0, None, cancel, |v| {
        check(cancel)?;
        progress(0.15 * v);
        check(cancel)
    })?;
    check(cancel)?;
    transcribe(&tmp.0, language, decoder, cancel, |v| {
        progress(0.15 + v * 0.85)
    })
}
/// Commit only against the exact unmodified snapshot. Return the first cue
/// position for the editor's reveal command.
pub fn commit(
    history: &mut History<Model>,
    snapshot: &Arc<Model>,
    cues: &[Caption],
    cancel: &Cancel,
) -> Result<Option<f64>> {
    check(cancel)?;
    if !Arc::ptr_eq(history.current(), snapshot) {
        return Err("识别结果已过期".into());
    }
    let Some(first) = cues.first() else {
        return Ok(None);
    };
    let mut doc = snapshot.to_document();
    doc["Captions"] = serde_json::to_value(cues).map_err(|e| e.to_string())?;
    let mut next = (**snapshot).clone();
    next.visual[1] = Model::parse(doc)?.visual[1].clone();
    check(cancel)?;
    history.commit(next, None, Duration::ZERO);
    Ok(Some(first.start))
}
