use super::complex::project;
use serde_json::{Value, json};
use std::path::Path;
/// 24 consecutive copies of the cut timeline, all using repeated lossless
/// packets. Source events and cut positions use the 4s source clock. Layer
/// timing uses the 2.6s program clock.
pub fn long(dir: &Path) -> Value {
    fn repeat(items: &mut Value, keys: &[&str], seconds: f64) {
        let src = items.as_array().unwrap();
        let mut out = Vec::with_capacity(src.len() * 24);
        for n in 0..24 {
            for mut item in src.iter().cloned() {
                for key in keys {
                    item[*key] = Value::from(item[*key].as_f64().unwrap() + n as f64 * seconds)
                }
                out.push(item);
            }
        }
        *items = Value::Array(out);
    }
    let mut v = project(dir);
    v["name"] = "long".into();
    let m = &mut v["model"];
    m["Source"] = json!(dir.join("bench/signal-96s.mp4"));
    m["SourceDuration"] = 96.into();
    m["HasAudio"] = false.into();
    m["Webcam"]["Path"] = json!(dir.join("bench/camera-96s.mp4"));
    m["Webcam"]["Duration"] = 96.into();
    repeat(&mut m["Webcam"]["Keys"], &["Time"], 4.);
    repeat(&mut m["Clips"], &["In", "Out"], 4.);
    for k in ["Annotations", "Captions", "Zooms"] {
        repeat(&mut m[k], &["Start", "End"], 2.6);
    }
    for k in ["Samples", "Clicks", "Keys", "Taps"] {
        repeat(&mut v["pointer"][k], &["Time"], 4.);
    }
    v
}
