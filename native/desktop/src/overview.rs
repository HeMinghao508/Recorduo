//! Media for the static timeline. Each editor owns one set of descriptors.
//! Panels request a project-issued id, never a path or a read range.
use super::{blocking};
use mio_audio::Ducking;
use mio_core::model::Model;
use mio_media::{Cancellation, Codecs};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, hash_map::Entry},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use crate::commands::Response;

const OLD: &str = "时间轴已更新";
const BUSY: &str = "时间轴正在读取";
const FILM: usize = 0;
const SOURCE: usize = 1;
const MIC: usize = 2;
const MUSIC: usize = 3;
static SERIAL: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub struct Overview {
    duck: Option<mio_audio::Envelope>,
    slots: HashMap<u64, Asset>,
    names: HashMap<(usize, String), u64>,
    active: Arc<Readers>,
}
#[derive(Default)]
struct Readers {
    held: Mutex<[bool; 4]>,
    finished: Condvar,
}
struct Asset {
    channel: usize,
    path: PathBuf,
    bins: usize,
    start: f64,
    end: f64,
    cancel: Cancellation,
}
impl Drop for Asset {
    fn drop(&mut self) {
        self.cancel.cancel()
    }
}
struct Read {
    readers: Arc<Readers>,
    channel: usize,
    path: PathBuf,
    bins: usize,
    start: f64,
    end: f64,
    cancel: Cancellation,
}
impl Drop for Read {
    fn drop(&mut self) {
        let mut held = self.readers.held.lock().unwrap_or_else(|e| e.into_inner());
        held[self.channel] = false;
        self.readers.finished.notify_all()
    }
}
impl Drop for Overview {
    fn drop(&mut self) {
        self.slots.clear();
        // Readers own their cancellation and do not need the editor lock.
        let held = self.active.held.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.active
                .finished
                .wait_while(held, |l| l.iter().any(|b| *b))
                .unwrap_or_else(|e| e.into_inner()),
        );
    }
}
impl Read {
    fn load(self, codecs: &Codecs) -> Result<Vec<u8>, String> {
        if self.channel == FILM {
            let frames = codecs.thumbnails_cancellable(&self.path, self.bins, &self.cancel)?;
            let Some(first) = frames.first() else {
                return Ok(vec![]);
            };
            let mut output = Vec::with_capacity(12 + frames.len() * first.bgra.len());
            for n in [first.width, first.height, frames.len() as u32] {
                output.extend(n.to_le_bytes())
            }
            for mut frame in frames {
                for p in frame.bgra.chunks_exact_mut(4) {
                    p.swap(0, 2)
                }
                output.extend(frame.bgra);
            }
            Ok(output)
        } else {
            let levels =
                codecs.waveform_range(&self.path, self.bins, self.start, self.end, &self.cancel)?;
            Ok(levels.into_iter().flat_map(|p| p.to_le_bytes()).collect())
        }
    }
}
fn gain(track: &Value, mute: &str) -> f64 {
    if track[mute] == true {
        0.
    } else {
        track["Volume"].as_f64().unwrap_or(1.).max(0.)
    }
}
fn ducking(m:&Model,source:f64,mic:Option<f64>)->Result<Option<mio_audio::Envelope>,String>{
    let d=&m.metadata["Ducking"];
    if d["Enabled"]!=true || m.music.is_empty() { return Ok(None) }
    Ducking::deserialize(d).map_err(|e|e.to_string())?
        .envelope(&m.timeline,m.source_duration,source,mic,true)
}
impl Overview {
    fn begin(&self, id: u64) -> Result<Read, String> {
        let asset = self.slots.get(&id).ok_or(OLD)?;
        let mut held = self.active.held.lock().map_err(|_| BUSY)?;
        if held[asset.channel] {
            return Err(BUSY.into());
        }
        held[asset.channel] = true;
        Ok(Read {
            readers: self.active.clone(),
            channel: asset.channel,
            bins: asset.bins,
            start: asset.start,
            end: asset.end,
            path: asset.path.clone(),
            cancel: asset.cancel.clone(),
        })
    }
    fn update(&mut self, m: &Model) -> Result<Value, String> {
        let d = &m.metadata;
        let source = d["Source"].as_str().ok_or("缺少原片")?;
        let source_gain = if d["HasAudio"] == true {
            gain(d, "SourceMuted")
        } else {
            0.
        };
        let mic = d["Microphone"]["Path"].as_str();
        let mic_gain = mic.map(|_| gain(&d["Microphone"], "Muted"));
        self.duck = ducking(m, source_gain, mic_gain)?;
        let duck=self.duck.as_ref().map(|env|json!({"spans":env.spans(),"low":env.reduced_gain()}));
        let mut ranges = HashMap::new();
        let mut clips = Vec::with_capacity(m.music.len());
        for c in m.music.iter() {
            let p = c.detail["Path"].as_str().ok_or("缺少音频")?;
            let start = c.detail["In"].as_f64().ok_or("缺少音频入点")?;
            let end = c.detail["Out"].as_f64().ok_or("缺少音频出点")?;
            let key = p.to_lowercase();
            match ranges.entry(key.clone()) {
                Entry::Vacant(e) => {
                    e.insert((p, start, end));
                }
                Entry::Occupied(mut e) => {
                    let (_, a, b) = e.get_mut();
                    *a = a.min(start);
                    *b = b.max(end);
                }
            }
            clips.push((
                key,
                start,
                c.detail["Speed"].as_f64().unwrap_or(1.),
                c.detail["Volume"].as_f64().unwrap_or(1.).max(0.),
            ));
        }
        let mut names = HashMap::with_capacity(ranges.len() + 3);
        let mut register = |channel: usize, path: &str, bins: usize, start: f64, end: f64| {
            let key = (channel, path.to_lowercase());
            let id = self
                .names
                .get(&key)
                .copied()
                .filter(|id| {
                    let a = &self.slots[id];
                    a.bins == bins && a.start <= start && a.end >= end
                })
                .unwrap_or_else(|| {
                    let id = SERIAL.fetch_add(1, Ordering::Relaxed);
                    self.slots.insert(
                        id,
                        Asset {
                            channel,
                            path: path.into(),
                            bins,
                            start,
                            end,
                            cancel: Cancellation::default(),
                        },
                    );
                    id
                });
            if let Some(old) = self.names.remove(&key)
                && old != id
            {
                self.slots.remove(&old);
            }
            names.insert(key, id);
            id
        };
        let film = register(
            FILM,
            source,
            ((m.timeline.duration() * 2.) as usize).clamp(8, 32),
            0.,
            m.source_duration,
        );
        let mut recorded = vec![];
        if d["HasAudio"] == true {
            let id = register(SOURCE, source, 2400, 0., m.source_duration);
            recorded.push(json!({"id":id,"mic":false,"gain":source_gain}));
        }
        if let Some(path) = mic {
            let id = register(MIC, path, 2400, 0., m.source_duration);
            recorded.push(json!({"id":id,"mic":true,"gain":mic_gain}));
        }
        for (_, (path, start, end)) in ranges {
            register(MUSIC, path, 2600, start, end);
        }
        // Dropping obsolete and outgrown descriptors cancels their reads.
        for id in self.names.values() {
            self.slots.remove(id);
        }
        self.names = names;
        let music:Vec<_>=clips.into_iter().map(|(path,input,speed,gain)|{
            let id=self.names[&(MUSIC,path)];
            let a=&self.slots[&id];
            json!({"id":id,"input":input-a.start,"duration":a.end-a.start,"speed":speed,"gain":gain})
        }).collect();
        Ok(json!({"film":film,"recorded":recorded,"music":music,"duck":duck}))
    }
}
// Invalidate queued IDs and signal current readers before joining the media worker.
pub(crate) fn retire_assets(state: &crate::Shared) {
    if let Ok(mut guard) = state.editor.lock() && let Some(e) = guard.as_mut() {
        e.overview.names.clear();
        e.overview.slots.clear();
    }
}
pub(crate) fn timeline_index(state: &crate::Shared, revision: u64) -> Result<Value, String> {
    timeline_assets(state,revision).map(|(index,_)|index)
}
pub(crate) fn timeline_assets(state:&crate::Shared,revision:u64)->Result<(Value,Option<mio_audio::Envelope>),String>{
    let h = state.clone();
    blocking(move || {
        let mut guard = h.editor.lock().map_err(|_| OLD)?;
        let e = guard
            .as_mut()
            .filter(|e| e.revision == revision)
            .ok_or(OLD)?;
        let index=e.overview.update(e.history.current())?;
        Ok((index,e.overview.duck.take()))
    })
    
}

pub(crate) fn timeline_data(state: &crate::Shared, id: u64) -> Result<Response, String> {
    let h = state.clone();
    blocking(move || {
        let codecs = h.codecs()?;
        let read = h
            .editor
            .lock()
            .map_err(|_| OLD)?
            .as_ref()
            .ok_or(OLD)?
            .overview
            .begin(id)?;
        read.load(&codecs).map(Response::new)
    })
    
}

#[cfg(test)]
mod tests {
    use super::*;
    fn codecs() -> Codecs {
        Codecs::open(&PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap())).unwrap()
    }
    fn demo() -> Model {
        let folder = PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap());
        crate::store::load(&folder.join("示例工程.recorduo")).unwrap()
    }
    fn fixture() -> Model {
        Model::parse(json!({"Source":"source.mp4","Width":1920,"Height":1080,
            "SourceDuration":10.,"Fps":60.,"Clips":[{"In":1.,"Out":9.,"Speed":2.}],
            "HasAudio":true,"Microphone":{"Path":"microphone.wav","Volume":4.},
            "Audio":[
                {"Path":"first.wav","In":2.,"Out":3.,"Start":0.},
                {"Path":"FIRST.wav","In":4.,"Out":5.,"Start":1.,"Speed":2.},
                {"Path":"second.wav","In":0.,"Out":1.,"Start":1.5}
            ],
            "Ducking":{"Microphone":true,"Enabled":true,"Regions":[{"Start":2.,"End":4.}]}
        }))
        .unwrap()
    }
    #[test]
    fn film_count_follows_the_edited_duration_without_rereading_audio() {
        let mut state = Overview::default();
        let m = fixture();
        let mut before = state.update(&m).unwrap();
        for (speed, bins, same) in [(1.9,8,true),(1.,16,false),(0.25,32,false),(0.4,32,true)] {
            let mut doc = m.to_document();
            doc["Clips"][0]["Speed"] = json!(speed);
            let after = state.update(&Model::parse(doc).unwrap()).unwrap();
            assert_eq!(before["film"]==after["film"],same);
            assert_eq!(before["recorded"],after["recorded"]);
            let film = after["film"].as_u64().unwrap();
            assert_eq!(state.slots[&film].bins,bins);
            assert_eq!(state.slots.len(),5);
            before = after;
        }
    }
    #[test]
    fn overview_ranges_cover_duplicate_paths_and_retain_fader_updates() {
        let mut state = Overview::default();
        let m = fixture();
        let a = state.update(&m).unwrap();
        assert_eq!(state.slots.len(), 5);
        assert_eq!(a["duck"]["spans"], json!([[24000, 72000]]));
        assert!((a["duck"]["low"].as_f64().unwrap() - 0.2511886).abs() < 0.000001);
        assert_eq!(a["recorded"][1]["gain"], 4.);
        let old = a["music"][0]["id"].as_u64().unwrap();
        assert_eq!(a["music"][1]["id"], old);
        assert_eq!(a["music"][1]["input"], 2.);
        let mut cut = m.clone();
        Arc::make_mut(&mut cut.metadata)["Microphone"]["Muted"] = true.into();
        cut.music = vec![cut.music[1].clone()].into();
        let read = state.begin(old).unwrap();
        assert!(state.begin(a["music"][2]["id"].as_u64().unwrap()).is_err());
        let b = state.update(&cut).unwrap();
        assert!(b["duck"].is_null());
        assert_eq!(b["music"][0], a["music"][1]);
        assert_eq!(b["film"], a["film"]);
        assert_eq!(state.slots.len(), 4);
        assert!(!state.names.keys().any(|(_, name)| name == "second.wav"));
        let mut larger = cut.clone();
        let first = &mut Arc::make_mut(&mut larger.music)[0];
        Arc::make_mut(&mut first.detail)["In"] = 0.into();
        let c = state.update(&larger).unwrap();
        assert_ne!(c["music"][0]["id"], old);
        assert!(state.begin(old).is_err());
        assert_eq!(read.load(&codecs()).unwrap_err(), "Media request cancelled");
    }
    #[test]
    fn retire_cancels_then_waits_for_all_owners() {
        let mut state = Overview::default();
        let a = state.update(&fixture()).unwrap();
        let read = state.begin(a["film"].as_u64().unwrap()).unwrap();
        let (send, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            send.send(()).unwrap();
            read.load(&codecs()).unwrap_err()
        });
        drop(state);
        rx.try_recv().unwrap();
        assert_eq!(worker.join().unwrap(), "Media request cancelled");
    }
    #[test]
    fn real_bgra_atlas_and_separate_2400_and_2600_bin_pulse() {
        let mut state = Overview::default();
        let media = codecs();
        let m = demo();
        let a = state.update(&m).unwrap();
        let id = a["film"].as_u64().unwrap();
        let length = ((m.timeline.duration() * 2.) as usize).clamp(8, 32);
        let read = state.begin(id).unwrap();
        assert_eq!(read.bins, length);
        let atlas = read.load(&media).unwrap();
        let n = |i: usize| u32::from_le_bytes(atlas[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!(n(0), 128);
        assert_eq!(n(8), length);
        assert_eq!(atlas.len(), 12 + n(0) * n(4) * n(8) * 4);
        let frame = media
            .thumbnails(
                std::path::Path::new(m.metadata["Source"].as_str().unwrap()),
                length,
            )
            .unwrap();
        for (rgba, bgra) in atlas[12..]
            .chunks_exact(4)
            .zip(frame.iter().flat_map(|f| f.bgra.chunks_exact(4)))
        {
            assert_eq!(rgba, &[bgra[2], bgra[1], bgra[0], bgra[3]]);
        }
        let path = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("timeline-pulse-{}.wav", std::process::id()));
        let mut wave = Vec::new();
        wave.extend(b"RIFF");
        wave.extend(16036u32.to_le_bytes());
        wave.extend(b"WAVEfmt ");
        for n in [16, 65537, 8000, 16000, 0x00100002u32] {
            wave.extend(n.to_le_bytes())
        }
        wave.extend(b"data");
        wave.extend(16000u32.to_le_bytes());
        for i in 0..8000 {
            wave.extend(
                if (3500..4500).contains(&i) {
                    16384_i16
                } else {
                    0
                }
                .to_le_bytes(),
            );
        }
        std::io::Write::write_all(&mut std::fs::File::create_new(&path).unwrap(), &wave).unwrap();
        let doc = Model::parse(
            json!({"Source":path,"Width":128,"Height":72,"Fps":30.,"SourceDuration":1.,
              "Clips":[{"In":0.,"Out":1.}],"HasAudio":true,"Microphone":{"Path":path},
              "Audio":[{"Path":path,"In":0.25,"Out":0.75,"Start":0.}]
            }),
        )
        .unwrap();
        let d = state.update(&doc).unwrap();
        for lane in [&d["recorded"][0], &d["recorded"][1], &d["music"][0]] {
            let raw = state
                .begin(lane["id"].as_u64().unwrap())
                .unwrap()
                .load(&media)
                .unwrap();
            assert_eq!(
                raw.len(),
                if lane.get("mic").is_some() {
                    2400 * 4
                } else {
                    2600 * 4
                }
            );
            let peak = |i: usize| f32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
            assert_eq!(peak(0), 0.);
            assert_eq!(peak(raw.len() / 2), 0.5);
            assert_eq!(peak(raw.len() - 4), 0.);
        }
        std::fs::remove_file(path).unwrap();
    }
}
