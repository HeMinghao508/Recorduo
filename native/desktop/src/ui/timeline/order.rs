//! Row positions are a workspace preference. A drag never renumbers project
//! items, changes their time mapping, or changes the renderer's layer order.
use super::*;

type Row = (usize, usize);

#[derive(Default)]
pub(in crate::ui) struct Order {
    counts: [usize; 5],
    rows: Vec<Row>,
    index: [Vec<usize>; 5],
    scrolling: Option<Instant>,
}

impl Order {
    fn rebuild(&mut self, mut counts: [usize; 5], saved: &Value) {
        self.rows.clear();
        self.counts = counts;
        // Video and its recorded audio always occupy the fixed header.
        // Older preferences may list video anywhere in the movable rows.
        counts[0] = 0;
        for (slots, count) in self.index.iter_mut().zip(counts) {
            slots.clear();
            slots.resize(count, usize::MAX);
        }
        // Ignore duplicates and rows absent in this project. A newly created
        // subrow starts beside its predecessor until the user moves it.
        let mut add = |lane: usize, row: usize| {
            let Some(slot) = self.index.get_mut(lane).and_then(|v| v.get_mut(row)) else { return };
            if *slot == usize::MAX {
                *slot = self.rows.len();
                self.rows.push((lane, row));
            }
        };
        let mut last = [None; 5];
        let saved = array(saved);
        for (i, pair) in saved.iter().enumerate() {
            if let (Some(k),Some(n)) = (pair[0].as_u64(),pair[1].as_u64())
                && k < 5 && n < counts[k as usize] as u64 {
                last[k as usize] = Some(i);
            }
        }
        for (i, pair) in saved.iter().enumerate() {
            let (Some(k),Some(n)) = (pair[0].as_u64(),pair[1].as_u64()) else { continue };
            let k = k as usize;
            if k >= 5 { continue }
            add(k,n as usize);
            if last[k] == Some(i) {
                for n in 0..counts[k] { add(k,n); }
            }
        }
        for (k, count) in counts.into_iter().enumerate() {
            for n in 0..count { add(k,n); }
        }
    }
}

impl LaneState {
    pub(in crate::ui) fn sync_order(&mut self, prefs: &Value) {
        if self.order.counts != self.row_counts {
            self.order.rebuild(self.row_counts, &prefs["trackOrder"]);
        }
    }
    pub(super) fn row_at(&self, index: usize) -> Option<Row> {
        self.order.rows.get(index).copied()
    }
    pub(super) fn layout_rows(&mut self, prefs: &Value, inner: R) {
        self.sync_order(prefs);
        let primary = self.row_height(prefs, 0, 0) + self.audio_height();
        self.scroll_area = R(inner.0, inner.1 + primary, inner.2, 0.);
        self.edges.clear();
        let mut total = 0.;
        for &(lane, row) in &self.order.rows {
            total += self.row_height(prefs, lane, row);
            self.edges.push(total);
        }
        self.update_body();
    }
    pub(super) fn row_top(&self, prefs: &Value, lane: usize, row: usize) -> Option<f32> {
        // Commands can arrive before layout reflects the new row counts.
        let pos = *self.order.index.get(lane)?.get(row)?;
        Some(self.order.rows.get(..pos)?.iter()
            .map(|&(k,i)| self.row_height(prefs,k,i)).sum())
    }
    pub(super) fn row_rect(&self, lane: usize, row: usize) -> Option<R> {
        let body = self.scroll_area;
        if (lane,row) == (0,0) {
            return Some(R(body.0,self.tracks.1,body.2,body.1-self.tracks.1));
        }
        let i = *self.order.index.get(lane)?.get(row)?;
        let top = if i == 0 { 0. } else { *self.edges.get(i-1)? };
        Some(R(body.0,body.1 + top - self.vertical,body.2,*self.edges.get(i)? - top))
    }
    fn movement(&self, id: &str, y: f32) -> Option<(usize,usize)> {
        let (k,n) = id.strip_prefix("row:")?.split_once(':')?;
        let from = *self.order.index.get(k.parse::<usize>().ok()?)?.get(n.parse::<usize>().ok()?)?;
        let body = self.scroll_area;
        let to = if y < body.1 { 0 } else {
            let at = y - body.1 + self.vertical;
            self.edges.partition_point(|&edge| edge <= at)
        };
        Some((from,to.min(self.order.rows.len()-1)))
    }
    pub(super) fn paint_drop(&self, b: &Board, id: &str, y: f32) {
        let Some((from,to)) = self.movement(id,y) else {return};
        let at = |i:usize| { let (k,n) = self.order.rows[i]; self.row_rect(k,n) };
        if let Some(line) = at(from) {
            let rect = line.intersect(self.scroll_area);
            if rect.3 > 0. {b.k.rect(rect,b.t.blue,0.14,6.);}
        }
        if to != from && let Some(target) = at(to) {
            let tr = self.tracks;
            let edge = if to > from {target.bottom()} else {target.1};
            let y = edge.clamp(self.scroll_area.1,self.scroll_area.bottom());
            b.k.rect(R(tr.0,y-1.,tr.2,2.),b.t.blue,1.,1.);
            b.k.circle(tr.0,y,3.,b.t.blue,1.);
        }
    }
}

impl Ui {
    // Lock the direction at the start of a body drag. Edge trims and ruler
    // scrubs keep their original gesture for the entire mouse capture.
    pub(in crate::ui) fn vertical_row_drag(&mut self, hit: &mut Hit, x: f32, y: f32) {
        if self.pt.moved || self.pt.st["grip"] != "body" || !hit.id.starts_with("clip:") {return}
        let [ox,oy] = self.pt.origin;
        if (y-oy).abs() <= 3_f32.max(1.25 * (x-ox).abs()) {return}
        let Some((k,i)) = self.pt.gesture.as_ref().and_then(|g|g.item) else {return};
        if k == 0 { return }
        let Some(item) = self.span(k,i) else {return};
        let n = (num(&item["row"]) as usize).min(9999);
        if self.screen.timeline.row_rect(k,n).is_none(){return}
        self.restore_selection();
        self.remember_selection();
        self.pt.st=Value::Null;
        hit.id=format!("row:{k}:{n}");
        self.pt.moved=true;
        self.dirty=true;
    }
    pub(in crate::ui) fn dragging_row(&self) -> bool {
        self.pt.moved && self.drag().starts_with("row:") && self.drag() != "row:0:0"
    }
    pub(in crate::ui) fn scroll_dragged_row(&mut self) {
        if !self.dragging_row() {return}
        let t=&mut self.screen.timeline;
        let y=self.pt.y;
        let speed=if y<t.scroll_area.1+14. {-1.} else if y>t.tracks.bottom()-14. {1.} else {0.};
        let now=Instant::now();
        let prev=t.order.scrolling.replace(now).unwrap_or(now);
        let next=(t.vertical+speed*350.*now.duration_since(prev).as_secs_f32().min(0.045)).clamp(0.,t.limit);
        if next!=t.vertical {t.vertical=next;self.dirty=true;}
    }
    pub(in crate::ui) fn drop_row(&mut self, id: &str, y: f32) {
        let t=&mut self.screen.timeline;
        t.order.scrolling=None;
        let Some((from,to))=t.movement(id,y) else{return};
        if from==to {return}
        let mut next=t.order.rows.clone();
        let moved=next.remove(from);
        next.insert(to,moved);
        // Preserve the complete order for older builds that allow moving video.
        next.insert(0,(0,0));
        self.prefs["trackOrder"]=json!(next);
        t.order.rebuild(t.row_counts,&self.prefs["trackOrder"]);
        t.layout_rows(&self.prefs,R(t.scroll_area.0,t.tracks.1,t.scroll_area.2,t.tracks.3));
        // Keep the dropped row in view below the fixed video.
        if to == 0 {
            t.vertical = 0.;
        } else if let Some(line) = t.row_rect(moved.0, moved.1) {
            let view = t.scroll_area;
            let delta = (line.bottom() - view.bottom()).max(0.).min(line.1 - view.1);
            t.vertical = (t.vertical + delta).clamp(0., t.limit);
        }
        t.painted.0=-1.;
        self.remember();
        self.dirty=true;
    }
}
