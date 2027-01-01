use super::{
    EPS,
    reframe::reframe,
    selection::{Grip, Item, Lane, OVERLAYS},
};
use crate::{clock::Timeline, model::Model};
use std::sync::Arc;

pub struct Clipboard {
    pub source: Arc<Model>,
    pub selected: Vec<Item>,
}
impl Clipboard {
    pub fn paste(&self, target: &Model, at: f64) -> Result<(Model, Vec<Item>), String> {
        let old = &self.source;
        let spans = old.selected(&self.selected);
        let mut added = vec![];
        if spans.is_empty() || !at.is_finite() {
            return Ok((target.clone(), added));
        }
        if spans[0].id.0 == Lane::Video {
            if target.metadata["Source"] != old.metadata["Source"] {
                return Ok((target.clone(), added));
            }
            let insert: Vec<_> = spans
                .iter()
                .filter(|s| s.id.0 == Lane::Video)
                .map(|s| old.timeline.segment(s.id.1))
                .collect();
            let mut i = target.timeline.locate(at).0;
            let split = target.split(at)?;
            if split.timeline.clips().len() != target.timeline.clips().len()
                || at - target.timeline.start_of(i as isize)
                    > target.timeline.clips()[i].duration() * 0.5
            {
                i += 1
            }
            let cut = split.timeline.start_of(i as isize);
            let length: f64 = insert.iter().map(|c| c.timing.duration()).sum();
            added.extend((i..i + insert.len()).map(|n| Item(Lane::Video, n)));
            let mut v: Vec<_> = split.timeline.segments().collect();
            v.splice(i..i, insert);
            let result = split.retime(
                Timeline::from_segments(v, target.source_duration)?,
                |t, end| {
                    if t < cut || (t == cut && end) {
                        t
                    } else {
                        t + length
                    }
                },
            );
            return Ok((result, added));
        }
        let start = spans.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
        let width = spans.iter().map(|s| s.end).fold(0., f64::max) - start;
        if width > target.timeline.duration() + EPS {
            return Ok((target.clone(), added));
        }
        let delta = at.clamp(0., (target.timeline.duration() - width).max(0.)) - start;
        let mut next = target.clone();
        for lane in OVERLAYS {
            let mut items = spans.iter().filter(|s| s.id.0 == lane).peekable();
            if items.peek().is_none() {
                continue;
            }
            let mut dest = target.cues(lane).to_vec();
            for s in items {
                let source = &old.cues(lane)[s.id.1];
                let mut c = source.shifted(s.start + delta, s.end + delta);
                if lane == Lane::Mark {
                    reframe(&mut c, target, old)?
                }
                if lane == Lane::Sound {
                    let d = Arc::make_mut(&mut c.detail);
                    d["Start"] = c.start.into();
                    c.end = c.start
                        + (d["Out"].as_f64().unwrap() - d["In"].as_f64().unwrap())
                            / d["Speed"].as_f64().unwrap_or(1.);
                }
                added.push(Item(lane, dest.len()));
                dest.push(c);
            }
            next.set_cues(lane, dest);
        }
        Ok((next, added))
    }
}

impl Model {
    pub fn duplicate_item(&self, id: Item) -> Result<Self, String> {
        let s = self.span(id).ok_or("无效的片段")?;
        if id.0 == Lane::Video {
            let clipboard = Clipboard {
                source: Arc::new(self.clone()),
                selected: vec![id],
            };
            return Ok(clipboard.paste(self, s.end)?.0);
        }
        let mut delta = (s.end - s.start).min(self.timeline.duration() - s.end);
        if delta <= 0. {
            delta = -s.start.min(s.end - s.start)
        }
        let mut dst = self.cues(id.0).to_vec();
        dst.insert(id.1 + 1, dst[id.1].clone());
        let mut result = self.clone();
        result.set_cues(id.0, dst);
        result.drag(&[Item(id.0, id.1 + 1)], Grip::Body, delta)
    }
}
