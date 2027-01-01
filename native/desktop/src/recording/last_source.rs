//! Restore an exact recording source. Titles, monitor handles and display
//! ordinals are not persistent identities.
use mio_capture::source::{Bounds, Desktop, Source, SystemDesktop, Target};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HWND},
    Graphics::Gdi::{DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, EnumDisplayDevicesW},
    System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::{EDD_GET_DEVICE_INTERFACE_NAME, GetWindowThreadProcessId},
};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Saved {
    Display { id: String, screen: Bounds },
    Region { id: String, screen: Bounds, rect: Bounds },
    Window { handle: isize, owner: u32, thread: u32, created: u64 },
}

fn monitor_id(device: &str, monitor: isize, screen: Bounds) -> Option<String> {
    let current = SystemDesktop.display(monitor)?;
    if current.name != device || current.screen != screen || !screen.valid() {
        return None;
    }
    let name: Vec<u16> = device.encode_utf16().chain([0]).collect();
    let mut id = None;
    for index in 0..32 {
        let mut info = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // Query the monitor interface behind this desktop output. A cloned
        // output or a driver without an unambiguous identity needs re-selection.
        if unsafe { EnumDisplayDevicesW(name.as_ptr(), index, &mut info, EDD_GET_DEVICE_INTERFACE_NAME) }
            == 0
        {
            return id;
        }
        if info.StateFlags & DISPLAY_DEVICE_ACTIVE == 0 {
            continue;
        }
        let len = info.DeviceID.iter().position(|&v| v == 0)?;
        if id.is_some() || len == 0 {
            return None;
        }
        let path = String::from_utf16(&info.DeviceID[..len]).ok()?;
        id = Some(format!("{:x}", Sha256::digest(path.as_bytes())));
    }
    None
}

fn identify(source: &Source) -> Option<Saved> {
    Some(match source {
        Source::Display { device, monitor, screen } => {
            Saved::Display { id: monitor_id(device, *monitor, *screen)?, screen: *screen }
        }
        Source::Region { device, monitor, screen, rect } if screen.contains_region(*rect) => {
            Saved::Region { id: monitor_id(device, *monitor, *screen)?, screen: *screen, rect: *rect }
        }
        &Source::Window { handle, owner } if handle != 0 && owner != 0 => {
            let thread_id = || {
                let mut pid = 0;
                let tid = unsafe { GetWindowThreadProcessId(handle as HWND, &mut pid) };
                (tid != 0 && pid == owner).then_some(tid)
            };
            let thread = thread_id()?;
            let mut born = FILETIME::default();
            // Check the HWND again after querying the process. A PID alone
            // can be recycled between sessions.
            unsafe {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, owner);
                if process.is_null() {
                    return None;
                }
                let ok = GetProcessTimes(
                    process,
                    &mut born,
                    &mut FILETIME::default(),
                    &mut FILETIME::default(),
                    &mut FILETIME::default(),
                );
                CloseHandle(process);
                if ok == 0 {
                    return None;
                }
            }
            let created = (u64::from(born.dwHighDateTime) << 32) | u64::from(born.dwLowDateTime);
            if created == 0 || thread_id()? != thread {
                return None;
            }
            Saved::Window { handle, owner, thread, created }
        }
        _ => return None,
    })
}

pub(super) fn remember(source: &Source) -> Value {
    identify(source).map_or_else(|| json!({"kind":"unavailable"}), |s| json!(s))
}

pub(super) fn resolve(saved: &Value, targets: &[Target]) -> Option<Target> {
    matching(saved, targets, identify)
}

fn matching(saved: &Value, targets: &[Target], read: impl Fn(&Source) -> Option<Saved>) -> Option<Target> {
    let saved: Saved = serde_json::from_value(saved.clone()).ok()?;
    let mut matches = targets.iter().filter_map(|target| {
        let candidate = match (&saved, &target.source) {
            (Saved::Window { handle, owner, .. }, Source::Window { handle: h, owner: p })
                if handle == h && owner == p =>
            {
                target.clone()
            }
            (Saved::Display { screen, .. }, Source::Display { screen: now, .. }) if screen == now => {
                target.clone()
            }
            (Saved::Region { screen, rect, .. }, Source::Display { device, monitor, screen: now })
                if screen == now && now.contains_region(*rect) =>
            {
                Target {
                    name: format!("{} × {}", rect.width(), rect.height()),
                    source: Source::Region {
                        device: device.clone(),
                        monitor: *monitor,
                        screen: *now,
                        rect: *rect,
                    },
                }
            }
            _ => return None,
        };
        (read(&candidate.source)? == saved).then_some(candidate)
    });
    let target = matches.next()?;
    matches.next().is_none().then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_rejects_ambiguity_and_geometry_changes() {
        let screen = Bounds { left: 0, top: 0, right: 640, bottom: 480 };
        let source = Source::Display { device: "current".into(), monitor: 3, screen };
        let target = Target { source, name: "display".into() };
        let read = |_: &Source| Some(Saved::Display { id: "one".into(), screen });
        let mut saved = json!(read(&target.source));
        let targets = [target.clone(), target.clone()];
        assert_eq!(matching(&saved, &targets[..1], read), Some(target));
        assert!(matching(&saved, &targets, read).is_none());
        saved["screen"]["right"] = json!(800);
        assert!(matching(&saved, &targets[..1], read).is_none());
    }

    #[test]
    fn region_requires_matching_monitor_and_never_degrades_to_display() {
        let screen = Bounds { left: -800, top: 0, right: 0, bottom: 600 };
        let rect = Bounds { left: -720, top: 50, right: -80, bottom: 410 };
        let source = Source::Display { device: "current".into(), monitor: 7, screen };
        let targets = [Target { source, name: "screen".into() }];
        let saved = json!(Saved::Region { id: "one".into(), screen, rect });
        let read = |source: &Source| match *source {
            Source::Region { monitor: 7, screen, rect, .. } => {
                Some(Saved::Region { id: "one".into(), screen, rect })
            }
            _ => None,
        };
        let target = matching(&saved, &targets, read).unwrap();
        assert!(matches!(target.source, Source::Region { monitor: 7, rect: r, .. } if r == rect));
        assert_eq!(target.name, "640 × 360");
        let mut bad = saved.clone();
        bad["id"] = json!("other");
        assert!(matching(&bad, &targets, read).is_none());
        let mut bad = saved.clone();
        bad["rect"]["right"] = json!(80);
        assert!(matching(&bad, &targets, read).is_none());
        let mut bad = saved;
        bad["rect"].take();
        assert!(matching(&bad, &targets, read).is_none());
    }

    #[test]
    fn window_rejects_recycled_pid_and_uses_only_the_current_title() {
        let source = Source::Window { handle: 11, owner: 22 };
        let target = Target { source, name: "renamed".into() };
        let identity = |created| Saved::Window { handle: 11, owner: 22, thread: 33, created };
        let saved = json!(identity(44));
        let targets = std::slice::from_ref(&target);
        assert_eq!(matching(&saved, targets, |_| Some(identity(44))).as_ref(), Some(&target));
        assert!(matching(&saved, targets, |_| Some(identity(45))).is_none());
        assert!(matching(&saved, targets, |_| None).is_none());
        assert!(!saved.to_string().contains("renamed"));
    }
}
