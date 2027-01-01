//! Windows path spelling is not file identity. Check the destination directory
//! even for new files, and existing file identities for hard-linked aliases.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Location {
    Personal,
    Profile,
    Tour,
    Recovery,
    // Foreign windows' slots and hard links are read-only, never adopted.
    RecoveryAlias,
}

impl Location {
    pub(crate) fn reserved(self) -> bool {
        matches!(self, Self::Tour | Self::Recovery | Self::RecoveryAlias)
    }
}

fn canonical_dir(dir: &Path) -> Result<Option<PathBuf>> {
    if !dir.is_absolute() {
        return Ok(None);
    }
    match dir.canonicalize() {
        Ok(dir) => Ok(Some(dir)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn within(dir: &Path, root: &Path) -> bool {
    dir.ancestors()
        .any(|p| p.as_os_str().eq_ignore_ascii_case(root.as_os_str()))
}

fn alias(path: &Path, known: &Path) -> Result<bool> {
    if !known.is_absolute() || !known.try_exists().map_err(|e| e.to_string())? {
        return Ok(false);
    }
    match same_file::is_same_file(path, known) {
        Ok(same) => Ok(same),
        // Another window may have finished saving and retired its slot.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

fn recovery_location(path: &Path, slot: u32) -> Option<Location> {
    if !is_project(path) { return None; }
    let stem = path.file_stem()?.to_str()?;
    // A backup from an earlier occupant can be opened but must never be
    // adopted as the current autosave, even after its slot is reused.
    let backup = stem.rsplit_once('-').filter(|(_, suffix)| {
        suffix.len() == 16 && suffix.bytes().all(|c| c.is_ascii_hexdigit())
    });
    let name = backup.map_or(stem, |(name, _)| name);
    let owner = if name.eq_ignore_ascii_case("Recovery") {
        0
    } else {
        let (_, number) = name.rsplit_once('-')?;
        let n = number.parse::<u32>().ok()?;
        if !name.eq_ignore_ascii_case(&recovery_stem(n)) { return None; }
        n
    };
    Some(if owner == slot && backup.is_none() { Location::Recovery } else { Location::RecoveryAlias })
}

impl Host {
    pub(crate) fn document_location(&self, path: &Path) -> Result<Location> {
        store::local(path)?;
        let parent = path
            .parent()
            .ok_or("没有工程目录")?
            .canonicalize()
            .map_err(|e| e.to_string())?;
        let tour = self.home.join("Tour");
        if canonical_dir(&tour)?.is_some_and(|root| within(&parent, &root)) {
            return Ok(Location::Tour);
        }
        let profile = canonical_dir(&self.profile())?;
        if let Some(root) = &profile
            && parent.as_os_str().eq_ignore_ascii_case(root.as_os_str())
            && let Some(location) = recovery_location(path, self.slot)
        {
            return Ok(location);
        }
        if is_project(path) && path.try_exists().map_err(|e| e.to_string())? {
            if let Some(root) = &profile {
                for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
                    let candidate = entry.map_err(|e| e.to_string())?.path();
                    if recovery_location(&candidate, self.slot).is_some() && alias(path, &candidate)? {
                        return Ok(Location::RecoveryAlias);
                    }
                }
            }
            for ext in PROJECT_EXTENSIONS {
                if alias(path, &tour.join("示例工程").with_extension(ext))? {
                    return Ok(Location::Tour);
                }
            }
        }
        Ok(if profile.is_some_and(|root| within(&parent, &root)) {
            Location::Profile
        } else {
            Location::Personal
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Host {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let home =
            std::env::temp_dir().join(format!("mio-protected-{:016x}", u64::from_le_bytes(nonce)));
        fs::create_dir(&home).unwrap();
        let host = Host {
            data: Some(home.join("profile")),
            home,
            smoke: true,
            ..Default::default()
        };
        for dir in [
            host.profile(),
            host.home.join("Tour"),
            host.home.join("Tour-backup"),
        ] {
            fs::create_dir(dir).unwrap();
        }
        host
    }

    #[test]
    fn protected_names_and_existing_links_do_not_claim_sibling_folders() {
        let h = fixture();
        let classify = |p: PathBuf| h.document_location(&p).unwrap();
        assert_eq!(
            classify(h.profile().join("recovery.RECORDUO")),
            Location::Recovery
        );
        assert_eq!(
            classify(h.home.join("Recovery.recorduo")),
            Location::Personal
        );
        assert_eq!(
            classify(h.profile().join("Recovery-extra.recorduo")),
            Location::Profile
        );
        assert_eq!(classify(h.home.join("tour/NEW.recorduo")), Location::Tour);
        assert_eq!(
            classify(h.home.join("Tour-backup/NEW.recorduo")),
            Location::Personal
        );
        assert_eq!(
            classify(h.home.join("Tour-backup/../Tour/new.recorduo")),
            Location::Tour
        );
        let example = h.home.join("Tour/示例工程.recorduo");
        let copy = h.home.join("copy.recorduo");
        fs::write(&example, b"fixture").unwrap();
        fs::hard_link(&example, &copy).unwrap();
        assert_eq!(classify(copy), Location::Tour);
    }

    #[test]
    fn numbered_recovery_reserves_both_formats_and_links_across_windows() {
        let mut h = fixture();
        h.slot = 2;
        let profile = h.profile();
        let legacy = profile.join("recovery-WINDOW-2.miostudio");
        fs::write(&legacy, b"legacy").unwrap();
        assert_eq!(h.available_recovery(), Some(h.recovery().with_extension("miostudio")));
        assert_eq!(h.document_location(&legacy).unwrap(), Location::Recovery);
        for name in [
            "Recovery.recorduo",
            "recovery-Window-1.MIOSTUDIO",
            "Recovery-window-10.recorduo",
            "Recovery-window-2-a124dabbcafefeed.recorduo",
        ] {
            let other = profile.join(name);
            assert_eq!(h.document_location(&other).unwrap(), Location::RecoveryAlias);
            fs::write(&other, b"another window").unwrap();
            let link = h.home.join(name);
            fs::hard_link(&other, &link).unwrap();
            assert_eq!(h.document_location(&link).unwrap(), Location::RecoveryAlias);
        }
        assert_eq!(h.document_location(&h.home.join("Recovery-window-2.recorduo")).unwrap(), Location::Personal);
        for name in ["Recovery-window-02.recorduo", "Recovery-window-2-1234.recorduo", "Recovery-window-2.mp4"] {
            assert_eq!(h.document_location(&profile.join(name)).unwrap(), Location::Profile);
        }
    }

    #[test]
    fn legacy_project_and_recovery_are_independent_of_the_current_slot() {
        let h = std::sync::Arc::new(fixture());
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        h.codecs.set(mio_media::Codecs::open(&dir)).ok().unwrap();
        let source = h.home.join("signal.mp4");
        fs::write(&source, b"fixture").unwrap();
        let model = store::import(
            &source,
            mio_media::MediaInfo { width: 320, height: 180, duration: 3., fps: 30., has_audio: false },
        ).unwrap();
        let legacy = h.home.join("project.MioStudio");
        store::save_copy(&model, &legacy).unwrap();
        let doc = open_given(&h, legacy.clone(), None).unwrap();
        assert_eq!(doc["writable"], true);
        assert_eq!(h.editor.lock().unwrap().as_ref().unwrap().destination.as_ref(), Some(&legacy));
        save_document(&h, false, doc["revision"].as_u64().unwrap()).unwrap().unwrap();
        assert!(!legacy.with_extension(PROJECT_EXTENSION).exists());
        assert_eq!(crate::shelf::shelf_list(&h).unwrap()["entries"][0]["project"], true);
        assert_eq!(SAVE_FILTER[0].1, &["recorduo"]);
        let slot = h.recovery().with_extension(LEGACY_PROJECT_EXTENSION);
        store::save_copy(&model, &slot).unwrap();
        assert_eq!(h.available_recovery().as_ref(), Some(&slot));
        let alias = h.home.join("alias.recorduo");
        fs::hard_link(&slot, &alias).unwrap();
        assert_eq!(h.document_location(&alias).unwrap(), Location::RecoveryAlias);
        fs::write(h.recovery(), b"unrelated session").unwrap();
        assert_eq!(h.available_recovery(), Some(h.recovery()));
        let recovered = h.install(slot.clone()).unwrap();
        assert_eq!(recovered["writable"], false);
        assert_eq!(recovered["dirty"], true);
        h.recover_now(recovered["revision"].as_u64().unwrap()).unwrap();
        h.forget_recovery().unwrap();
        assert!(!slot.exists());
        assert_eq!(fs::read(h.recovery()).unwrap(), b"unrelated session");
    }

    #[test]
    fn saving_to_a_recovery_alias_preserves_the_only_recoverable_project() {
        let h = fixture();
        let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        h.codecs.set(mio_media::Codecs::open(&dir)).ok().unwrap();
        let src = h.home.join("generated.mp4");
        fs::write(&src, b"test asset").unwrap();
        let model = store::import(
            &src,
            mio_media::MediaInfo {
                width: 320,
                height: 180,
                duration: 3.,
                fps: 30.,
                has_audio: false,
            },
        )
        .unwrap();
        store::save_copy(&model, &h.recovery()).unwrap();
        let lower = h.profile().join("recovery.recorduo");
        let alias = h.home.join("link.recorduo");
        fs::hard_link(h.recovery(), &alias).unwrap();
        assert_eq!(
            h.document_location(&alias).unwrap(),
            Location::RecoveryAlias
        );
        let original = fs::read(h.recovery()).unwrap();
        let doc = h.install(lower.clone()).unwrap();
        assert_eq!(doc["dirty"], true);
        assert_eq!(doc["writable"], false);
        let mut guard = h.editor.lock().unwrap();
        let e = guard.as_mut().unwrap();
        e.edit("split", 0, 1., 0.).unwrap();
        for path in [&lower, &alias, &h.home.join("tour/copy.recorduo")] {
            assert!(h.save_to(e, path).is_err());
            assert!(e.dirty() && e.destination.is_none());
            assert_eq!(fs::read(h.recovery()).unwrap(), original);
            assert_eq!(fs::read(&alias).unwrap(), original);
        }
        let saved = h.home.join("personal.recorduo");
        h.save_to(e, &saved).unwrap();
        assert_eq!(store::load(&saved).unwrap().timeline.clips().len(), 2);
        assert!(!h.recovery().exists());
        assert_eq!(fs::read(alias).unwrap(), original);
    }
}
