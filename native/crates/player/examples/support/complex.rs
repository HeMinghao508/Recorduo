//! Shared synthetic 4K project. Same source, inset, clips and layer settings
//! across the sequential and wall-clock playback probes.
use serde_json::{Value, json};
use std::{fs, path::Path};
pub fn project(dir: &Path) -> Value {
    let cases: Vec<Value> =
        serde_json::from_slice(&fs::read(dir.join("scene/inset.json")).unwrap()).unwrap();
    let case = |label: &str| cases.iter().find(|c| c["label"] == label).unwrap();
    let mut v = case("glass")["model"].clone();
    v["Source"] = json!(dir.join("bench/signal.mp4"));
    v["Width"] = 3840.into();
    v["Height"] = 2160.into();
    v["Webcam"]["Path"] = json!(dir.join("bench/camera.mp4"));
    v["Webcam"]["Duration"] = 4.into();
    v["HasAudio"] = true.into();
    v["SourceDuration"] = 4.into();
    v["Clips"] = json!([{"In":0,"Out":0.7,"Speed":1},{"In":1.1,"Out":1.6,"Speed":1.25},{"In":2,"Out":2.5,"Speed":1},{"In":3,"Out":4,"Speed":1}]);
    v["Zooms"] = case("zoom")["model"]["Zooms"].clone();
    v["Zooms"][1]["End"] = json!(2.53);
    v["Scene"]["Padding"] = 0.042.into();
    v["Scene"]["Radius"] = 24.into();
    v["Scene"]["Shadow"] = 0.6.into();
    v["Scene"]["Border"] = true.into();
    v["Annotations"][0]["Width"] = 0.36.into();
    v["Annotations"][0]["Loupe"]["Follow"] = true.into();
    let all = v["Annotations"].as_array_mut().unwrap();
    all.push(case("stage")["model"]["Annotations"][0].clone());
    for (i, k) in ["blur", "rect", "arrow"].iter().enumerate() {
        all.push(json!({"Kind":k,"Start":0.0,"End":2.3,"X":0.26+i as f64*0.1,"Y":0.45,"Width":0.21,"Height":0.12,"Color":"#FFCE53","Size":2,"Glow":0.2,"Shadow":0.5,"Animate":true}));
    }

    json!({"name":"complex","model":v,"pointer":case("glass")["pointer"]})
}
