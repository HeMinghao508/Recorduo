//! Commands share a single cancellable slot. Recognition runs against immutable
//! snapshots and commits only while this slot and its exact source are current.
pub mod options;
pub mod review;
use super::{Editor, Host, blocking};
use mio_transcription::{
    Cancel, Result,
    models::{self, Selection},
    narration,
    native::{self, Analysis, Task},
    recognition,
    review::Review,
};

use serde_json::{Value, json};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicU32, Ordering},
};

/// These jobs only access the model cache. They are independent of the timeline.
pub(crate) fn model_task(op: &str) -> bool {
    matches!(op, "download" | "verify")
}

#[derive(Default)]
pub struct Speech {
    work: Mutex<Option<Arc<Job>>>,
    // Native commands enter a queue before a worker acquires the lease.
    // Keep just the current generation here so an early Cancel cannot be lost.
    pending: Mutex<Option<Pending>>,
    idle: Condvar,
    review: Mutex<Option<Review>>,
}
struct Pending {
    generation: u64,
    cancelled: bool,
    // Approval belongs to one UI request, never a profile or a model path.
    download: Option<(String, u64)>,
}
struct Job {
    op: String,
    generation: u64,
    vad_approval: Option<u64>,
    cancel: Cancel,
    progress: AtomicU32,
}
impl Job {
    fn report(&self, value: f64) {
        if value.is_finite() && !self.cancel.is_cancelled() {
            self.progress.fetch_max(
                (value.clamp(0., 1.) * 1000.).floor().min(999.) as u32,
                Ordering::Relaxed,
            );
        }
    }
    fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err("语音任务已取消".into())
        } else {
            Ok(())
        }
    }
}
struct Lease<'a>(&'a Speech, Arc<Job>);
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut w = self.0.work.lock().unwrap();
        if w.as_ref().is_some_and(|j| Arc::ptr_eq(j, &self.1)) {
            w.take();
            self.0.idle.notify_all()
        }
    }
}
impl Speech {
    pub(crate) fn queue(&self, generation: u64) {
        self.queue_task(generation, None)
    }
    pub(crate) fn queue_task(&self, generation: u64, approval: Option<(&str, u64)>) {
        *self.pending.lock().unwrap() = Some(Pending {
            generation,
            cancelled: false,
            download: approval
                .filter(|(op, _)| matches!(*op, "review" | "cut" | "duck"))
                .map(|(op, revision)| (op.to_owned(), revision)),
        });
    }
    pub(crate) fn unqueue(&self, generation: u64) {
        self.pending
            .lock()
            .unwrap()
            .take_if(|p| p.generation == generation);
    }
    #[cfg(test)]
    fn start(&self, op: &str, generation: u64) -> Result<Lease<'_>> {
        self.acquire(op, generation, false)
    }
    fn acquire(&self, op: &str, generation: u64, queued: bool) -> Result<Lease<'_>> {
        let mut w = self.work.lock().map_err(|_| "语音任务不可用")?;
        if w.is_some() {
            self.unqueue(generation);
            return Err("请等待当前语音任务结束".into());
        }
        let pending = self
            .pending
            .lock()
            .unwrap()
            .take_if(|p| p.generation == generation);
        // Switching projects can supersede a queued request before it starts.
        if (queued && pending.is_none()) || pending.as_ref().is_some_and(|p| p.cancelled) {
            return Err("语音任务已取消".into());
        }
        let job = Arc::new(Job {
            op: op.to_owned(),
            generation,
            vad_approval: pending
                .and_then(|p| p.download)
                .filter(|(approved, _)| approved == op)
                .map(|(_, revision)| revision),
            cancel: Cancel::default(),
            progress: AtomicU32::new(0),
        });
        *w = Some(job.clone());
        Ok(Lease(self, job))
    }
    pub fn cancel(&self, generation: Option<u64>) {
        let work = self.work.lock().unwrap();
        if let Some(j) = work
            .as_ref()
            .filter(|j| generation.is_none_or(|g| g == j.generation))
        {
            j.cancel.cancel()
        }
        if let Some(p) = self
            .pending
            .lock()
            .unwrap()
            .as_mut()
            .filter(|p| generation.is_none_or(|g| g == p.generation))
        {
            p.cancelled = true;
        }
    }
    pub fn clear(&self) {
        self.cancel(None);
        self.review.lock().unwrap().take();
    }
    pub fn join(&self) {
        let mut w = self.work.lock().unwrap();
        while w.is_some() {
            w = self.idle.wait(w).unwrap()
        }
    }
}
pub(crate) fn speech_cancel(state: &crate::Shared, generation: u64) {
    state.speech.cancel(Some(generation));
}
pub(crate) fn speech_progress(state: &crate::Shared) -> Value {
    state.speech.work.lock().unwrap().as_ref().map(|j|json!({"op":j.op,"generation":j.generation,"progress":j.progress.load(Ordering::Relaxed)})).unwrap_or(Value::Null)
}
pub(crate) fn speech_run(
    state: &crate::Shared,
    op: String,
    generation: u64,
    revision: u64,
    head: f64,
) -> Result<Value> {
    let host = state.clone();
    // Reserve before handing off to the blocking pool so immediate cancellation works.
    let reserve = host.speech.acquire(&op, generation, true)?;
    let job = reserve.1.clone();
    let h = host.clone();
    let result = blocking(move || h.run_speech(&job, revision, head));
    drop(reserve);
    result
}
impl Host {
    fn run_speech(&self, job: &Job, revision: u64, head: f64) -> Result<Value> {
        let prefs = self.prefs()?;
        let home = self.profile();
        let selection = models::select(&home, prefs.model.as_deref().unwrap_or(""))?;
        let token = &job.cancel;
        job.check()?;
        let op = job.op.as_str();
        if model_task(op) {
            if op == "download" {
                if self.smoke {
                    return Err("自动测试不联网".into());
                }
                let Selection::BuiltIn(m) = selection else {
                    return Err("请选择内置模型".into());
                };
                m.ensure(&home, token, |v| job.report(v))?;
            }
            let valid = options::verified(&selection, &home, token)?;
            job.check()?;
            return Ok(
                json!({"valid":valid, "cached":valid || options::cached(&selection, &home)}),
            );
        }
        if !head.is_finite() || !matches!(op, "recognize" | "duck" | "review" | "cut") {
            return Err("语音任务参数无效".into());
        }
        let native = self.home.join("Speech");
        let ff = self.ffmpeg_dir();
        let (p, pointer) = {
            let guard = self.editor.lock().map_err(|_| "工程忙")?;
            let e = guard
                .as_ref()
                .filter(|e| e.revision == revision)
                .ok_or("工程已更新")?;
            (e.history.current().clone(), e.automatic.full.clone())
        };
        // A file's presence is only a hint. Verify once on this worker and pass
        // those same bytes to ONNX even if the file subsequently changes.
        let cached = if op != "recognize" && job.vad_approval != Some(revision) {
            let Some(model) = native::Silero::cached(&home, token)? else {
                job.check()?;
                return Ok(json!({"vadRequired":true}));
            };
            Some(model)
        } else {
            None
        };
        if self.smoke {
            return Err("自动测试仅允许模拟推理".into());
        }
        let _lease = self.codecs()?;
        if op == "recognize" {
            let decoder = if matches!(selection, Selection::Local(_))
                && !options::verified(&selection, &home, token)?
            {
                None
            } else {
                native::Whisper::open_checked(&native, &home, &selection, token)?
            };
            let Some(mut decoder) = decoder else {
                job.check()?;
                let notice = match selection {
                    Selection::Local(_) => "请选择有效的本地 GGML 模型|Choose a valid local GGML model",
                    Selection::BuiltIn(_) => "模型缺失或校验失败，请重新下载。|Model missing or invalid. Download again.",
                };
                return Ok(json!({
                    "valid":false, "cached":options::cached(&selection, &home), "notice":notice
                }));
            };
            let cues = recognition::mixed(
                &p,
                &pointer,
                &ff,
                &prefs.language,
                &mut decoder,
                token,
                |v| job.report(v),
            )?;
            let mut lock = self.editor.lock().map_err(|_| "工程忙")?;
            let e = current(&mut lock, revision)?;
            let _active = self.speech.work.lock().unwrap();
            job.check()?;
            let Some(start) = recognition::commit(&mut e.history, &p, &cues, token)? else {
                return Ok(json!({"notice":"empty"}));
            };
            return Ok(post(e, start, Some(cues.len())));
        }
        let task = if op == "duck" {
            if p.music.is_empty() {
                return Err("请先添加配乐".into());
            }
            Task::Ducking
        } else {
            Task::Pauses {
                minimum: prefs.minimum_pause,
                keep: prefs.keep_gap,
            }
        };
        let report = |v| job.report(v);
        let outcome = if let Some(model) = cached {
            model.analyze(task, &p, &native, &ff, token, report)?
        } else if job.vad_approval == Some(revision) {
            native::analyze(task, &p, &native, &home, &ff, token, report)?
        } else {
            return Err("未确认下载 Silero VAD".into());
        };
        self.install_analysis(job, revision, head, p, pointer, outcome)
    }
    // Check the original revision even when analysis returns no usable regions.
    // A late "no speech" must not replace feedback for a different document.
    fn install_analysis(
        &self,
        job: &Job,
        revision: u64,
        head: f64,
        p: Arc<mio_core::model::Model>,
        pointer: Arc<mio_pointer::PointerTrack>,
        outcome: Analysis,
    ) -> Result<Value> {
        job.check()?;
        let token = &job.cancel;
        let op = job.op.as_str();
        let plan = match outcome {
            Analysis::Regions(spans) => {
                let mut lock = self.editor.lock().map_err(|_| "工程忙")?;
                let e = current(&mut lock, revision)?;
                let _active = self.speech.work.lock().unwrap();
                job.check()?;
                if !narration::commit_regions(&mut e.history, &p, &spans, token)? {
                    return Ok(json!({"notice":"empty"}));
                }
                return Ok(post(e, head, None));
            }
            Analysis::Pauses(found) => {
                if !found.has_speech || found.cuts.is_empty() {
                    let mut lock = self.editor.lock().map_err(|_| "工程忙")?;
                    let e = current(&mut lock, revision)?;
                    if !Arc::ptr_eq(&p, e.history.current()) {
                        return Err("口播分析已过期".into());
                    }
                    job.check()?;
                    return Ok(json!({"notice":if found.has_speech {"short"} else {"empty"}}));
                }
                Review::new(&p, pointer.clone(), found.cuts, token)?
            }
        };
        let mut lock = self.editor.lock().map_err(|_| "工程忙")?;
        let e = current(&mut lock, revision)?;
        let _active = self.speech.work.lock().unwrap();
        job.check()?;
        if !Arc::ptr_eq(&p, e.history.current())
            || !plan.matches(e.history.current(), &e.automatic.full)
        {
            return Err("口播分析已过期".into());
        }
        if op == "cut" && plan.count() > 0 {
            let at = plan.apply(&mut e.history, &pointer, head)?;
            self.speech.review.lock().unwrap().take();
            let mut response = post(e, at, None);
            response["protectedCount"] = plan.protected().into();
            return Ok(response);
        }
        let response = review::describe(&plan);
        *self.speech.review.lock().unwrap() = Some(plan);
        Ok(response)
    }
}
#[cfg(test)]
pub(crate) fn generated_download(
    host: &crate::Shared,
    args: &Value,
    transfer: impl FnOnce(&dyn Fn(f64) -> Result<()>) -> Result<()>,
) -> Result<Value> {
    assert!(host.smoke && args["op"] == "download");
    let lease = host
        .speech
        .start("download", args["generation"].as_u64().unwrap())?;
    transfer(&|fraction| {
        lease.1.report(fraction);
        lease.1.check()
    })?;
    let installed = models::TINY.installed(&host.profile(), &lease.1.cancel)?;
    lease.1.check()?;
    Ok(json!({"cached": installed, "valid": installed}))
}
#[cfg(test)]
pub(crate) fn generated_analysis(
    host: &crate::Shared,
    args: &Value,
    outcome: Analysis,
) -> Result<Value> {
    let revision = args["revision"].as_u64().unwrap();
    let lease = host.speech.start(
        args["op"].as_str().unwrap(),
        args["generation"].as_u64().unwrap(),
    )?;
    let (model, pointer) = {
        let lock = host.editor.lock().unwrap();
        let e = lock.as_ref().unwrap();
        (e.history.current().clone(), e.automatic.full.clone())
    };
    host.install_analysis(
        &lease.1,
        revision,
        args["head"].as_f64().unwrap(),
        model,
        pointer,
        outcome,
    )
}

fn current(lock: &mut Option<Editor>, revision: u64) -> Result<&mut Editor> {
    lock.as_mut()
        .filter(|e| e.revision == revision)
        .ok_or_else(|| "工程已更新".into())
}
fn post(e: &mut Editor, time: f64, count: Option<usize>) -> Value {
    e.track_history_change();
    json!({"session":e.session(),"head":time,"count":count})
}
#[cfg(test)]
mod test_boundaries;
#[cfg(test)]
mod tests;

#[test]
fn speech_cancel_before_worker_start_respects_generation_and_shutdown() {
    let s = Speech::default();
    s.queue(5);
    s.cancel(Some(5));
    assert_eq!(
        s.start("recognize", 5).err().as_deref(),
        Some("语音任务已取消")
    );
    s.queue(6);
    s.cancel(Some(5));
    let lease = s.start("review", 6).unwrap();
    lease.1.check().unwrap();
    s.cancel(Some(6));
    assert!(lease.1.check().is_err());
    drop(lease);
    s.queue(7);
    s.cancel(None);
    assert!(s.start("download", 7).is_err());
    s.queue(8);
    s.unqueue(8);
    s.cancel(None);
    assert!(s.start("verify", 8).is_ok());
}
