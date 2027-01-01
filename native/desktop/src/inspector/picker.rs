// Tests replace just the OS file chooser. Key by the isolated profile's
// home because command dispatch may run on another thread.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
static PICKS: LazyLock<Mutex<HashMap<PathBuf, Option<PathBuf>>>> = LazyLock::new(Default::default);
pub(crate) fn expect(root: &Path, file: Option<&Path>) {
    if let Some(path) = file {
        assert_eq!(path.parent(), Some(root))
    }
    assert!(
        PICKS
            .lock()
            .unwrap()
            .insert(root.into(), file.map(PathBuf::from))
            .is_none()
    )
}
pub(crate) fn take(profile:&Path,home:&Path)->Option<PathBuf>{
    let mut picks=PICKS.lock().unwrap();
    picks.remove(profile).or_else(||picks.remove(home)).expect("unexpected file picker")
}
