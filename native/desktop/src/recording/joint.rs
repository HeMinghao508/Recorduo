//! Opt-in integration boundary for the generated-window recorder. The real
//! recorder, IPC parent checks, shell, HUD, jobs, and document handoff run.
//! Input sources, global hotkeys and the pointer sampler are substituted.
use super::*;
use std::{env, sync::OnceLock};
use windows_sys::Win32::System::StationsAndDesktops::*;

mod source;
mod driver;
mod audio;
pub(super) mod devices;
pub(crate) use driver::advance;

static TARGET: OnceLock<Target> = OnceLock::new();
static WITH_AUDIO: OnceLock<bool> = OnceLock::new();
fn with_audio() -> bool { WITH_AUDIO.get() == Some(&true) }
fn restart_only() -> bool {
    !with_audio() && matches!(env::var("MIO_JOINT_RESTART").as_deref(),Ok("1"))
}

pub(crate) fn active() -> bool { TARGET.get().is_some() }
pub(super) fn target() -> Option<&'static Target> { TARGET.get() }

fn base() -> PathBuf {
    let root=Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap()
        .join(".local/native-app");
    let base=PathBuf::from(env::var_os("MIO_ORACLE_DIR").unwrap());
    assert!(base.is_absolute() && base.is_dir());
    assert_eq!(base.canonicalize().unwrap().parent().unwrap(),root.canonicalize().unwrap());
    assert!(base.file_name().unwrap().to_str().unwrap().starts_with("check-"));
    base
}

pub(crate) fn export_path(host:&Host,format:&str,name:&str)->Result<PathBuf> {
    let root=base().join(&target().ok_or("No generated recording target")?.name);
    let out=root.join("joint-export.mp4");
    if format!="mp4" || !name.ends_with(" - Recorduo.mp4") || host.home!=root
        || root.canonicalize().map_err(|e|e.to_string())?.parent()!=Some(base().canonicalize().unwrap().as_path())
        || out.try_exists().map_err(|e|e.to_string())? {
        return Err("Expected a new MP4 under the generated recording root".into())
    }
    Ok(out)
}

pub(super) fn check_defaults(host:&Host,o:&Options) -> Result<()> {
    if o.source!=target().unwrap().source || o.fps!=60 || o.countdown!=3
        || o.camera.is_some() || devices::pair(o.microphone.as_deref(),o.speakers.as_deref())?!=devices::armed()
        || o.display_keys || host.home.parent()!=Some(base().as_path())
        || host.videos.as_ref()!=Some(&host.home.join("Videos")) {
        return Err("Unsafe fixture or unexpected recording defaults".into())
    }
    Ok(())
}

// Both the UI job and its separate worker re-check ownership, nonce, class,
// scope, and destination before entering any capture code.
pub(super) fn validate(r:&Request)->Result<bool> {
    let generated=devices::pair(r.microphone.as_deref(),r.speakers.as_deref())?;
    let root = r.path.parent().and_then(Path::parent).ok_or("No test root")?;
    if r.display.is_some() || r.fps!=60 || active() && generated!=devices::armed()
        || r.path.parent()!=Some(root.join("Videos").as_path())
        || root.canonicalize().map_err(|e|e.to_string())?.parent()!=Some(base().canonicalize().unwrap().as_path())
        || r.path.parent().unwrap().canonicalize().map_err(|e|e.to_string())?!=root.canonicalize().unwrap().join("Videos")
        || !source::owned(r.window,r.window_owner,root.file_name().unwrap().to_str().unwrap()) {
        return Err("Expected the isolated generated test window and approved audio configuration".into())
    }
    Ok(generated)
}

pub(super) fn pointer() -> PointerTrack {
    PointerTrack {
        // A fake nonzero end timestamp would incorrectly truncate recovery.
        samples:vec![mio_pointer::PointerSample{time:0.,x:0.3,y:0.25,..Default::default()}],
        typing:Some(vec![]),
        ..Default::default()
    }
}

pub(crate) fn main(){
    let mut args=env::args().skip(1);
    let generated_audio=match args.next().as_deref(){
        Some(mio_capture::protocol::SWITCH) if args.next().is_none() => {
            let code=mio_capture::worker::run(|r,ctl|{
                let generated=validate(&r)?;
                let dir=PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
                if generated { mio_capture::screen::record_generated(r,ctl,&dir) }
                else { mio_capture::screen::record(r,ctl,&dir) }
            });
            std::process::exit(code)
        }
        Some("--fixture")=>return source::paint(args.next().unwrap()),
        Some("--generated-window-test") if args.next().is_none()=>false,
        Some("--generated-audio-test") if args.next().is_none()=>true,
        _=>{println!("Skipped: requires --generated-window-test or --generated-audio-test");return}
    };
    WITH_AUDIO.set(generated_audio).unwrap();
    let mut random=[0;16];
    getrandom::fill(&mut random).unwrap();
    let name=format!("MioGenerated-{:032x}",u128::from_le_bytes(random));
    let root=base().join(&name);
    fs::create_dir(&root).unwrap();
    // An occupied directory name produces a real, recoverable startup error.
    fs::write(root.join("Videos"),b"occupied").unwrap();
    let fixture=source::spawn(&name);
    let desktop_name=name.encode_utf16().chain([0]).collect::<Vec<_>>();
    let access=DESKTOP_CREATEWINDOW|DESKTOP_CREATEMENU|DESKTOP_READOBJECTS|DESKTOP_WRITEOBJECTS;
    let raw=unsafe{CreateDesktopW(desktop_name.as_ptr(),std::ptr::null(),std::ptr::null(),0,access,std::ptr::null())};
    assert!(!raw.is_null());
    let desktop=raw as isize;
    let dir=PathBuf::from(env::var_os("MIO_FFMPEG_DIR").unwrap());
    let host=Arc::new(Host{
        data:Some(root.join("Profile")),videos:Some(root.join("Videos")),home:root.clone(),
        runtime_dir:Some(dir.clone()),..Host::default()
    });
    // Ui and preview must bind the same verified Skia library for the
    // entire process, including the automatic post-recording seek.
    for relative in ["SceneCompat/libSkiaSharp.dll","Wallpapers/Midnight.jpg"] {
        let dest=root.join(relative);
        fs::create_dir(dest.parent().unwrap()).unwrap();
        fs::copy(dir.parent().unwrap().join(relative),dest).unwrap();
    }
    mio_skia::set_home(&root).unwrap();
    let test=host.clone();
    let (close,watchdog)=std::sync::mpsc::channel();
    thread::spawn(move||{
        if watchdog.recv_timeout(Duration::from_secs(75)).is_err(){
            eprintln!("Timed out in generated recorder test");
            std::process::exit(124);
        }
    });
    let result=thread::spawn(move||{
        assert_ne!(unsafe{SetThreadDesktop(desktop as _)},0);
        crate::shell::run(test).unwrap();
        driver::completed();
    }).join();
    host.recorder.shutdown();
    host.movie.cancel(true);
    host.movie.join();
    host.shelf.stop();
    host.preview.invalidate(true);
    host.preview.join();
    drop(fixture);
    assert_ne!(unsafe{CloseDesktop(raw)},0);
    close.send(()).unwrap();
    result.unwrap();
    driver::verify(&host);
    if restart_only(){
        println!("PASS U041–044 · silent 60 fps recorder → restart → pause/resume → cancel deletion → second take only → toolbar · {}",root.display());
        return
    }
    let mode=if generated_audio{"generated loopback + mic"}else{"silent"};
    println!("PASS U041–044 · {mode} 60 fps recorder → split → save → reopen → 720p MP4 → recovery · {}",root.display());
}
