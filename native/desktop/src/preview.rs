//! The UI posts snapshots. One worker owns the presenter's device and decoder.
//! Neither Present nor worker shutdown may hold an application or editor lock.
#[cfg(test)] mod tests;
use super::{Host, Shared};
use mio_audio::AudioRuntime;
use mio_core::model::Model;
use mio_listener::Playback;
use mio_player::{Engine, Output, Stop, present};
use mio_pointer::PointerTrack;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicIsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Request {
    revision: u64,
    model: Arc<Model>,
    pointer: Arc<PointerTrack>,
    guides: Option<present::Guides>,
    audition: Option<Arc<mio_transcription::review::Audition>>,
    long: u32,
    fps: u32,
    gain: f32,
    blur: bool,
    time: f64,
    play: bool,
    epoch: u64,
}
impl Request {
    // Visual edits may replace the renderer snapshot while the current mix
    // and playback clock stay live. Compare immutable inputs before reuse.
    fn same_mix(&self, model: &Model, pointer: &Arc<PointerTrack>) -> bool {
        const KEYS: [&str; 9] = [
            "Source", "PointerPath", "HasAudio", "SystemAudio", "Volume",
            "SourceMuted", "Microphone", "Sounds", "Ducking",
        ];
        self.play && self.audition.is_none() && Arc::ptr_eq(&self.pointer, pointer)
            && std::ptr::eq(self.model.timeline.clips(), model.timeline.clips())
            && Arc::ptr_eq(&self.model.music, &model.music)
            && self.model.source_duration == model.source_duration
            && self.model.fps == model.fps
            && KEYS.iter().all(|key| self.model.metadata.get(*key) == model.metadata.get(*key))
    }
    fn continuous_seek(&self, next: &Self) -> bool {
        !self.play
            && !next.play
            && self.revision == next.revision
            && self.long == next.long
            && self.audition.is_none()
            && next.audition.is_none()
            && self.guides == next.guides
            && Arc::ptr_eq(&self.model, &next.model)
    }
}
#[derive(Default)]
struct StateData {
    seq: u64,
    epoch: u64,
    request: Option<Request>,
    scrubbing: bool,
    settling: bool,
    drafting:bool,
    drafts:u64,
    
    injected: bool,
    scrub_frames: u64,
    surface_seeks: u64,
    quit: bool,
    retiring: bool,
    time: f64,
    playing: bool,
    ready: bool,
    // A previous presentation is still usable during a same-project edit.
    // "ready" remains specific to the requested frame, including its guides.
    has_frame: bool,
    peak: f32,
    backend: &'static str,
    error: Option<String>,
    audio_error: Option<String>,
    stop: Option<Stop>,
    frame_stop: Option<(u64, Stop)>,
    intervals: Vec<f64>,
    last_play: Option<Instant>,
    decode_path: &'static str,
    frames: u64,
    opens: u64,
}
impl StateData {
    // Called with the publication lock held. A cancelled job must never
    // retire a replacement frame, even inside the same scrub epoch.
    fn lose_frame(&mut self, seq:u64, epoch:u64)->bool {
        if self.quit || self.retiring || self.seq!=seq || self.epoch!=epoch {
            return false;
        }
        self.ready=false;
        self.has_frame=false;
        self.peak=0.;
        self.stop.take();
        true
    }
    // submit only keeps a live epoch across compatible mix snapshots or
    // same-revision configuration. The frame already in flight can finish
    // in that clock domain. Never reuse a different render target.
    // Only continue an in-flight decode for the same uninterrupted gesture.
    // Publishing time, guides or ready still requires the newest sequence.
    fn preparing(&self, r: &Request, seq: u64) -> bool {
        self.accepts(r, seq) || (self.drafting && !self.quit && !self.retiring && self.epoch==r.epoch
            && self.request.as_ref().is_some_and(|n|!n.play && !r.play && n.revision==r.revision && n.time==r.time && n.long==r.long && Arc::ptr_eq(&n.pointer,&r.pointer))) || (!self.quit && !self.retiring && self.scrubbing
            && self.epoch == r.epoch && self.request.as_ref().is_some_and(|next|
                next.epoch == r.epoch && next.blur == r.blur && r.continuous_seek(next)))
    }
    // Limit stale compositions to the requested preview cadence. Do not
    // discard an already decoded frame for two ticks on a 60 Hz drag.
    fn compose(&self, r: &Request, seq: u64, age: Option<Duration>) -> bool {
        self.preparing(r, seq) && (self.seq == seq || !self.scrubbing || !self.has_frame
            || age.is_none_or(|d| d >= Duration::from_micros(1_000_000 / r.fps.clamp(30, 60) as u64)))
    }
    fn latest_scrub_time(&self, r: &Request, seq: u64) -> Option<f64> {
        if !self.scrubbing || self.seq == seq || !self.preparing(r, seq) { return None; }
        let next = self.request.as_ref()?;
        Arc::ptr_eq(&r.pointer, &next.pointer).then_some(next.time)
    }
    fn track_scrub(&mut self, r: &Request, seq: u64, chosen: f64) -> Option<f64> {
        let time = self.latest_scrub_time(r, seq)?;
        // The decoder confirms the time it adopted on the next poll. A
        // release can keep that exact read, never a rejected candidate.
        if time == chosen && let Some((id, _)) = self.frame_stop.as_mut() {
            *id = self.seq;
        }
        Some(time)
    }
    fn accepts(&self, r: &Request, seq: u64) -> bool {
        !self.quit
            && (self.seq == seq
                || (r.play
                    && self.playing
                    && self.epoch == r.epoch
                    && self.request.as_ref().is_some_and(|next| {
                        next.play && next.epoch == r.epoch && next.long == r.long
                    })))
    }
}

/// Hot UI reads do not need to build a JSON map or copy the backend name.
/// Serialization is reserved for the diagnostic and command interfaces.
#[derive(Default, serde::Serialize, Debug)]
#[serde(rename_all="camelCase")]
pub(crate) struct Snapshot {
    revision: u64,
    pub audition: bool,
    pub time: f64,
    pub playing: bool,
    pub ready: bool,
    pub peak: f32,
    pub audio_error: Option<String>,
    pub error: Option<String>,
    backend: &'static str,
}

#[derive(Default)]
pub struct Preview {
    data: Mutex<StateData>,
    wake: Condvar,
    deadline: mio_player::pacing::Deadline,
    child: AtomicIsize,
    pub layer: Mutex<Option<(windows::Win32::Graphics::Dxgi::IDXGISwapChain1,u32,u32)>>,
    handle: Mutex<Option<JoinHandle<()>>>,
}
impl Preview {
    fn notify_frame(&self) {
        let child=self.child.load(Ordering::Acquire);
        if child!=0 {
            unsafe {windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(child as _,0x8001,0,0);}
        }
    }
    pub fn start(h: Shared, child: isize) -> Result<(), String> {
        let p = h.clone();
        p.preview.child.store(child, Ordering::Release);
        let task = thread::Builder::new()
            .name("mio-preview".into())
            .spawn(move || mio_gpu::adapter::with_preview_device(||worker(&h)))
            .map_err(|e| e.to_string())?;
        *p.preview.handle.lock().unwrap() = Some(task);
        Ok(())
    }
    pub fn end_session(&self) {
        self.clear(false, true);
    }
    pub fn invalidate(&self, closing: bool) {
        self.clear(closing, closing);
    }
    fn clear(&self, closing: bool, retiring: bool) {
        let mut s = self.data.lock().unwrap();
        s.quit |= closing;
        s.retiring |= retiring;
        if retiring {
            s.has_frame = false;
            self.layer.lock().unwrap().take();
        }
        s.request = None;
        s.drafting=false;
        s.scrubbing = false;
        s.settling = false;
        s.seq += 1;
        s.epoch += 1;
        s.ready = false;
        s.playing = false;
        s.peak = 0.;
        let frame = s.frame_stop.take().map(|(_, token)| token);
        let stop = if retiring { s.stop.take() } else { None };
        drop(s);
        if let Some(cancel) = frame {
            cancel.cancel()
        }
        if let Some(t) = stop {
            t.cancel()
        }
        self.deadline.interrupt();
        self.wake.notify_one();
    }
    pub fn join(&self) {
        if let Some(t) = self.handle.lock().unwrap().take() {
            let _ = t.join();
        }
    }
    pub fn draft(&self, revision: u64, model: Arc<Model>) -> Result<(), String> {
        self.stage(revision, model, None, None, true)
    }
    pub fn stage(
        &self,
        revision: u64,
        model: Arc<Model>,
        at: Option<(f64, u32)>,
        guides: Option<present::Guides>,
        drafting:bool,
    ) -> Result<(), String> {
        let mut s = self.data.lock().unwrap();
        if s.quit || s.playing {
            return Err("请先暂停预览".into());
        }
        let first = s.drafting != drafting;
        let r = s
            .request
            .as_mut()
            .filter(|r| r.revision == revision)
            .ok_or("预览已失效")?;
        if r.audition.is_some()
            || at.is_some_and(|(t, long)| r.long != long || (r.time - t).abs() > 1e-6)
        {
            return Err("预览位置已变化".into());
        }
        // Returning to the press position can reuse the same cached model
        // and guides. Release must still retire any in-flight gesture frame.
        if !first && Arc::ptr_eq(&r.model, &model) && r.guides == guides {
            return Ok(());
        }
        r.model = model;
        r.guides = guides;
        // Geometry drags may advance while a frame is being shaded. Publish
        // intermediate frames only inside this continuous gesture.
        s.drafting=drafting;
        if first{
            s.epoch+=1;
            let epoch=s.epoch;
            s.request.as_mut().unwrap().epoch=epoch;
        }
        s.seq += 1;
        s.error = None;
        drop(s);
        self.deadline.interrupt();
        self.wake.notify_one();
        Ok(())
    }
    fn retain_mix(&self, model: &Model, pointer: &Arc<PointerTrack>) -> bool {
        let s = self.data.lock().unwrap();
        s.playing && s.request.as_ref().is_some_and(|r| r.same_mix(model, pointer))
    }
    fn submit(&self, mut request: Request, op: &str) -> Result<(), String> {
        let mut s = self.data.lock().unwrap();
        if s.quit {
            return Err("预览已经退出".into());
        }
        let old = s.request.clone();
        if old.as_ref().is_some_and(|r| r.revision > request.revision) {
            return Err("过期的预览请求".into());
        }
        // Keep an in-flight paused decode during a continuous same-source scrub.
        // A new playback generation, edit, resize or retry still interrupts it.
        let dragging = op == "scrub";
        let scrub = (dragging && s.scrubbing || op == "seek" && !s.scrubbing)
            && old.as_ref().is_some_and(|r| r.continuous_seek(&request) && r.blur == request.blur);
        // High zoom can report dozens of pointer positions inside one frame.
        // Leave the in-flight decode and its publication sequence intact.
        let same_sample = s.scrubbing && !s.drafting && s.error.is_none() && s.audio_error.is_none()
            && old.as_ref().is_some_and(|r| r.continuous_seek(&request) && r.time == request.time
                && r.blur == request.blur && r.gain == request.gain && r.fps == request.fps
                && Arc::ptr_eq(&r.pointer, &request.pointer));
        if dragging && same_sample {
            return Ok(());
        }
        // If the last move is still decoding the exact release point, let it
        // populate the reader. Never wait on an earlier, unrelated move.
        let reuse_decode = op == "seek" && same_sample
            && s.frame_stop.as_ref().is_some_and(|(seq, _)| *seq == s.seq);
        // Release is a fresh epoch. It may use the same verified decoder,
        // but an earlier gesture frame can no longer publish its timestamp.
        s.settling = op == "seek" && s.scrubbing
            && old.as_ref().is_some_and(|r| r.continuous_seek(&request));
        s.drafting=false;
        s.scrubbing = dragging;
        let carry = op == "play" && request.play && s.playing && request.audition.is_none()
            && old.as_ref().is_some_and(|r| {
                r.revision < request.revision && r.same_mix(&request.model, &request.pointer)
            });
        let retry = op == "retry";
        let resize = old.as_ref().is_some_and(|r| r.long != request.long);
        if op == "configure" && old.as_ref().is_some_and(|r| r.revision == request.revision) {
            if let Some(prior) = old.as_ref().filter(|v| v.audition.is_some()) {
                request.audition = prior.audition.clone();
                request.model = prior.model.clone();
            }
            request.play = s.playing;
            request.time = s.time;
        } else if carry {
            request.time = s.time;
        } else if !scrub {
            s.epoch += 1;
        }
        request.epoch = s.epoch;
        s.seq += 1;
        s.ready = s.ready && carry && !resize;
        s.time = request.time;
        s.playing = request.play;
        s.request = Some(request);
        s.error = None;
        s.audio_error = None;
        if !s.playing {
            s.peak = 0.
        }
        let frame = if op != "configure" && !scrub && !carry && !reuse_decode {
            s.frame_stop.take().map(|(_, token)| token)
        } else {
            None
        };
        let stop = if retry || resize { s.stop.take() } else { None };
        drop(s);
        if let Some(cancel) = frame {
            cancel.cancel()
        }
        if let Some(t) = stop {
            t.cancel()
        }
        self.deadline.interrupt();
        self.wake.notify_one();
        Ok(())
    }
    pub(crate) fn snapshot(&self, revision: u64) -> Option<Snapshot> {
        let s = self.data.lock().unwrap();
        let r = s.request.as_ref().filter(|r| r.revision == revision)?;
        Some(Snapshot {
            revision,
            audition: r.audition.is_some(),
            time: r.audition.as_ref().map_or(s.time, |a| a.original_time(s.time)),
            playing: s.playing,
            ready: s.ready,
            peak: s.peak,
            audio_error: s.audio_error.clone(),
            error: s.error.clone(),
            backend: s.backend,
        })
    }
}
#[derive(Default)]
struct Run {
    audio: Option<Playback>,
    epoch: u64,
    origin: Option<(Instant, f64)>,
    engine: Option<Engine>,
    frozen: Option<present::Presenter>,
    next: Option<Instant>,
    last: Option<Instant>,
    audio_error: Option<String>,
    previous: f64,
    shown: Option<Request>,
}
impl Run {
    // Release the decoder and scene now but keep the last flip chain until
    // the replacement has prepared its frame, even across interrupted opens.
    fn freeze(&mut self) {
        self.shown.take();
        if let Some(front) = self.engine.take().and_then(Engine::freeze) {
            self.frozen = Some(front);
        }
    }
    fn reset(&mut self) {
        self.audio.take();
        self.origin = None;
        self.audio_error = None;
        self.next = None;
    }
    fn tick(&mut self, h: &Host, r: &Request, seq: u64) -> Result<(), String> {
        let p = &h.preview;
        if self.epoch != r.epoch || !r.play {
            self.reset();
            self.epoch = r.epoch;
        }
        let target = Output::Preview(r.long);
        if !r.play
            && self.engine.is_some()
            && self.shown.as_ref().is_some_and(|last| {
                !last.play
                    && last.time == r.time
                    && last.blur == r.blur
                    && last.long == r.long
                    && last.guides == r.guides
                    && audio_only(&last.model, &r.model)
            })
        {
            self.shown = Some(r.clone());
            let mut s = p.data.lock().unwrap();
            if s.seq == seq {
                s.ready = true;
                s.peak = 0.;
                s.playing = false;
                s.time = r.time;
                drop(s);
                p.notify_frame();
            }
            return Ok(());
        }
        let reuse = match self.engine.as_mut() {
            Some(e) => e.refresh(r.model.clone(), &r.pointer, target)?,
            None => false,
        };
        if !reuse {
            self.freeze();
            let stop = Stop::default();
            {
                let mut s = p.data.lock().unwrap();
                if !s.preparing(r, seq) {
                    return Ok(());
                }
                s.stop = Some(stop.clone());
                s.opens += 1;
            }
            self.engine = Some(Engine::new(
                &h.home,
                r.model.clone(),
                &r.pointer,
                h.codecs()?,
                target,
                stop,
            )?);
        }
        if !p.data.lock().unwrap().preparing(r, seq) {
            return Ok(());
        }
        // Prepare the next frame as soon as the previous one is submitted.
        // Only the current render target is live. No readback or second
        // scene buffer, and presentation still follows the playback clock.
        let now = Instant::now();
        let deadline = self.next.unwrap_or(now);
        let sample_at = deadline.max(now);
        let mut t = r.time;
        if let Some((anchor, base)) = self.origin {
            t = base + sample_at.duration_since(anchor).as_secs_f64();
            if let Some(audio) = &self.audio {
                audio.set_gain(r.gain);
                if let Some(a) = audio.time() {
                    t = self
                        .previous
                        .max(a + sample_at.duration_since(now).as_secs_f64());
                    self.origin = Some((sample_at, t));
                }
                self.audio_error = audio.error();
            }
            t = t.max(self.previous).min(r.model.timeline.duration());
        }
        let end = r
            .audition
            .as_ref()
            .map_or(r.model.timeline.duration(), |a| a.end);
        t = t.min(end);
        let live = r.play && t < end;
        let engine = self.engine.as_mut().unwrap();
        let frame_stop = Stop::default();
        let (scrubbing, drafting) = {
            let mut s = p.data.lock().unwrap();
            if !s.compose(r, seq, self.last.map(|t| t.elapsed())) {
                return Ok(());
            }
            if s.scrubbing || s.settling { engine.enable_scrub_cache(s.settling); }
            s.frame_stop = Some((seq, frame_stop.clone()));
            (s.scrubbing, s.drafting)
        };
        let sr_draft = drafting && (r.model.metadata["VideoSR"] == true || r.model.metadata["CursorSR"] == true);
        let draw = if scrubbing || sr_draft {
            engine.prepare_scrub_tracking(
                t, r.blur, &frame_stop,
                || p.data.lock().unwrap().compose(r, seq, self.last.map(|t| t.elapsed())),
                |chosen| p.data.lock().unwrap().track_scrub(r, seq, chosen),
            )
        } else {
            engine.prepare_cancellable(t, live, r.blur, &frame_stop).map(|()| Some(t))
        };
        let seq = {
            let mut s = p.data.lock().unwrap();
            s.frame_stop = None;
            // A newer sequence can own the composition only if the decoder
            // actually returned its exact time within this same gesture.
            match &draw {
                Ok(Some(at)) if scrubbing && s.latest_scrub_time(r, seq) == Some(*at) => s.seq,
                _ => seq,
            }
        };
        if frame_stop.cancelled() && draw.is_err() {
            return Ok(());
        }
        let Some(drawn) = draw? else { return Ok(()) };
        t = drawn;
        if r.play && Instant::now()<deadline {
            engine.stage_display();
        }
        if r.play
            && !p.deadline.wait_until(deadline, || {
                p.data.lock().unwrap().accepts(r, seq)
            })
        {
            return Ok(());
        }
        {
            let s = p.data.lock().unwrap();
            if !s.compose(r, seq, self.last.map(|t| t.elapsed())) {
                return Ok(());
            }
        }
        if live && self.origin.is_none() {
            if !h.smoke {
                // Share the host's verified lease, including after idle release.
                match h.codecs().and_then(|codecs| {
                    Playback::start(
                        AudioRuntime::from_verified(codecs),
                        r.model.clone(),
                        r.pointer.clone(),
                        r.time,
                        r.gain,
                    )
                }) {
                    Ok(playback) => self.audio = Some(playback),
                    Err(e) => self.audio_error = Some(e),
                }
            }
            self.origin = Some((Instant::now(), r.time));
            self.previous = r.time;
        }

        // A pause, seek or project switch can supersede us during audio start.
        if r.play && !p.data.lock().unwrap().accepts(r, seq) {
            return Ok(());
        }
        
        if h.smoke && std::env::var_os("MIO_PROBE_REMOVAL").is_some() {
            let mut s=p.data.lock().unwrap();
            if !s.injected && s.scrub_frames>=4 {
                s.injected=true;
                return Err("DXGI_ERROR_DEVICE_REMOVED (injected)".into());
            }
        }
        self.previous = t;
        let child = p.child.load(Ordering::Acquire);
        if child != 0 {
            self.frozen.take();
            let frame=engine.present_composed(r.guides.as_ref().filter(|_| !r.play))?;
            {let guard=p.data.lock().unwrap(); if !guard.preparing(r,seq) && !guard.accepts(r,seq) {return Ok(())} *p.layer.lock().unwrap()=Some(frame);}
        } else if !cfg!(test) {
            return Err("未创建预览窗口".into());
        }
        self.last = Some(Instant::now());
        self.shown = Some(Request {
            play: live,
            time: t,
            ..r.clone()
        });
        let backend = engine.backend();
        if live {
            let period = Duration::from_secs_f64(1. / r.fps as f64);
            let at = self.next.unwrap_or_else(|| self.origin.unwrap().0);
            self.next = Some(mio_player::pacing::next_frame(at, Instant::now(), period));
        } else {
            self.audio.take();
            self.origin = None;
            self.next = None;
        }
        let mut s = p.data.lock().unwrap();
        // Present does not hold the state lock. Check again before publishing
        // its clock and meter. Keep the most recent model and controls intact.
        if s.drafting && s.preparing(r,seq){s.drafts+=1;}
        if s.scrubbing && s.preparing(r,seq) {
            s.scrub_frames += 1;
            s.surface_seeks = engine.surface_seeks();
            s.has_frame = true;
        }
        if s.accepts(r, seq) {
            if h.smoke{
                s.decode_path=engine.decode_path();
                if live{
                    let now=Instant::now();
                    if let Some(previous)=s.last_play.replace(now) {
                        if s.intervals.len()<4096{s.intervals.push((now-previous).as_secs_f64()*1000.);}
                    }else{s.intervals.clear()}
                }else{s.last_play=None}
            }
            s.frames += 1;
            s.settling = false;
            s.has_frame = true;
            s.ready = true;
            s.playing = live;
            s.time = t;
            s.backend = backend;
            s.peak = self.audio.as_ref().map_or(0., Playback::peak);
            s.audio_error = self.audio_error.clone();
            if !live && let Some(q) = &mut s.request {
                q.play = false;
                q.time = t;
            }
        }
        // Wake the UI after the same presentation's time and peak are visible.
        // Posting before updating these fields could leave the pin one frame behind.
        drop(s);
        if child != 0 { p.notify_frame(); }
        Ok(())
    }
}
impl Host {
    pub(crate) fn changed_appearance(&self, e: &crate::Editor) {
        self.crop.cancel(None);
        if !self.preview.retain_mix(e.history.current(), &e.automatic.full) {
            self.preview.invalidate(false);
        }
    }
}
fn audio_only(a: &Model, b: &Model) -> bool {
    if !std::ptr::eq(a.timeline.clips(), b.timeline.clips())
        || a.width != b.width
        || a.height != b.height
        || a.fps != b.fps
        || a.source_duration != b.source_duration
        || !a
            .visual
            .iter()
            .zip(&b.visual)
            .all(|(x, y)| Arc::ptr_eq(x, y))
    {
        return false;
    }
    const AUDIO: [&str; 5] = ["Volume", "SourceMuted", "Microphone", "Sounds", "Ducking"];
    let same = |x: &Model, y: &Model| {
        x.metadata.as_object().is_some_and(|obj| {
            obj.iter()
                .all(|(k, v)| AUDIO.contains(&k.as_str()) || y.metadata.get(k) == Some(v))
        })
    };
    (!Arc::ptr_eq(&a.music, &b.music)
        || AUDIO
            .iter()
            .any(|k| a.metadata.get(*k) != b.metadata.get(*k)))
        && same(a, b)
        && same(b, a)
}
fn worker(h: &Host) {
    let _scheduling = mio_player::pacing::PreviewThread::enter();
    let p = &h.preview;
    let mut run = Run::default();
    let mut seen = 0;
    loop {
        let mut s = p.data.lock().unwrap();
        // An in-flight reverse read may already have presented the latest move.
        if s.scrubbing && s.ready {
            seen = s.seq;
        }
        while !s.quit && seen == s.seq {
            if run.next.is_some() {
                break;
            } else if run.engine.is_some()
                || (s.request.is_none() && mio_gpu::adapter::has_idle_preview_device())
            {
                let grace = if cfg!(test) {
                    Duration::from_millis(1000)
                } else {
                    Duration::from_secs(4)
                };
                let (lock, idle) = p.wake.wait_timeout(s, grace).unwrap();
                s = lock;
                if idle.timed_out() && s.seq == seen && !s.quit {
                    let displayed = s.request.is_some() && s.has_frame && p.layer.lock().unwrap().is_some();
                    s.stop.take();
                    drop(s);
                    run.reset();
                    run.freeze();
                    run.frozen.take();
                    // The displayed DComp chain already owns this device. Keep
                    // only its cleared, reusable context while the editor is open.
                    // The decoder, rendering textures and shaders still expire.
                    if !displayed {
                        mio_gpu::adapter::release_idle_preview_device();
                    }
                    s = p.data.lock().unwrap();
                }
            } else {
                s = p.wake.wait(s).unwrap()
            }
        }
        if s.quit {
            return;
        }
        seen = s.seq;
        let req = s.request.clone();
        let retiring = std::mem::take(&mut s.retiring);
        drop(s);
        if retiring {
            mio_gpu::adapter::recover(0);
            run = Run::default();
            mio_gpu::adapter::release_idle_preview_device();
        }
        let Some(r) = req else {
            run.reset();
            continue;
        };
        let mut request = r;
        for attempt in 0..=3 {
            let Err(err) = run.tick(h, &request, seen) else { break };
            let lost = run.engine.as_ref().is_some_and(Engine::device_removed)
                || present::device_error(&err);
            run.reset();
            run.freeze();
            if lost { run.frozen.take(); }
            let mut s = p.data.lock().unwrap();
            if !s.lose_frame(seen,request.epoch){break}
            // Detach the failed device or terminal error before UI rebuild.
            // Normal idle freeze and scene replacement never enter this path.
            let failed=p.layer.lock().unwrap().take();
            if lost && attempt < 3 {
                request.time=s.time;
                drop(s);
                drop(failed);
                p.notify_frame();
                // Recreate once, then avoid the failed LUID, then try WARP.
                mio_gpu::adapter::recover(attempt + 1);
                continue;
            }
            s.playing = false;
            s.error = Some(err.clone());
            drop(s);
            drop(failed);
            run.frozen.take();
            p.notify_frame();
            if h.smoke {
                let _ = std::fs::write(h.home.join("smoke/error.txt"), err);
            }
            break;
        }
    }
}

pub(crate) fn preview_control(
    state: &crate::Shared,
    revision: u64,
    op: String,
    time: f64,
    long_edge: u32,
    fps: u32,
    volume: f32,
    still_blur: bool,
    cue: Option<usize>,
    after: Option<bool>,
    scrubbing: Option<bool>,
) -> Result<(), String> {
    if !time.is_finite()
        || !(160..=4096).contains(&long_edge)
        || !matches!(fps, 15 | 24 | 30 | 60)
        || !(0.0..=1.0).contains(&volume)
        || !matches!(
            op.as_str(),
            "play" | "pause" | "seek" | "configure" | "retry" | "audition"
        )
    {
        return Err("预览参数无效".into());
    }
    let editor = state.editor.lock().map_err(|_| "工程忙")?;
    let e = editor
        .as_ref()
        .filter(|e| e.revision == revision)
        .ok_or("过期的工程")?;
    let m = e.history.current();
    let mut time = time.clamp(0., m.timeline.duration());
    if op == "play" && time >= m.timeline.duration() - 0.005 {
        time = 0.
    }
    let audition = if op == "audition" {
        let listen = state.speech.listen(e, cue, after.unwrap_or(false))?;
        time = listen.start;
        Some(Arc::new(listen))
    } else {
        None
    };
    state.preview.submit(
        Request {
            model: audition
                .as_ref()
                .map_or_else(|| m.clone(), |a| Arc::new(a.model.clone())),
            audition,
            pointer: e.automatic.full.clone(),
            guides: None,
            revision,
            long: long_edge,
            fps,
            gain: volume,
            time,
            blur: still_blur,
            play: op == "play" || op == "audition",
            epoch: 0,
        },
        if op == "seek" && scrubbing == Some(true) { "scrub" } else { &op },
    )
}
pub(crate) fn preview_status(state: &crate::Shared, revision: u64) -> Result<Value, String> {
    state.preview.snapshot(revision).map(|s| json!(s)).ok_or_else(||"预览请求已过期".into())
}
impl Preview {
    pub fn cadence(&self)->Value{
        let (path,mut v)={let s=self.data.lock().unwrap();(s.decode_path,s.intervals.clone())};
        v.sort_by(f64::total_cmp);
        json!({"decode":path,"intervals":v.len(),"elapsedMs":v.iter().sum::<f64>(),
            "p50":v.get(v.len()/2),"p95":v.get(v.len()*95/100),"p99":v.get(v.len()*99/100),"max":v.last(),
            "over25ms":v.iter().filter(|&&x|x>25.).count()})
    }
    pub fn metrics(&self)->Value{let s=self.data.lock().unwrap();json!({"decode":s.decode_path,"injected":s.injected,"frames":s.frames,"drafts":s.drafts,"scrubs":s.scrub_frames,"surfaceSeeks":s.surface_seeks,"opens":s.opens})}}
