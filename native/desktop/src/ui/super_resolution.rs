//! Keep model and cursor notifications off the timeline's frame loop.
use super::Ui;
use crate::sr;

pub(super) struct Monitor {
    status: &'static str,
    engine: &'static str,
    revision: u64,
    pending: bool,
}

impl Ui {
    pub(super) fn sync_sr(&mut self, retry: bool) {
        if self.screen.doc["videoSR"] != true && self.screen.doc["cursorSR"] != true {
            self.screen.sr = None;
            return;
        }
        if self.screen.sr.is_some() && !retry {
            return;
        }
        self.screen.sr = Some(Monitor {
            status: sr::status(),
            engine: sr::engine(),
            revision: mio_gpu::sr::revision(),
            pending: false,
        });
        if !(cfg!(test) && self.host.smoke) {
            sr::request(&self.host.profile(), retry);
        }
    }

    // Runs only on the existing low-frequency job timer. A completed model
    // or cursor may need a new still, never an interruption of live playback.
    pub(super) fn poll_sr(&mut self) {
        let Some(m) = &mut self.screen.sr else { return };
        let (status, engine) = (sr::status(), sr::engine());
        if (m.status, m.engine) != (status, engine) {
            m.pending |= status == "ready" && m.status != "ready";
            m.status = status;
            m.engine = engine;
            self.dirty |= self.screen.right.page == "motion";
        }
        if self.screen.doc["cursorSR"] == true {
            let revision = mio_gpu::sr::revision();
            m.pending |= revision != m.revision;
            m.revision = revision;
        }
        if !m.pending
            || self.screen.playing
            || !self.screen.status.ready
            || self.busy
            || self.pt.down.is_some()
            || self.screen.drag_value.is_some()
            || self.screen.canvas_commit.is_some()
            || self.screen.audition_origin.is_some()
            || !self.pop.dialog.is_empty()
        {
            return;
        }
        m.pending = false;
        self.transport("seek", false);
    }
}
