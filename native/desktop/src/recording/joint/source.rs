use super::*;
use std::{io::{BufRead,BufReader,Write},os::windows::process::CommandExt,process::{Child,Command,Stdio},ptr::{null,null_mut}};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*,WindowsAndMessaging::*}};

const BLUE:usize=0xff0000;
pub(super) const RED:usize=0x0000ff;
pub(super) const GREEN:usize=0x00ff00;
pub(super) const END:usize=0xffffffff;
fn valid(name:&str)->bool{
    name.strip_prefix("MioGenerated-").is_some_and(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit()))
}
pub(super) fn owned(handle:isize,pid:u32,name:&str)->bool{
    let hwnd=handle as HWND;
    let mut id=0;
    let mut class=[0u16;96];
    unsafe{
        GetWindowThreadProcessId(hwnd,&mut id);
        let n=GetClassNameW(hwnd,class.as_mut_ptr(),class.len()as i32);
        id!=0 && id==pid && valid(name) && n>0 && String::from_utf16_lossy(&class[..n as usize])==name
            && GetWindowLongW(hwnd,GWL_EXSTYLE) as u32 & (WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW)
                == (WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW)
    }
}

unsafe extern "system" fn proc(h:HWND,m:u32,w:usize,l:isize)->isize{
    unsafe{
        if m==WM_MOUSEACTIVATE{return MA_NOACTIVATE as isize}
        if m==WM_PAINT{
            let mut ps=PAINTSTRUCT::default();
            let dc=BeginPaint(h,&mut ps);
            let brush=CreateSolidBrush(GetWindowLongPtrW(h,GWLP_USERDATA)as u32);
            FillRect(dc,&ps.rcPaint,brush);
            DeleteObject(brush);
            EndPaint(h,&ps);
            return 0
        }
        DefWindowProcW(h,m,w,l)
    }
}
pub(super) fn paint(name:String){
    assert!(valid(&name));
    let w=name.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe{
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class=WNDCLASSW{lpfnWndProc:Some(proc),hInstance:GetModuleHandleW(null()),lpszClassName:w.as_ptr(),..Default::default()};
        assert_ne!(RegisterClassW(&class),0);
        let h=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,w.as_ptr(),w.as_ptr(),WS_POPUP,
            GetSystemMetrics(SM_XVIRTUALSCREEN)-640,0,320,180,null_mut(),null_mut(),class.hInstance,null());
        assert!(owned(h as isize,std::process::id(),&name));
        SetWindowLongPtrW(h,GWLP_USERDATA,BLUE as isize);
        // DWM can return only black GDI frames for a completely offscreen
        // window. Use the same bounds as window_session, below all other HWNDs.
        assert_ne!(SetWindowPos(h,HWND_BOTTOM,0,0,0,0,
            SWP_SHOWWINDOW|SWP_NOACTIVATE|SWP_NOMOVE|SWP_NOSIZE),0);
        let source=Source::Window{handle:h as isize,owner:std::process::id()};
        assert_eq!(source.checked_bounds(&SystemDesktop).unwrap_err(),mio_capture::source::OFFSCREEN_WINDOW);
        assert_ne!(SetWindowPos(h,HWND_BOTTOM,80,120,0,0,SWP_NOACTIVATE|SWP_NOSIZE),0);
        assert!(source.checked_bounds(&SystemDesktop).is_ok());
        eprintln!("Off-screen window refused, same HWND restored onto display");
        UpdateWindow(h);
        println!("{}",h as isize);
        std::io::stdout().flush().unwrap();
        let start=Instant::now();
        let mut msg=MSG::default();
        while start.elapsed()<Duration::from_secs(80){
            if PeekMessageW(&mut msg,h,WM_APP,WM_APP,PM_REMOVE)!=0{
                match msg.wParam{
                    END=>break,
                    c @ (RED|GREEN)=>{SetWindowLongPtrW(h,GWLP_USERDATA,c as isize);}
                    _=>()
                }
            }
            InvalidateRect(h,null(),0);
            UpdateWindow(h);
            thread::sleep(Duration::from_millis(16));
        }
        DestroyWindow(h);
    }
}

pub(super) struct Guard(Child);
impl Drop for Guard{
    fn drop(&mut self){
        if self.0.try_wait().ok().flatten().is_none(){
            // This process is our own fixture and has no writable files.
            let _=self.0.kill();
            let _=self.0.wait();
        }
    }
}
pub(super) fn spawn(name:&str)->Guard{
    let mut child=Guard(Command::new(env::current_exe().unwrap())
        .args(["--fixture",name]).stdin(Stdio::null()).stdout(Stdio::piped())
        .creation_flags(0x08000000).spawn().unwrap());
    let mut line=String::new();
    BufReader::new(child.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let handle=line.trim().parse().unwrap();
    let owner=child.0.id();
    assert!(owned(handle,owner,name));
    TARGET.set(Target{name:name.into(),source:Source::Window{handle,owner}}).unwrap();
    child
}
pub(super) fn send(value:usize){
    let target=target().unwrap();
    let Source::Window{handle,owner}=target.source else{unreachable!()};
    assert!(owned(handle,owner,&target.name));
    assert_ne!(unsafe{PostMessageW(handle as HWND,WM_APP,value,0)},0)
}
