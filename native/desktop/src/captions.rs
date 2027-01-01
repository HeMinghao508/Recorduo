pub mod style;
use crate::{blocking, editor::Editor, store};
use mio_captions::Caption;
use mio_core::model::{Cue, MAX_PROJECT};
use serde_json::{Value, json};
use std::{io::Read, sync::Arc};

/// Index into the current session, rebuilt only when its layers change.
/// Ties retain document order, including cues imported from separate files.
#[derive(Default)]
pub(crate) struct CaptionList {
    pub ordered: Vec<usize>,
    pub total: usize,
    pub latest: f64,
}
impl CaptionList {
    pub(crate) fn new(doc: &Value) -> Self {
        let mut rows = Vec::new();
        let mut latest = 0_f64;
        for (index, layer) in doc["layers"].as_array().into_iter().flatten().enumerate() {
            if layer["kind"] != "caption" {
                continue;
            }
            let start = layer["start"].as_f64().unwrap_or(0.).max(0.);
            latest = latest.max(start);
            // Nonnegative finite f64s sort by their bit representation.
            rows.push((start.to_bits(), index));
        }
        rows.sort_unstable();
        Self {
            total: rows.len(),
            ordered: rows.into_iter().map(|(_, i)| i).collect(),
            latest,
        }
    }
}

// Native multiline EDIT uses CRLF. Confirming an existing cue or annotation
// must retain its original bytes, including final and consecutive line breaks.
pub(crate) fn same_multiline_text(original: &str, edited: &str) -> bool {
    fn normalized(text: &str) -> impl Iterator<Item = u8> + '_ {
        let mut bytes = text.bytes().peekable();
        std::iter::from_fn(move || match bytes.next()? {
            b'\r' => {
                let _ = bytes.next_if_eq(&b'\n');
                Some(b'\n')
            }
            byte => Some(byte),
        })
    }
    original == edited || normalized(original).eq(normalized(edited))
}

fn snapshot(c: &Cue) -> Caption {
    Caption {
        start: c.start,
        end: c.end,
        text: c.detail["Text"].as_str().unwrap_or("").to_string(),
        beats: vec![],
    }
}
impl Editor {
    fn set_captions(&mut self, captions: Vec<Cue>) -> Value {
        let mut model = self.history.current().as_ref().clone();
        model.visual[1] = captions.into();
        self.commit(model);
        self.session()
    }
    pub fn append_subtitles(&mut self, text: &str) -> Result<Value, String> {
        let p = self.history.current();
        let incoming = mio_captions::parse(text, p.timeline.duration());
        if incoming.is_empty() {
            return Err("未找到时长范围内的有效字幕。".into());
        }
        let mut list = p.visual[1].to_vec();
        list.extend(incoming.into_iter().map(|c| Cue {
            start: c.start,
            end: c.end,
            detail: Arc::new(json!({"Text":c.text})),
        }));
        Ok(self.set_captions(list))
    }
    pub fn change_caption(
        &mut self,
        index: i32,
        start: f64,
        end: f64,
        text: String,
    ) -> Result<Value, String> {
        let p = self.history.current();
        if !(0. <= start && start < end && end <= p.timeline.duration()) || text.len() > MAX_PROJECT
        {
            return Err("请检查字幕时间和内容".into());
        }
        let mut list = p.visual[1].to_vec();
        if index == -1 {
            list.push(Cue {
                start,
                end,
                detail: Arc::new(json!({"Text":text})),
            });
        } else {
            let current = list.get_mut(index as usize).ok_or("找不到字幕")?;
            current.start = start;
            current.end = end;
            if !same_multiline_text(current.detail["Text"].as_str().unwrap_or(""), &text) {
                let value = Arc::make_mut(&mut current.detail);
                value["Text"] = text.into();
                value.as_object_mut().unwrap().remove("Beats");
            }
        }
        Ok(self.set_captions(list))
    }
    pub fn remove_caption(&mut self, index: usize) -> Result<Value, String> {
        let mut list = self.history.current().visual[1].to_vec();
        if index >= list.len() {
            return Err("找不到字幕".into());
        }
        list.remove(index);
        Ok(self.set_captions(list))
    }
}
pub(crate) fn import_subtitles(state: &crate::Shared) -> Result<Option<Value>, String> {
    let host = state.clone();
    blocking(move || {
        let (revision, original) = {
            let lock = host.editor.lock().map_err(|_| "工程忙")?;
            let editor = lock.as_ref().ok_or("没有工程")?;
            (editor.revision, Arc::downgrade(editor.history.current()))
        };
        let Some(path)=caption_path(&host,"导入字幕 · Import subtitles",&[("SRT / WebVTT",&["srt","vtt"])],None)?
        else {
            return Ok(None);
        };
        store::local(&path)?;
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .map_err(|e| e.to_string())?
            .take(MAX_PROJECT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_PROJECT {
            return Err("字幕超过工程容量".into());
        }
        let text = if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
            if !bytes.len().is_multiple_of(2) {
                return Err("UTF-16 字幕末尾不完整，请重新保存后再试。".into());
            }
            let le = bytes[0] == 255;
            let words = bytes[2..]
                .chunks_exact(2)
                .map(|p| {
                    if le {
                        u16::from_le_bytes([p[0], p[1]])
                    } else {
                        u16::from_be_bytes([p[0], p[1]])
                    }
                })
                .collect::<Vec<_>>();
            String::from_utf16(&words).map_err(|e| e.to_string())?
        } else {
            String::from_utf8(bytes).map_err(|e| e.to_string())?
        };
        let mut lock = host.editor.lock().map_err(|_| "工程忙")?;
        lock.as_mut()
            .filter(|e| {
                e.revision == revision && original.ptr_eq(&Arc::downgrade(e.history.current()))
            })
            .ok_or("工程已更新")?
            .append_subtitles(&text)
            .map(Some)
    })
}
pub(crate) fn export_subtitles(state: &crate::Shared, vtt: bool) -> Result<bool, String> {
    let host = state.clone();
    blocking(move || {
        let (cues, title) = {
            let lock = host.editor.lock().map_err(|_| "工程忙")?;
            let editor = lock.as_ref().ok_or("没有工程")?;
            (
                editor.history.current().visual[1]
                    .iter()
                    .map(snapshot)
                    .collect::<Vec<_>>(),
                source_name(editor),
            )
        };
        if cues.is_empty() {
            return Err("没有字幕".into());
        }
        let ext = if vtt { "vtt" } else { "srt" };
        let alt=if vtt{"srt"}else{"vtt"};
        let Some(path)=caption_path(&host,"导出字幕 · Export subtitles",
            &[(ext,&[ext]),(if vtt{"SubRip"}else{"WebVTT"},&[alt])],Some(&format!("{title}.{ext}")))?
        else {
            return Ok(false);
        };
        export_to(&path, &cues)?;
        Ok(true)
    })
}
pub(crate) fn caption(
    state: &crate::Shared,
    index: i32,
    start: f64,
    end: f64,
    text: String,
) -> Result<Value, String> {
    let host = state.clone();
    blocking(move || {
        host.editor
            .lock()
            .map_err(|_| "工程忙")?
            .as_mut()
            .ok_or("没有工程")?
            .change_caption(index, start, end, text)
    })
}
pub(crate) fn remove_caption(state: &crate::Shared, index: usize) -> Result<Value, String> {
    let host = state.clone();
    blocking(move || {
        host.editor
            .lock()
            .map_err(|_| "工程忙")?
            .as_mut()
            .ok_or("没有工程")?
            .remove_caption(index)
    })
}

fn source_name(editor: &Editor) -> String {
    editor.history.current().metadata["Source"]
        .as_str()
        .and_then(|p| std::path::Path::new(p).file_stem())
        .and_then(|x| x.to_str())
        .unwrap_or(&editor.title)
        .to_string()
}
fn export_to(path: &std::path::Path, cues: &[Caption]) -> Result<(), String> {
    if cues.is_empty() {
        return Err("请先添加或生成字幕。".into());
    }
    let vtt = match path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "vtt" => true,
        "srt" => false,
        _ => return Err("请选择 .srt 或 .vtt 文件名".into()),
    };
    store::commit(path, mio_captions::format(cues, vtt).as_bytes(), true)
}
impl Editor {
    fn alter_cue(&mut self, index: usize, op: &str, time: f64) -> Result<Value, String> {
        use mio_core::editing::{Item, Lane};
        let p = self.history.current();
        let a = p.visual[1].get(index).ok_or("找不到字幕")?;
        let (mut doc, target) = match op {
            "merge" => {
                let (j, b) = p.visual[1]
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.start > a.start)
                    .min_by(|(_, x), (_, y)| x.start.total_cmp(&y.start))
                    .ok_or("没有下一条字幕")?;
                let mut list = p.visual[1].to_vec();
                list[index].end = a.end.max(b.end);
                let d = Arc::make_mut(&mut list[index].detail);
                d["Text"] = format!(
                    "{} {}",
                    a.detail["Text"].as_str().unwrap_or(""),
                    b.detail["Text"].as_str().unwrap_or("")
                )
                .into();
                d.as_object_mut().unwrap().remove("Beats");
                list.remove(j);
                (
                    self.set_captions(list),
                    if j < index { index - 1 } else { index },
                )
            }
            "split" => {
                let (next, ids) = p.split_at(&[Item(Lane::Caption, index)], time)?;
                let target = ids.first().ok_or("请将播放头置于字幕内部")?.1;
                self.commit(next);
                (self.session(), target)
            }
            _ => return Err("未知的字幕操作".into()),
        };
        doc["cueIndex"] = target.into();
        Ok(doc)
    }
}
pub(crate) fn transform_caption(
    state: &crate::Shared,
    revision: u64,
    index: usize,
    op: String,
    time: f64,
) -> Result<Value, String> {
    let mut lock = state.editor.lock().map_err(|_| "工程忙")?;
    lock.as_mut()
        .filter(|e| e.revision == revision)
        .ok_or("工程已更新")?
        .alter_cue(index, &op, time)
}
#[cfg(test)]
pub(crate) mod test_files;
#[cfg(test)]
mod tests;
fn caption_path(host:&crate::Host,title:&str,filters:crate::picker::Filters,name:Option<&str>)->Result<Option<std::path::PathBuf>,String>{
    #[cfg(test)]
    if !crate::shell::native_tests::picker_armed(){
        return Ok(test_files::picker::choose(filters,name));
    }
    host.choose(title,filters,name,None)
}
