mod mark;
pub mod stage;
use super::{Host, blocking};
use mio_core::{
    camera::ZoomClip,
    editing::{Clipboard, Grip, Item, Lane},
    model::{Cue, Model},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize, Copy, Clone)]
pub struct Selection {
    pub lane: usize,
    pub index: usize,
}
impl Selection {
    pub(crate) fn item(&self) -> Option<Item> {
        Some(Item(*LANES.get(self.lane)?, self.index))
    }
}
const LANES: [Lane; 5] = [
    Lane::Video,
    Lane::Zoom,
    Lane::Caption,
    Lane::Mark,
    Lane::Sound,
];

// A click in the empty zoom lane may only fill a gap. The Add Zoom command
// can layer shots, using the inspector's final 300 ms rule at project end.
fn add_zoom(editor: &crate::Editor, time: f64, gap: bool) -> Result<(Model, Item), String> {
    let project = editor.history.current().as_ref();
    let duration = project.timeline.duration();
    let start = if gap {
        project.timeline.frame_time(time, project.fps)
    } else {
        time.clamp(0., (duration - 0.3).max(0.))
    };
    let mut end = duration.min(start + 2.5);
    if gap {
        for shot in project.visual[0].iter() {
            if shot.start <= start && start < shot.end {
                return Err("当前位置已有镜头".into());
            }
            if shot.start > start {
                end = end.min(shot.start);
            }
        }
        let fps = if (1.0..=240.).contains(&project.fps) {
            project.fps
        } else {
            30.
        };
        if end - start < 1. / fps - 0.000001 {
            return Err("镜头空隙不足一帧".into());
        }
    }
    let lens = editor.automatic.frame_lens(
        project,
        ZoomClip { start, end, ..ZoomClip::default() },
        true,
    )?;
    let mut detail = serde_json::to_value(lens).map_err(|e| e.to_string())?;
    let fields = detail.as_object_mut().ok_or("镜头参数无效")?;
    fields.remove("Start");
    fields.remove("End");
    let mut shots = project.visual[0].to_vec();
    let id = Item(Lane::Zoom, shots.len());
    shots.push(Cue {
        start,
        end,
        detail: detail.into(),
    });
    let mut next = project.clone();
    next.visual[0] = shots.into();
    Ok((next, id))
}

impl Host {
    pub fn select_edit(
        &self,
        op: &str,
        items: &[Selection],
        time: f64,
        value: f64,
        revision: u64,
    ) -> Result<Value, String> {
        let mut guard = self.editor.lock().map_err(|_| "工程忙")?;
        let editor = guard.as_mut().ok_or("没有打开工程")?;
        if revision != editor.revision {
            return Err("当前选区已过期".into());
        }
        if !time.is_finite() || !value.is_finite() {
            return Err("时间无效".into());
        }
        let p = editor.history.current();
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for s in items {
            let id = s.item().ok_or("轨道无效")?;
            if p.span(id).is_none() {
                return Err("选中项已不存在".into());
            }
            if seen.insert(id) {
                ids.push(id)
            }
        }
        let at = p.timeline.frame_time(time, p.fps);
        let (changed, selection) = match op {
            "copy" if !ids.is_empty() => {
                let mut clipboard = self.clipboard.lock().map_err(|_| "剪贴板忙")?;
                *clipboard = Some(Clipboard {
                    source: p.clone(),
                    selected: ids.clone(),
                });
                (None, ids)
            }
            "paste" => {
                let clipboard = self.clipboard.lock().map_err(|_| "剪贴板忙")?;
                let (next, added) = clipboard.as_ref().ok_or("请先复制片段")?.paste(p, at)?;
                (Some(next), added)
            }
            "remove_range" => {
                let end = p.timeline.frame_time(value, p.fps);
                if end - at <= 1e-7 {
                    return Err("请选择有效的时间区间".into());
                }
                let (next, _) = p.remove_ranges(&[(at, end)], at)?;
                (Some(next), vec![])
            }
            "add_zoom" | "insert_zoom" => {
                let (next, id) = add_zoom(editor, time, op == "insert_zoom")?;
                (Some(next), vec![id])
            }
            "fill_mark_gap" => {
                let &[Item(Lane::Mark, left), Item(Lane::Mark, right)] = ids.as_slice() else {
                    return Err("标注间隙无效".into());
                };
                let marks = &p.visual[2];
                let rows = mio_core::model::row_numbers(marks);
                let start = marks[left].end;
                let end = marks[right].start;
                // The hit test is only a preview. Validate neighbours against the
                // immutable revision and preserve authored sub-frame boundaries.
                if rows[left] != rows[right] || end - start < 1. / p.fps - 1e-6
                    || marks.iter().zip(&rows).any(|(m, row)| {
                        *row == rows[left] && m.start < end && m.end > start
                    })
                {
                    return Err("标注间隙不足或已被占用".into());
                }
                let mut next = p.as_ref().clone();
                let mut updated = marks.to_vec();
                updated.push(marks[left].shifted(start, end));
                next.visual[2] = updated.into();
                (Some(next), vec![Item(Lane::Mark, marks.len())])
            }
            "delete" => (Some(p.delete_items(&ids)?), vec![]),
            "split" => {
                let (next, added) = p.split_at(&ids, at)?;
                (Some(next), added)
            }
            "duplicate" if ids.len() == 1 => {
                let id = ids[0];
                (Some(p.duplicate_item(id)?), vec![Item(id.0, id.1 + 1)])
            }
            "duplicate" if ids.len() > 1 => {
                let mut start = f64::INFINITY;
                let mut end = 0f64;
                for id in &ids {
                    let s = p.span(*id).unwrap();
                    start = start.min(s.start);
                    end = end.max(s.end);
                }
                if end >= p.timeline.duration() && !ids.iter().any(|i| i.0 == Lane::Video) {
                    end = (2. * start - end).max(0.)
                }
                let (next, added) = Clipboard {
                    source: p.clone(),
                    selected: ids,
                }
                .paste(p, end)?;
                (Some(next), added)
            }
            "reorder" | "body" if ids.iter().any(|id| id.0 == Lane::Video) => {
                let slot = if op == "reorder" {
                    let i = p.timeline.locate(time).0;
                    i + usize::from(
                        time >= p.timeline.start_of(i as isize)
                            + p.timeline.clips()[i].duration() * 0.5,
                    )
                } else {
                    let first = ids
                        .iter()
                        .filter(|id| id.0 == Lane::Video)
                        .min_by_key(|id| id.1)
                        .unwrap();
                    let s = p.span(*first).unwrap();
                    let i = p.timeline.locate((s.start + s.end) * 0.5 + value).0;
                    i + usize::from(i > first.1)
                };
                let (next, moved) = p.move_items(&ids, slot)?;
                (Some(next), moved)
            }
            "body" | "left" | "right" => {
                let grip = match op {
                    "body" => Grip::Body,
                    "left" => Grip::Left,
                    _ => Grip::Right,
                };
                (Some(p.drag(&ids, grip, value)?), ids)
            }
            _ => return Err("请选择可编辑片段".into()),
        };
        if let Some(next) = changed {
            editor.commit(next);
            if editor.revision == revision {
                return Err("当前位置不能执行此操作".into());
            }
            self.stop_frame();
        }
        let mut result = editor.session();
        result["selection"] = Value::Array(
            selection
                .iter()
                .map(|id| json!({"lane":id.0 as usize,"index":id.1}))
                .collect(),
        );
        Ok(result)
    }
}

pub(crate) fn preview_mark(
    state: &crate::Shared,
    revision: u64,
    time: f64,
    mark: Option<mark::Draft>,
) -> Result<(), String> {
    let host = state.clone();
    blocking(move || host.stage_mark(revision, time, mark, true).map(|_| ()))
}

pub(crate) fn create_mark(
    state: &crate::Shared,
    revision: u64,
    time: f64,
    mark: mark::Draft,
) -> Result<Value, String> {
    let host = state.clone();
    blocking(move || host.stage_mark(revision, time, Some(mark), false))
}

pub(crate) fn edit_selection(
    state: &crate::Shared,
    op: String,
    items: Vec<Selection>,
    time: f64,
    value: f64,
    revision: u64,
) -> Result<Value, String> {
    let host = state.clone();
    blocking(move || host.select_edit(&op, &items, time, value, revision))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Codecs;
    use std::{path::PathBuf, sync::Arc};

    pub(super) fn fixture() -> Host {
        let host = Host {
            smoke: true,
            ..Host::default()
        };
        let folder = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let codecs = Codecs::open(&folder("MIO_FFMPEG_DIR")).unwrap();
        host.codecs.set(Ok(codecs)).ok().unwrap();
        host.install(folder("MIO_TOUR_DIR").join("示例工程.recorduo"))
            .unwrap();
        host
    }

    #[test]
    fn clipboard_snapshot_lifetime_and_end_of_project_duplicate() {
        let host = fixture();
        let items = [
            Selection { lane: 1, index: 0 },
            Selection { lane: 1, index: 1 },
        ];
        let before = {
            let mut guard = host.editor.lock().unwrap();
            let ed = guard.as_mut().unwrap();
            let mut p = (**ed.history.current()).clone();
            let length = p.timeline.duration();
            let zoom = p.visual[0][0].clone();
            p.visual[0] = Arc::from([
                zoom.shifted(length - 3., length - 2.),
                zoom.shifted(length - 1., length),
            ]);
            ed.commit(p);
            Arc::downgrade(ed.history.current())
        };
        let original = before.upgrade().unwrap();
        let duration = original.timeline.duration();
        host.select_edit("copy", &items, 0., 0., 2).unwrap();
        let result = host.select_edit("duplicate", &items, 0., 0., 2).unwrap();
        assert_eq!(
            result["selection"],
            json!([{"lane":1,"index":2},{"lane":1,"index":3}])
        );
        let first = result["layers"][2]["start"].as_f64().unwrap();
        assert!((duration - 6. - first).abs() < 1e-7);
        assert_eq!(original.visual[0].len(), 2);
        let single = host
            .select_edit("duplicate", &items[..1], 0., 0., 3)
            .unwrap();
        assert_eq!(single["selection"][0]["index"], 1);
        drop(original);
        let tour =
            PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.recorduo");
        host.install(tour).unwrap();
        assert_eq!(before.strong_count(), 1);
        let pasted = host.select_edit("paste", &[], 1.003, 0., 5).unwrap();
        let index = pasted["selection"][0]["index"].as_u64().unwrap() as usize;
        let fps = pasted["fps"].as_f64().unwrap();
        let start = pasted["layers"][index]["start"].as_f64().unwrap();
        assert!((start - (1.003 * fps).round() / fps).abs() < 1e-7);
        drop(host);
        assert!(before.upgrade().is_none());
    }

    #[test]
    fn sound_handles_follow_source_speed_not_project_duration() {
        let host = fixture();
        let mut guard = host.editor.lock().unwrap();
        let editor = guard.as_mut().unwrap();
        let mut doc = (**editor.history.current()).clone();
        doc.music = Arc::from([Cue {
            start: 3.,
            end: 5.,
            detail: Arc::new(
                json!({"Path":"./tone.wav","In":2.,"Out":6.,"SourceDuration":7.,"Speed":2.}),
            ),
        }]);
        editor.commit(doc);
        let session = editor.session();
        let music = session["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["kind"] == "sound")
            .unwrap();
        assert_eq!(music["before"], 1.);
        assert_eq!(music["after"], 0.5);
        assert!(music.get("Path").is_none());
        let model = editor.history.current();
        let selected = [model.span(Item(Lane::Sound, 0)).unwrap()];
        assert_eq!(model.constrain(&selected, Grip::Left, -2.), -1.);
        assert_eq!(model.constrain(&selected, Grip::Right, 5.), 0.5);
        assert_eq!(model.constrain(&selected, Grip::Body, -2.), -2.);
    }

    #[test]
    fn range_delete_rounds_to_frames_and_preserves_history() {
        let host = fixture();
        let before = host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .clone();
        let start = before.timeline.frame_time(0.502, before.fps);
        let end = before.timeline.frame_time(1.508, before.fps);
        assert!(host.select_edit("remove_range", &[], 1., 0., 1).is_err());
        assert!(host.select_edit("remove_range", &[], 0., 0., 1).is_err());
        assert!(host.select_edit("remove_range", &[], 0., 999., 1).is_err());
        let result = host
            .select_edit("remove_range", &[], 0.502, 1.508, 1)
            .unwrap();
        assert_eq!(result["selection"], json!([]));
        assert_eq!(result["revision"], 2);
        assert!(
            (result["duration"].as_f64().unwrap() - before.timeline.duration() + end - start).abs()
                < 1e-7
        );
        assert!(host.select_edit("remove_range", &[], 1., 2., 1).is_err());
        let mut guard = host.editor.lock().unwrap();
        let editor = guard.as_mut().unwrap();
        let changed = editor.history.current().clone();
        assert_eq!(
            changed.as_ref(),
            &before.remove_ranges(&[(start, end)], start).unwrap().0
        );
        editor.edit("undo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(&before, editor.history.current()));
        editor.edit("redo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(&changed, editor.history.current()));
    }

    #[test]
    fn zoom_slot_respects_overlaps_crop_transition_and_undo() {
        let host = fixture();
        let duration = {
            let mut guard = host.editor.lock().unwrap();
            let editor = guard.as_mut().unwrap();
            let mut doc = (**editor.history.current()).clone();
            doc.visual[0] = Arc::from([]);
            doc.fps = 30.;
            let scene = &mut Arc::make_mut(&mut doc.metadata)["Scene"];
            scene["CropLeft"] = json!(0.25);
            scene["CropTop"] = json!(0.);
            scene["CropRight"] = json!(0.);
            scene["CropBottom"] = json!(0.125);
            let duration = doc.timeline.duration();
            editor.commit(doc);
            duration
        };
        host.select_edit("add_zoom", &[], 1.01, 0., 2).unwrap();
        host.select_edit("add_zoom", &[], 1.5, 0., 3).unwrap();
        assert!(host.select_edit("insert_zoom", &[], 1., 0., 4).is_err());
        assert!(host.select_edit("insert_zoom", &[], 2., 0., 4).is_err());
        assert!(host.select_edit("insert_zoom", &[], duration, 0., 4).is_err());
        let result = host.select_edit("insert_zoom", &[], 0.51, 1.01, 4).unwrap();
        assert_eq!(result["selection"], json!([{ "lane": 1, "index": 2 }]));
        assert_eq!(result["canSuggest"], false);
        host.select_edit("add_zoom", &[], duration, 0., 5)
            .unwrap();
        let mut guard = host.editor.lock().unwrap();
        let editor = guard.as_mut().unwrap();
        let doc = editor.history.current();
        assert_eq!(doc.visual[0][3].start, duration - 0.3);
        assert_eq!(doc.visual[0][3].end, duration);
        let cue = &doc.visual[0][2];
        assert_eq!((cue.start, cue.end), (0.5, 1.01));
        let zoom: ZoomClip = serde_json::from_value(cue.detail.as_ref().clone()).unwrap();
        assert!(doc.visual[0].iter().all(|cue| cue.detail["Follow"] == true));
        assert_eq!(zoom.scale, 1.8);
        assert_eq!(zoom.transition, 1.522575);
        assert_eq!(zoom.exit_transition, None);
        assert!(Model::parse(doc.to_document()).is_ok());
        editor.edit("undo", 0, 0., 0.).unwrap();
        editor.edit("undo", 0, 0., 0.).unwrap();
        assert_eq!(editor.history.current().visual[0].len(), 2);
    }
}
