use super::{EPS, MIN};
use crate::model::{Cue, Model, row_numbers};
use std::{collections::HashSet, sync::Arc};

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
#[repr(usize)]
pub enum Lane {
    Video,
    Zoom,
    Caption,
    Mark,
    Sound,
}
pub const OVERLAYS: [Lane; 4] = [Lane::Zoom, Lane::Caption, Lane::Mark, Lane::Sound];
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Item(pub Lane, pub usize);
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub id: Item,
    pub start: f64,
    pub end: f64,
}
#[derive(Debug)]
pub struct Row {
    pub lane: Lane,
    pub spans: Vec<Span>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grip {
    Body,
    Left,
    Right,
}

impl Model {
    pub(super) fn cues(&self, lane: Lane) -> &Arc<[Cue]> {
        if lane == Lane::Sound {
            &self.music
        } else {
            &self.visual[lane as usize - 1]
        }
    }
    pub(super) fn set_cues(&mut self, lane: Lane, cues: Vec<Cue>) {
        if lane == Lane::Sound {
            self.music = cues.into()
        } else {
            self.visual[lane as usize - 1] = cues.into()
        }
    }
    pub fn span(&self, id: Item) -> Option<Span> {
        let Item(lane, i) = id;
        if lane == Lane::Video {
            self.timeline.clips().get(i)?;
            Some(Span {
                id,
                start: self.timeline.start_of(i as isize),
                end: self.timeline.start_of(i as isize + 1),
            })
        } else {
            let c = self.cues(lane).get(i)?;
            Some(Span {
                id,
                start: c.start,
                end: c.end,
            })
        }
    }
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row {
            lane: Lane::Video,
            spans: (0..self.timeline.clips().len())
                .map(|i| self.span(Item(Lane::Video, i)).unwrap())
                .collect(),
        }];
        for lane in OVERLAYS {
            let cues = self.cues(lane);
            let slots = row_numbers(cues);
            let count = slots
                .iter()
                .max()
                .map_or(usize::from(lane == Lane::Zoom), |r| r + 1);
            let start = rows.len();
            rows.extend((0..count).map(|_| Row {
                lane,
                spans: vec![],
            }));
            for (i, slot) in slots.into_iter().enumerate() {
                rows[start + slot]
                    .spans
                    .push(self.span(Item(lane, i)).unwrap());
            }
            for row in &mut rows[start..] {
                row.spans.sort_by(|a, b| a.start.total_cmp(&b.start));
            }
        }
        rows
    }
    pub(super) fn selected(&self, ids: &[Item]) -> Vec<Span> {
        let mut ids = ids.to_vec();
        ids.sort_unstable_by_key(|i| (i.0 as usize, i.1));
        ids.dedup();
        ids.into_iter().filter_map(|i| self.span(i)).collect()
    }
    pub fn split_at(&self, ids: &[Item], at: f64) -> Result<(Self, Vec<Item>), String> {
        if !at.is_finite() {
            return Ok((self.clone(), vec![]));
        }
        let targets: HashSet<_> = if ids.iter().all(|id| id.0 == Lane::Video) {
            [Item(Lane::Video, self.timeline.locate(at).0)].into()
        } else {
            ids.iter().copied().collect()
        };
        let mut next = self.clone();
        let mut right = vec![];
        let i = self.timeline.locate(at).0;
        if targets.contains(&Item(Lane::Video, i)) {
            next = self.split(at)?;
            if next.timeline.clips().len() > self.timeline.clips().len() {
                right.push(Item(Lane::Video, i + 1))
            }
        }
        let min = MIN.min(1. / self.fps.max(1.)) - EPS;
        for lane in OVERLAYS {
            let source = self.cues(lane);
            let cuts: Vec<_> = source
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    targets.contains(&Item(lane, *i)) && at - c.start >= min && c.end - at >= min
                })
                .collect();
            if cuts.is_empty() {
                continue;
            }
            let mut dest = Vec::with_capacity(source.len() + cuts.len());
            let mut start = 0;
            for (i, c) in cuts {
                dest.extend_from_slice(&source[start..i]);
                let mut a = c.shifted(c.start, at);
                let mut b = c.shifted(at, c.end);
                if lane == Lane::Sound {
                    let speed = c.detail["Speed"].as_f64().unwrap_or(1.);
                    let input = c.detail["In"].as_f64().ok_or("无效的配乐")?;
                    let cut = input + (at - c.start) * speed;
                    Arc::make_mut(&mut a.detail)["Out"] = cut.into();
                    let d = Arc::make_mut(&mut b.detail);
                    d["In"] = cut.into();
                    d["Start"] = at.into();
                    a.end = c.start + (cut - input) / speed;
                    b.end = at + (d["Out"].as_f64().unwrap() - cut) / speed;
                }
                dest.push(a);
                right.push(Item(lane, dest.len()));
                dest.push(b);
                start = i + 1;
            }
            dest.extend_from_slice(&source[start..]);
            next.set_cues(lane, dest);
        }
        Ok((next, right))
    }
    pub fn delete_items(&self, ids: &[Item]) -> Result<Self, String> {
        let set: HashSet<_> = ids.iter().copied().collect();
        let mut next = self.clone();
        for lane in OVERLAYS {
            if set.iter().any(|id| id.0 == lane) {
                next.set_cues(
                    lane,
                    self.cues(lane)
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| !set.contains(&Item(lane, *i)))
                        .map(|(_, c)| c.clone())
                        .collect(),
                )
            }
        }
        let videos: Vec<_> = set
            .iter()
            .filter(|i| i.0 == Lane::Video && i.1 < self.timeline.clips().len())
            .map(|i| i.1)
            .collect();
        if videos.is_empty() {
            Ok(next)
        } else {
            next.delete(&videos)
        }
    }
    pub fn move_items(&self, ids: &[Item], slot: usize) -> Result<(Self, Vec<Item>), String> {
        let group: Vec<_> = self
            .selected(ids)
            .iter()
            .filter(|s| s.id.0 == Lane::Video)
            .map(|s| s.id.1)
            .collect();
        let target =
            slot.min(self.timeline.clips().len()) - group.iter().filter(|&&i| i < slot).count();
        let moved = (target..target + group.len())
            .map(|i| Item(Lane::Video, i))
            .collect();
        Ok((self.reorder(&group, slot)?, moved))
    }
    pub fn constrain(&self, items: &[Span], grip: Grip, delta: f64) -> f64 {
        if items.is_empty() || !delta.is_finite() {
            return 0.;
        }
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        for s in items {
            let available = (s.end - s.start - MIN).max(0.);
            let mut before = s.start;
            let mut after = (self.timeline.duration() - s.end).max(0.);
            match s.id.0 {
                Lane::Video => {
                    let v = self.timeline.clips()[s.id.1];
                    before = v.input / v.speed;
                    after = ((self.source_duration - v.out) / v.speed).max(0.);
                }
                Lane::Sound if grip != Grip::Body => {
                    let c = &self.music[s.id.1].detail;
                    let speed = c["Speed"].as_f64().unwrap_or(1.);
                    before = before.min(c["In"].as_f64().unwrap() / speed);
                    after = after.min(
                        ((c["SourceDuration"].as_f64().unwrap_or(0.) - c["Out"].as_f64().unwrap())
                            / speed)
                            .max(0.),
                    );
                }
                _ => {}
            }
            low = low.max(if grip == Grip::Right {
                -available
            } else {
                -before
            });
            high = high.min(if grip == Grip::Left { available } else { after });
        }
        delta.clamp(low, high)
    }
    pub fn drag(&self, ids: &[Item], grip: Grip, delta: f64) -> Result<Self, String> {
        if !delta.is_finite() || delta.abs() < EPS {
            return Ok(self.clone());
        }
        let selected = self.selected(ids);
        let Some(first) = selected.first() else {
            return Ok(self.clone());
        };
        if first.id.0 == Lane::Video && grip == Grip::Body {
            let target = self
                .timeline
                .locate((first.start + first.end) / 2. + delta)
                .0;
            return Ok(self
                .move_items(ids, target + usize::from(target > first.id.1))?
                .0);
        }
        let delta = self.constrain(&selected, grip, delta);
        if delta.abs() < EPS {
            return Ok(self.clone());
        }
        if first.id.0 == Lane::Video {
            let left = grip == Grip::Left;
            let mut clips = self.timeline.clips().to_vec();
            let mut cuts = vec![];
            for s in selected.iter().filter(|s| s.id.0 == Lane::Video) {
                let v = &mut clips[s.id.1];
                if left {
                    v.input = (v.input + delta * v.speed).max(0.);
                    cuts.push(s.start)
                } else {
                    v.out = (v.out + delta * v.speed).min(self.source_duration);
                    cuts.push(s.end)
                }
            }
            return Ok(self.retime(
                self.timeline.retimed(clips, self.source_duration)?,
                |t, end| {
                    let k = cuts.partition_point(|&cut| cut < t || (!end && cut == t));
                    let n = k as f64;
                    if left {
                        if k == 0 {
                            t
                        } else {
                            (cuts[k - 1] - (n - 1.) * delta).max(t - n * delta)
                        }
                    } else if k == cuts.len() {
                        t + n * delta
                    } else {
                        (cuts[k] + (n + 1.) * delta).min(t + n * delta)
                    }
                },
            ));
        }
        let mut result = self.clone();
        for s in selected {
            let Item(lane, i) = s.id;
            let cue = if lane == Lane::Sound {
                &mut Arc::make_mut(&mut result.music)[i]
            } else {
                &mut Arc::make_mut(&mut result.visual[lane as usize - 1])[i]
            };
            if grip != Grip::Right {
                cue.start += delta
            }
            if grip != Grip::Left {
                cue.end += delta
            }
            if lane == Lane::Sound {
                let d = Arc::make_mut(&mut cue.detail);
                let speed = d["Speed"].as_f64().unwrap_or(1.);
                let mut input = d["In"].as_f64().unwrap();
                let mut out = d["Out"].as_f64().unwrap();
                let limit = d["SourceDuration"].as_f64().unwrap_or(0.).max(out);
                if grip == Grip::Left {
                    input = (input + delta * speed).max(0.)
                }
                if grip == Grip::Right {
                    out = (out + delta * speed).min(limit)
                }
                d["In"] = input.into();
                d["Out"] = out.into();
                d["SourceDuration"] = limit.into();
                d["Start"] = cue.start.into();
                cue.end = cue.start + (out - input) / speed;
            }
        }
        Ok(result)
    }
}
