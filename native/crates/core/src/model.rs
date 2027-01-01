mod validation;
pub mod webcam;
use crate::clock::{Segment, Timeline};
use serde_json::{Value, json};
use std::sync::Arc;

pub const MAX_PROJECT: usize = 32 * 1024 * 1024;
pub const LANES: [&str; 3] = ["Zooms", "Captions", "Annotations"];
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    // Preserve fields that do not participate in this edit, including old optional fields.
    pub detail: Arc<Value>,
}
impl Cue {
    pub fn shifted(&self, start: f64, end: f64) -> Self {
        Self {
            start,
            end,
            detail: self.detail.clone(),
        }
    }
    pub fn json(&self) -> Value {
        let mut v = (*self.detail).clone();
        v["Start"] = self.start.into();
        v["End"] = self.end.into();
        v
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub timeline: Timeline,
    pub visual: [Arc<[Cue]>; 3],
    pub music: Arc<[Cue]>,
    pub metadata: Arc<Value>,
    pub source_duration: f64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
}
fn num(value: &Value, key: &str) -> Result<f64, String> {
    value[key]
        .as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("无效数值 {key}"))
}
fn dimension(value: &Value, key: &str) -> Result<u32, String> {
    value[key]
        .as_u64()
        .filter(|v| (1..=16384).contains(v))
        .map(|v| v as u32)
        .ok_or_else(|| format!("无效尺寸 {key}"))
}
fn track(value: &mut Value, key: &str) -> Result<Arc<[Cue]>, String> {
    let Some(Value::Array(mut entries)) = value.as_object_mut().unwrap().remove(key) else {
        return Err(format!("不支持的轨道 {key}"));
    };
    let mut cues = Vec::with_capacity(entries.len());
    for mut v in entries.drain(..) {
        let start = num(&v, "Start")?;
        let end = if key == "Audio" {
            let speed = v.get("Speed").map_or(Ok(1.), |_| num(&v, "Speed"))?;
            let input = num(&v, "In")?;
            if !(0.25..=4.).contains(&speed) || input < 0. {
                return Err("无效的配乐速度或入点".into());
            }
            start + (num(&v, "Out")? - input) / speed
        } else {
            num(&v, "End")?
        };
        if start < 0. || end <= start || !end.is_finite() {
            return Err(format!("无效的 {key} 时间"));
        }
        match key {
            "Captions" if !v["Text"].is_string() => return Err("无效的字幕".into()),
            "Annotations" if !v["Kind"].is_string() => return Err("无效的标注".into()),
            "Zooms" if v.get("Scale").is_some() && num(&v, "Scale")? <= 0. => {
                return Err("无效的镜头倍率".into());
            }
            _ => {}
        }
        if key != "Audio" {
            v.as_object_mut().unwrap().remove("Start");
            v.as_object_mut().unwrap().remove("End");
        }
        cues.push(Cue {
            start,
            end,
            detail: Arc::new(v),
        });
    }
    Ok(cues.into())
}
pub fn depth_ok(v: &Value, available: usize) -> bool {
    match v {
        Value::Object(o) => available > 0 && o.values().all(|child| depth_ok(child, available - 1)),
        Value::Array(a) => available > 0 && a.iter().all(|child| depth_ok(child, available - 1)),
        _ => true,
    }
}
impl Model {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_PROJECT {
            return Err("工程数据超过 32 MiB".into());
        }
        let value =
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
                .map_err(|e| e.to_string())?;
        Self::parse(value)
    }
    pub fn parse(mut v: Value) -> Result<Self, String> {
        if !depth_ok(&v, 16)
            || v.get("Version").is_some_and(|n| n.as_u64() != Some(1))
            || v["Source"].as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err("工程版本或源文件无效".into());
        }
        validation::validate(&v)?;
        validation::normalize_missing(&mut v);
        let width = dimension(&v, "Width")?;
        let height = dimension(&v, "Height")?;
        let fps = num(&v, "Fps")?;
        let source_duration = num(&v, "SourceDuration")?;
        let ratio = v["Scene"]["Aspect"]
            .as_f64()
            .filter(|x| *x > 0.)
            .unwrap_or(width as f64 / height as f64);
        if !(0.05..=20.).contains(&ratio) || width * height > 67_108_864 || fps <= 0. {
            return Err("无效的媒体格式".into());
        }
        let clips: Vec<Segment> =
            serde_json::from_value(v["Clips"].take()).map_err(|e| e.to_string())?;
        let timeline = Timeline::from_segments(clips, source_duration)?;
        v.as_object_mut().unwrap().remove("Clips");
        for key in ["Zooms", "Captions", "Annotations", "Audio"] {
            if v.get(key).is_none() {
                v[key] = json!([]);
            }
        }
        let visual = [
            track(&mut v, "Zooms")?,
            track(&mut v, "Captions")?,
            track(&mut v, "Annotations")?,
        ];
        let music = track(&mut v, "Audio")?;
        Ok(Self {
            timeline,
            visual,
            music,
            metadata: Arc::new(v),
            source_duration,
            fps,
            width,
            height,
        })
    }
    pub fn to_document(&self) -> Value {
        let mut v = (*self.metadata).clone();
        v["Clips"] = Value::Array(self.timeline.segments().map(|c| json!(c)).collect());
        for (key, cues) in LANES.into_iter().zip(&self.visual) {
            v[key] = Value::Array(cues.iter().map(Cue::json).collect());
        }
        v["Audio"] = Value::Array(self.music.iter().map(|c| (*c.detail).clone()).collect());
        v
    }
}
/// Stable, first-available rows. Indices keep the original ordering for selection identity.
pub fn row_numbers(cues: &[Cue]) -> Vec<usize> {
    use std::cmp::{Ordering, Reverse};
    use std::collections::BinaryHeap;
    #[derive(PartialEq)]
    struct Slot(f64, usize);
    impl Eq for Slot {}
    impl Ord for Slot {
        fn cmp(&self, b: &Self) -> Ordering {
            self.0.total_cmp(&b.0).then(self.1.cmp(&b.1))
        }
    }
    impl PartialOrd for Slot {
        fn partial_cmp(&self, b: &Self) -> Option<Ordering> {
            Some(self.cmp(b))
        }
    }
    let mut order: Vec<_> = (0..cues.len()).collect();
    order.sort_by(|a, b| cues[*a].start.total_cmp(&cues[*b].start));
    let mut result = vec![0; cues.len()];
    let mut active: BinaryHeap<Reverse<Slot>> = BinaryHeap::new();
    let mut free = BinaryHeap::new();
    let mut count = 0;
    for index in order {
        let cue = &cues[index];
        while active
            .peek()
            .is_some_and(|Reverse(s)| s.0 <= cue.start + 1e-8)
        {
            let Reverse(Slot(_, row)) = active.pop().unwrap();
            free.push(Reverse(row));
        }
        let row = free.pop().map_or_else(
            || {
                count += 1;
                count - 1
            },
            |Reverse(x)| x,
        );
        result[index] = row;
        active.push(Reverse(Slot(cue.end, row)));
    }
    result
}


