//! The + belongs to the empty part of its own annotation row. It never
//! takes pointer capture away from the normal marquee or playhead drag.
use super::*;

struct Gap {
    row: usize,
    left: usize,
    right: usize,
    start: f64,
    end: f64,
}

#[derive(Default)]
pub(super) struct MarkGaps {
    slots: Vec<Gap>,
    shown: Option<usize>,
    fade: Tween,
}

impl MarkGaps {
    pub(super) fn rebuild(&mut self, doc: &Value) {
        let mut marks: Vec<_> = array(&doc["layers"])
            .iter()
            .filter(|m| m["kind"] == "mark")
            .map(|m| {
                (
                    num(&m["row"]) as usize,
                    num(&m["start"]),
                    num(&m["end"]),
                    num(&m["index"]) as usize,
                )
            })
            .collect();
        marks.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let frame = 1. / gestures::rate(num(&doc["fps"]));
        for pair in marks.windows(2) {
            let (row, _, start, left) = pair[0];
            let (next, end, _, right) = pair[1];
            if row == next && end - start >= frame - 1e-6 {
                self.slots.push(Gap {
                    row,
                    left,
                    right,
                    start,
                    end,
                });
            }
        }
    }

    fn rect(&self, t: &LaneState, index: usize) -> Option<R> {
        let gap = self.slots.get(index)?;
        let line = t.row_rect(3, gap.row)?;
        let px = |sec: f64| t.tracks.0 + ((sec - t.scroll) * t.pps) as f32;
        let area = R(t.tracks.0, t.scroll_area.1, t.tracks.2, t.scroll_area.3);
        let r = paint::bounds(px(gap.start), px(gap.end), line.1, line.3).intersect(area);
        (r.2 >= 18. && r.3 >= 16.).then_some(r)
    }

    fn locate(&self, t: &LaneState, x: f32, y: f32) -> Option<(usize, bool)> {
        if self.slots.is_empty() || t.pps <= 0. || !t.scroll_area.contains(x, y) {
            return None;
        }
        let line = t
            .edges
            .partition_point(|&v| t.scroll_area.1 + v - t.vertical <= y);
        let (3, row) = t.row_at(line)? else {
            return None;
        };
        let at = t.scroll + (x - t.tracks.0) as f64 / t.pps;
        let i = self
            .slots
            .partition_point(|g| g.row < row || (g.row == row && g.end <= at));
        let r = self.rect(t, i)?;
        r.contains(x, y)
            .then(|| (i, r.center(26., 26.).contains(x, y)))
    }
}

impl SpanIndex {
    pub(super) fn paint_mark_gap(&mut self, b: &mut Board, t: &LaneState, viewport: R) {
        let gaps = &mut self.mark_gaps;
        if gaps.slots.is_empty() || !matches!(b.pressed, "" | "scrub_area" | "scrub") {
            gaps.shown = None;
            return;
        }
        let [x, y] = b.pointer;
        let hot = if b.hot == "scrub_area" && viewport.contains(x, y) {
            gaps.locate(t, x, y)
        } else {
            None
        };
        // A press that started on blank space must not arm a hidden +.
        if !b.pressed.is_empty() && hot.map(|(index, _)| index) != gaps.shown {
            gaps.shown = None;
            return;
        }
        if let Some((i, _)) = hot
            && gaps.shown != Some(i)
        {
            gaps.shown = Some(i);
            gaps.fade = Tween::at(false);
        }
        let Some(i) = gaps.shown else { return };
        let (amount, more) = gaps.fade.update(hot.is_some(), b.dt, 0.14, 3);
        b.more |= more;
        if amount <= 0. && hot.is_none() {
            gaps.shown = None;
            return;
        }
        let Some(r) = gaps.rect(t, i) else { return };
        let plus = hot.is_some_and(|(_, active)| active);
        let accent = labels::accent(b, 3);
        let radius = 8.5f32.min(r.3 * 0.5);
        b.k.rect(r, 0xb73a69, amount * if plus { 0.36 } else { 0.24 }, radius);
        b.k.edge(r, accent, amount * 0.35, radius, 1.);
        let tone = if plus { b.t.text } else { accent };
        b.k.icon("addLayer", r, 16., tone, amount);
        if r.2 > 180. && plus {
            let s = tr("沿用左侧标注|Reuse left annotation", b.lang);
            let width = b.k.text_width(s, 10., false);
            if width + 18. < r.2 * 0.5 {
                let _ = b.k.text(
                    s,
                    R(r.x() + 13., r.y() - 8., width + 2., 16.),
                    10.,
                    false,
                    0,
                    b.t.text,
                    amount,
                );
            }
        }
    }
}

impl Ui {
    pub(in crate::ui) fn mark_gap_at(&self, x: f32, y: f32) -> Option<(usize, bool)> {
        self.screen
            .spans
            .mark_gaps
            .locate(&self.screen.timeline, x, y)
    }

    pub(in crate::ui) fn insert_hovered_mark(&mut self, x: f32, y: f32) {
        let [a, b] = self.pt.origin;
        let Some((i, true)) = self.mark_gap_at(a, b) else {
            return;
        };
        let gaps = &self.screen.spans.mark_gaps;
        if gaps.shown != Some(i) || self.mark_gap_at(x, y) != Some((i, true)) {
            return;
        }
        let gap = &gaps.slots[i];
        let items = [gap.left, gap.right].map(|index| json!({"lane":3,"index":index}));
        self.enqueue(
            "edit_selection",
            json!({"revision":self.rev(),"op":"fill_mark_gap",
            "items":items,"time":gap.start,"value":0.}),
        );
    }
}
