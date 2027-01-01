//! Resolve the pointer's original target against the accepted session. The
//! primary selection need not be the item that was grabbed in a group trim.
use super::*;

impl Ui {
    pub(in crate::ui) fn commit_timeline_drag(&mut self, x: f32) {
        let Some(g) = self.pt.gesture.as_ref() else {
            return;
        };
        let Some((lane, index)) = g.item else { return };
        let grip = strv(&self.pt.st["grip"]);
        let op = if lane == 0 && grip == "body" {
            "reorder"
        } else {
            grip
        };
        // Dragging vertically on the fixed video row must not reorder a
        // multi-selection whose clips happen to straddle the pointer.
        if op == "reorder" && self.pt.drag.abs() * self.screen.timeline.pps <= 3. {
            return;
        }
        if op != "reorder" && self.pt.drag.abs() < 1e-8 {
            self.seek(g.time, false);
            return;
        }
        let at = if op == "reorder" {
            self.track_time(x)
        } else {
            g.press
        };
        let request = json!({"revision":self.rev(),"op":op,"items":self.selected(),
            "time":at,"value":self.pt.drag,"grabbed":[lane,index]});
        let shift = gestures::drag_shift(grip, self.pt.drag);
        self.pause();
        self.enqueue("edit_selection", request);
        if lane != 0 && self.busy {
            self.screen.timeline.pending_shift = Some(shift);
        }
    }
    pub(in crate::ui) fn edit_landing(&mut self, op: &str, args: &Value, doc: &Value) {
        let action = strv(&args["op"]);
        let hz = gestures::rate(num(&doc["fps"]));
        let duration = num(&doc["duration"]);
        if op == "edit" {
            let index = num(&args["index"]) as usize;
            if action == "split" {
                let cut = (index + 1).min(array(&doc["clips"]).len().saturating_sub(1));
                self.screen.timeline.selection = vec![(0, cut)];
                self.screen.clock = num(&doc["clips"][cut]["start"]);
            } else if matches!(action, "trimLeft" | "trimRight") {
                self.screen.timeline.selection = vec![(0, index)];
                self.screen.clock = if action == "trimLeft" {
                    num(&doc["clips"][index]["start"])
                } else {
                    num(&args["time"]).min(duration)
                };
            }
            return;
        }
        if op != "edit_selection" {
            return;
        }
        let added = array(&doc["selection"]);
        let at = num(&args["time"]);
        match action {
            "remove_range" => self.screen.clock = at,
            "body" => {
                self.screen.clock = gestures::at_frame(at + num(&args["value"]), duration, hz)
            }
            "left" | "right" => {
                // Q/W position at the cut. A dragged right edge displays the
                // last frame inside the edited span, even on a sub-frame item.
                let Some(grab) = args["grabbed"].as_array() else {
                    self.screen.clock = at;
                    return;
                };
                let Some(row) =
                    selection::span(doc, num(&grab[0]) as usize, num(&grab[1]) as usize)
                else {
                    return;
                };
                let start = num(&row["start"]);
                self.screen.clock = if action == "left" {
                    start
                } else {
                    (num(&row["end"]) - 1. / hz).max(start)
                };
            }
            "reorder" | "duplicate" | "paste" | "insert_zoom" | "add_zoom" => {
                let mut earliest = f64::INFINITY;
                for item in added {
                    if let Some(row) = selection::span(
                        doc,
                        num(&item["lane"]) as usize,
                        num(&item["index"]) as usize,
                    ) {
                        earliest = earliest.min(num(&row["start"]));
                    }
                }
                if earliest.is_finite() {
                    self.screen.clock = earliest
                }
            }
            _ => {}
        }
    }
    pub(in crate::ui) fn reveal_edited_row(&mut self) {
        let Some(&(lane, id)) = self.screen.timeline.selection.last() else {
            return;
        };
        if lane == 0 {
            return;
        }
        let Some(item) = self.span(lane, id) else {
            return;
        };
        let row = num(&item["row"]) as usize;
        let t = &mut self.screen.timeline;
        let page = t.scroll_area.3;
        if page <= 0. || lane >= 5 || row >= t.row_counts[lane] {
            return;
        }
        let Some(top) = t.row_top(&self.prefs, lane, row) else { return };
        let height = t.row_height(&self.prefs, lane, row);
        if top < t.vertical || top + height > t.vertical + page {
            t.vertical = if height > page {
                if top > t.vertical || top + height < t.vertical + page {
                    top
                } else {
                    t.vertical
                }
            } else if top < t.vertical {
                top
            } else {
                top + height - page
            };
        }
    }
}
