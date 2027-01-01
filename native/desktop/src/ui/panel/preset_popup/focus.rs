use super::*;
use std::ptr::null_mut;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};

fn component(id: &str) -> bool {
    id.starts_with("preset:") || id.starts_with("preset_") || id == "scroll:presets"
}

// Traverse all rows, including those virtualized out of the current hit list.
fn next_target(count: usize, current: &str, back: bool) -> (String, Option<usize>) {
    let name = || ("preset_save".into(), None);
    let save = || ("preset:add:0".into(), None);
    let row = |i: usize, action: &str| (format!("preset:{action}:{i}"), Some(i));
    let last = |i| row(i, "delete");
    let tail = || count.checked_sub(1).map_or_else(save, last);
    if current == "preset_save" {
        return if back { tail() } else { save() };
    }
    if current == "preset:add:0" {
        return if back || count == 0 {
            name()
        } else {
            row(0, "apply")
        };
    }
    let parsed = current
        .strip_prefix("preset:")
        .and_then(|s| s.split_once(':'))
        .and_then(|(op, i)| Some((op, i.parse::<usize>().ok()?)))
        .filter(|(_, i)| *i < count);
    let Some((op, i)) = parsed else {
        return if back { tail() } else { name() };
    };
    let ops = ["apply", "default", "update", "rename", "delete"];
    if let Some(n) = ops.iter().position(|&x| x == op) {
        if back && n > 0 {
            return row(i, ops[n - 1]);
        }
        if !back && n + 1 < ops.len() {
            return row(i, ops[n + 1]);
        }
    }
    if back {
        i.checked_sub(1).map_or_else(save, last)
    } else if i + 1 < count {
        row(i + 1, "apply")
    } else {
        name()
    }
}

impl Ui {
    fn advance_preset(&mut self, back: bool) {
        let d = &mut self.screen.right;
        let (id, row) = next_target(array(&d.values["rows"]).len(), &self.pt.focus, back);
        if let Some(i) = row {
            let top = 56. * i as f32;
            let visible = preset_list(d.area).3.max(54.);
            d.y = d.y.clamp((top + 54. - visible).max(0.), top).min(d.max);
        }
        self.pt.focus = id;
        self.dirty = true;
    }

    // Transfer focus only between our own active window and its native EDIT.
    // Reuse the same child, selection and IME context throughout a rename.
    fn rename_focus(&mut self, back: bool, from_entry: bool) {
        let id = match (from_entry, self.pt.focus.as_str(), back) {
            (true, _, false) => "cancel",
            (true, _, true) => "ok",
            (false, "cancel", false) => "ok",
            (false, "ok", true) => "cancel",
            _ => "",
        };
        self.pt.focus = id.into();
        self.dirty = true;
        let parent = self.hwnd();
        if parent.is_null() {
            return;
        }
        unsafe {
            let focus = GetFocus();
            let edit = FindWindowExW(
                parent,
                null_mut(),
                windows_sys::core::w!("EDIT"),
                std::ptr::null(),
            );
            if !edit.is_null() {
                if id.is_empty() && focus == parent {
                    SetFocus(edit);
                } else if !id.is_empty() && focus == edit {
                    SetFocus(parent);
                }
            }
        }
    }

    pub(crate) fn preset_entry_tab(&mut self, back: bool) -> bool {
        if self.screen.right.page != "presets"
            || self.pop.dialog != "input"
            || self.pop.action != "preset_name"
        {
            return false;
        }
        if self.busy || self.pt.down.is_some() {
            return true;
        }
        if self.creating_preset() {
            self.screen.right.values["draft"] = json!(self.pop.input);
            self.cancel();
            self.advance_preset(back);
        } else {
            self.rename_focus(back, true)
        }
        true
    }

    pub(in crate::ui) fn preset_tab(&mut self, back: bool) -> bool {
        if self.screen.right.page != "presets" || !self.pop.menu.is_empty() {
            return false;
        }
        if self.busy || self.pt.down.is_some() {
            return true;
        }
        if !self.pop.dialog.is_empty() {
            if self.pop.dialog != "input" || self.pop.action != "preset_name" {
                return false;
            }
            if self.creating_preset() || self.pt.focus.is_empty() {
                return self.preset_entry_tab(back);
            }
            self.rename_focus(back, false);
            return true;
        }
        if self.screen.right.values["pending"].is_object() {
            return self.preset_key(9);
        }
        self.advance_preset(back);
        true
    }

    pub(super) fn release_preset_interaction(&mut self) {
        // Deactivation can already have cancelled the EDIT before we release
        // the card. Retire its stale draft and hit targets in either order.
        let input =
            self.pop.action == "preset_name" && matches!(self.pop.dialog.as_str(), "" | "input");
        if input {
            if self.pop.dialog == "input" {
                self.cancel();
            }
            self.pop.input.clear();
            self.pop.action.clear();
            self.pop.form = Value::Null;
            self.pop.text_rect = R::default();
        }
        let owned = |id: &str| component(id) || input && matches!(id, "ok" | "cancel" | "dismiss");
        if owned(self.drag()) {
            self.pt.down = None;
            self.pt.st = Value::Null;
            self.pt.drag = 0.;
            self.pt.moved = false;
            self.pt.gesture = None;
            self.pt.repeat = None;
        }
        if owned(&self.pt.hover) {
            self.pt.hover.clear();
            self.pt.entered = None
        }
        self.hits.retain(|h| !owned(&h.id));
    }

    pub(crate) fn retire_presets(&mut self, restore_focus: bool) {
        let open = self.screen.right.page == "presets";
        let closing = self.screen.right.presets.is_some();
        if !open && !closing {
            if !restore_focus && (self.pt.focus == "panel:presets" || component(&self.pt.focus)) {
                self.pt.focus.clear();
                self.dirty = true;
            }
            return;
        }
        self.release_preset_interaction();
        if open {
            restore(&mut self.screen.right, false)
        }
        self.screen.right.presets = None;
        self.motion.retain(|id, _| !component(id));
        if open || component(&self.pt.focus) || self.pt.focus == "panel:presets" {
            self.pt.focus = if restore_focus && self.editing() {
                "panel:presets".into()
            } else {
                String::new()
            };
        }
        self.dirty = true;
    }
}
