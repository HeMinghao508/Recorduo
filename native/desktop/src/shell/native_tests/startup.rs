use super::*;
const TEST_ALERT: &str = "Recorduo 测试提示\nRecorduo test alert";

#[test]
#[ignore="Runs the setup frame and alerts in an isolated process on a private desktop"]
fn private_windows_setup_and_alerts(){
    private_desktop(||{
        crate::setup::verify_native_window();
    });
}

thread_local!{
    static VERIFIED:Cell<bool>=const{Cell::new(false)};
}
unsafe extern "system" fn confirm_our_alert(_:HWND,_:u32,timer:usize,_:u32){
    unsafe{
        let w=FindWindowW(wide("#32770").as_ptr(),wide("Recorduo").as_ptr());
        let mut pid=0;
        GetWindowThreadProcessId(w,&mut pid);
        if w.is_null()||pid!=std::process::id(){return}
        let mut title=[0;32];
        let n=GetWindowTextW(w,title.as_mut_ptr(),32);
        if String::from_utf16_lossy(&title[..n as usize])!="Recorduo"{return}
        let mut s=null_mut();
        loop{
            s=FindWindowExW(w,s,wide("Static").as_ptr(),null());
            if s.is_null(){break}
            let mut label=[0;512];
            let n=GetWindowTextW(s,label.as_mut_ptr(),512);
            if String::from_utf16_lossy(&label[..n as usize]).replace("\r\n","\n")==TEST_ALERT{
                VERIFIED.set(true);break
            }
        }
        KillTimer(null_mut(),timer);
        PostMessageW(w,WM_CLOSE,0,0);
    }
}

#[test]
#[ignore="Bilingual startup alert, private desktop only"]
fn private_message_box_reports_already_open_and_returns(){
    private_desktop(||unsafe{
        let timer=SetTimer(null_mut(),0,100,Some(confirm_our_alert));
        assert_ne!(timer,0);
        crate::launch::message(TEST_ALERT);
        assert!(VERIFIED.get());
    });
}

#[test]
#[ignore="Private test process, only generated characters sent to its own edit controls"]
fn private_generated_ime_commits_multiline_and_password_style_is_available(){
    use windows_sys::Win32::UI::Controls::{EM_GETPASSWORDCHAR,EM_SETSEL};
    private_desktop(||isolated_window(|owner,ui|unsafe{
        let mut edit=Entry{handle:null_mut(),font:null_mut(),rect:R::default(),dpi:1.,id:0};
        ui.test_entry("set_caption","测试\n",R(44.,40.,316.,108.),false);
        edit.sync(ui);
        SendMessageW(edit.handle,EM_SETSEL,4,4);
        for ch in "中文".encode_utf16(){SendMessageW(edit.handle,WM_IME_CHAR,ch as usize,1);}
        let mut msg=MSG::default();
        while PeekMessageW(&mut msg,edit.handle,0,0,PM_REMOVE)!=0{
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
        edit.save(ui);
        assert_eq!(ui.field().unwrap().0,"测试\r\n中文");
        ui.test_end_entry();edit.sync(ui);
        let password=CreateWindowExW(0,wide("EDIT").as_ptr(),wide("generated").as_ptr(),
            WS_CHILD|ES_PASSWORD as u32,0,0,140,30,owner,null_mut(),GetModuleHandleW(null_mut()),null());
        assert!(!password.is_null());
        assert_ne!(SendMessageW(password,EM_GETPASSWORDCHAR,0,0),0);
        assert_ne!(DestroyWindow(password),0);
    }));
}
