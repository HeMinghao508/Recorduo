//! Pure naming and shelf logic. The host supplies local time and file probes.
use super::{Preferences, clean_paths};
use std::path::{Path, PathBuf};

pub const PROJECT_EXTENSION: &str = "recorduo";
pub const LEGACY_PROJECT_EXTENSION: &str = "miostudio";
pub const PROJECT_EXTENSIONS: &[&str] = &[PROJECT_EXTENSION, LEGACY_PROJECT_EXTENSION];

pub fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| PROJECT_EXTENSIONS.iter().any(|s| ext.eq_ignore_ascii_case(s)))
}

fn key(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut u = c.to_uppercase();
            let first = u.next().unwrap();
            if u.next().is_some() { c } else { first }
        })
        .collect()
}
fn valid(s: &str) -> bool {
    !s.trim().is_empty() && !s.contains('\0')
}
pub fn recording_name(
    folder: &Path,
    now: [u16; 6],
    mut exists: impl FnMut(&Path) -> bool,
) -> PathBuf {
    let [y, m, d, h, i, s] = now;
    let stem = format!("{y:04}{m:02}{d:02}-{h:02}{i:02}{s:02}");
    for n in 1u64.. {
        let prefix = if n == 1 {
            stem.clone()
        } else {
            format!("{stem}-{n}")
        };
        if ["mp4", "miopointer", "camera.mp4", "mic.flac"]
            .iter()
            .chain(PROJECT_EXTENSIONS)
            .all(|suffix| !exists(&folder.join(format!("{prefix}.{suffix}"))))
        {
            return folder.join(format!("{prefix}.mp4"));
        }
    }
    unreachable!()
}
fn automatic(name: &str, year: u16) -> Option<String> {
    if !name.is_ascii() {
        return None;
    }
    let (digits, suffix) = if name.len() == 27
        && name.starts_with("Mio ")
        && [8, 11, 17, 20, 23]
            .iter()
            .all(|&i| name.as_bytes()[i] == b'-')
        && name.as_bytes()[14] == 32
    {
        name[24..].parse::<u16>().ok()?;
        (name[4..23].replace([' ', '-'], ""), String::new())
    } else {
        if name.len() < 15 || name.as_bytes()[8] != 45 {
            return None;
        }
        let end = if name.len() > 15 {
            let ix = name[15..].strip_prefix('-')?.trim().parse::<i32>().ok()?;
            if ix <= 1 {
                return None;
            }
            format!(" ({ix})")
        } else {
            String::new()
        };
        (name[..15].replace('-', ""), end)
    };
    if digits.len() != 14 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |a, b| digits[a..b].parse::<u16>().ok();
    let (y, m, d, h, i, s) = (
        n(0, 4)?,
        n(4, 6)?,
        n(6, 8)?,
        n(8, 10)?,
        n(10, 12)?,
        n(12, 14)?,
    );
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [
        0,
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if y == 0 || m == 0 || m > 12 || d == 0 || d > days[m as usize] || h > 23 || i > 59 || s > 59 {
        return None;
    }
    let prefix = if y == year {
        String::new()
    } else {
        format!("{:02}-", y % 100)
    };
    Some(format!(
        "{prefix}{m:02}-{d:02} {h:02}:{i:02}:{s:02}{suffix}"
    ))
}
pub fn project_title(path: &Path, year: u16) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    automatic(&stem, year).unwrap_or_else(|| stem.into_owned())
}
pub fn renamed(path: &Path, name: &str) -> Result<PathBuf, String> {
    let label = name.trim();
    if !is_project(path)
        || label.is_empty()
        || label.ends_with('.')
        || name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
    {
        return Err("工程名称无效".into());
    }
    let root = label
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(&*root, "NUL" | "CON" | "AUX" | "PRN" | "CONIN$" | "CONOUT$")
        || ["LPT", "COM"].into_iter().any(|p| {
            root.strip_prefix(p)
                .is_some_and(|d| d.chars().count() == 1 && "123456789¹²³".contains(d))
        })
    {
        return Err("工程名为系统保留名称".into());
    }
    // A shelf rename changes only the stem of an existing project.
    let mut name = std::ffi::OsString::from(label);
    name.push(".");
    name.push(path.extension().unwrap());
    Ok(path.with_file_name(name))
}
impl Preferences {
    pub fn entries(&self) -> Vec<String> {
        let mut v: Vec<_> = self.pinned.iter().chain(&self.recent).cloned().collect();
        clean_paths(&mut v, usize::MAX);
        v
    }
    pub fn remember(&mut self, path: &str) {
        if valid(path) {
            self.recent.insert(0, path.to_owned());
            clean_paths(&mut self.recent, 12)
        }
    }
    pub fn pin(&mut self, path: &str, pin: bool) {
        if !valid(path) {
            return;
        }
        if pin {
            self.pinned.insert(0, path.to_owned());
            clean_paths(&mut self.pinned, usize::MAX)
        } else {
            self.remember(path);
            let k = key(path);
            self.pinned.retain(|s| key(s) != k)
        }
    }
    pub fn replace_path(&mut self, path: &str, replacement: Option<&str>) {
        let k = key(path);
        for list in [&mut self.pinned, &mut self.recent] {
            for s in list.iter_mut() {
                if key(s) == k {
                    *s = replacement.unwrap_or_default().to_owned()
                }
            }
            clean_paths(list, usize::MAX)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shelf_restart() {
        let mut p = Preferences::new_user();
        for i in 0..35 {
            p.remember(&format!("clip{i}"))
        }
        p.pin("clip4", true);
        p.pin("CLIP4", true);
        p.pin("clip34", true);
        p.pin("clip2", true);
        p.remember("   ");
        p.pin("A\0B", true);
        p.remember("Éd");
        p.remember("éd");
        let mut p = Preferences::decode(&p.encode().unwrap()).unwrap();
        assert_eq!(p.recent.len(), 12);
        assert_eq!(p.pinned, ["clip2", "clip34", "CLIP4"]);
        assert_eq!(p.entries().len(), 14);
        p.replace_path("CLIP34", Some("clip4"));
        assert_eq!(p.pinned, ["clip2", "clip4"]);
        p.pin("cLiP4", false);
        assert_eq!(p.recent[0], "cLiP4");
        p.replace_path("clip2", None);
        p.replace_path("clip4", None);
        assert!(p.pinned.is_empty());
        assert_eq!(p.recent.len(), 11);
    }
    #[test]
    fn names() {
        let taken = [
            "20260228-040506.mp4",
            "20260228-040506-2.mic.flac",
            "20260228-040506-3.camera.mp4",
            "20260228-040506-4.miopointer",
            "20260228-040506-5.recorduo",
            "20260228-040506-6.miostudio",
        ];
        let p = recording_name(Path::new("dir"), [2026, 2, 28, 4, 5, 6], |p| {
            taken.iter().any(|&s| p.ends_with(s))
        });
        assert!(p.ends_with("20260228-040506-7.mp4"));
        assert_eq!(project_title(&p, 2025), "26-02-28 04:05:06 (7)");
        for ext in ["MiOStudio", "RecordUO"] {
            let old = PathBuf::from(format!("before.{ext}"));
            assert_eq!(renamed(&old, "after.cut").unwrap(), PathBuf::from(format!("after.cut.{ext}")));
        }
        let title = |p: &str| project_title(Path::new(p), 2024);
        assert_eq!(title("Mio 2024-02-29 04-05-06-345.mp4"), "02-29 04:05:06");
        for s in [
            "20230229-065522",
            "Mio 2024-02-31 04-05-06-345",
            "20240229-265522",
            "20240229-165522-1",
            "标题",
        ] {
            assert_eq!(title(s), s)
        }
        for s in [
            "CON", "NUL.jsx", "name.", "a?", " ", "a/b", "../a", "Lpt3", "a\nb",
        ] {
            assert!(renamed(Path::new("A.recorduo"), s).is_err())
        }
        assert!(renamed(Path::new("A.mp4"), "next").is_err());
    }
}
