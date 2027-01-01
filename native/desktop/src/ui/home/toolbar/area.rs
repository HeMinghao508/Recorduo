//! The selected area is session-local. A cancelled or failed pick never
//! replaces the previous source and never widens it to an entire display.
use super::*;
use mio_capture::source::{Source, Target};

impl Ui {
    pub(crate) fn clear_area_guide(&mut self) {
        self.lobby.area_guide = Default::default();
    }

    pub(crate) fn sync_area_guide(&mut self, recording: Option<&Source>) {
        use serde::Deserialize;
        let selected;
        let source = if self.hud() {
            // Once capture starts only the recorder's frozen target is authoritative.
            recording.filter(|_| self.hud_centered().is_some())
        } else if self.compact_home() && !self.window_pressed() && self.home_visible() {
            selected = self.lobby.sources.get(self.lobby.source)
                .map(|entry| &entry["source"])
                .filter(|s| s["kind"] == "region")
                .and_then(|s| Source::deserialize(s).ok());
            selected.as_ref()
        } else {
            None
        };
        let hwnd = self.hwnd();
        if let Err(reason) = self.lobby.area_guide.sync(hwnd, source) {
            self.error(&reason);
        }
    }

    pub(in crate::ui) fn pick_recording_area(&mut self) {
        if self.exit || self.lobby.started || self.busy || self.host.smoke { return; }
        self.abort();
        self.pop.exit_menu.clear();
        self.pop.until = None;
        self.toolbar_leave_pointer();
        self.clear_area_guide();
        let hints = [
            self.text("拖动调整 · Enter 确定|Drag to adjust · Enter to confirm"),
            self.text("请调整选区大小|Resize the selection"),
            self.text("自由比例|Free"),
            self.text("拖动框选，Esc 取消|Drag to select · Esc to cancel"),
            self.text("滚轮切换比例|Scroll to switch ratios"),
        ];
        let result = crate::shell::area_picker::pick_area(self.hwnd() as isize, hints);
        self.dirty = true;
        match result {
            Ok(target) => self.finish_area_pick(target),
            Err(message) => self.error(&message),
        }
    }

    pub(super) fn finish_area_pick(&mut self, target: Option<Target>) {
        let Some(target) = target else { return };
        let Source::Region { screen, rect, .. } = &target.source else { return };
        if !screen.contains_region(*rect) || !self.compact_home() || self.lobby.started { return; }
        let sources = &mut self.lobby.sources;
        let index = sources.iter().position(|v| v["source"]["kind"] == "region")
            .unwrap_or(sources.len());
        let entry = json!(target);
        if index == sources.len() { sources.push(entry); } else { sources[index] = entry; }
        self.select_source(index);
    }
}
