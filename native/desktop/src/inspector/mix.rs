//! AudioInspector. The mixer targets the project, and TrackVolume alone
//! targets one music clip. The picker owns paths, never the webview.
use super::{Editor, Host, Model, blocking, number};
use mio_core::{model::Cue, preferences::Sounds};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

const NO_AUDIO: &str = "文件没有音轨。";
const STALE: &str = "工程已更新";
const AUDIO: &[&str] = &["wav", "mp3", "flac", "aac", "m4a", "ogg", "opus", "mp4"];
fn actions(e: &Editor) -> (bool, bool, bool) {
    let t = &e.history.current().timeline;
    let p = &e.automatic.full;
    let clicks = t.events(&p.clicks, |c| c.time).next().is_some();
    let legacy = p.taps.is_empty();
    let typing = if legacy {
        t.events(&p.keys, |k| k.time).next().is_some()
    } else {
        t.events(&p.taps, |t| *t).next().is_some()
    };
    (clicks, typing, legacy)
}
fn level(data: &Value, key: &str, default: f64) -> f64 {
    data[key].as_f64().unwrap_or(default)
}
fn gain(data: &Value) -> f64 {
    level(data, "Volume", 1.)
}
pub(super) fn info(e: &Editor, recorded_only: bool) -> Result<Value, String> {
    let m = e.history.current();
    let d = &m.metadata;
    let mic = &d["Microphone"];
    let mut res = json!({
        "source":d["Source"],"available":d["HasAudio"]==true,"system":d["SystemAudio"]==true,
        "volume":gain(d),"muted":d["SourceMuted"]==true,"mic":mic.is_object(),
        "micVolume":gain(mic),"micMuted":mic["Muted"]==true,
        "voice":mic["Voice"]["Enabled"]==true,"strength":level(&mic["Voice"],"Strength",0.7)
    });
    if recorded_only {
        return Ok(res);
    }
    let (clicks, typing, legacy) = actions(e);
    let s = d
        .get("Sounds")
        .map_or_else(|| Ok(Sounds::default()), Sounds::deserialize)
        .map_err(|e| e.to_string())?;
    res["clicks"] = clicks.into();
    res["typing"] = typing.into();
    res["legacy"] = legacy.into();
    res["sounds"] = json!(s);
    res["music"]=Value::Array(m.music.iter().map(|c|json!({"path":c.detail["Path"],"start":c.start,"end":c.end,"volume":gain(&c.detail)})).collect());
    Ok(res)
}

pub(super) fn change(e: &Editor, index: i32, op: &str, v: &Value) -> Result<Model, String> {
    let mut m = e.history.current().as_ref().clone();
    let value = |max| number(v.as_f64().ok_or("音量无效")?, 0., max);
    let flag = || v.as_bool().map(Value::Bool).ok_or("无效开关");
    if op == "TrackVolume" {
        let item = Arc::make_mut(&mut m.music)
            .get_mut(index as usize)
            .ok_or("请选择音轨")?;
        Arc::make_mut(&mut item.detail)["Volume"] = json!(value(2.)?);
        return Ok(m);
    }
    let d = Arc::make_mut(&mut m.metadata);
    match op {
        "Volume" | "MicVolume" | "Mute" | "MicMute" => {
            let mic = op.starts_with("Mic");
            if if mic {
                !d["Microphone"].is_object()
            } else {
                d["HasAudio"] != true
            } {
                return Err(NO_AUDIO.into());
            }
            let (data, key) = if mic {
                (&mut d["Microphone"], "Muted")
            } else {
                (d, "SourceMuted")
            };
            if op.ends_with("Mute") {
                let vol = gain(data);
                data[key] = (vol > 0. && data[key] != true).into();
                if vol == 0. {
                    data["Volume"] = json!(1.)
                }
            } else {
                data["Volume"] = json!(value(if mic { 4. } else { 2. })?);
                data[key] = false.into();
            }
        }
        "Voice" | "Strength" if d["Microphone"].is_object() => {
            let voice = &mut d["Microphone"]["Voice"];
            if op == "Voice" {
                voice["Enabled"] = flag()?
            } else if voice["Enabled"] == true {
                voice["Strength"] = json!(value(1.)? as f32)
            } else {
                return Err("请先开启麦克风人声美化".into());
            }
        }
        _ => {
            let (clicks, typing, _) = actions(e);
            let sounds = &mut d["Sounds"];
            sounds[op] = match op {
                "Mouse" if clicks => flag()?,
                "Keyboard" if typing => flag()?,
                "Preset"
                    if clicks
                        && sounds["Mouse"] == true
                        && matches!(v.as_str(), Some("classic" | "mechanical")) =>
                {
                    v.clone()
                }
                "MouseVolume" if clicks && sounds["Mouse"] == true => json!(value(1.)? as f32),
                "KeyboardVolume" if typing && sounds["Keyboard"] == true => {
                    json!(value(1.)? as f32)
                }
                _ => return Err("没有对应操作记录的音效不可用。".into()),
            };
        }
    }
    Ok(m)
}

fn attach(m: &Model, path: &Path, time: f64, info: mio_media::MediaInfo) -> Result<Model, String> {
    if !time.is_finite() || !info.has_audio || !info.duration.is_finite() || info.duration <= 0. {
        return Err(NO_AUDIO.into());
    }
    let mut next = m.clone();
    let mut items = m.music.to_vec();
    let duration = m.timeline.duration();
    let start = time.clamp(0., (duration - 0.1).max(0.));
    let length = info.duration.min(duration - start);
    let detail = Arc::new(
        json!({"Path":path,"Start":start,"In":0.,"Out":length,"SourceDuration":info.duration,"Volume":1.,"Speed":1.}),
    );
    items.push(Cue {
        start,
        end: start + length,
        detail,
    });
    next.music = items.into();
    Ok(next)
}
impl Host {
    fn install_music(
        &self,
        revision: u64,
        before: &Arc<Model>,
        time: f64,
        file: &Path,
    ) -> Result<Value, String> {
        let file = crate::store::resolve(Path::new(""), file.to_str().ok_or("无效的素材路径")?)?;
        let info = self.codecs()?.probe(&file)?;
        let next = attach(before, &file, time, info)?;
        let mut guard = self.editor.lock().map_err(|_| STALE)?;
        let e = guard
            .as_mut()
            .filter(|e| e.revision == revision && Arc::ptr_eq(e.history.current(), before))
            .ok_or(STALE)?;
        e.commit(next);
        self.stop_frame();
        Ok(e.session())
    }
}

pub(crate) fn import_music(
    state: &crate::Shared,
    revision: u64,
    time: f64,
) -> Result<Option<Value>, String> {
    let host = state.clone();
    blocking(move || {
        let before = host
            .editor
            .lock()
            .map_err(|_| STALE)?
            .as_ref()
            .filter(|e| e.revision == revision)
            .ok_or(STALE)?
            .history
            .current()
            .clone();
        let Some(file)=host.choose("添加音频 · Add audio",&[("Audio",AUDIO)],None,None)?
        else {
            return Ok(None);
        };
        host.install_music(revision, &before, time, &file).map(Some)
    })
    
}

#[cfg(test)]
mod formats;
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Host {
        let h = crate::inspector::tests::fixture();
        {
            let mut guard = h.editor.lock().unwrap();
            let e = guard.as_mut().unwrap();
            e.commit(
                Model::parse(json!({"Source":"source.mp4","Width":1920,"Height":1080,
                    "SourceDuration":4.,"Fps":60.,"Clips":[{"In":1.,"Out":3.}],
                    "HasAudio":true,"SystemAudio":true,"Microphone":{"Path":"synthetic.wav"},
                    "Cursor":{"Visible":false,"ShowKeys":false}
                }))
                .unwrap(),
            );
            let p = Arc::make_mut(&mut e.automatic.full);
            p.clicks = vec![mio_pointer::ClickEvent {
                time: 1.,
                x: 0.,
                y: 0.,
                button: 0,
            }];
            p.keys = vec![mio_pointer::KeyEvent {
                time: 1.,
                text: "Synthetic".into(),
            }];
            p.taps = vec![3.];
        }
        h
    }
    fn state(h: &Host) -> (u64, Arc<Model>) {
        let guard = h.editor.lock().unwrap();
        let e = guard.as_ref().unwrap();
        (e.revision, e.history.current().clone())
    }
    fn op(h: &Host, field: &str, value: Value) -> Result<Value, String> {
        h.inspect_look(state(h).0, "mix", 0, field, &value, 0.)
            .map(|r| r["settings"].clone())
    }
    #[test]
    fn unmute_recovers_gain_voice_is_mic_only_and_sliders_share_history() {
        let h = fixture();
        let before = state(&h).1;
        let s = op(&h, "read", Value::Null).unwrap();
        assert_eq!(s["voice"], false);
        assert_eq!(s["strength"], 0.7);
        assert_eq!(s["system"], true);
        assert_eq!(s["micVolume"], 1.);
        for (vol, mute, v, m, max) in [
            ("Volume", "Mute", "volume", "muted", 2.),
            ("MicVolume", "MicMute", "micVolume", "micMuted", 4.),
        ] {
            assert!(op(&h, vol, json!(max + 0.01)).is_err());
            op(&h, vol, json!(max)).unwrap();
            assert_eq!(op(&h, mute, Value::Null).unwrap()[m], true);
            assert_eq!(op(&h, mute, Value::Null).unwrap()[v], max);
            op(&h, mute, Value::Null).unwrap();
            assert_eq!(op(&h, vol, json!(0.)).unwrap()[m], false);
            assert_eq!(op(&h, mute, Value::Null).unwrap()[v], 1.);
        }
        op(&h, "Voice", true.into()).unwrap();
        let active = state(&h).1;
        op(&h, "Strength", json!(0.12)).unwrap();
        op(&h, "Strength", json!(0.95)).unwrap();
        let new = state(&h).1;
        assert!(Arc::ptr_eq(&before.music, &new.music));
        assert_eq!(before.metadata["Microphone"]["Voice"], Value::Null);
        assert_eq!(
            new.metadata["Microphone"]["Voice"]["Strength"],
            json!(0.95f32)
        );
        let mut guard = h.editor.lock().unwrap();
        let e = guard.as_mut().unwrap();
        e.edit("undo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(e.history.current(), &active));
        let mut m = active.as_ref().clone();
        Arc::make_mut(&mut m.metadata)["Microphone"] = Value::Null;
        e.commit(m);
        assert!(change(e, 0, "Voice", &true.into()).is_err());
        assert!(change(e, 0, "MicVolume", &json!(1.)).is_err());
    }
    #[test]
    fn click_and_key_lookup_uses_retained_half_open_intervals_and_legacy_fallback() {
        let h = fixture();
        let s = op(&h, "read", Value::Null).unwrap();
        assert_eq!(s["clicks"], true);
        assert_eq!(s["typing"], false);
        assert!(op(&h, "Keyboard", true.into()).is_err());
        {
            let mut guard = h.editor.lock().unwrap();
            let e = guard.as_mut().unwrap();
            Arc::make_mut(&mut e.automatic.full).taps.clear();
            assert_eq!(actions(e), (true, true, true))
        }
        op(&h, "Keyboard", true.into()).unwrap();
        op(&h, "Mouse", true.into()).unwrap();
        op(&h, "Preset", json!("mechanical")).unwrap();
        op(&h, "KeyboardVolume", json!(0.8)).unwrap();
        op(&h, "MouseVolume", json!(0.5)).unwrap();
        assert!(op(&h, "MouseVolume", json!(1.01)).is_err());
        assert!(op(&h, "Preset", json!("other")).is_err());
        let s = op(&h, "read", Value::Null).unwrap();
        let m = state(&h).1;
        assert_eq!(m.metadata["Cursor"]["Visible"], false);
        assert_eq!(m.metadata["Cursor"]["ShowKeys"], false);
        assert_eq!(m.take_style("sounds")["Sounds"], s["sounds"]);
    }
    #[test]
    fn real_wav_import_tail_length_project_identity_and_separate_volume() {
        let h = fixture();
        let (rev, m) = state(&h);
        let path = std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("mixer-silence-{}.wav", std::process::id()));
        let mut wave = Vec::new();
        wave.extend(b"RIFF");
        wave.extend(16036u32.to_le_bytes());
        wave.extend(b"WAVEfmt ");
        for n in [16, 65537, 8000, 16000, 0x00100002u32] {
            wave.extend(n.to_le_bytes())
        }
        wave.extend(b"data");
        wave.extend(16000u32.to_le_bytes());
        wave.resize(16044, 0);
        std::io::Write::write_all(&mut std::fs::File::create_new(&path).unwrap(), &wave).unwrap();
        let mut probe = h.codecs().unwrap().probe(&path).unwrap();
        assert!(probe.has_audio && probe.duration == 1.);
        let a = attach(&m, &path, 0.5, probe).unwrap();
        assert_eq!(a.music[0].end, 1.5);
        probe.has_audio = false;
        assert_eq!(attach(&m, &path, 0.5, probe).unwrap_err(), NO_AUDIO);
        assert_eq!(
            h.install_music(rev, &Arc::new(m.as_ref().clone()), 0., &path)
                .unwrap_err(),
            STALE
        );
        h.install_music(rev, &m, 9., &path).unwrap();
        assert_eq!(h.install_music(rev, &m, 0., &path).unwrap_err(), STALE);
        std::fs::remove_file(&path).unwrap();
        let original = state(&h).1;
        let c = &original.music[0];
        assert_eq!((c.start, c.end), (1.9, 2.));
        assert_eq!(c.detail["SourceDuration"], 1.);
        assert!(op(&h, "TrackVolume", json!(2.01)).is_err());
        op(&h, "TrackVolume", json!(1.25)).unwrap();
        let adjusted = state(&h).1;
        assert_eq!(gain(&original.music[0].detail), 1.);
        assert_eq!(gain(&adjusted.music[0].detail), 1.25);
        let reopened = Model::parse(adjusted.to_document()).unwrap();
        assert_eq!(reopened.music, adjusted.music);
        assert!(Arc::ptr_eq(&original.metadata, &adjusted.metadata));
        assert!(m.music.is_empty());
    }
}
