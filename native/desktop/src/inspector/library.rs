//! Captured custom tools. Work on bounded PNG bytes, never remember a file
//! path, and validate the full replacement set before committing the snapshot.
use super::{Editor, Host, Model, blocking, pointer};
use crate::commands::Response;
use mio_pointer::{CursorAsset, CursorReplacement, PointerTrack, read_library, replace_library};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::File,
    io::{Cursor, Read},
    path::Path,
    sync::{Arc, Weak},
};
const MAX_BYTES: usize = 2 * 1024 * 1024;
const INVALID: &str = "请选择不超过 512 × 512 的 PNG。";
const LIMIT: &str = "光标库已满，最多 64 张，共 6 MiB。";
const MISSING: &str = "该工具光标不存在";
const CHANGED: &str = "工程已更新";
type Captured = (Arc<PointerTrack>, Arc<Model>);
fn fingerprint(asset: &CursorAsset) -> String {
    format!("{:X}", Sha256::digest(&asset.png))
}
fn tools(track: &PointerTrack) -> impl Iterator<Item = usize> + '_ {
    let mut seen = HashSet::new();
    track.samples.iter().filter_map(move |s| {
        let id = usize::try_from(s.asset).ok()?;
        let shape = s.shape.as_ref();
        (id < track.assets.len()
            && !pointer::ROLES.contains(&shape)
            && !matches!(shape, "busy" | "forbidden" | "help")
            && seen.insert(id))
        .then_some(id)
    })
}
struct ToolIndex {
    track: Weak<PointerTrack>,
    entries: Vec<(usize, String)>,
}
// Scrolling requests several tiles on one worker. Build the first-use order
// and PNG identities once per immutable sidecar, independently of style edits.
// At most one index per thread (<=512 IDs), with no ownership of the track.
fn with_tools<T>(track: &Arc<PointerTrack>, visit: impl FnOnce(&[(usize, String)]) -> T) -> T {
    thread_local! {
        static INDEX:RefCell<Option<ToolIndex>>=const{RefCell::new(None)};
    }
    INDEX.with_borrow_mut(|slot| {
        let identity = Arc::downgrade(track);
        if slot.as_ref().is_none_or(|old| !old.track.ptr_eq(&identity)) {
            let entries = tools(track)
                .take(track.assets.len())
                .map(|id| (id, fingerprint(&track.assets[id])))
                .collect();
            *slot = Some(ToolIndex {
                track: identity,
                entries,
            });
        }
        visit(&slot.as_ref().unwrap().entries)
    })
}
fn raw(track: &Arc<PointerTrack>, id: usize) -> Result<(&CursorAsset, String), String> {
    with_tools(track, |entries| {
        entries
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, key)| (&track.assets[id], key.clone()))
            .ok_or_else(|| MISSING.into())
    })
}
pub(super) fn info(e: &Editor) -> Result<Value, String> {
    let t = &e.automatic.full;
    let library = read_library(&e.history.current().metadata)?;
    let lookup: HashMap<_, _> = library
        .iter()
        .map(|entry| (entry.fingerprint.to_ascii_uppercase(), &entry.image))
        .collect();
    let rows = with_tools(t, |entries| {
        entries
            .iter()
            .map(|(id, hash)| {
                let entry = lookup.get(hash);
                let shown = entry.copied().unwrap_or(&t.assets[*id]);
                json!({
                    "id":id, "width":shown.width, "height":shown.height,
                    "x":shown.hot_x, "y":shown.hot_y, "replaced":entry.is_some()
                })
            })
            .collect::<Vec<_>>()
    });
    Ok(json!({"rows":rows}))
}
fn replacement(doc: &Model, hash: &str) -> Result<Option<CursorAsset>, String> {
    doc.metadata["Cursor"]["Library"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|r| {
                r["Fingerprint"]
                    .as_str()
                    .is_some_and(|v| v.eq_ignore_ascii_case(hash))
            })
        })
        .map(|row| CursorAsset::deserialize(&row["Image"]).map_err(|e| e.to_string()))
        .transpose()
}
fn encode(
    width: u32,
    height: u32,
    color: png::ColorType,
    pixels: &[u8],
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    {
        let mut output = png::Encoder::new(&mut bytes, width, height);
        output.set_color(color);
        output.set_depth(png::BitDepth::Eight);
        let mut writer = output.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(pixels).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}
fn prepare(raw: &CursorAsset, bytes: &[u8]) -> Result<CursorAsset, String> {
    if !(1..=512).contains(&raw.width)
        || !(1..=512).contains(&raw.height)
        || raw.hot_x >= raw.width
        || raw.hot_y >= raw.height
    {
        return Err(INVALID.into());
    }
    if bytes.len() > MAX_BYTES {
        return Err("PNG > 2 MiB".into());
    }
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: 8 * 1024 * 1024,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|_| INVALID)?;
    let (w, h) = reader.info().size();
    if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
        return Err(INVALID.into());
    }
    let mut pixels = vec![
        0;
        reader
            .output_buffer_size()
            .filter(|n| *n <= 512 * 512 * 4)
            .ok_or(INVALID)?
    ];
    let frame = reader.next_frame(&mut pixels).map_err(|_| INVALID)?;
    reader.finish().map_err(|_| INVALID)?;
    let (width, height) = (frame.width, frame.height);
    let png = encode(
        width,
        height,
        frame.color_type,
        &pixels[..frame.buffer_size()],
    )?;
    Ok(CursorAsset {
        width,
        height,
        png,
        hot_x: raw.hot_x * width / raw.width,
        hot_y: raw.hot_y * height / raw.height,
    })
}
fn open(path: &Path, raw: &CursorAsset) -> Result<CursorAsset, String> {
    let path = crate::store::resolve(Path::new(""), path.to_str().ok_or(INVALID)?)?;
    let mut data = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    prepare(raw, &data)
}
fn coordinate(v: &Value, bound: u32) -> Result<u32, String> {
    Ok(v.as_u64()
        .filter(|n| *n < bound as u64)
        .ok_or("热点超出图像范围")? as u32)
}
pub(super) fn change(e: &Editor, op: &str, v: &Value) -> Result<Model, String> {
    let id = v["id"].as_u64().ok_or(MISSING)? as usize;
    let (source, key) = raw(&e.automatic.full, id)?;
    let mut m = e.history.current().as_ref().clone();
    let mut items = read_library(&m.metadata)?;
    let mut previous = None;
    if let Some(pos) = items
        .iter()
        .position(|r| r.fingerprint.eq_ignore_ascii_case(&key))
    {
        previous = Some(items.remove(pos).image)
    }
    if op == "restore" {
        if previous.is_none() {
            return Err(MISSING.into());
        }
    } else {
        let mut image = match op {
            "hotspot" => previous.unwrap_or_else(|| source.clone()),
            "replace" => {
                let upload = CursorAsset::deserialize(&v["image"]).map_err(|_| INVALID)?;
                let verified = prepare(source, &upload.png)?;
                if verified.width != upload.width || verified.height != upload.height {
                    return Err(INVALID.into());
                }
                verified
            }
            _ => return Err("未知的光标工具操作".into()),
        };
        image.hot_x = coordinate(&v["x"], image.width)?;
        image.hot_y = coordinate(&v["y"], image.height)?;
        items.push(CursorReplacement {
            fingerprint: key,
            image,
        });
    }
    if items.len() > 64 || items.iter().map(|x| x.image.png.len()).sum::<usize>() > 6 * 1024 * 1024
    {
        return Err(LIMIT.into());
    }
    replace_library(Arc::make_mut(&mut m.metadata), &items)?;
    Ok(m)
}
fn snapshot(host: &Host, revision: u64) -> Result<Captured, String> {
    let guard = host.editor.lock().map_err(|_| CHANGED)?;
    let e = guard
        .as_ref()
        .filter(|e| e.revision == revision)
        .ok_or(CHANGED)?;
    Ok((e.automatic.full.clone(), e.history.current().clone()))
}
pub(crate) fn cursor_tool(
    state: &crate::Shared,
    revision: u64,
    id: usize,
    pick: bool,
) -> Result<Option<CursorAsset>, String> {
    let host = state.clone();
    blocking(move || {
        let (t, m) = snapshot(&host, revision)?;
        let (source, key) = raw(&t, id)?;
        let image = if pick {
            let selected=host.pick_asset("选择光标 · Select cursor",&[("PNG",&["png"])])?;
            let Some(file) = selected else {
                return Ok(None);
            };
            open(&file, source)?
        } else {
            replacement(&m, &key)?.unwrap_or_else(|| source.clone())
        };
        snapshot(&host, revision)?;
        Ok(Some(image))
    })
}
pub(crate) fn cursor_tool_tile(
    state: &crate::Shared,
    revision: u64,
    id: usize,
) -> Result<Response, String> {
    let host = state.clone();
    blocking(move || {
        let (t, m) = snapshot(&host, revision)?;
        let (source, key) = raw(&t, id)?;
        let replacement = replacement(&m, &key)?;
        let shown = replacement.as_ref().unwrap_or(source);
        let style = pointer::cursor(&m)?;
        mio_scene::configure_native_assets(host.codecs()?.component_root())?;
        // The inspector renders the asset at its own size (CursorOrigin.Captured).
        let pixels = mio_scene::native::cursor_captured(
            &shown.png,
            shown.width,
            shown.height,
            style.sharpness,
            style.shadow,
        )?;
        snapshot(&host, revision)?;
        Ok(pointer::bgra(pixels))
    })
}
#[cfg(test)]
#[path = "library/replay.rs"]
mod replay;
#[cfg(test)]
mod tests {
    use super::*;
    use mio_pointer::PointerSample;
    fn image(w: u32, h: u32) -> CursorAsset {
        CursorAsset {
            width: w,
            height: h,
            hot_x: w / 2,
            hot_y: h / 3,
            png: encode(w, h, png::ColorType::Rgba, &vec![255; (w * h * 4) as usize]).unwrap(),
        }
    }
    fn fixture() -> Host {
        let h = crate::inspector::tests::fixture();
        let t = PointerTrack {
            assets: vec![image(32, 48), image(10, 20), image(24, 40)],
            samples: [
                ("busy", 1),
                ("arrow", 1),
                ("cross", 1),
                ("custom", 2),
                ("custom", 0),
                ("custom", 2),
            ]
            .map(|(shape, asset)| PointerSample {
                shape: shape.into(),
                asset,
                ..Default::default()
            })
            .to_vec(),
            ..Default::default()
        };
        h.editor.lock().unwrap().as_mut().unwrap().automatic.full = Arc::new(t);
        h
    }
    fn edit(h: &Host, op: &str, value: Value) -> Result<Value, String> {
        let r = h.editor.lock().unwrap().as_ref().unwrap().revision;
        h.inspect_look(r, "library", -1, op, &value, 0.)
            .map(|v| v["settings"].clone())
    }
    #[test]
    fn custom_tool_filter_pick_hotspot_reopen_restore_and_undo() {
        let ffmpeg = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_scene::configure_native_assets(ffmpeg.parent().unwrap()).unwrap();
        let h = fixture();
        let initial = edit(&h, "read", Value::Null).unwrap();
        let rows = initial["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], 2);
        assert_eq!(rows[1]["id"], 0);
        assert!(edit(&h, "hotspot", json!({"id":1,"x":3,"y":5})).is_err());
        let raw = image(32, 48);
        let replacement = prepare(&raw, &image(19, 65).png).unwrap();
        assert_eq!((replacement.hot_x, replacement.hot_y), (9, 21));
        let next = edit(
            &h,
            "replace",
            json!({"id":0,"x":18,"y":0,"image":replacement}),
        )
        .unwrap();
        assert_eq!(next["rows"][1]["x"], 18);
        assert_eq!(next["rows"][1]["width"], 19);
        assert_eq!(next["rows"][1]["replaced"], true);
        assert!(edit(&h, "hotspot", json!({"id":0,"x":19,"y":0})).is_err());
        let next = edit(&h, "hotspot", json!({"id":0,"x":5,"y":64})).unwrap();
        assert_eq!(next["rows"][1]["y"], 64);
        let rev = h.editor.lock().unwrap().as_ref().unwrap().revision;
        h.inspect_look(rev, "cursor", -1, "Reset", &Value::Null, 0.)
            .unwrap();
        let before = {
            let g = h.editor.lock().unwrap();
            let m = g.as_ref().unwrap().history.current().clone();
            let reopened = Model::parse(m.to_document()).unwrap();
            let chosen = super::replacement(&reopened, &fingerprint(&raw))
                .unwrap()
                .unwrap();
            assert_eq!(
                (chosen.width, chosen.height, chosen.hot_x, chosen.hot_y),
                (19, 65, 5, 64)
            );
            let (w, h, p) =
                mio_scene::native::cursor_captured(&chosen.png, 19, 65, 0.56, true).unwrap();
            assert_eq!(p.len(), (w * h * 4) as usize);
            m
        };
        assert_eq!(edit(&h, "restore", json!({"id":0})).unwrap(), initial);
        let mut g = h.editor.lock().unwrap();
        let e = g.as_mut().unwrap();
        e.edit("undo", 0, 0., 0.).unwrap();
        assert!(Arc::ptr_eq(e.history.current(), &before));
    }
    #[test]
    fn reject_corrupt_and_oversized_png_and_full_libraries_without_changing_history() {
        let h = fixture();
        let raw = image(32, 48);
        let mut corrupt = raw.png.clone();
        corrupt[46] ^= 53;
        for bad in [corrupt, image(513, 1).png, vec![0; MAX_BYTES + 1]] {
            assert!(prepare(&raw, &bad).is_err());
        }
        let mut lock = h.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let mut m = e.history.current().as_ref().clone();
        let items = (0..64)
            .map(|i| CursorReplacement {
                fingerprint: format!("{i:064X}"),
                image: raw.clone(),
            })
            .collect::<Vec<_>>();
        replace_library(Arc::make_mut(&mut m.metadata), &items).unwrap();
        e.commit(m);
        let rev = e.revision;
        assert_eq!(
            change(e, "hotspot", &json!({"id":0,"x":0,"y":0})).unwrap_err(),
            LIMIT
        );
        assert_eq!(rev, e.revision);
    }
}
