//! Group neighbouring items without sorting. Project order determines z-order
//! and hit priority, and a long annotation can span many shorter neighbours.
use super::*;

const GROUP: usize = 32;

struct Block {
    items: std::ops::Range<usize>,
    start: f64,
    end: f64,
}

#[derive(Default)]
pub(in crate::ui) struct SpanIndex {
    pub(super) mark_gaps: super::mark_gap::MarkGaps,
    lanes: [Vec<Block>; 5],
    counts: [usize; 2],
}

fn counts(doc: &Value) -> [usize; 2] {
    [array(&doc["clips"]).len(), array(&doc["layers"]).len()]
}

impl SpanIndex {
    pub(super) fn lengths_changed(&self, doc: &Value) -> bool {
        self.counts != counts(doc)
    }

    pub(in crate::ui) fn rebuild(&mut self, doc: &Value) -> [usize; 5] {
        *self = Self { counts: counts(doc), ..Default::default() };
        self.mark_gaps.rebuild(doc);
        let mut rows = [1; 5];
        for (i, c) in array(&doc["clips"]).iter().enumerate() {
            self.add(0, i, c);
        }
        for (i, c) in array(&doc["layers"]).iter().enumerate() {
            let k = lane(c);
            if k != 0 {
                rows[k] = rows[k].max((num(&c["row"]) as usize).min(9999) + 1);
                self.add(k, i, c);
            }
        }
        rows
    }

    fn add(&mut self, k: usize, i: usize, c: &Value) {
        let start = num(&c["start"]);
        let end = num(&c["end"]);
        let blocks = &mut self.lanes[k];
        if let Some(tail) = blocks.last_mut()
            && tail.items.end == i && tail.items.len() < GROUP
        {
            tail.items.end += 1;
            tail.start = tail.start.min(start);
            tail.end = tail.end.max(end);
        } else {
            blocks.push(Block { items: i..i + 1, start, end });
        }
    }

    pub(super) fn has_zooms(&self) -> bool {
        !self.lanes[1].is_empty()
    }

    // Keep both the original and the translated or resized ghost. Never
    // exclude a tiny clip whose 1.5 DIP minimum width crosses the boundary.
    pub(super) fn candidates(&self, k: usize, origin: f64, width: f32, pps: f64, shift: [f64; 2])
        -> impl DoubleEndedIterator<Item = usize> + '_ {
        let left = origin - 3. / pps;
        let right = origin + (width as f64 + 3.) / pps;
        self.lanes[k].iter().filter(move |b| {
            b.end >= left && b.start <= right
                || b.end + shift[1] >= left && b.start + shift[0] <= right
        }).flat_map(|b| b.items.clone())
    }
}

impl LaneState {
    pub(super) fn viewport_key(&self) -> (f64, f64, f32, bool) {
        (self.pps, self.scroll, self.vertical, self.zoom > 1.)
    }

    // Scroll indices follow the visual order, while clip IDs retain their lane and row.
    pub(super) fn layer_row(&self, index: usize) -> Option<(usize, usize, R)> {
        let (lane, row) = self.row_at(index)?;
        Some((lane, row, self.row_rect(lane, row)?))
    }

    fn clip_viewport(&self, lane: usize) -> R {
        if lane == 0 {
            self.tracks
        } else {
            R(self.tracks.0, self.scroll_area.1, self.tracks.2, self.scroll_area.3)
        }
    }

    fn clip_rect(&self, item: &Value, line: R) -> R {
        let px = |s: f64| self.tracks.0 + ((s - self.scroll) * self.pps) as f32;
        paint::bounds(px(num(&item["start"])), px(num(&item["end"])), line.1, line.3)
    }
}

impl Ui {
    // A keyboard context action follows its item, never the clip now lying
    // under the previous screen position. Respect clipping and popovers.
    pub(in crate::ui) fn focused_clip_rect(&self) -> Option<R> {
        let t = &self.screen.timeline;
        let (lane, index) = self.pt.focus.strip_prefix("clip:")?.split_once(':')?;
        let lane: usize = lane.parse().ok()?;
        let item = self.span(lane, index.parse().ok()?)?;
        let row = if lane == 0 { 0 } else { (num(&item["row"]) as usize).min(9999) };
        let line = t.row_rect(lane, row)?;
        let r = t.clip_rect(item, line).intersect(t.clip_viewport(lane));
        (r.2 > 0. && r.3 > 0. && self.hit(r.x(), r.y())?.id == self.pt.focus).then_some(r)
    }

    // Several wheel, pan and press events can arrive before the next draw.
    // Recheck only a topmost track hit and only when its projection changed.
    pub(in crate::ui) fn track_hit(&self, painted: Option<&Hit>, x: f32, y: f32) -> Option<Hit> {
        let t = &self.screen.timeline;
        let tracks = t.tracks;
        let body = t.scroll_area;
        if t.painted == t.viewport_key() || t.pps <= 0. || y < tracks.1
            || x < body.0 || x >= body.right()
            || painted.is_some_and(|h| !(h.id.starts_with("clip:") || h.id.starts_with("row:")
                || h.id.starts_with("row_size:")
                || matches!(h.id.as_str(), "zoom_gap" | "scrub_area" | "t_scroll" | "v_scroll")))
        {
            return painted.cloned();
        }
        // Crossing fit can expose a previously empty 2 DIP strip or remove it.
        if painted.is_none() && (t.painted.3 == (t.zoom > 1.) || !self.editing() || !self.pop.dialog.is_empty()) {
            return None;
        }
        if y >= tracks.bottom() {
            if t.zoom <= 1. { return None }
            let (bar, r) = t.horizontal_bar(self.duration().max(0.01));
            return r.contains(x, y).then(|| Hit {
                id: "t_scroll".into(), r, meta: bar.meta(), ..Default::default()
            });
        }
        if let Some((bar, r)) = t.vertical_bar() && r.contains(x, y) {
            return Some(Hit { id: "v_scroll".into(), r, meta: bar.meta(), ..Default::default() });
        }
        let inner = R(body.0, tracks.1, body.2, tracks.3);
        let mut background = Hit { id: "scrub_area".into(), r: inner, ..Default::default() };
        let idx = t.edges.partition_point(|&edge| body.1 + edge - t.vertical <= y);
        if x < tracks.0 {
            // A pinned video divider extends 5 DIP into the scrolling region.
            if y < body.1 || painted.is_some_and(|h| {
                matches!(h.id.as_str(), "row_size:0:0" | "row_size:compact")
            }) {
                return painted.cloned();
            }
            let gutter = tracks.0 - body.0;
            for n in [idx, idx.saturating_sub(1)] {
                let Some((k, i, line)) = t.layer_row(n) else { continue };
                let r = rows::divider(body.0, gutter, line.bottom()).intersect(body);
                if line.bottom() >= body.1 && line.bottom() <= body.bottom() && r.contains(x, y) {
                    return Some(Hit {
                        id: format!("row_size:{}", rows::key(k, i, t.mini)), r, meta: json!(line.3),
                        tip: self.text("拖动调整轨道高度，双击恢复默认|Drag to resize track · Double-click to reset").into(),
                        ..Default::default()
                    });
                }
            }
            if let Some((k, i, line)) = t.layer_row(idx) {
                let r = R(line.0, line.1, gutter, line.3).intersect(body);
                return Some(Hit {
                    id: format!("row:{k}:{i}"), r, meta: json!(k), tip: paint::row_name(k, i, self.locale()),
                    ..Default::default()
                });
            }
            return Some(background);
        }
        if x >= tracks.right() { return Some(background) }
        let (lane, row, line) = if y < body.1 {
            (0, 0, t.row_rect(0, 0)?)
        } else {
            let Some(line) = t.layer_row(idx) else { return Some(background) };
            line
        };
        let viewport = t.clip_viewport(lane);
        if lane == 1 {
            background.id = "zoom_gap".into();
            background.tip = self.text(ZOOM_GAP_TIP).into();
            background.r = R(tracks.0, line.1, tracks.2, line.3).intersect(viewport);
        }
        let items = array(&self.screen.doc[if lane == 0 { "clips" } else { "layers" }]);
        let time = t.scroll + (x - tracks.0) as f64 / t.pps;
        // Traverse in reverse paint order, including minimum-width overlaps.
        self.screen.spans.candidates(lane, time, 0., t.pps, [0.; 2]).rev().find_map(|n| {
            let item = items.get(n)?;
            if lane != 0 && (num(&item["row"]) as usize).min(9999) != row { return None }
            let rect = t.clip_rect(item, line);
            let r = rect.intersect(viewport);
            if !r.contains(x, y) { return None }
            let index = if lane == 0 { n } else { num(&item["index"]) as usize };
            Some(Hit {
                id: format!("clip:{lane}:{index}"), r, meta: paint::clip_meta(lane, index, rect),
                ..Default::default()
            })
        }).or(Some(background))
    }
}

#[test]
fn unordered_spans_keep_draw_order_and_dragged_offscreen_ghosts() {
    let mut layers: Vec<Value> = (0..4096).map(|i|
        json!({"kind":"caption","start":i,"end":i as f64 + 0.1})
    ).collect();
    layers[70] = json!({"kind":"mark","start":1.,"end":4080.,"row":2});
    layers[108] = json!({"kind":"caption","start":3000.01,"end":3000.02});
    let mut index = SpanIndex::default();
    let rows = index.rebuild(&json!({"layers":layers}));
    assert_eq!(rows, [1, 1, 1, 3, 1]);
    let items = |k, offset| index.candidates(k, 3000., 900., 450., offset).collect::<Vec<_>>();
    let fixed = items(2, [0., 0.]);
    assert!(fixed.contains(&108) && fixed.contains(&3000) && !fixed.contains(&500));
    assert!(fixed.len() <= 3 * GROUP && fixed.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(items(3, [0., 0.]), [70]);
    for delta in [[2500., 2500.], [0., 2500.], [-500., 0.]] {
        let moving = items(2, delta);
        assert!(moving.contains(&3000) && moving.contains(&if delta[0] < 0. {3500} else {500}));
    }
    index.rebuild(&json!({"layers":[{"kind":"zoom","start":2999.996,"end":2999.997}]}));
    assert!(index.has_zooms());
    assert_eq!(index.candidates(1, 3000., 900., 450., [0.; 2]).count(), 1);
    assert_eq!(index.candidates(2, 3000., 900., 450., [0.; 2]).count(), 0);
}
