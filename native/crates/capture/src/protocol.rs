//! UTF-8 worker control protocol. Samples never cross these two private pipes.
use super::{
    Result, files,
    source::{Desktop, Source},
};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;
pub const SWITCH: &str = "--capture-session";
pub const CONTROL_LIMIT: usize = 64 * 1024;
pub const MIC_READY: Duration = Duration::from_secs(8);
pub const STARTUP: Duration = Duration::from_secs(20);
pub const TRANSITION: Duration = Duration::from_secs(3);
pub const STOP: Duration = Duration::from_secs(8);
pub const TERMINATION: Duration = Duration::from_secs(3);
pub const EXIT: Duration = Duration::from_secs(2);
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Request {
    pub parent: u32,
    pub path: PathBuf,
    pub display: Option<String>,
    // Region requests leave both legacy targets unset. Missing/invalid crop
    // data must never be interpreted as permission to capture a full display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Source>,
    pub window: isize,
    pub window_owner: u32,
    pub fps: u32,
    pub microphone: Option<String>,
    pub speakers: Option<String>,
    pub take: Uuid,
}
impl Request {
    pub fn new(
        target: &Source,
        output: &Path,
        fps: u32,
        microphone: Option<String>,
        speakers: Option<String>,
    ) -> Result<Self> {
        let mut req = Self {
            parent: std::process::id(),
            path: std::path::absolute(output).map_err(|e| e.to_string())?,
            display: None,
            region: None,
            window: 0,
            window_owner: 0,
            fps,
            microphone,
            speakers,
            take: Uuid::new_v4(),
        };
        match target {
            Source::Display { device, .. } => req.display = Some(device.clone()),
            Source::Region { .. } => req.region = Some(target.clone()),
            Source::Window { handle, owner } => {
                req.window = *handle;
                req.window_owner = *owner;
            }
        }
        req.validate()?;
        Ok(req)
    }
    pub fn validate(&self) -> Result<()> {
        if self.parent == 0 || self.take.is_nil() || !(1..=120).contains(&self.fps) {
            return Err("无效的录制请求".into());
        }
        self.validate_source()?;
        if [
            self.display.as_deref(),
            self.microphone.as_deref(),
            self.speakers.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|s| s.contains('\0') || s.len() > 8192)
        {
            return Err("标识超出录制控制协议".into());
        }
        if self.microphone.is_some()
            && files::stage(&self.path, self.take)
                .try_exists()
                .map_err(|e| e.to_string())?
        {
            return Err("本次麦克风临时文件已存在".into());
        }
        files::validate_output(&self.path, self.microphone.is_some())
    }
    fn validate_source(&self) -> Result<()> {
        let no_window = self.window == 0 && self.window_owner == 0;
        match (self.display.as_deref(), &self.region) {
            (Some(d), None) if !d.trim().is_empty() && no_window => Ok(()),
            (None, Some(Source::Region { device, monitor, screen, rect }))
                if no_window && *monitor != 0 && !device.trim().is_empty()
                    && !device.contains('\0') && device.len() <= 8192
                    && screen.contains_region(*rect) => Ok(()),
            (None, None) if self.window != 0 && self.window_owner != 0
                && self.window_owner != self.parent => Ok(()),
            _ => Err("无效的录制来源".into()),
        }
    }
    pub fn resolve(&self, d: &impl Desktop) -> Result<Source> {
        self.validate_source()?;
        if let Some(region) = &self.region {
            region.checked_bounds(d)?;
            return Ok(region.clone());
        }
        let source = match &self.display {
            Some(name) => {
                let m = d
                    .displays()?
                    .into_iter()
                    .find(|m| &m.name == name)
                    .ok_or("所选显示器已移除")?;
                Source::Display {
                    device: m.name,
                    monitor: m.handle,
                    screen: m.screen,
                }
            }
            None => Source::Window {
                handle: self.window,
                owner: self.window_owner,
            },
        };
        source.checked_bounds(d)?;
        Ok(source)
    }
    pub fn encode(&self) -> Result<String> {
        let line = serde_json::to_string(self).map_err(|e| e.to_string())?;
        if line.len() > CONTROL_LIMIT {
            return Err("录制请求过大".into());
        }
        Ok(line)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Startup,
    Recording,
    Paused,
    Finalizing,
    Done,
    Error,
}
impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::Recording => "recording",
            Self::Paused => "paused",
            Self::Finalizing => "finalizing",
            Self::Done => "done",
            Self::Error => "error",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Pause,
    Resume,
    Stop,
}
impl Command {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            "stop" => Some(Self::Stop),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Stop => "stop",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Stage(Stage),
    MicSaved,
    MicError(String),
    SpeakersError(String),
    Error(String),
}
impl Status {
    pub fn parse(line: &str) -> Result<Option<Self>> {
        let message = |s: &str| serde_json::from_str::<String>(s).map_err(|e| e.to_string());
        Ok(Some(match line {
            "recording" => Self::Stage(Stage::Recording),
            "paused" => Self::Stage(Stage::Paused),
            "finalizing" => Self::Stage(Stage::Finalizing),
            "done" => Self::Stage(Stage::Done),
            "mic-saved" => Self::MicSaved,
            s if s.starts_with("mic-error ") => Self::MicError(message(&s[10..])?),
            s if s.starts_with("speakers-error ") => Self::SpeakersError(message(&s[15..])?),
            s if s.starts_with("error ") => Self::Error(message(&s[6..])?),
            _ => return Ok(None),
        }))
    }
    pub fn write(&self, to: &mut impl Write) -> Result<()> {
        let line = match self {
            Self::Stage(s) => s.name().into(),
            Self::MicSaved => "mic-saved".into(),
            Self::MicError(msg) => format!("mic-error {}", serde_json::to_string(msg).unwrap()),
            Self::SpeakersError(msg) => {
                format!("speakers-error {}", serde_json::to_string(msg).unwrap())
            }
            Self::Error(msg) => format!("error {}", serde_json::to_string(msg).unwrap()),
        };
        if line.len() > CONTROL_LIMIT {
            return Err("控制消息过长".into());
        }
        writeln!(to, "{line}")
            .and_then(|_| to.flush())
            .map_err(|e| e.to_string())
    }
}
pub fn line(reader: &mut impl BufRead) -> Result<Option<String>> {
    let mut data = Vec::new();
    let n = reader
        .take((CONTROL_LIMIT + 2) as u64)
        .read_until(b'\n', &mut data)
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(None);
    }
    if data.pop() != Some(b'\n') {
        return Err("录制控制消息过大或断管".into());
    }
    if data.last() == Some(&b'\r') {
        data.pop();
    }
    if data.len() > CONTROL_LIMIT {
        return Err("录制控制消息过大".into());
    }
    String::from_utf8(data)
        .map(Some)
        .map_err(|_| "控制管道不是 UTF-8".into())
}
