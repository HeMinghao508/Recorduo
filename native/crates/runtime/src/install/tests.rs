use super::*;
use crate::tests::temp;
use std::{io::Cursor, thread, time::Instant};
fn sha(v: &[u8]) -> &'static str {
    Box::leak(format!("{:x}", Sha256::digest(v)).into_boxed_str())
}
fn sample(payload: &[u8]) -> (Package, Vec<u8>) {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for name in ["tools/test.exe", "dir/unknown.dll", "../outside.txt"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(payload).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let files = Box::leak(Box::new([FilePin {
        entry: "tools/test.exe",
        size: payload.len() as u64,
        sha: sha(payload),
    }]));
    (
        Package {
            name: "Test",
            folder: "ffmpeg",
            url: "https://invalid",
            size: bytes.len() as u64,
            sha: sha(&bytes),
            files,
        },
        bytes,
    )
}
fn response(status: u32, length: Option<u64>, bytes: &[u8]) -> Result<Response> {
    Ok(Response {
        status,
        length,
        stream: Box::new(Cursor::new(bytes.to_vec())),
    })
}
#[test]
fn simulated_network_retry_backoff_and_partial_body() {
    let folder = temp();
    let mut target = File::options()
        .create_new(true)
        .write(true)
        .read(true)
        .open(folder.0.join("test.part"))
        .unwrap();
    let token = Cancel::default();
    let (p, bytes) = sample(b"data");
    struct Interrupted;
    impl Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> Result<usize> {
            Err(Error::other("simulated failure"))
        }
    }
    for code in [0, 1, 408, 429, 500, 503, 599, 302, 403, 404, 204, 600] {
        let mut calls = 0;
        let mut delays = vec![];
        let mut events = vec![];
        let result = download(
            &mut target,
            &p,
            &token,
            &mut |v| events.push(v),
            &mut |_, _| {
                calls += 1;
                if calls == 3 {
                    return response(200, None, &bytes);
                }
                match code {
                    0 => Err(network("connect")),
                    1 => Ok(Response {
                        status: 200,
                        length: None,
                        stream: Box::new(Interrupted),
                    }),
                    _ => response(code, None, b""),
                }
            },
            |d| {
                delays.push(d.as_secs());
                Ok(())
            },
        );
        if matches!(code, 0 | 1 | 408 | 429 | 500..=599) {
            result.unwrap();
            assert_eq!(delays, [1, 2]);
            assert_eq!(calls, 3);
            assert!(events.iter().any(|p| p.total.is_none()));
            assert!(events.last().unwrap().verifying);
        } else {
            assert!(result.is_err());
            assert_eq!(calls, 1);
        }
    }
    let mut bad = bytes.clone();
    bad[0] ^= 1;
    for (length, v) in [
        (Some(1), bytes.clone()),
        (None, bytes[1..].to_vec()),
        (None, bad),
        (None, [bytes, b"x".to_vec()].concat()),
    ] {
        assert!(
            download(
                &mut target,
                &p,
                &token,
                &mut |_| {},
                &mut |_, _| response(200, length, &v),
                |_| panic!("never retry integrity")
            )
            .is_err()
        );
    }
}
#[test]
fn cancelled_swap_preserves_existing_component() {
    let folder = temp();
    let token = Cancel::default();
    let (p, _) = sample(b"new");
    let dest = folder.0.join(p.folder);
    let staged = folder.0.join("staged");
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&staged).unwrap();
    fs::write(dest.join("test.exe"), b"old").unwrap();
    fs::write(staged.join("test.exe"), b"new").unwrap();
    token.cancel();
    let error = swap(&staged, &dest, &p, &token).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Interrupted);
    assert_eq!(fs::read(dest.join("test.exe")).unwrap(), b"old");
    assert_eq!(fs::read(staged.join("test.exe")).unwrap(), b"new");
}
#[test]
fn fixed_entries_swap_rollback_unknown_file_and_bad_archives() {
    let folder = temp();
    let root = &folder.0;
    let token = Cancel::default();
    let (p, valid) = sample(b"data");
    let destination = root.join(p.folder);
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("test.exe"), b"old").unwrap();
    fs::write(destination.join("keep.txt"), b"unknown").unwrap();
    assert!(swap(&root.join("missing"), &destination, &p, &token).is_err());
    assert_eq!(fs::read(destination.join("test.exe")).unwrap(), b"old");
    let damaged = b"broken";
    let bad = Package {
        size: damaged.len() as u64,
        sha: sha(damaged),
        ..p
    };
    assert!(
        install(root, &bad, &token, &mut |_| {}, &mut |_, _| response(
            200, None, damaged
        ))
        .is_err()
    );
    let wrong = sample(b"other").0;
    assert!(
        install(
            root,
            &Package {
                files: wrong.files,
                ..p
            },
            &token,
            &mut |_| {},
            &mut |_, _| response(200, None, &valid)
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    install(root, &p, &token, &mut |_| {}, &mut |_, _| {
        response(200, None, &valid)
    })
    .unwrap();
    assert!(!root.join("outside.txt").exists());
    assert_eq!(fs::read(destination.join("test.exe")).unwrap(), b"data");
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
    verify(root, &p, &token).unwrap();
    let other = fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.path() != destination)
        .unwrap();
    assert_eq!(fs::read(other.path().join("keep.txt")).unwrap(), b"unknown");
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 1);
}
#[test]
fn exclusive_lock_wait_cancel_and_verified_progress() {
    let folder = temp();
    let token = Cancel::default();
    let lease = lock(&folder.0, &token).unwrap();
    let other = token.clone();
    let scheduled = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        other.cancel();
    });
    let start = Instant::now();
    assert!(lock(&folder.0, &token).is_err());
    assert!(start.elapsed() < Duration::from_millis(210));
    scheduled.join().unwrap();
    let token = Cancel::default();
    let release = thread::spawn(move || {
        thread::sleep(Duration::from_millis(40));
        drop(lease);
    });
    let start = Instant::now();
    let _next = lock(&folder.0, &token).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(240));
    release.join().unwrap();
    let plain = vec![41; CHUNK * 4];
    let pin = FilePin {
        entry: "test",
        size: plain.len() as u64,
        sha: sha(&plain),
    };
    let mut progress = vec![];
    copy_verified(&mut plain.as_slice(), &mut io::sink(), pin, &token, |i| {
        progress.push(i)
    })
    .unwrap();
    assert_eq!(progress, [CHUNK as u64, 2 * CHUNK as u64, 3 * CHUNK as u64]);
    let mut written = vec![];
    assert!(
        copy_verified(&mut plain.as_slice(), &mut written, pin, &token, |_| token
            .cancel())
        .is_err()
    );
    assert_eq!(written.len(), CHUNK);
}

#[test]
fn read_only_lock_and_interrupted_stage() {
    let directory = temp();
    let root = &directory.0;
    let token = Cancel::default();
    let path = root.join(".download.lock");
    fs::write(&path, []).unwrap();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&path, locked).unwrap();
    assert_eq!(
        lock(root, &token).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    fs::set_permissions(&path, original).unwrap();
    fs::remove_file(path).unwrap();
    let (p, bytes) = sample(b"temporary");
    assert!(
        install(
            root,
            &p,
            &token,
            &mut |v| {
                if v.verifying {
                    token.cancel();
                }
            },
            &mut |_, _| response(200, Some(p.size), &bytes)
        )
        .is_err()
    );
    assert!(fs::read_dir(root).unwrap().next().is_none());
}
