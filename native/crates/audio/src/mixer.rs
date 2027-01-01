use super::{
    ActionTrack, AudioRuntime, Cancel, Ducking, Envelope, RATE, Sounds, Stereo, VoiceProcessor,
    decoder::Decoder, frame,
};
use mio_core::{
    clock::{Clip, Timeline},
    model::Model,
};
use mio_pointer::PointerTrack;
use serde::Deserialize;
use std::{collections::VecDeque, path::PathBuf, sync::Arc};

pub struct SourceSegment {
    pub start: f64,
    pub end: f64,
    pub clip: Clip,
}

pub fn source_segments(timeline: &Timeline) -> Vec<SourceSegment> {
    let clips = timeline.clips();
    let mut index = 0;
    let mut segments = Vec::new();
    while index < clips.len() {
        let start = timeline.start_of(index as isize);
        let mut clip = clips[index];
        index += 1;
        while let Some(next) = clips.get(index)
            && next.input == clip.out
            && next.speed == clip.speed
        {
            clip.out = next.out;
            index += 1;
        }
        segments.push(SourceSegment {
            start,
            end: timeline.start_of(index as isize),
            clip,
        });
    }
    segments
}
fn unity() -> f64 {
    1.
}
fn strength() -> f32 {
    0.7
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Voice {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "strength")]
    strength: f32,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Mic {
    path: PathBuf,
    #[serde(default = "unity")]
    volume: f64,
    #[serde(default)]
    muted: bool,
    voice: Option<Voice>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Audio {
    source: PathBuf,
    #[serde(default = "unity")]
    volume: f64,
    #[serde(default)]
    has_audio: bool,
    #[serde(default)]
    source_muted: bool,
    microphone: Option<Mic>,
    ducking: Option<Ducking>,
    #[serde(default)]
    sounds: Sounds,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Music {
    path: PathBuf,
    #[serde(rename = "In")]
    input: f64,
    out: f64,
    #[serde(default = "unity")]
    speed: f64,
    #[serde(default = "unity")]
    volume: f64,
}

struct Segment {
    path: Arc<PathBuf>,
    start: f64,
    clip: Clip,
    gain: f64,
    voice: Option<f32>,
    music: bool,
}
impl Segment {
    fn end(&self) -> i64 {
        frame(self.start + self.clip.duration())
    }
}
struct Input {
    segment: Segment,
    decoder: Decoder,
    voice: Option<VoiceProcessor>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MixMode {
    Playback,
    Export,
    Speech,
}

pub struct Mixer {
    runtime: AudioRuntime,
    cancel: Cancel,
    pending: VecDeque<Segment>,
    active: Vec<Input>,
    actions: ActionTrack,
    envelope: Option<Envelope>,
    end: i64,
    position: i64,
    scratch: Vec<Stereo>,
    peak: f32,
    playback: bool,
}
impl Mixer {
    /// Paths in the immutable model must already be resolved against the project directory.
    pub fn new(
        runtime: &AudioRuntime,
        model: &Model,
        pointer: &PointerTrack,
        start: f64,
        mode: MixMode,
        cancel: Cancel,
    ) -> Result<Self, String> {
        cancel.check()?;
        if !start.is_finite() {
            return Err("无效的起点".into());
        }
        let position = frame(start.max(0.));
        let end = frame(model.timeline.duration());
        let audio = Audio::deserialize(model.metadata.as_ref()).map_err(|e| e.to_string())?;
        if let Some(m) = &audio.microphone
            && (m.path.as_os_str().is_empty()
                || !(0.0..=4.).contains(&m.volume)
                || m.voice
                    .as_ref()
                    .is_some_and(|v| !(0.0..=1.).contains(&v.strength)))
        {
            return Err("麦克风参数无效".into());
        }
        let source = Arc::new(audio.source);
        let mic = audio.microphone.as_ref().map(|m| Arc::new(m.path.clone()));
        let gain = if audio.has_audio && !audio.source_muted {
            audio.volume
        } else {
            0.
        };
        let mic_gain = audio
            .microphone
            .as_ref()
            .map(|m| if m.muted { 0. } else { m.volume });
        let strength = audio
            .microphone
            .as_ref()
            .and_then(|m| m.voice.as_ref())
            .filter(|v| v.enabled && v.strength > 0.)
            .map(|v| v.strength);
        let mut pending = vec![];
        for SourceSegment { start, clip, .. } in source_segments(&model.timeline) {
            if gain > 0. {
                pending.push(Segment {
                    path: source.clone(),
                    start,
                    clip,
                    gain,
                    voice: None,
                    music: false,
                });
            }
            if let (Some(path), Some(g)) = (&mic, mic_gain)
                && g > 0.
            {
                pending.push(Segment {
                    path: path.clone(),
                    start,
                    clip,
                    gain: g,
                    voice: strength,
                    music: false,
                });
            }
        }
        for cue in model.music.iter() {
            let item = Music::deserialize(cue.detail.as_ref()).map_err(|e| e.to_string())?;
            pending.push(Segment {
                path: Arc::new(item.path),
                start: cue.start,
                clip: Clip {
                    input: item.input,
                    out: item.out,
                    speed: item.speed,
                },
                gain: item.volume,
                voice: None,
                music: true,
            });
        }
        pending.retain(|s| s.gain > 0. && s.end() > position && frame(s.start) < end);
        pending.sort_by(|a, b| a.start.total_cmp(&b.start));
        let actions = if mode == MixMode::Speech {
            ActionTrack::default()
        } else {
            ActionTrack::new(&model.timeline, pointer, &audio.sounds, position)?
        };
        let envelope = match audio.ducking {
            Some(d) => d.envelope(
                &model.timeline,
                model.source_duration,
                gain,
                mic_gain,
                !model.music.is_empty(),
            )?,
            None => None,
        };
        Ok(Self {
            runtime: runtime.clone(),
            cancel,
            pending: pending.into(),
            active: vec![],
            actions,
            envelope,
            end,
            position,
            scratch: vec![[0.; 2]; 8192],
            peak: 0.,
            playback: mode == MixMode::Playback,
        })
    }
    pub fn has_audio(&self) -> bool {
        !self.pending.is_empty() || !self.active.is_empty() || self.actions.has_audio()
    }
    pub fn peak(&self) -> f32 {
        self.peak
    }
    pub fn position(&self) -> f64 {
        self.position as f64 / RATE as f64
    }
    pub fn active_inputs(&self) -> usize {
        self.active.len()
    }
    fn start(&mut self) -> Result<(), String> {
        if self.active.len() >= 16 {
            return Err("同时解码的音轨超过 16 条".into());
        }
        let segment = self.pending.pop_front().unwrap();
        let mut voice = segment.voice.map(VoiceProcessor::new).transpose()?;
        let elapsed = (self.position - frame(segment.start)).max(0);
        let mut warm = if voice.is_some() && segment.clip.speed == 1. {
            elapsed.min(RATE / 3)
        } else {
            0
        };
        let source =
            segment.clip.input + (elapsed - warm) as f64 / RATE as f64 * segment.clip.speed;
        let mut decoder = self.runtime.decoder(
            &segment.path,
            source,
            segment.clip.out - source,
            segment.clip.speed,
            voice.is_none().then_some(segment.gain),
            &self.cancel,
        )?;
        if let Some(v) = &mut voice {
            while warm > 0 {
                let n = (warm as usize).min(self.scratch.len());
                if decoder.read(&mut self.scratch[..n], &self.cancel)? < n {
                    break;
                }
                v.process(&mut self.scratch[..n]);
                warm -= n as i64;
            }
        }
        self.active.push(Input {
            segment,
            decoder,
            voice,
        });
        Ok(())
    }
    fn block(&mut self, out: &mut [Stereo], until: i64) -> Result<(), String> {
        for i in (0..self.active.len()).rev() {
            let Input {
                segment,
                decoder,
                voice,
            } = &mut self.active[i];
            let start = self.position.max(frame(segment.start));
            if start >= until {
                continue;
            }
            let end = until.min(segment.end());
            let size = (end - start).max(0) as usize;
            let n = decoder.read(&mut self.scratch[..size], &self.cancel)?;
            let data = &mut self.scratch[..n];
            if segment.music
                && let Some(d) = &self.envelope
            {
                d.apply(data, start);
            }
            let gain = if let Some(v) = voice {
                v.process(data);
                segment.gain as f32
            } else {
                1.
            };
            for (dest, src) in out[(start - self.position) as usize..].iter_mut().zip(data) {
                dest[0] += src[0] * gain;
                dest[1] += src[1] * gain;
            }
            if end >= segment.end() || n < size {
                self.active.remove(i);
            }
        }
        Ok(())
    }
    /// Returns whole frames. The caller retains ownership of the unwritten tail.
    pub fn read(&mut self, output: &mut [Stereo]) -> Result<usize, String> {
        self.cancel.check()?;
        let n = output.len().min((self.end - self.position).max(0) as usize);
        if n == 0 {
            return Ok(0);
        }
        let output = &mut output[..n];
        output.fill([0.; 2]);
        let origin = self.position;
        let until = origin + n as i64;
        while self.position < until {
            while self
                .pending
                .front()
                .is_some_and(|next| frame(next.start) <= self.position)
            {
                self.start()?;
            }
            let stop = until
                .min(self.position + self.scratch.len() as i64)
                .min(self.pending.front().map_or(until, |s| frame(s.start)));
            self.block(&mut output[(self.position - origin) as usize..], stop)?;
            self.position = stop;
        }
        if self.playback
            && self
                .active
                .last()
                .is_none_or(|s| frame(s.segment.start) < until)
            && let Some(next) = self.pending.front()
            && frame(next.start) - until <= RATE / 4
        {
            let start = next.start;
            for _ in 0..2 {
                if self.active.len() < 16 && self.pending.front().is_some_and(|s| s.start == start)
                {
                    self.start()?;
                } else {
                    break;
                }
            }
        }
        self.actions.mix(output, origin);
        self.peak = 0.;
        for v in output.iter_mut().flatten() {
            *v = v.clamp(-1., 1.);
            self.peak = self.peak.max(v.abs());
        }
        self.cancel.check()?;
        Ok(n)
    }
}
