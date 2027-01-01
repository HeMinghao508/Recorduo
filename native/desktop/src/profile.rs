//! A package's project library and preferences are shared by its editor processes.
use super::{Host, store};
use mio_core::{
    model::MAX_PROJECT,
    preferences::{PREVIEW_DIVISORS, PREVIEW_RATES, Preferences, renamed},
};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewOptions {
    divisor: i32,
    fps: i32,
    still_blur: bool,
}

pub(crate) fn preview_options(
    state: &crate::Shared,
    options: Option<PreviewOptions>,
) -> Result<Value, String> {
    state.preview_options(options)
}

impl Host {
    fn preview_options(&self, options: Option<PreviewOptions>) -> Result<Value, String> {
        // Only share the settings needed by the monitor. Changing a tier
        // must never rewrite the fixed width or expose other profile data.
        let view = |p: &Preferences| {
            json!({
                "width": p.preview_width,
                "divisor": p.preview_divisor,
                "fps": p.preview_rate,
                "stillBlur": p.paused_blur,
            })
        };
        let Some(options) = options else {
            return Ok(view(&self.prefs()?));
        };
        if !PREVIEW_DIVISORS.contains(&options.divisor) || !PREVIEW_RATES.contains(&options.fps) {
            return Err("预览分辨率或帧率无效".into());
        }
        self.update_prefs(|prefs| {
            prefs.preview_divisor = options.divisor;
            prefs.preview_rate = options.fps;
            prefs.paused_blur = options.still_blur;
            Ok(view(prefs))
        })
    }
    pub(crate) fn profile(&self) -> PathBuf {
        if let Some(dir) = &self.data {
            return dir.clone();
        }
        self.home
            .join(if self.smoke { "smoke" } else { "UserData" })
    }
    fn read_profile(&self) -> Result<Preferences, String> {
        let path = self.profile().join("preferences.json");
        let mut buf = Vec::new();
        match File::open(path).or_else(|e| {
            if e.kind() == ErrorKind::NotFound {
                File::open(self.profile().join("settings.json"))
            } else {
                Err(e)
            }
        }) {
            Ok(f) => {
                f.take(MAX_PROJECT as u64 + 1)
                    .read_to_end(&mut buf)
                    .map_err(|e| e.to_string())?;
                Preferences::decode(&buf)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Preferences::new_user()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn prefs(&self) -> Result<Preferences, String> {
        let _guard = self.profile_lock.lock().map_err(|_| "无法访问偏好设置")?;
        self.read_profile()
    }
    pub fn update_prefs<R>(
        &self,
        apply: impl FnOnce(&mut Preferences) -> Result<R, String>,
    ) -> Result<R, String> {
        let _guard = self.profile_lock.lock().map_err(|_| "无法访问偏好设置")?;
        // Always take the in-process lock first. Read-only callers can use
        // the last atomically published snapshot without a filesystem lock.
        let path = self.profile().join("preferences.json");
        let _writer = store::lock_settings(&path)?;
        let mut p = self.read_profile()?;
        let r = apply(&mut p)?;
        p.normalize();
        let bytes = p.encode()?;
        store::commit(&path, &bytes, true)?;
        Ok(r)
    }
    pub fn rename_item(&self, path: &Path, name: &str) -> Result<PathBuf, String> {
        store::local(path)?;
        let target = renamed(path, name)?;
        store::local(&target)?;
        let old = path.to_str().ok_or("路径无效")?;
        let new = target.to_str().ok_or("路径无效")?;
        if new == old {
            return Ok(target);
        }
        let mut moved = false;
        let result = self.update_prefs(|p| {
            if !p.entries().iter().any(|s| s == old) {
                return Err("请重新选择工程".into());
            }
            // An entry can change after the menu opens. Recheck the source
            // and reserve the recovery filename even before it exists.
            if !crate::shelf::can_modify_recent(self, path)
                || self.document_location(&target)?.reserved()
            {
                return Err("不能重命名示例、恢复工程或受保护的文件".into());
            }
            move_no_replace(path, &target)?;
            moved = true;
            p.replace_path(old, Some(new));
            Ok(())
        });
        if let Err(err) = result {
            if moved {
                move_no_replace(&target, path).map_err(|e| format!("{err}，无法回滚重命名 {e}"))?
            }
            return Err(err);
        }
        Ok(target)
    }
}
fn move_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |s: &Path| s.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (a, b) = (wide(from), wide(to));
    // SAFETY The buffers own both NUL-terminated paths through the call.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn independent_hosts_share_recent_and_pinned_updates() {
        let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("shared-profile-{}", std::process::id()));
        let paths = ["one.recorduo", "two.recorduo"].map(|name| dir.join(name));
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for path in &paths {
                // Each host owns a distinct profile_lock, as in separate windows.
                let host = Host { data: Some(dir.clone()), smoke: true, ..Default::default() };
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    host.update_prefs(|p| {
                        let peer = File::open(host.profile().join("preferences.lock")).unwrap();
                        assert!(peer.try_lock().is_err());
                        p.remember(path.to_str().unwrap());
                        p.pin(path.to_str().unwrap(), true);
                        Ok(())
                    }).unwrap();
                });
            }
        });
        let host = Host { data: Some(dir), smoke: true, ..Default::default() };
        let prefs = host.prefs().unwrap();
        assert_eq!(prefs.recent, prefs.pinned);
        assert_eq!(prefs.recent.len(), paths.len());
        for path in paths {
            assert!(prefs.recent.iter().any(|entry| Path::new(entry) == path));
        }
    }

    #[test]
    fn preview_profile_defaults_legacy_tiers_and_private_roundtrip() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("preview-prefs-{}-{stamp}", std::process::id()));
        let host = Host {
            data: Some(root.clone()),
            smoke: true,
            ..Default::default()
        };
        fs::create_dir_all(&root).unwrap();
        let original = root.join("settings.json");
        let saved = root.join("preferences.json");
        assert_eq!(
            host.preview_options(None).unwrap(),
            json!({
                "width":1280, "divisor":1, "fps":60, "stillBlur":true
            })
        );
        fs::write(&original, r#"{"PreviewRate":24}"#).unwrap();
        assert_eq!(
            host.preview_options(None).unwrap(),
            json!({"width":1280, "divisor":1, "fps":24, "stillBlur":true})
        );
        // Before tiers existed, a saved width was itself the selection.
        fs::write(&original, r#"{"PreviewWidth":1537}"#).unwrap();
        assert_eq!(
            host.preview_options(None).unwrap(),
            json!({"width":1537, "divisor":0, "fps":60, "stillBlur":true})
        );
        for (raw, expected) in [(10, 160), (10000, 4096), (1537, 1537)] {
            fs::write(
                &original,
                json!({
                    "PreviewWidth":raw,"PreviewDivisor":3,"PreviewRate":49,
                    "PausedBlur":false,"InterfaceScale":135
                })
                .to_string(),
            )
            .unwrap();
            assert_eq!(
                host.preview_options(None).unwrap(),
                json!({
                    "width":expected,"divisor":0,"fps":60,"stillBlur":false
                })
            );
        }
        let legacy = fs::read(&original).unwrap();
        assert!(!saved.exists());
        for divisor in PREVIEW_DIVISORS {
            for fps in PREVIEW_RATES {
                let changed = host
                    .preview_options(Some(PreviewOptions {
                        divisor,
                        fps,
                        still_blur: divisor == 0,
                    }))
                    .unwrap();
                assert_eq!(
                    changed,
                    json!({
                        "width":1537, "divisor":divisor, "fps":fps, "stillBlur":divisor == 0
                    })
                );
                assert_eq!(host.preview_options(None).unwrap(), changed);
                assert_eq!(host.prefs().unwrap().interface_scale, 135);
            }
        }
        let prior = fs::read(&saved).unwrap();
        for (divisor, fps) in [(3, 60), (0, 25)] {
            assert!(
                host.preview_options(Some(PreviewOptions {
                    divisor,
                    fps,
                    still_blur: true,
                }))
                .is_err()
            );
        }
        assert_eq!(fs::read(&original).unwrap(), legacy);
        assert_eq!(fs::read(&saved).unwrap(), prior);
    }
    #[test]
    fn recent_mutations_recheck_aliases_and_unused_recovery_destination() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let home = std::env::temp_dir().join(format!("mio-rename-{:016x}",u64::from_le_bytes(nonce)));
        fs::create_dir(&home).unwrap();
        let h = Host { home, smoke: true, ..Default::default() };
        fs::create_dir(h.profile()).unwrap();
        fs::create_dir(h.home.join("Tour")).unwrap();
        let personal = h.profile().join("personal.recorduo");
        let stale = h.home.join("stale.recorduo");
        let sample = h.home.join("Tour/another.recorduo");
        for path in [&personal, &stale, &sample] {
            fs::write(path, b"fixture").unwrap();
        }
        h.update_prefs(|p| {
            for path in [&personal, &stale, &sample] {
                p.remember(path.to_str().unwrap());
            }
            Ok(())
        }).unwrap();
        let before = h.prefs().unwrap().entries();
        assert!(!crate::shelf::can_modify_recent(&h, &sample));
        assert!(h.rename_item(&sample, "other").is_err());
        assert!(h.rename_item(&personal, "reCovery").is_err());
        assert!(!h.recovery().exists());
        assert!(crate::shelf::can_modify_recent(&h, &stale));
        // Simulate a new identity at the path already shown in the menu.
        fs::rename(&stale, h.home.join("previous.recorduo")).unwrap();
        fs::write(h.recovery(), b"reserved").unwrap();
        fs::hard_link(h.recovery(), &stale).unwrap();
        assert!(!crate::shelf::can_modify_recent(&h, &stale));
        assert!(h.rename_item(&stale, "other").is_err());
        assert_eq!(h.prefs().unwrap().entries(), before);
        assert_eq!(fs::read(&stale).unwrap(), b"reserved");
        assert_eq!(fs::read(h.recovery()).unwrap(), b"reserved");
        assert_eq!(fs::read(&personal).unwrap(), b"fixture");
        assert_eq!(fs::read(&sample).unwrap(), b"fixture");
    }
    #[test]
    fn profile_roundtrip_and_conflicts() {
        let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join(format!("prefs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let h = Host {
            home: dir.clone(),
            smoke: true,
            ..Default::default()
        };
        let a = dir.join("a.recorduo");
        let b = dir.join("b.recorduo");
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"second").unwrap();
        assert!(h.prefs().unwrap().use_default_preset);
        h.update_prefs(|p| {
            p.remember(a.to_str().unwrap());
            p.pin(a.to_str().unwrap(), true);
            Ok(())
        })
        .unwrap();
        assert!(h.rename_item(&a, "b").is_err());
        assert_eq!(fs::read(&b).unwrap(), b"second");
        let c = h.rename_item(&a, "  中文  ").unwrap();
        assert_eq!(fs::read(&c).unwrap(), b"first");
        let p = h.prefs().unwrap();
        assert_eq!(p.recent, p.pinned);
        assert_eq!(p.pinned[0], c.to_string_lossy());
        assert!(!a.exists());
        let f = h.profile().join("preferences.json");
        let original = fs::read(&f).unwrap();
        assert!(
            h.update_prefs::<()>(|p| {
                p.recent.clear();
                Err("cancel".into())
            })
            .is_err()
        );
        assert_eq!(original, fs::read(&f).unwrap());
    }
}
