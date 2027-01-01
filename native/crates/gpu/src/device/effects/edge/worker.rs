//! One owned A8 buffer and row buffer move between the render thread and
//! this worker. No frame data, borrowed geometry, or D3D11 objects cross over.
use super::{Coverage, Request};
use std::{
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread::{Builder, JoinHandle},
};

type Job = (Request, Coverage);
type Completed = (Request, Coverage, Result<(), String>);

pub(super) struct Worker {
    jobs: Option<SyncSender<Job>>,
    done: Receiver<Completed>,
    thread: Option<JoinHandle<()>>,
    pending: bool,
}

impl Worker {
    pub(super) fn new() -> Option<Self> {
        let (jobs, tasks) = sync_channel::<Job>(1);
        let (reply, done) = sync_channel(1);
        let thread = Builder::new()
            .name("mio-loupe".into())
            .spawn(move || {
                while let Ok((request, mut coverage)) = tasks.recv() {
                    let result = coverage.draw(request);
                    if reply.send((request, coverage, result)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            jobs: Some(jobs),
            done,
            thread: Some(thread),
            pending: false,
        })
    }

    pub(super) fn begin(&mut self, request: Request, coverage: &mut Coverage) {
        // Only an aborted or superseded frame can leave a result here.
        // Reclaim the allocation but discard even an identical old result.
        let _ = self.take(request, coverage);
        match self.jobs.as_ref().unwrap().send((request, std::mem::take(coverage))) {
            Ok(()) => self.pending = true,
            Err(err) => *coverage = err.0.1,
        }
    }

    pub(super) fn take(
        &mut self,
        expected: Request,
        coverage: &mut Coverage,
    ) -> Option<Result<(), String>> {
        if !std::mem::take(&mut self.pending) {
            return None;
        }
        let (request, pixels, result) = self.done.recv().ok()?;
        *coverage = pixels;
        request.matches(expected).then_some(result)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // The single outstanding reply fits in the bounded channel even if
        // its frame was cancelled. Closing jobs therefore also releases recv.
        drop(self.jobs.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
