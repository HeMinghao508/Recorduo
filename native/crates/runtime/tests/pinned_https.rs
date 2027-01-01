//! U020. Opt-in download through the standard installer. No code from the
//! archives is run. The second process only reopens the verified cache.
#![cfg(windows)]
mod support;
use mio_runtime::{Cancel, Layout};
use std::{env, fs::File, os::windows::process::CommandExt, process::Command};

#[test]
#[ignore = "Contacts the pinned runtime providers only with MIO_PINNED_HTTPS_TEST=runtime"]
fn runtime_install_and_offline_restart() {
    const OFFLINE: &str = "runtime-read-only";
    const CONFIRMED: &str = "OFFLINE: verified all pinned runtime members";
    if env::var(support::OPT_IN).as_deref() == Ok(OFFLINE) {
        let home = support::root().join("runtime");
        let layout = Layout::resolve(&home, None, true).unwrap();
        assert_eq!(
            layout.root().parent().unwrap(),
            home.join("UserData/Components")
        );
        let _lease = layout
            .verified(&Cancel::default())
            .expect("offline verification");
        println!("{CONFIRMED}");
        return;
    }
    let home = support::fresh("runtime");
    File::create_new(home.join("portable.flag")).unwrap();
    let layout = Layout::resolve(&home, None, true).unwrap();
    let token = Cancel::default();
    assert!(layout.managed() && !layout.root().try_exists().unwrap());
    let mut archives = Vec::new();
    let lease = layout
        .ensure(&token, |p| {
            if p.bytes == 0 && p.total.is_some() {
                println!("Starting {} through WinHTTP", p.name);
            }
            if p.verifying {
                assert_eq!(p.total, Some(p.bytes));
                assert!(p.bytes > 0);
                archives.push(p.name);
                println!(
                    "{}: received {} bytes, archive SHA-256 verified",
                    p.name, p.bytes
                );
            }
        })
        .expect("pinned HTTPS runtime install");
    assert_eq!(archives, ["FFmpeg", "Visual C++"]);
    drop(lease);
    let child = Command::new(env::current_exe().unwrap())
        .current_dir(&home)
        .creation_flags(0x08000000)
        .args([
            "--exact",
            "runtime_install_and_offline_restart",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(support::OPT_IN, OFFLINE)
        .output()
        .expect("restart the test executable");
    let stdout = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && stdout.contains(CONFIRMED),
        "offline child failed: {stdout} {}",
        String::from_utf8_lossy(&child.stderr)
    );
    println!("{CONFIRMED} after process restart");
}
