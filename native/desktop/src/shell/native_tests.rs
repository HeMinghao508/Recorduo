//! Real Win32 EDIT messages on a private, never switched-to desktop.
use super::*;
mod dpi;
mod prompts;
mod search;
mod startup;
pub(crate) use prompts::{picker_armed,arm_prompt,choose as choose_prompt};
use windows_sys::Win32::{System::StationsAndDesktops::*, UI::Controls::{
    EM_GETSEL, EM_SETSEL, EM_REPLACESEL, EM_GETLINECOUNT, EM_GETLIMITTEXT, EM_GETMARGINS
}};
use std::{ptr::null, path::PathBuf, sync::Arc,thread};

pub(crate) fn private_desktop(task: impl FnOnce() + Send + 'static){
    use std::{process::Command,os::windows::process::CommandExt};
    const CHILD:&str="MIO_PRIVATE_DESKTOP_CHECK";
    const ACCESS:u32=DESKTOP_CREATEWINDOW|DESKTOP_CREATEMENU|DESKTOP_READOBJECTS|DESKTOP_WRITEOBJECTS;
    if let Ok(name)=std::env::var(CHILD){
        // A fresh process prevents COM/TSF helper threads and GUI handle
        // counters from outliving the private desktop or affecting other tests.
        assert!(name.starts_with("MioNativeCheck")&&name.len()==46);
        let (done,watch)=std::sync::mpsc::channel();
        thread::spawn(move||{
            if matches!(watch.recv_timeout(std::time::Duration::from_secs(40)),Err(std::sync::mpsc::RecvTimeoutError::Timeout)){
                eprintln!("Private test window exceeded its deadline");
                std::process::exit(124);
            }
        });
        thread::spawn(move||unsafe{
            let desktop=OpenDesktopW(wide(&name).as_ptr(),0,0,ACCESS);
            assert!(!desktop.is_null(),"OpenDesktopW: {}",std::io::Error::last_os_error());
            assert_ne!(SetThreadDesktop(desktop),0);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            task();
        }).join().unwrap();
        let _=done.send(());
        return
    }
    let mut bytes=[0;16];
    getrandom::fill(&mut bytes).unwrap();
    let name=format!("MioNativeCheck{:032x}",u128::from_le_bytes(bytes));
    let desktop=unsafe{CreateDesktopW(wide(&name).as_ptr(),null(),null(),0,ACCESS,null())};
    assert!(!desktop.is_null(),"CreateDesktopW: {}",std::io::Error::last_os_error());
    let current=thread::current();
    let child=Command::new(std::env::current_exe().unwrap())
        .args(["--exact",current.name().unwrap(),"--ignored","--test-threads=1","--nocapture"])
        .env(CHILD,name).creation_flags(0x08000000).output().unwrap();
    let closed=unsafe{CloseDesktop(desktop)};
    let err=std::io::Error::last_os_error();
    eprint!("{}",String::from_utf8_lossy(&child.stderr));
    let log=String::from_utf8_lossy(&child.stdout);
    assert!(child.status.success()&&log.contains("1 passed"),"{log}");
    assert_ne!(closed,0,"CloseDesktop: {err}");
}

pub(crate) fn queued_input()->Vec<(u32,usize,isize)>{INPUT.with_borrow_mut(std::mem::take)}
pub(crate) fn isolated_window(test:impl FnOnce(HWND,&mut Ui)){
    unsafe{
        let instance=GetModuleHandleW(null_mut());
        let name=wide(&format!("Mio.NativeFixture.{}",std::process::id()));
        let class=WNDCLASSW{hInstance:instance,lpszClassName:name.as_ptr(),lpfnWndProc:Some(proc),..Default::default()};
        assert_ne!(RegisterClassW(&class),0);
        let hwnd=CreateWindowExW(COMPOSITION_STYLE|WS_EX_TOOLWINDOW,name.as_ptr(),wide("Mio generated window").as_ptr(),
            WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,20,20,1100,720,null_mut(),null_mut(),instance,null());
        assert!(!hwnd.is_null());
        let dir=PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let home=dir.parent().unwrap().to_owned();
        mio_skia::set_home(&home).unwrap();
        let profile=PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join(format!("window-{}",std::process::id()));
        let host=Arc::new(crate::Host{home,smoke:true,data:Some(profile),window:(hwnd as isize).into(),..Default::default()});
        let mut ui=Ui::new(host).unwrap();
        ShowWindow(hwnd,SW_SHOWNOACTIVATE);
        SetFocus(hwnd);
        test(hwnd,&mut ui);
        ui.shutdown();
        DestroyWindow(hwnd);
        assert_ne!(UnregisterClassW(name.as_ptr(),instance),0);
    }
}

#[test]
#[ignore="Private Win32 desktop only. Uses generated text and messages."]
fn private_edit_selection_accent_multiline_unicode_and_focus(){
    private_desktop(||isolated_window(|hwnd,ui|unsafe{
        let mut entry=Entry{handle:null_mut(),font:null_mut(),rect:R::default(),dpi:1.,id:0};
        for dpi in [1.,1.25,1.5,2.]{
            ui.dpi=dpi;
            for light in [false,true]{
                ui.test_entry("set_caption","A中😀\n第二行",R(40.,30.,300.,108.),light);
                entry.sync(ui);
                let h=entry.handle;
                assert_eq!(GetFocus(),h);
                let send=|m,w,l|SendMessageW(h,m,w,l);
                assert_eq!(send(EM_GETSEL,0,0),9<<16);
                assert_eq!(send(EM_GETLINECOUNT,0,0),2);
                assert_eq!(send(EM_GETMARGINS,0,0),0);
                let pixels=selection::count(h,crate::ui::accent(light));
                assert!(pixels>50,"expected highlighted selection, got {pixels} pixels @ {dpi} light={light}");
                send(EM_SETSEL,1,4);
                send(EM_REPLACESEL,1,wide("重选").as_ptr()as isize);
                entry.save(ui);
                assert_eq!(ui.field().unwrap().0,"A重选\r\n第二行");
                assert_eq!(selection::count(h,crate::ui::accent(light)),0);
                ui.test_end_entry();
                entry.sync(ui);
                assert_eq!(GetFocus(),hwnd);
                assert_eq!(IsWindow(h),0);
                ui.test_entry("search_text","",R(40.,30.,300.,21.),light);
                entry.sync(ui);
                let search=entry.handle;
                assert_eq!(SendMessageW(search,EM_GETLIMITTEXT,0,0),100);
                SendMessageW(search,EM_REPLACESEL,1,wide(&"搜".repeat(112)).as_ptr()as isize);
                entry.save(ui);
                assert_eq!(ui.field().unwrap().0,"搜".repeat(100));
                ui.test_end_entry();
                entry.sync(ui);
                assert_eq!(ui.test_focus(),"search");
                assert_eq!(GetFocus(),hwnd);
                assert_eq!(IsWindow(search),0);
            }
        }
    }));
}

#[test]
#[ignore = "Real annotation EDIT controls and generated messages on a private desktop"]
fn private_annotation_first_char_selection_background_and_ibeam() {
    private_desktop(|| isolated_window(|_, ui| unsafe {
        let mut entry = Entry {
            handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0,
        };
        for (kind, initial_selection, expected) in [
            ("mark_text", 2 << 16, "字"),
            ("edit_mark", 2 | (2 << 16), "原文字"),
        ] {
            ui.test_entry(kind, "原文", R(40., 30., 320., 88.), false);
            entry.sync(ui);
            let h = entry.handle;
            assert!(!h.is_null());
            assert_eq!(GetFocus(), h);
            assert_eq!(GetWindowLongW(h, GWL_STYLE) as u32 & WS_VSCROLL, 0);
            assert_eq!(SendMessageW(h, EM_GETSEL, 0, 0), initial_selection);

            // Type into the focused window without clicking or setting its text.
            SendMessageW(GetFocus(), WM_CHAR, '字' as usize, 1);
            entry.save(ui);
            assert_eq!(ui.field().unwrap().0, expected);

            let previous = SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            let hit = HTCLIENT as isize | ((WM_MOUSEMOVE as isize) << 16);
            SendMessageW(h, WM_SETCURSOR, h as usize, hit);
            let cursor = GetCursor();
            SetCursor(previous);
            assert_eq!(cursor, LoadCursorW(null_mut(), IDC_IBEAM));

            // Exercise the selected-text WM_PRINTCLIENT path with a short first
            // line, leaving most of the multiline control below it uncovered.
            SendMessageW(h, EM_SETSEL, 0, -1);
            let mut rect = RECT::default();
            assert_ne!(GetClientRect(h, &mut rect), 0);
            let area = (rect.right * rect.bottom) as usize;
            assert!(selection::count(h, crate::ui::accent(false)) > 20);
            assert!(selection::count(h, crate::ui::Theme::new(false).field) > area * 9 / 10);
            assert!(selection::count(h, 0) < area / 20);
            ui.test_end_entry();
            entry.sync(ui);
        }
    }));
}

#[test]
#[ignore="Creates only a generated HWND on a private desktop"]
fn private_hwnd_caption_grips_dwm_minimize_maximize_and_home_placement(){
    private_desktop(||isolated_window(|hwnd,ui|unsafe{
        let mut frame=frame::Frame::default();
        let rect=||{let mut r=RECT::default();assert_ne!(GetWindowRect(hwnd,&mut r),0);[r.left,r.top,r.right,r.bottom]};
        let hit=|x:i32,y:i32|{
            let a=rect();
            SendMessageW(hwnd,WM_NCHITTEST,0,((a[0]+x)as u16 as isize)|(((a[1]+y)as isize)<<16))as u32
        };
        let dpi=GetDpiForWindow(hwnd)as f32/96.;
        let min=||{
            let mut info=MINMAXINFO::default();
            SendMessageW(hwnd,WM_GETMINMAXINFO,0,(&mut info as *mut MINMAXINFO)as isize);
            [info.ptMinTrackSize.x,info.ptMinTrackSize.y]
        };
        assert_eq!(min(),[(840.*dpi)as i32,(480.*dpi)as i32]);
        let [l,t,r,b]=rect();
        let (w,h)=(r-l,b-t);
        for (x,y,expected)in [(0,0,HTTOPLEFT),(0,h/2,HTLEFT),(0,h-1,HTBOTTOMLEFT),
            (w/2,h-1,HTBOTTOM),(w-1,h-1,HTBOTTOMRIGHT),(w-1,h/2,HTRIGHT),
            (w-1,0,HTTOPRIGHT),(w/2,0,HTTOP)]{
            assert_eq!(hit(x,y),expected);
        }
        for scale in [0.8,1.,1.35]{
            DPI.set(dpi*scale);
            let y=(20.*dpi*scale)as i32;
            assert_eq!(hit(100,y),HTCAPTION);
            assert_eq!(hit(100,(40.*dpi*scale).ceil()as i32),HTCLIENT);
            assert_eq!(hit(w-(165.*dpi*scale)as i32,y),HTCLIENT);
            TITLE.set(true);assert_eq!(hit(100,y),HTCLIENT);TITLE.set(false);
        }
        let caption=||{
            let mut buf=[0;128];
            let n=GetWindowTextW(hwnd,buf.as_mut_ptr(),128);
            String::from_utf16_lossy(&buf[..n as usize])
        };
        for theme in ["dark","light","system"]{
            ui.test_caption("合成片段.mp4",theme);
            frame.sync(ui);
            assert_eq!(caption(),"合成片段 • Recorduo");
            let light=ui.light();
            assert_eq!(light,theme=="light"||theme=="system"&&read_theme());
            let [dark,round]=frame::appearance(hwnd,light,false);
            eprintln!("private DWM {theme} dark={dark:?} round={round:?}");
        }
        ui.test_caption("工程另存.Recorduo","dark");frame.sync(ui);
        assert_eq!(caption(),"工程另存 • Recorduo");
        ui.test_caption("","dark");frame.sync(ui);
        assert_eq!(caption(),"Recorduo");
        let start=rect();
        let double=||{SendMessageW(hwnd,WM_NCLBUTTONDBLCLK,HTCAPTION as _,0);};
        double();assert_ne!(IsZoomed(hwnd),0);
        double();assert_eq!(IsZoomed(hwnd),0);
        assert_eq!(rect(),start);
        frame.transition(hwnd,true);
        assert_eq!(min(),[(840.*dpi)as i32,(560.*dpi)as i32]);
        assert_ne!(IsZoomed(hwnd),0);
        ShowWindow(hwnd,SW_MINIMIZE);assert_ne!(IsIconic(hwnd),0);
        ShowWindow(hwnd,SW_RESTORE);assert_eq!(IsIconic(hwnd),0);
        frame.transition(hwnd,true);frame.transition(hwnd,false);
        assert_eq!(rect(),start);
        ShowWindow(hwnd,SW_MAXIMIZE);
        frame.transition(hwnd,true);ShowWindow(hwnd,SW_RESTORE);
        frame.transition(hwnd,false);assert_ne!(IsZoomed(hwnd),0);
        ShowWindow(hwnd,SW_RESTORE);assert_eq!(rect(),start);
        for d in [1.,1.25,1.5,2.]{
            let r=frame::initial(RECT{left:-3000,top:-30,right:0,bottom:1970},d);
            assert_eq!([r.right-r.left,r.bottom-r.top],[(912.*d)as i32,(520.*d)as i32]);
            assert_eq!([r.left+r.right,r.top+r.bottom],[-3000,1940]);
        }
    }));
}

#[test]
#[ignore="Native preset EDIT focus and GuiResources on a private desktop"]
fn private_preset_rename_ctrl_tab_esc_resize_and_resource_retirement(){
    use windows_sys::Win32::System::Threading::{GetProcessHandleCount,GetCurrentProcess,GetGuiResources,GR_GDIOBJECTS,GR_USEROBJECTS};
    private_desktop(||isolated_window(|hwnd,ui|unsafe{
        let mut entry=Entry{handle:null_mut(),font:null_mut(),rect:R::default(),dpi:1.,id:0};
        let resources=||{
            GdiFlush();
            let process=GetCurrentProcess();
            let mut count=0;
            assert_ne!(GetProcessHandleCount(process,&mut count),0);
            [GetGuiResources(process,GR_GDIOBJECTS),GetGuiResources(process,GR_USEROBJECTS),count]
        };
        let mut baseline=[0;3];
        ui.test_caption("编辑.recorduo","dark");
        for i in 0..360{
            ui.test_rename_preset();
            entry.sync(ui);
            let edit=entry.handle;
            assert_eq!(GetFocus(),edit);
            assert_eq!(SendMessageW(edit,EM_GETLIMITTEXT,0,0),28);
            SendMessageW(edit,EM_REPLACESEL,1,wide("独立预设").as_ptr()as isize);
            let mut keys=[0u8;256];keys[17]=0x80;if i%2==0{keys[16]=0x80}
            assert_ne!(SetKeyboardState(keys.as_ptr()),0);
            assert!(entry.tab(ui));
            assert_eq!(GetFocus(),hwnd);
            assert_eq!(ui.test_focus(),if i%2==0{"ok"}else{"cancel"});
            ui.key(9);ui.key(9);
            assert_eq!(GetFocus(),edit);
            assert_eq!(ui.field().unwrap().0,"独立预设");
            assert_ne!(SetKeyboardState([0;256].as_ptr()),0);
            match i%3{
                0=>{ui.key(27);ui.key(27);}
                1=>{ui.resize(1060+i as u32,646,1.);}
                _=>{ui.deactivate_controls();ui.retire_presets(false);}
            }
            entry.sync(ui);
            assert_eq!(IsWindow(edit),0);
            assert_eq!(GetFocus(),hwnd);
            assert!(!ui.title_blocked());
            INPUT.with_borrow_mut(|q|q.clear());
            let mut msg=MSG::default();
            while PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)!=0{DispatchMessageW(&msg);}
            if i%60==59{eprintln!("cycle {} {:?}",i+1,resources());}
            if i==239{baseline=resources()}
        }
        let end=resources();
        eprintln!("preset EDIT 120 cycles GDI/USER/handles {baseline:?} -> {end:?}");
        for i in 0..3{assert!(end[i]<=baseline[i]+2)}
    }));
}

#[test]
fn shell_drop_owns_list_and_only_uses_first_utf16_path(){
    use windows_sys::Win32::System::Memory::*;
    use windows_sys::Win32::UI::Shell::DROPFILES;
    unsafe{
        let data=wide("工程一😀.recorduo\0忽略.mp4\0");
        let header=std::mem::size_of::<DROPFILES>();
        let h=GlobalAlloc(GMEM_MOVEABLE,header+data.len()*2);
        assert!(!h.is_null());
        let bytes=GlobalLock(h).cast::<u8>();
        assert!(!bytes.is_null());
        bytes.cast::<DROPFILES>().write(DROPFILES{pFiles:header as u32,fWide:1,..Default::default()});
        bytes.add(header).cast::<u16>().copy_from_nonoverlapping(data.as_ptr(),data.len());
        GlobalUnlock(h);
        assert_eq!(first_drop(h as usize).as_deref(),Some("工程一😀.recorduo"));
    }
}

#[test]
#[ignore = "Private HWND, bundled Tour, presentation messages only, no audio devices"]
fn private_frame_notification_includes_the_published_clock_and_end() {
    private_desktop(|| isolated_window(|hwnd, ui| {
        let host = &ui.host;
        assert!(host.smoke);
        let doc = crate::open_demo(host).unwrap();
        let revision = host.editor.lock().unwrap().as_ref().unwrap().revision;
        let duration = doc["duration"].as_f64().unwrap();
        assert!(duration > 3.);
        crate::preview::Preview::start(host.clone(), hwnd as isize).unwrap();
        let control = |op: &str, time: f64| {
            crate::preview::preview_control(host,revision,op.into(),time,720,30,0.,false,None,None,None).unwrap();
        };
        let next = || {
            let mut message = MSG::default();
            // There is no timer poll. Windows wakes this test on publication.
            assert!(unsafe {GetMessageW(&mut message,hwnd,0x8001,0x8001)} > 0);
            let s = host.preview.snapshot(revision).unwrap();
            assert!(s.ready && s.error.is_none(), "{s:?}");
            assert!(s.audio_error.is_none());
            s
        };
        for time in [0., 1.25, 0.75] {
            control("seek",time);
            let s=next();
            assert_eq!(s.time,time);
            assert!(!s.playing);
            assert!(host.preview.snapshot(revision+1).is_none());
            assert_eq!(serde_json::to_value(&s).unwrap(),crate::preview::preview_status(host,revision).unwrap());
        }
        control("play",duration-1.);
        let mut clock=duration-1.;
        let mut advances=0;
        loop {
            let s=next();
            assert!(s.time>=clock && s.time<=duration,"{s:?}");
            advances+=usize::from(s.time>clock);
            clock=s.time;
            if !s.playing {break}
        }
        assert!(advances>=2);
        assert_eq!(clock,duration);
        host.preview.invalidate(true);
        host.preview.join();
        assert!(host.preview.snapshot(revision).is_none());
    }));
}
