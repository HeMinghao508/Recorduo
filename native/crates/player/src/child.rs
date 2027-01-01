use super::Result;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::{Child, Command},
    ptr::null,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::System::JobObjects::*;

#[derive(Default)]
struct Group {
    cancelled: AtomicBool,
    media: mio_media::Cancellation,
    jobs: Mutex<Vec<Weak<Job>>>,
    children: Mutex<Vec<Weak<Group>>>,
}
#[derive(Clone, Default)]
pub struct Stop(Arc<Group>);
impl Stop {
    pub(crate) fn media(&self) -> mio_media::Cancellation {
        self.0.media.clone()
    }
    pub(crate) fn fork(&self) -> Result<Self> {
        let child = Self::default();
        let mut list = self.0.children.lock().unwrap();
        self.check()?;
        list.retain(|v| v.strong_count() > 0);
        list.push(Arc::downgrade(&child.0));
        Ok(child)
    }
    pub fn cancel(&self) {
        self.0.media.cancel();
        if self.0.cancelled.swap(true, Ordering::AcqRel) {
            return;
        }
        for child in self
            .0
            .children
            .lock()
            .unwrap()
            .iter()
            .filter_map(Weak::upgrade)
        {
            Self(child).cancel()
        }
        for job in self.0.jobs.lock().unwrap().iter().filter_map(Weak::upgrade) {
            job.abort()
        }
    }
    pub fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        if self.cancelled() {
            Err("已取消".into())
        } else {
            Ok(())
        }
    }
    fn add(&self, job: &Arc<Job>) -> Result<()> {
        let mut jobs = self.0.jobs.lock().unwrap();
        self.check()?;
        jobs.retain(|job| job.strong_count() > 0);
        jobs.push(Arc::downgrade(job));
        Ok(())
    }
}
struct Job(OwnedHandle);
impl Job {
    fn new() -> Result<Self> {
        // SAFETY: private unnamed job, owns only the process created below and its children.
        unsafe {
            let h = CreateJobObjectW(null(), null());
            if h.is_null() {
                return Err(last());
            }
            let job = Self(OwnedHandle::from_raw_handle(h));
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            ) == 0
            {
                return Err(last());
            }
            Ok(job)
        }
    }
    fn abort(&self) {
        unsafe {
            TerminateJobObject(self.0.as_raw_handle(), 1);
        }
    }
}
pub(crate) fn last() -> String {
    std::io::Error::last_os_error().to_string()
}
pub(crate) struct Worker {
    pub process: Child,
    job: Arc<Job>,
}
impl Worker {
    pub fn start(command: &mut Command, stop: &Stop) -> Result<Self> {
        stop.check()?;
        let job = Arc::new(Job::new()?);
        let mut process = command.spawn().map_err(|e| e.to_string())?;
        // SAFETY: both handles are live, and the worker waits for the parent's handshake.
        if unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), process.as_raw_handle()) } == 0
        {
            let e = last();
            let _ = process.kill();
            let _ = process.wait();
            return Err(e);
        }
        let owner = Self { process, job };
        stop.add(&owner.job)?;
        Ok(owner)
    }
    pub(crate) fn interrupt(&self) {
        self.job.abort()
    }
    pub fn also_cancel_with(&self, stop: &Stop) -> Result<()> {
        stop.add(&self.job)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.job.abort();
        let _ = self.process.wait();
    }
}

/// The worker's lifetime job stays registered with its playback session.
/// A scrub request borrows that job only for its blocking read, so cancelling
/// it after a successful delivery cannot tear down a subsequent request.
pub(crate) struct RequestLease {
    stop: Stop,
    job: Weak<Job>,
}
impl Drop for RequestLease {
    fn drop(&mut self) {
        let mut jobs = self.stop.0.jobs.lock().unwrap();
        if let Some(i) = jobs.iter().rposition(|job| Weak::ptr_eq(job, &self.job)) {
            jobs.swap_remove(i);
        }
    }
}
impl Worker {
    pub(crate) fn during_request(&self, request: &Stop) -> Result<RequestLease> {
        request.add(&self.job)?;
        Ok(RequestLease {
            stop: request.clone(),
            job: Arc::downgrade(&self.job),
        })
    }
}
