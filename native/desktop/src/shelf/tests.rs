use super::*;
fn dir(key: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(key).unwrap())
}
#[test]
fn times() {
    let v = json!({"Version":1,"Source":"local.mp4","Width":2160,"Height":3840,"Fps":30,"SourceDuration":4.,"Clips":[{"In":0.44,"Out":0.68,"Speed":2.},{"In":2,"Out":4.001}],"PointerPath":"missing.miopointer","Cursor":{"Library":["ignored"]}});
    let test = |v: &Value| serde_json::from_value::<Head>(v.clone()).unwrap().times();
    let (time, at) = test(&v).unwrap();
    assert!((time - 2.121).abs() < 1e-12);
    assert_eq!(at, 16. / 30.);
    for (k, b) in [
        ("Version", json!(2)),
        ("Width", json!(0)),
        ("Height", json!(16385)),
        ("Fps", json!(0)),
        ("SourceDuration", json!(3.99)),
        ("Clips", json!([])),
        ("Clips", json!([{"In":0,"Out":1,"Speed":0.24}])),
    ] {
        let mut bad = v.clone();
        bad[k] = b;
        assert!(test(&bad).is_err())
    }
}
#[test]
fn portrait_cover_preserves_the_center_at_grid_resolution() {
    use std::{os::windows::process::CommandExt, process::Command};
    let bin = dir("MIO_FFMPEG_DIR");
    let media = dir("MIO_ORACLE_DIR").join(format!("portrait-{}.mp4",std::process::id()));
    let output = Command::new(bin.join("ffmpeg.exe")).creation_flags(0x08000000)
        .env_remove("FFREPORT").args(["-n","-v","error","-nostdin","-f","lavfi","-i",
            "color=red:s=720x1280:r=2:d=1,drawbox=x=0:y=414:w=720:h=452:color=blue:t=fill",
            "-threads","1","-c:v","libx264","-preset","ultrafast","-an"])
        .arg(&media).output().unwrap();
    assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
    let pic = Codecs::open(&bin).unwrap()
        .cover(&media,0.,720,1280,&Cancellation::default()).unwrap();
    assert_eq!((pic.width,pic.height),(512,320));
    assert!(pic.bgra.chunks_exact(4).all(|pixel| pixel[0] > 200 && pixel[2] < 40));
}

#[test]
fn covers() {
    let shelf = Shelf::default();
    let codecs = Codecs::open(&dir("MIO_FFMPEG_DIR")).unwrap();
    let base = dir("MIO_ORACLE_DIR").join(format!("covers-{}", std::process::id()));
    fs::create_dir_all(&base).unwrap();
    let path = base.join("first.recorduo");
    let media = base.join("signal.mp4");
    let source = dir("MIO_TOUR_DIR").join("示例工程.mp4");
    let make = |i: u32| {
        json!({"Version":1,"Source":"./signal.mp4","Width":2560,"Height":1600,"Fps":60,"SourceDuration":4,"Clips":[{"In":i as f64/30.,"Out":4,"Speed":1}],"PointerPath":"./missing.miopointer","Scene":{"ImagePath":"./missing.jpg"}}).to_string()
    };
    let read = |p: &Path| shelf.render(&codecs, p, &Cancellation::default());
    fs::write(&path, make(0)).unwrap();
    assert!(read(&path).is_err());
    fs::copy(source, &media).unwrap();
    let c = Cancellation::default();
    c.cancel();
    assert!(shelf.render(&codecs, &path, &c).is_err());
    let a = read(&path).unwrap();
    assert_eq!((u32::from_le_bytes(a[..4].try_into().unwrap()),
                u32::from_le_bytes(a[4..8].try_into().unwrap())), (512, 320));
    assert_eq!(a.len(), 24 + 512 * 320 * 4);
    assert_eq!(a, read(&path).unwrap());
    fs::write(&path, make(20)).unwrap();
    let b = read(&path).unwrap();
    assert_ne!(a, b);
    assert_eq!(read(&media).unwrap().len(), a.len());
    {
        let mut l = shelf.covers.lock().unwrap();
        for i in 0..18 {
            let p = base.join(format!("x{i}"));
            fs::write(&p, b"file").unwrap();
            l.push_front(Cover {
                project: Stamp::read(&p).unwrap(),
                source: Stamp::read(&media).unwrap(),
                bytes: vec![],
            });
        }
    }
    fs::write(&path, make(3)).unwrap();
    read(&path).unwrap();
    assert_eq!(shelf.covers.lock().unwrap().len(), 16);
    fs::write(&media, b"invalid").unwrap();
    assert!(read(&path).is_err());
    fs::write(&path, b"{").unwrap();
    assert!(read(&path).is_err());
    let file = File::create(&path).unwrap();
    file.set_len((MAX_PROJECT + 1) as u64).unwrap();
    drop(file);
    assert!(Head::read(&path).is_err());
}
