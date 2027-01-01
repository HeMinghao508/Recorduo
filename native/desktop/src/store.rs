use mio_core::model::{MAX_PROJECT, Model};
use mio_media::MediaInfo;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

// commit replaces the JSON file. Lock a stable sibling instead, and keep
// it in place so a waiting writer always locks the same file. Dropping the
// handle releases the lock even on an early return or process exit.
pub(crate) fn lock_settings(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    local(path)?;
    fs::create_dir_all(path.parent().ok_or("没有保存目录")?).map_err(io)?;
    let lock = File::options()
        .read(true).write(true).create(true).truncate(false)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path.with_extension("lock")).map_err(io)?;
    lock.lock().map_err(io)?;
    Ok(lock)
}

const MAX_UI: usize = 65536;

fn read_ui(path: &Path) -> Result<Value, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(e) => return Err(io(e)),
    };
    let mut buf = Vec::new();
    file.take(MAX_UI as u64 + 1).read_to_end(&mut buf).map_err(io)?;
    if buf.len() > MAX_UI { return Err("界面设置超过 64 KiB".into()); }
    serde_json::from_slice(&buf).map_err(|e| e.to_string())
}

pub fn ui_settings(dir: &Path) -> Value {
    read_ui(&dir.join("desktop.json")).unwrap_or_default()
}

// Keep unrelated changes from other windows, including individual timeline
// rows and shortcuts. Arrays such as the track order are one setting.
fn apply_ui_changes(latest: &mut Value, saved: &Value, current: &Value) {
    let Some(fields) = current.as_object() else {
        latest.clone_from(current);
        return;
    };
    if !latest.is_object() { *latest = json!({}); }
    let target = latest.as_object_mut().unwrap();
    if let Some(old) = saved.as_object() {
        for key in old.keys().filter(|k| !fields.contains_key(*k)) {
            target.remove(key);
        }
    }
    for (key, value) in fields {
        if saved.get(key) != Some(value) {
            apply_ui_changes(target.entry(key.clone()).or_insert(Value::Null), &saved[key], value);
        }
    }
}

pub fn merge_ui(dir: &Path, saved: &mut Value, current: &Value) -> Result<(), String> {
    if saved == current { return Ok(()); }
    let path = dir.join("desktop.json");
    let _writer = lock_settings(&path)?;
    let mut latest = read_ui(&path)?;
    apply_ui_changes(&mut latest, saved, current);
    commit(&path, &encode(&latest, MAX_UI)?, true)?;
    // Retain the local snapshot. Copying the merged file here would make
    // the next edit look like a reversal of another window's changes.
    saved.clone_from(current);
    Ok(())
}

#[cfg(test)]
pub fn remember_ui(dir: &Path, v: &Value) -> Result<(), String> {
    let path = dir.join("desktop.json");
    let _writer = lock_settings(&path)?;
    commit(&path, &encode(v, MAX_UI)?, true)
}
fn io(e: std::io::Error) -> String {
    e.to_string()
}

pub fn local(path: &Path) -> Result<(), String> {
    let s = path.to_str().ok_or("路径需要是有效 Unicode")?;
    let b = s.as_bytes();
    if b.len() <= 3
        || !b[0].is_ascii_alphabetic()
        || &b[1..3] != b":\\"
        || b[3..].iter().any(|c| *c == 0 || *c == b':')
    {
        return Err("需要受支持的本机路径".into());
    }
    let root = [b[0] as u16, 58, 92, 0];
    // SAFETY: a checked ASCII drive letter and a NUL-terminated drive root.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3) {
        return Err("仅支持本地素材".into());
    }
    Ok(())
}
pub(crate) fn resolve(folder: &Path, text: &str) -> Result<PathBuf, String> {
    let path = if let Some(name) = text.strip_prefix("./") {
        if name.is_empty() || name.contains(['/', '\\', ':']) || matches!(name, "." | "..") {
            return Err("不合法的相对引用".into());
        }
        folder.join(name)
    } else {
        PathBuf::from(text)
    };
    local(&path)?;
    if !path.is_file() {
        return Err("找不到工程引用的本地素材".into());
    }
    let resolved = path.canonicalize().map_err(io)?;
    let native = resolved.to_str().ok_or("无效的素材路径")?;
    local(Path::new(native.strip_prefix(r"\\?\").unwrap_or(native)))?;
    Ok(path)
}
fn map_assets(
    value: &mut Value,
    mut map: impl FnMut(&str) -> Result<String, String>,
) -> Result<(), String> {
    fn visit(
        slot: &mut Value,
        f: &mut impl FnMut(&str) -> Result<String, String>,
    ) -> Result<(), String> {
        if !slot.is_null() {
            *slot = Value::String(f(slot.as_str().ok_or("素材路径无效")?)?)
        }
        Ok(())
    }
    for field in [
        "/Source",
        "/PointerPath",
        "/Microphone/Path",
        "/Webcam/Path",
        "/Webcam/Replacement/Path",
        "/Scene/ImagePath",
    ] {
        if let Some(slot) = value.pointer_mut(field) {
            visit(slot, &mut map)?;
        }
    }
    if let Some(list) = value["Audio"].as_array_mut() {
        for entry in list {
            if !entry["Path"].is_string() {
                return Err("配乐缺少路径".into());
            }
            visit(&mut entry["Path"], &mut map)?;
        }
    }
    Ok(())
}
pub fn load(path: &Path) -> Result<Model, String> {
    local(path)?;
    let mut data = Vec::new();
    File::open(path)
        .map_err(io)?
        .take(MAX_PROJECT as u64 + 1)
        .read_to_end(&mut data)
        .map_err(io)?;
    let mut doc = Model::decode(&data)?.to_document();
    let folder = path.parent().ok_or("没有工程目录")?;
    map_assets(&mut doc, |text| {
        Ok(resolve(folder, text)?.to_string_lossy().into_owned())
    })?;
    let model = Model::parse(doc)?;
    mio_core::preferences::normalize_project(&model)
}
pub fn import(path: &Path, info: MediaInfo) -> Result<Model, String> {
    local(path)?;
    let mut doc: Value =
        serde_json::from_str(include_str!("../defaults/import.json")).map_err(|e| e.to_string())?;
    doc["Version"] = 1.into();
    doc["Shortcuts"] = json!(mio_core::preferences::Shortcuts::default());
    doc["Source"] = path.to_str().ok_or("路径无效")?.into();
    doc["Width"] = info.width.into();
    doc["Height"] = info.height.into();
    doc["Fps"] = info.fps.into();
    doc["SourceDuration"] = info.duration.into();
    doc["HasAudio"] = info.has_audio.into();
    doc["Clips"] = json!([{"In":0,"Out":info.duration,"Speed":1}]);
    Model::parse(doc)
}
pub fn save_copy(model: &Model, path: &Path) -> Result<(), String> {
    save(model, path, false)
}
pub fn save(model: &Model, path: &Path, replace: bool) -> Result<(), String> {
    local(path)?;
    if !mio_core::preferences::is_project(path) {
        return Err("请选择 .recorduo 文件名".into());
    }
    let folder = path.parent().ok_or("没有保存目录")?;
    let mut doc = model.to_document();
    map_assets(&mut doc, |text| {
        let asset = resolve(folder, text)?;
        if std::path::absolute(&asset)
            .map_err(io)?
            .to_string_lossy()
            .to_uppercase()
            == std::path::absolute(path)
                .map_err(io)?
                .to_string_lossy()
                .to_uppercase()
            || (path.try_exists().map_err(io)?
                && same_file::is_same_file(&asset, path).map_err(io)?)
        {
            return Err("不能覆盖原素材".into());
        }
        if asset.parent() == Some(folder) {
            return Ok(format!(
                "./{}",
                asset.file_name().unwrap().to_string_lossy()
            ));
        }
        Ok(text.to_string())
    })?;
    let bytes = encode(&doc, MAX_PROJECT)?;
    commit(path, &bytes, replace)
}
fn encode(doc: &Value, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        bytes = serde_json::to_vec(&doc).map_err(|e| e.to_string())?;
    }
    if bytes.len() > limit {
        return Err("工程数据超过 32 MiB".into());
    }
    Ok(bytes)
}
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    commit(path, bytes, false)
}
pub fn commit(path: &Path, bytes: &[u8], replace: bool) -> Result<(), String> {
    local(path)?;
    let folder = path.parent().ok_or("没有保存目录")?;
    if !replace && path.exists() {
        return Err("另存副本需要新文件名，已有文件已保留".into());
    }
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let tmp = folder.join(format!(".mio-{:032x}.tmp", u128::from_le_bytes(nonce)));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(io)?;
    let write = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    // Same-directory atomic publication. Copy mode never overwrites an existing path.
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let result = write.and_then(|_| {
        let (src, dst) = (wide(&tmp), wide(path));
        // SAFETY: both are live, NUL-terminated native paths. The host must request replacement explicitly.
        if unsafe {
            MoveFileExW(
                src.as_ptr(),
                dst.as_ptr(),
                MOVEFILE_WRITE_THROUGH
                    | if replace {
                        MOVEFILE_REPLACE_EXISTING
                    } else {
                        0
                    },
            )
        } == 0
        {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_window_only_publishes_its_own_ui_changes() {
        let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("shared-ui-{}", std::process::id()));
        let mut first = json!({"theme":"dark","rows":{"0:0":100},"right_div":300});
        let mut second = first.clone();
        remember_ui(&dir, &first).unwrap();
        let mut a = first.clone();
        let mut b = second.clone();
        a["theme"] = "light".into();
        a["rows"]["1:0"] = 45.into();
        a["keys"]["play"] = "F6".into();
        merge_ui(&dir, &mut first, &a).unwrap();
        b["rows"].as_object_mut().unwrap().remove("0:0");
        b.as_object_mut().unwrap().remove("right_div");
        b["keys"]["next"] = "F7".into();
        merge_ui(&dir, &mut second, &b).unwrap();
        b["scale"] = 1.25.into();
        merge_ui(&dir, &mut second, &b).unwrap();
        assert_eq!(ui_settings(&dir), json!({
            "theme":"light","rows":{"1:0":45},"keys":{"play":"F6","next":"F7"},"scale":1.25
        }));
        // A failed write must leave the change pending for the next save.
        a["oversize"] = "x".repeat(MAX_UI + 1).into();
        assert!(merge_ui(&dir, &mut first, &a).is_err());
        assert!(first.get("oversize").is_none());
        assert_eq!(ui_settings(&dir)["scale"], 1.25);
    }

    #[test]
    fn atomic_guard_and_size() {
        let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("atomic-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let orig = dir.join("source.recorduo");
        fs::write(&orig, b"media").unwrap();
        let alias = dir.join("alias.recorduo");
        fs::hard_link(&orig, &alias).unwrap();
        let mut source=Model::parse(json!({"Source":orig,"Width":640,"Height":360,"Fps":60,"SourceDuration":4,"Clips":[{"In":0,"Out":4,"Speed":1}]})).unwrap();
        for path in [orig.clone(), dir.join("SOURCE.recorduo"), alias] {
            assert!(save(&source, &path, true).is_err())
        }
        assert_eq!(fs::read(&orig).unwrap(), b"media");
        let file = dir.join("recovery.recorduo");
        commit(&file, b"old", false).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(save(&source, &file, true).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"old");
        drop(lock);
        assert!(
            fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().ends_with(".tmp"))
        );
        save(&source, &file, true).unwrap();
        assert_eq!(&source, &load(&file).unwrap());
        let old = fs::read(&file).unwrap();
        let doc = source.to_document();
        let size = serde_json::to_vec(&doc).unwrap().len();
        assert_eq!(encode(&doc, size).unwrap().len(), size);
        assert!(encode(&doc, size - 1).is_err());
        std::sync::Arc::make_mut(&mut source.metadata)["Comment"] =
            Value::String("a".repeat(MAX_PROJECT));
        assert!(save(&source, &file, true).is_err());
        assert_eq!(fs::read(&file).unwrap(), old);
    }
}
