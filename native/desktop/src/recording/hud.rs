use super::*;
use mio_capture::source::{Bounds, Desktop, target_display};
use std::ptr::null_mut;
use windows_sys::Win32::UI::{
    HiDpi::GetDpiForWindow,
    Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey},
    WindowsAndMessaging::*,
};

// Center on the physical monitor, not the rectangle left by the taskbar.
// Clamp to work bounds only to keep every button reachable.
fn placement(bar: Bounds, screen: Bounds, work: Bounds, anchor: Option<bool>) -> (i32, i32) {
    let right = work.left.max(work.right - bar.width());
    let bottom = work.top.max(work.bottom - bar.height());
    let outside = bar.top >= work.bottom || bar.bottom <= work.top
        || bar.left >= work.right || bar.right <= work.left;
    let (x,y) = match anchor {
        None if !outside => (bar.left, bar.top),
        _ => {
            let left = if anchor == Some(true) {
                screen.left + (screen.width() - bar.width()) / 2
            } else { right };
            (left, screen.top + (screen.height() - bar.height()) / 2)
        }
    };
    (x.clamp(work.left, right), y.clamp(work.top, bottom))
}

pub(crate) fn initial(hub: &Hub) -> Result<(Source, bool)> {
    let take = hub.current()?;
    Ok((take.options.source.clone(), take.options.countdown > 0))
}

// The shell calls this on the HWND's owning thread. An explicit anchor is
// also valid before SW_SHOW so a frame never appears at the previous origin.
pub(crate) fn position(hwnd: isize, anchor: Option<(&Source, bool)>) -> bool {
    if unsafe { IsIconic(hwnd as _) } != 0 { return false; }
    let Some(display) = target_display(&SystemDesktop, hwnd, anchor.map(|a| a.0)) else {
        return false;
    };
    if !display.screen.valid() || !display.work.valid() { return false; }
    for _ in 0..2 {
        let Some(bar) = SystemDesktop.window_rect(hwnd).filter(|r| r.valid()) else { return false };
        let (x, y) = placement(bar, display.screen, display.work, anchor.map(|a| a.1));
        if (x, y) == (bar.left, bar.top) { break; }
        let dpi = unsafe { GetDpiForWindow(hwnd as _) };
        if unsafe {
            SetWindowPos(hwnd as _, null_mut(), x, y, 0, 0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)
        } == 0 { return false; }
        // WM_DPICHANGED can synchronously resize a bar moved to another display.
        if unsafe { GetDpiForWindow(hwnd as _) } == dpi { break; }
    }
    true
}
pub fn restore(hwnd:isize){unsafe{ShowWindowAsync(hwnd as _,SW_RESTORE);}}
pub(crate) fn toggle_window(hwnd:&isize){unsafe{ShowWindowAsync(*hwnd as _,if IsIconic(*hwnd as _)!=0{SW_RESTORE}else{SW_MINIMIZE});}}
fn pause(t:&Arc<Take>,desired:Option<bool>)->Result<bool>{
    let mut worker=t.pause_worker.lock().unwrap();
    let stage=t.recorder().status().stage;
    if !t.pending()||t.closed.load(Ordering::Acquire)||!matches!(stage,Stage::Recording|Stage::Paused)
        ||worker.as_ref().is_some_and(|w|!w.is_finished()){return Ok(false)}
    if let Some(old)=worker.take(){let _=old.join();}
    let paused=desired.unwrap_or(stage==Stage::Recording);
    if paused==(stage==Stage::Paused){return Ok(false)}
    let current=t.clone();
    t.changing.store(true,Ordering::Release);
    let task=thread::Builder::new().name("recorder-pause".into()).spawn(move||{
        if current.pending()&&!current.recorder().pause(paused){current.choose(true)}
        current.changing.store(false,Ordering::Release);
    });
    match task {
        Ok(handle)=>{*worker=Some(handle);Ok(true)}
        Err(e)=>{t.changing.store(false,Ordering::Release);Err(e.to_string())}
    }
}
pub(super) struct Hotkeys(Arc<AtomicBool>, Option<thread::JoinHandle<()>>);
fn register(mut request: impl FnMut(i32, u32, u32) -> bool) -> u8 {
    let mut mask = 0;
    for i in 0..3 {
        // MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT, VK_F9 .. VK_F11.
        if request(i + 1, 0x4006, 0x78 + i as u32) {
            mask |= 1 << i;
        }
    }
    mask
}
fn unregister(mask: u8, mut release: impl FnMut(i32)) {
    for i in 0..3 {
        if mask & (1 << i) != 0 {
            release(i + 1)
        }
    }
}
impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
        if let Some(join) = self.1.take() {
            join.thread().unpark();
            let _ = join.join();
        }
    }
}
pub(super) fn keys(app: isize, take: Arc<Take>) -> Result<Hotkeys> {
    let stop = Arc::new(AtomicBool::new(false));
    #[cfg(all(test,feature="capture-check"))]
    if super::joint::active(){return Ok(Hotkeys(stop,None))}
    let closed = stop.clone();
    let worker = thread::Builder::new()
        .name("recording-controls".into())
        .spawn(move || {
            // Register the set from a single HUD, so two simultaneous starts
            // cannot split pause and stop between different recordings.
            let _owner = loop {
                if closed.load(Ordering::Acquire) || (!take.pending() && !take.restarting()) {
                    return;
                }
                match crate::launch::Session::enter("com.recorduo.recording.hotkeys") {
                    Ok(Some(owner)) => break owner,
                    Ok(None) => thread::park_timeout(Duration::from_millis(250)),
                    Err(_) => return, // HUD controls still work without global shortcuts.
                }
            };
            let mut msg = MSG::default();
            let mask =
                register(|id, mods, key| unsafe { RegisterHotKey(null_mut(), id, mods, key) != 0 });
            take.hotkeys.store(mask, Ordering::Release);
            while !closed.load(Ordering::Acquire) {
                while unsafe { PeekMessageW(&mut msg, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }
                    != 0
                {
                    if !take.pending() && !(msg.wParam == 2 && take.restarting()) {
                        continue;
                    }
                    match msg.wParam {
                        1 => {
                            let _=pause(&take,None);
                        }
                        2 => take.choose(true),
                        3 => {
                            let _ = toggle_window(&app);
                        }
                        _ => {}
                    }
                }
                thread::sleep(Duration::from_millis(15));
            }
            take.hotkeys.store(0, Ordering::Release);
            unregister(mask, |id| unsafe {
                UnregisterHotKey(null_mut(), id);
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(Hotkeys(stop, Some(worker)))
}
pub(crate) fn capture_status(hub: &crate::recording::Hub) -> Result<Value> {
    timed_status(hub).map(|(status, _)| status)
}
pub(crate) fn timed_status(hub: &crate::recording::Hub) -> Result<(Value, Option<Instant>)> {
    let t = hub.current()?;
    // Keep the transport and timer from the same segment across a rearm.
    let recorder = t.recorder.lock().unwrap();
    let s = recorder.status();
    // The control bar only needs the transport and sanitized warning flags.
    let mut v = json!({"stage":s.stage, "elapsed":s.elapsed, "recovering":s.recovering,
        "speakersInterrupted":s.speakers_interrupted, "micInterrupted":s.mic_interrupted});
    let saving = *t.saving.lock().unwrap();
    let (seconds, deadline) = *t.countdown.lock().unwrap();
    v["countdown"] = json!(seconds);
    let restarting = t.restarting();
    v["restarting"] = json!(restarting);
    v["saving"] = json!(saving.is_some() || restarting);
    v["savingTime"] = json!(saving.map_or(0., |i| i.elapsed().as_secs_f64()));
    v["displayKeys"] = json!(t.options.display_keys);
    v["theme"] = json!(t.options.theme);
    v["language"] = json!(t.options.language);
    v["hotkeys"] = json!(t.hotkeys.load(Ordering::Acquire));
    v["changing"] = json!(t.changing.load(Ordering::Acquire));
    Ok((v, deadline.filter(|_| t.pending())))
}
pub(crate) fn capture_pause(hub: &crate::recording::Hub, paused: bool) -> Result<bool> {
    let t = hub.current()?;
    pause(&t,Some(paused))
}
pub(crate) fn capture_stop(hub: &crate::recording::Hub) -> Result<()> {
    hub.current()?.choose(true);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn countdown_and_recording_anchor_on_physical_screen_and_keep_drags() {
        let screen=Bounds{left:-2560,top:-320,right:0,bottom:1120};
        let work=Bounds{bottom:1080,..screen};
        let bar=Bounds{left:-500,top:-250,right:-90,bottom:-198};
        assert_eq!(placement(bar,screen,work,Some(true)),(-1485,374));
        assert_eq!(placement(bar,screen,work,Some(false)),(-410,374));
        assert_eq!(placement(bar,screen,work,None),(-500,-250));
        let clipped=Bounds{left:-190,top:1040,right:220,bottom:1092};
        assert_eq!(placement(clipped,screen,work,None),(-410,1028));
        let offscreen=Bounds{left:1,top:0,right:411,bottom:52};
        assert_eq!(placement(offscreen,screen,work,None),(-410,374));
        let taskbar=Bounds{right:-60,..screen};
        assert_eq!(placement(bar,screen,taskbar,Some(false)),(-470,374));
    }
    #[test]
    #[ignore="Dedicated child process with a private non-interactive window station only"]
    fn private_station_recorder_hotkey_conflict_unregister_and_rebind(){
        crate::feedback::private_clipboard::private_station(|station|{
            // Bind only this thread, never synthesize keystrokes or switch desktops.
            let bind=|id,mods,key|{
                station.verify();
                unsafe{RegisterHotKey(null_mut(),id,mods,key)!=0}
            };
            let free=|id|{
                station.verify();
                assert_ne!(unsafe{UnregisterHotKey(null_mut(),id)},0);
            };
            // Simulate another registrant in this isolated station owning F11.
            assert!(bind(41,0x4006,0x7a));
            let partial=register(bind);
            assert_eq!(partial,0b011);
            unregister(partial,free);
            assert!(!bind(42,0x4006,0x7a));
            free(41);
            for _ in 0..3{
                let mask=register(bind);
                assert_eq!(mask,0b111);
                unregister(mask,free);
            }
        });
    }
    #[test]
    fn register_and_unregister_only_successful_recording_keys(){
        let mut attempts=vec![];
        let mask=register(|id,mods,key|{attempts.push((id,mods,key));id!=3});
        assert_eq!(attempts,[(1,0x4006,0x78),(2,0x4006,0x79),(3,0x4006,0x7a)]);
        let mut released=Vec::new();
        unregister(mask,|id|released.push(id));
        assert_eq!(released,[1,2]);
    }
}
