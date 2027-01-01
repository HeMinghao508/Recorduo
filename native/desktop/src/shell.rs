//! Win32 owns the frame, IME host and message routing. During native resize
//! the window procedure can repaint via a single, non-reentrant UI borrow.
pub(crate) mod modal_owner;
mod clip_cursor;
mod grip;
use crate::{Shared,ui::{Ui,access},view::Painter,layout::R};
use std::{cell::{Cell,RefCell},ptr::null_mut,time::Instant};
use windows_sys::Win32::{
    Foundation::*,Graphics::Gdi::*,System::{LibraryLoader::GetModuleHandleW,Registry::*},
    UI::{HiDpi::*,Input::KeyboardAndMouse::*,Shell::{DragAcceptFiles,DragFinish,DragQueryFileW},WindowsAndMessaging::*}
};
// Probe only keys addressed to our shortcut dialog. Flag 4 leaves the
// keyboard layout's dead-key state untouched. Ignore the translated text.
fn dead_shortcut(msg:&MSG)->bool{
    let mut modifiers=[0u8;256];
    unsafe{
        for k in [16,17,18]{if GetKeyState(k)<0{modifiers[k as usize]=0x80}}
        let mut scratch=[0u16;8];
        ToUnicodeEx(msg.wParam as u32,((msg.lParam>>16)&255)as u32,modifiers.as_ptr(),
            scratch.as_mut_ptr(),scratch.len()as i32,4,GetKeyboardLayout(0))<0
    }
}
fn wide(t:&str)->Vec<u16>{t.encode_utf16().chain([0]).collect()}
pub fn light()->bool{
    if let Some(light)=SYSTEM_LIGHT.get(){return light}
    let value=read_theme();
    SYSTEM_LIGHT.set(Some(value));
    value
}
fn read_theme()->bool{
    let mut value=0u32;let mut len=4;
    unsafe{
        RegGetValueW(HKEY_CURRENT_USER,wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),wide("AppsUseLightTheme").as_ptr(),RRF_RT_REG_DWORD,null_mut(),(&mut value as *mut u32).cast(),&mut len)==0&&value!=0
    }
}
thread_local!{
    static SYSTEM_LIGHT:Cell<Option<bool>>=const{Cell::new(None)};
    static LIGHT_FIELD:Cell<bool>=const{Cell::new(false)};
    static INPUT:RefCell<Vec<(u32,usize,isize)>>=const{RefCell::new(Vec::new())};
    static RELEASING:Cell<bool>=const{Cell::new(false)};
    static HUD:Cell<bool>=const{Cell::new(false)};
    static COUNTDOWN:Cell<bool>=const{Cell::new(false)};
    static COUNTDOWN_HIT:Cell<Option<R>>=const{Cell::new(None)};
    static BAR:Cell<bool>=const{Cell::new(false)};
    static BAR_Y:Cell<i32>=const{Cell::new(0)};
    static LIBRARY:Cell<bool>=const{Cell::new(false)};
    static EDITOR:Cell<bool>=const{Cell::new(false)};
    static TITLE:Cell<bool>=const{Cell::new(false)};
    static CURSOR:Cell<HCURSOR>=const{Cell::new(null_mut())};
    static DPI:Cell<f32>=const{Cell::new(1.)};
}
// WM_MOUSE* carries Ctrl/Shift in the low word but omits Alt. Capture the
// thread's Alt state here, before a later key-up can overtake batched input.
// The high word of wheel messages carries a delta and is never touched.
pub(crate) const MOUSE_ALT_PRESENT:usize=1<<16;
pub(crate) const MOUSE_ALT_DOWN:usize=1<<17;
fn signed(v:isize)->(i32,i32){(v as i16 as i32,(v>>16)as i16 as i32)}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT{
    unsafe{
        match msg{
            // ReleaseCapture sends this synchronously. Queuing our own release
            // behind the next press would cancel a new drag or menu.
            WM_CAPTURECHANGED if RELEASING.get()=>return 0,
            WM_NCCALCSIZE=>return 0,
            WM_ENABLE=>{
                modal_owner::enabled(hwnd as isize,w!=0);
                return DefWindowProcW(hwnd,msg,w,l)
            }
            WM_CTLCOLOREDIT=>{
                let dc=w as HDC;
                // Win32 uses BGR COLORREF, unlike the RGB idiom in Theme.
                let theme=crate::ui::Theme::new(LIGHT_FIELD.get());
                let colorref=|rgb:u32|rgb.swap_bytes()>>8;
                let (bg,fg)=(colorref(theme.field),colorref(theme.text));
                SetBkColor(dc,bg);SetTextColor(dc,fg);SetDCBrushColor(dc,bg);
                return GetStockObject(DC_BRUSH)as LRESULT
            }
            WM_ERASEBKGND=>return 1,
            WM_GETOBJECT if l as i32==access::ROOT_ID=>return access::provide(hwnd,w,l),
            WM_GETMINMAXINFO=>{
                let info=&mut*(l as *mut MINMAXINFO);let d=GetDpiForWindow(hwnd)as f32/96.;
                info.ptMinTrackSize=if BAR.get(){POINT{x:1,y:1}}else if HUD.get(){recording_bar::size(d)}else{POINT{x:(840.*d)as i32,y:(if EDITOR.get(){560.}else{480.}*d)as i32}};
                let mut mon=MONITORINFO{cbSize:std::mem::size_of::<MONITORINFO>()as _,..Default::default()};
                if GetMonitorInfoW(MonitorFromWindow(hwnd,MONITOR_DEFAULTTONEAREST),&mut mon)!=0{
                    let r=mon.rcWork;info.ptMaxPosition=POINT{x:r.left-mon.rcMonitor.left,y:r.top-mon.rcMonitor.top};
                    info.ptMaxSize=POINT{x:r.right-r.left,y:r.bottom-r.top}
                }
                return 0
            }
            WM_NCHITTEST=>{
                let mut r=RECT::default();GetWindowRect(hwnd,&mut r);
                let (x,y)=signed(l);let d=DPI.get();
                if BAR.get() {
                    let px=(x-r.left) as f32/d;
                    let py=(y-r.top-BAR_Y.get()) as f32/d;
                    return if !TITLE.get() && Ui::toolbar_grip(px,py) {HTCAPTION}else{HTCLIENT} as _;
                }
                if !HUD.get()&&IsZoomed(hwnd)==0{
                    let b=(6.*GetDpiForWindow(hwnd)as f32/96.).round()as i32;
                    let edge=match (x<r.left+b,x>=r.right-b,y<r.top+b,y>=r.bottom-b){
                        (true,_,true,_)=>HTTOPLEFT,(_,true,true,_)=>HTTOPRIGHT,(true,_,_,true)=>HTBOTTOMLEFT,(_,true,_,true)=>HTBOTTOMRIGHT,
                        (true,_,_,_)=>HTLEFT,(_,true,_,_)=>HTRIGHT,(_,_,true,_)=>HTTOP,(_,_,_,true)=>HTBOTTOM,_=>HTCLIENT
                    };if edge!=HTCLIENT{return edge as _}
                }
                if COUNTDOWN.get() {
                    let px = (x - r.left) as f32 / d;
                    let py = (y - r.top) as f32 / d;
                    return if COUNTDOWN_HIT.get().is_some_and(|n| n.contains(px,py)) {
                        HTCLIENT as LRESULT
                    } else { HTTRANSPARENT as LRESULT };
                }
                if HUD.get(){
                    return recording_bar::hit(r.left,x,GetDpiForWindow(hwnd) as f32/96.) as _;
                }
                if LIBRARY.get() && x-r.left < (182.*d) as i32 {return HTCLIENT as _}
                let right=if EDITOR.get(){101.}else{crate::ui::HOME_TOOLS.get()};
                if !HUD.get()&&!TITLE.get()&&y-r.top<(40.*d)as i32&&r.right-x>(right*d).ceil()as i32{return HTCAPTION as _}
                return HTCLIENT as _
            }
            WM_NCLBUTTONDBLCLK if HUD.get()||BAR.get()=>return 0,
            WM_NCLBUTTONDOWN if (BAR.get()||HUD.get()) && w==HTCAPTION as usize=>{
                // Show the grasp before Windows waits for the drag threshold.
                grip::hand(hwnd,true);
                let result=DefWindowProcW(hwnd,msg,w,l);
                if grip::over(hwnd){grip::hand(hwnd,false)}
                return result
            }
            WM_NCMOUSEMOVE if (BAR.get()||HUD.get()) && w==HTCAPTION as usize=>{
                grip::track(hwnd);
            }
            WM_NCMOUSELEAVE if BAR.get()||HUD.get()=>{},
            WM_ENTERSIZEMOVE if (BAR.get()||HUD.get()) && !COUNTDOWN.get()=>{
                grip::begin(hwnd);
                return DefWindowProcW(hwnd,msg,w,l)
            }
            WM_TIMER if w==grip::TIMER=>{
                grip::tick(hwnd);
                return 0
            }
            WM_SYSCOMMAND if BAR.get() && w as u32 & 0xfff0 == SC_MAXIMIZE=>return 0,
            WM_ENTERSIZEMOVE if !HUD.get()&&!BAR.get()=>{
                resize::enter(hwnd);
                return DefWindowProcW(hwnd,msg,w,l)
            }
            WM_SIZE if resize::repaint(hwnd)=>return 0,
            WM_EXITSIZEMOVE if resize::active(hwnd)=>{
                resize::leave(hwnd);
                // Reconcile the exact size and release the temporary capacity.
                INPUT.with_borrow_mut(|q|q.push((WM_SIZE,0,0)));
                return DefWindowProcW(hwnd,msg,w,l)
            }
            WM_EXITSIZEMOVE if HUD.get()||BAR.get()=>{grip::end(hwnd);},
            windows_sys::Win32::UI::Controls::WM_MOUSELEAVE if BAR.get()||HUD.get()=>{},
            WM_MOVING if grip::moving(hwnd)=>{
                grip::hand(hwnd,true);
                return DefWindowProcW(hwnd,msg,w,l)
            }
            WM_SETCURSOR if (BAR.get()||HUD.get()) && (l as u16==HTCAPTION as u16||grip::moving(hwnd))=>{
                grip::hand(hwnd,grip::moving(hwnd));
                return 1
            }
            WM_SETCURSOR if w as HWND==hwnd&&l as u16==HTCLIENT as u16=>{
                if HUD.get(){SetCursor(LoadCursorW(null_mut(),IDC_HAND));return 1}
                let cursor=CURSOR.get();
                SetCursor(if cursor.is_null(){LoadCursorW(null_mut(),IDC_ARROW)}else{cursor});return 1
            }
            WM_DPICHANGED=>{
                let r=*(l as *const RECT);SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
                // Nothing in lParam may escape the call. A DPI change can
                // leave the suggested size unchanged, omitting WM_SIZE.
                INPUT.with_borrow_mut(|q|q.push((WM_DPICHANGED,w,0)));
                return 0
            }
            WM_PAINT=>{ValidateRect(hwnd,std::ptr::null());if resize::active(hwnd){return 0}}
            WM_DESTROY=>{access::detach();PostQuitMessage(0);return 0}
            WM_SYSKEYDOWN if !matches!(w,32|115)=>{},
            WM_KEYUP if w==16=>{},
            WM_COMMAND if l!=0&&matches!(w>>16,0x0300|0x0200)=>{}, // EN_CHANGE / EN_KILLFOCUS
            WM_ACTIVATEAPP=>{},
            WM_SETFOCUS|WM_KILLFOCUS|WM_SIZE|WM_CLOSE|WM_MBUTTONDOWN|WM_MBUTTONUP|WM_LBUTTONDOWN|WM_LBUTTONDBLCLK|WM_RBUTTONDOWN|WM_MOUSEMOVE|WM_LBUTTONUP|WM_RBUTTONUP|WM_MOUSEWHEEL|WM_KEYDOWN|WM_CAPTURECHANGED|WM_DROPFILES|WM_CANCELMODE|WM_DISPLAYCHANGE|WM_SETTINGCHANGE|WM_THEMECHANGED|0x8001..=0x8006|access::FOCUS|access::SET_RANGE=>{}
            _=>return DefWindowProcW(hwnd,msg,w,l)
        }
        let w=if matches!(msg,WM_LBUTTONDOWN|WM_LBUTTONDBLCLK|WM_RBUTTONDOWN|WM_MOUSEMOVE|WM_LBUTTONUP|WM_RBUTTONUP){
            (w&0xffff)|MOUSE_ALT_PRESENT|if GetKeyState(VK_MENU as i32)<0{MOUSE_ALT_DOWN}else{0}
        }else{w};
        INPUT.with_borrow_mut(|q|{
            if matches!(msg,WM_MOUSEMOVE|WM_NCMOUSEMOVE|WM_SIZE|WM_PAINT|0x8001)&&q.last().is_some_and(|m|m.0==msg){q.pop();}
            q.push((msg,w,l));
        });
        0
    }
}
// DragFinish owns the HDROP. Release it before the asynchronous open path.
unsafe fn first_drop(w:WPARAM)->Option<String>{
    unsafe{
        let count=DragQueryFileW(w as _,0,null_mut(),0);
        let path=if (1..32768).contains(&count){
            let mut buf=vec![0;count as usize+1];
            (DragQueryFileW(w as _,0,buf.as_mut_ptr(),count+1)==count)
                .then(||String::from_utf16_lossy(&buf[..count as usize]))
        }else{None};
        DragFinish(w as _);
        path
    }
}
mod dib;
mod selection;
mod edit;
mod frame;
// Reuse the same two cubic segments per corner as the D2D surface.
// Coordinates are rounded outwards around each island's own centre.
fn surface_region(r:R, radius:f32, d:f32)->HRGN {
    let Some(curves)=crate::ink::surface_points(r,radius) else {return null_mut()};
    let mut points = Vec::with_capacity(68);
    for curve in curves {
        for i in 0..=16 {
            let k = if i < 8 { 0 } else { 3 };
            let t = (i as f32 / 8.) - (k / 3) as f32;
            let q = 1. - t;
            let cubic = |a: f32, b: f32, c: f32, e: f32| {
                (((a * q + 3. * b * t) * q + 3. * c * t * t) * q + e * t * t * t) * d
            };
            let [a, b, c, e] = [curve[k], curve[k + 1], curve[k + 2], curve[k + 3]];
            let coord = |p: f32, mid: f32| {
                if p < mid {
                    p.floor() as i32
                } else {
                    p.ceil() as i32
                }
            };
            points.push(POINT {
                x: coord(cubic(a.X, b.X, c.X, e.X), r.x()*d),
                y: coord(cubic(a.Y, b.Y, c.Y, e.Y), r.y()*d),
            });
        }
    }
    unsafe { CreatePolygonRgn(points.as_ptr(), points.len() as i32, WINDING) }
}
mod animation;
mod recording_bar;
mod resize;
#[cfg(test)] mod resize_tests;
mod toolbar;
pub(crate) mod area_picker;
mod pick_overlay;
pub(crate) use pick_overlay::AreaGuide;
mod window_picker;
#[cfg(test)] mod toolbar_tests;
#[cfg(test)]
pub(crate) fn toolbar_proof(ui:&mut Ui) -> impl FnMut(&mut Ui) + use<> {
    struct TestBar(toolbar::Dock);
    impl Drop for TestBar {
        fn drop(&mut self) { BAR.set(false); BAR_Y.set(0); }
    }
    let mut bar=TestBar(toolbar::Dock::default());
    ui.start_toolbar();
    bar.0.sync(ui);
    update(ui);
    ui.proof_toolbar_menu(false);
    let mut sync=move |ui:&mut Ui|{
        if bar.0.sync(ui){update(ui);}
    };
    sync(ui);
    frame::Frame::default().sync(ui);
    sync
}
pub(crate) use frame::project_name;
#[cfg(test)]pub(crate) mod native_tests;
struct Entry{handle:HWND,font:HFONT,rect:R,dpi:f32,id:u64}
// The parent has WS_EX_NOREDIRECTIONBITMAP. Give the small native EDIT its
// own opaque surface so Windows can compose its text, selection and IME.
pub(crate) fn create_edit(parent: HWND, text: &str, style: u32) -> HWND {
    unsafe {
        let h = CreateWindowExW(WS_EX_LAYERED, wide("EDIT").as_ptr(), wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | style, 0, 0, 1, 1, parent,
            null_mut(), GetModuleHandleW(null_mut()), null_mut());
        if !h.is_null() {
            SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA);
            selection::attach(h);
        }
        h
    }
}
impl Drop for Entry{
    fn drop(&mut self){self.destroy()}
}
impl Entry{
    fn destroy(&mut self){
        unsafe{
            if !self.handle.is_null(){DestroyWindow(self.handle);self.handle=null_mut()}
            if !self.font.is_null(){DeleteObject(self.font);self.font=null_mut()}
        }
    }
    fn tab(&self,ui:&mut Ui)->bool{
        if self.composing(){return false}
        self.save(ui);
        ui.preset_entry_tab(unsafe{GetKeyState(16)}<0)||ui.tab_from_entry()
    }
    fn composing(&self)->bool{
        use windows_sys::Win32::UI::Input::Ime::*;
        if self.handle.is_null(){return false}
        if edit::in_progress(self.handle){return true}
        unsafe{
            // A shared input context can already belong to the next field.
            if GetFocus()!=self.handle{return false}
            let ctx=ImmGetContext(self.handle);
            if ctx.is_null(){return false}
            let len=ImmGetCompositionStringW(ctx,GCS_COMPSTR,null_mut(),0);
            ImmReleaseContext(self.handle,ctx);
            len>0
        }
    }
    fn sync(&mut self,ui:&Ui){
        unsafe{
            let Some((value,rect))=ui.field()else{
                if !self.handle.is_null(){
                    let focused=GetFocus()==self.handle;self.destroy();
                    if focused{SetFocus(ui.hwnd());}
                }
                return
            };
            if self.id!=ui.input_id(){self.destroy();self.id=ui.input_id()}
            let fresh=self.handle.is_null();let d=ui.dpi;
            let recolor=LIGHT_FIELD.replace(ui.light())!=LIGHT_FIELD.get();
            if fresh{
                let style=if ui.multiline(){
                    let scroll=if ui.annotation_input(){0}else{WS_VSCROLL};
                    (ES_MULTILINE|ES_AUTOVSCROLL|ES_WANTRETURN)as u32|scroll
                }
                    else if ui.input_kind()=="set_hex"{(ES_AUTOHSCROLL|ES_UPPERCASE|ES_CENTER)as u32}
                    else if ui.input_kind().starts_with("number:"){(ES_AUTOHSCROLL|ES_RIGHT)as u32}
                    else{ES_AUTOHSCROLL as u32};
                let text=if ui.multiline(){value.replace("\r\n","\n").replace('\r',"\n").replace('\n',"\r\n")}else{value.to_owned()};
                self.handle=create_edit(ui.hwnd(),&text,style);
                if self.handle.is_null(){return}
                SendMessageW(self.handle,0x00c5,ui.input_limit(),0);
            }
            if fresh||d!=self.dpi{
                let face=if ui.input_kind()=="set_hex"{"Consolas"}else{"Microsoft YaHei UI"};
                let next=CreateFontW(-(13.*d).round()as i32,0,0,0,400,0,0,0,1,0,0,5,0,wide(face).as_ptr());
                if !next.is_null(){
                    SendMessageW(self.handle,WM_SETFONT,next as usize,1);
                    if !self.font.is_null(){DeleteObject(self.font);}
                    self.font=next;
                }
            }
            if fresh||rect!=self.rect||d!=self.dpi{
                self.rect=rect;self.dpi=d;
                SetWindowPos(self.handle,HWND_TOP,(rect.0*d).round()as i32,(rect.1*d).round()as i32,(rect.2*d).round()as i32,(rect.3*d).round()as i32,SWP_NOACTIVATE);
            }
            if fresh{
                use windows_sys::Win32::UI::Controls::{EM_CHARFROMPOS,EM_SCROLLCARET,EM_SETSEL};
                SetFocus(self.handle);
                if ui.input_kind()=="edit_mark"{
                    let pos=if let Some([x,y])=ui.entry_point(){
                        let local=|p:f32,size:f32|(p*d).round().clamp(0.,(size*d-1.).max(0.)) as isize;
                        let point=local(x-rect.0,rect.2)|(local(y-rect.1,rect.3)<<16);
                        SendMessageW(self.handle,EM_CHARFROMPOS,0,point)&0xffff
                    }else{GetWindowTextLengthW(self.handle) as isize};
                    SendMessageW(self.handle,EM_SETSEL,pos as usize,pos);
                    SendMessageW(self.handle,EM_SCROLLCARET,0,0);
                }else{
                    SendMessageW(self.handle,EM_SETSEL,0,-1);
                }
            }
            else if recolor{InvalidateRect(self.handle,std::ptr::null(),1);}
        }
    }
    fn save(&self,ui:&mut Ui){
        if self.handle.is_null()||self.id!=ui.input_id()||self.composing(){return}
        let Some((original,_))=ui.field()else{return};
        unsafe{
            let mut chars=vec![0;GetWindowTextLengthW(self.handle).clamp(0,262144)as usize+1];
            let n=GetWindowTextW(self.handle,chars.as_mut_ptr(),chars.len()as i32);
            let text=String::from_utf16_lossy(&chars[..n.max(0)as usize]);
            if !ui.multiline()||!crate::captions::same_multiline_text(original,&text){
                ui.input(text);
            }
        }
    }
}
// DirectComposition supplies all top-level pixels. This flag must be set
// when creating the HWND; changing the extended style later has no effect.
pub(crate) const COMPOSITION_STYLE:u32=WS_EX_NOREDIRECTIONBITMAP;

// Shared resource 1 in recorduo.rc is owned by Windows.
pub(crate) fn app_icon(instance:HINSTANCE)->HICON{
    unsafe{LoadIconW(instance,1usize as *const u16)}
}

pub fn run(host:Shared)->Result<(),String>{
    unsafe{
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance=GetModuleHandleW(null_mut());
        let name=wide("Recorduo.Rust.Desktop");
        let icon=app_icon(instance);
        let class=WNDCLASSW{style:CS_DBLCLKS,lpfnWndProc:Some(proc),hInstance:instance,hIcon:icon,hCursor:LoadCursorW(null_mut(),IDC_ARROW),lpszClassName:name.as_ptr(),..Default::default()};
        if RegisterClassW(&class)==0{return Err(std::io::Error::last_os_error().to_string())}
        let smoke=host.smoke;
        let d=GetDpiForSystem()as f32/96.;
        let mut work=RECT::default();SystemParametersInfoW(SPI_GETWORKAREA,0,(&mut work as *mut RECT).cast(),0);
        let sw=work.right-work.left;let sh=work.bottom-work.top;
        let home=frame::initial(work,d);
        let (w,h)=if smoke&&std::env::var_os("MIO_DESKTOP_COMPACT").is_some(){((840.*d)as i32,(560.*d)as i32)}else if smoke&&std::env::var_os("MIO_DESKTOP_COMPARE").is_some(){(1920.min(sw),1260.min(sh))}else if smoke{(1280.min(sw),800.min(sh))}else{(home.right-home.left,home.bottom-home.top)};
        let hwnd=CreateWindowExW(COMPOSITION_STYLE|if smoke{WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE}else{0},name.as_ptr(),wide("Recorduo").as_ptr(),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,
            if smoke{GetSystemMetrics(SM_XVIRTUALSCREEN)-w-128}else{home.left},if smoke{work.top+(sh-h)/2}else{home.top},w,h,null_mut(),null_mut(),instance,null_mut());
        if hwnd.is_null(){return Err(std::io::Error::last_os_error().to_string())}
        host.window.store(hwnd as isize,std::sync::atomic::Ordering::Release);
        if !smoke{DragAcceptFiles(hwnd,1);}
        crate::preview::Preview::start(host.clone(),hwnd as isize)?;
        let result=execute(Ui::new(host)?);
        DestroyWindow(hwnd);
        result
    }
}
fn release_pointer(hwnd:HWND){
    if unsafe{GetCapture()}==hwnd{
        RELEASING.set(true);
        unsafe{ReleaseCapture();}
        RELEASING.set(false);
    }
}
fn workspace_scale(w:u32,h:u32,dpi:f32,saved:f32)->f32{
    let zoom=saved.clamp(0.8,1.35).min((w as f32/dpi/835.).max(1.)).min((h as f32/dpi/512.).max(1.));
    (dpi*zoom).min(w as f32/835.).min(h as f32/480.).max(0.55)
}
#[cfg(test)]
#[test]
fn workspace_scale_is_bounded_without_overriding_the_saved_choice(){
    for dpi in [1.,1.25,1.5,2.]{
        for saved in [0.8,0.9,1.,1.1,1.2,1.35]{
            let scale=workspace_scale(3840,2160,dpi,saved);
            assert!((scale-dpi*saved).abs()<1e-5);
            let compact=workspace_scale(836,512,dpi,saved);
            assert!(compact<=scale&&compact<=836./835.);
            assert_eq!(workspace_scale(3840,2160,dpi,saved),scale);
        }
    }
    assert_eq!(workspace_scale(1670,1024,2.,1.35),2.);
    assert_eq!(workspace_scale(835,480,1.,1.35),1.);
}
fn update(ui:&mut Ui)->(u32,u32){
    unsafe{
        let hwnd=ui.hwnd();let mut r=RECT::default();GetClientRect(hwnd,&mut r);
        let(w,h)=(r.right.max(1)as u32,r.bottom.max(1)as u32);
        let dpi=GetDpiForWindow(hwnd)as f32/96.;
        let scale=if BAR.get(){w as f32/toolbar::WIDTH}else if ui.host.smoke{if std::env::var_os("MIO_DESKTOP_COMPACT").is_some(){dpi}else if std::env::var_os("MIO_DESKTOP_COMPARE").is_some(){1.5}else{1.}}else if ui.hud(){dpi}else{workspace_scale(w,h,dpi,if ui.editing(){ui.scale()}else{1.})};
        DPI.set(scale);ui.resize(w,h,scale);(w,h)
    }
}
// Creation and drawing share one budget. A device which constructs but
// cannot submit its first frame must also advance to the next adapter.
fn retry_painter<T,E:std::fmt::Display>(
    failures:&mut usize, mut build:impl FnMut(usize)->Result<T,E>
)->Result<T,String>{
    loop {
        match build(*failures){
            Ok(painter)=>return Ok(painter),
            Err(e) if *failures>=3=>return Err(format!("界面设备创建失败 {e}")),
            Err(_)=>*failures+=1,
        }
    }
}
fn make_painter(hwnd:HWND,failures:&mut usize,mut inject:bool)->Result<Painter,String>{
    retry_painter(failures,|tier|{
        if std::mem::take(&mut inject){return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))}
        mio_gpu::adapter::with_recovery(tier,||Painter::new(hwnd as isize))
    })
}
fn execute(ui:Ui)->Result<(),String>{
    let mut window=resize::Window::new(ui);
    let ui=&mut window.ui;
    let hwnd=ui.hwnd();let smoke=ui.host.smoke;
    let mut dock=toolbar::Dock::default();
    let mut picker=window_picker::WindowPicker::default();
    if !smoke {ui.start_toolbar();dock.sync(ui);}
    let mut size=update(ui);
    let mut fail=0;
    let gpu=make_painter(hwnd,&mut fail,false)?;
    let mut probe=crate::verify::Probe::new(ui,&gpu.name);
    window.gpu=Some(gpu);
    let mut first=true;let mut video=None;
    let mut chrome=frame::Frame::default();
    let mut recording_bar:Option<recording_bar::Bar>=None;
    let mut last=Instant::now();
    let mut motion=animation::Clock::default();
    while !window.ui.exit{
        window=resize::pump(window);
        let resize::Window{ui,entry,gpu:slot,cursors}=&mut *window;
        if ui.exit{break}
        // Posted smoke messages carry their own gesture flags. A physical modifier
        // pressed in another window must not become part of a generated shortcut.
        // SetKeyboardState only changes this private UI thread's input queue.
        if smoke&&unsafe{windows_sys::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState([0u8;256].as_ptr())}==0{
            return Err("Cannot isolate the smoke window keyboard state".into())
        }
        for (msg,w,l) in INPUT.with_borrow_mut(std::mem::take){
            let (x,y)=signed(l);let (x,y)=(x as f32/ui.dpi,y as f32/ui.dpi);
            if ui.window_pressed(){
                let escape=msg==WM_KEYDOWN&&w==VK_ESCAPE as usize;
                if escape||matches!(msg,WM_CAPTURECHANGED|WM_CANCELMODE|WM_RBUTTONDOWN|WM_CLOSE)
                    ||msg==WM_ACTIVATEAPP&&w==0{
                    picker.cancel(ui);
                    if escape||msg==WM_RBUTTONDOWN{continue}
                }else if matches!(msg,WM_RBUTTONUP|WM_LBUTTONDOWN|WM_LBUTTONDBLCLK|WM_MBUTTONDOWN|WM_MOUSEWHEEL){
                    // Click-to-pick keeps capture until the next left release.
                    continue
                }
            }
            if matches!(msg,WM_DISPLAYCHANGE|WM_SETTINGCHANGE|WM_EXITSIZEMOVE|WM_DPICHANGED|WM_SIZE)&&let Some(bar)=recording_bar.as_mut(){
                bar.reposition()
            }
            match msg{
                WM_COMMAND if l as HWND==entry.handle&&!entry.handle.is_null()&&entry.id==ui.input_id()&&!entry.composing()=>{
                    if matches!(ui.input_kind(),"search_text"|"set_hex"|"mark_text"|"edit_mark")||w>>16==0x0200{entry.save(ui)}
                    if w>>16==0x0200{ui.blur_inline()}
                }
                WM_ACTIVATEAPP if w==0=>{
                    cursors.reset();
                    if !entry.handle.is_null()&&!entry.composing(){entry.save(ui);ui.blur_inline()}
                    ui.deactivate_controls();ui.retire_presets(false);
                }
                WM_ACTIVATEAPP if ui.library_visible()&&!ui.busy&&!smoke=>ui.home_list(),
                WM_SIZE|WM_DPICHANGED|0x8005=>{if unsafe{IsIconic(hwnd)}==0{size=update(ui)}}
                WM_SETFOCUS|WM_KILLFOCUS if access::listening()=>ui.dirty=true,
                access::SET_RANGE=>access::set_range(ui,w,entry.handle.is_null()&&unsafe{GetFocus()}==hwnd,l),
                access::FOCUS=>access::focus(ui,w,entry.handle.is_null()&&unsafe{GetFocus()}==hwnd,l),
                WM_DISPLAYCHANGE=>{motion.invalidate();ui.clear_area_guide();ui.force_reset=true;}
                WM_CLOSE=>ui.close_request(),
                WM_MBUTTONDOWN=>{
                    if ui.middle_down(x,y)&&!smoke{unsafe{SetCapture(hwnd);}}
                }
                WM_MBUTTONUP if ui.drag()=="pan"=>{
                    ui.up(x,y);
                    if !smoke{release_pointer(hwnd)}
                }
                WM_LBUTTONDOWN|WM_RBUTTONDOWN|WM_LBUTTONDBLCLK if ui.drag()!="pan"=>{
                    // End the native edit's composition before an outside press
                    // reads or commits its value.
                    if entry.composing(){unsafe{SetFocus(hwnd);}}
                    entry.save(ui);
                    if !smoke{unsafe{SetCapture(hwnd);}}
                    ui.mouse_modifiers(w);
                    ui.down(x,y,msg==WM_LBUTTONDBLCLK,msg==WM_RBUTTONDOWN);
                    if ui.drag().starts_with("clip:"){cursors.update(ui,x,y)}
                }
                WM_NCMOUSEMOVE|WM_EXITSIZEMOVE|WM_NCMOUSELEAVE=>ui.grip_feedback(grip::over(hwnd),false),
                windows_sys::Win32::UI::Controls::WM_MOUSELEAVE=>{
                    ui.toolbar_leave_pointer();
                    ui.grip_feedback(grip::over(hwnd),false);
                }
                WM_MOUSEMOVE=>{
                    if BAR.get()||HUD.get(){
                        let mut event=TRACKMOUSEEVENT{cbSize:size_of::<TRACKMOUSEEVENT>() as _,dwFlags:TME_LEAVE,hwndTrack:hwnd,dwHoverTime:0};
                        unsafe{TrackMouseEvent(&mut event);}
                    }
                    ui.mouse_modifiers(w);
                    ui.hover(x,y);
                    cursors.update(ui,x,y)
                }
                WM_RBUTTONUP if matches!(ui.drag(),"stage"|"crop_box")=>{},
                WM_LBUTTONUP|WM_RBUTTONUP if ui.drag()!="pan"=>{
                    let clip=ui.drag().starts_with("clip:");
                    let pick=ui.window_pressed();
                    entry.save(ui);ui.mouse_modifiers(w);
                    // A fast drop can be the first message outside the button.
                    if pick{ui.hover(x,y)}
                    if ui.picking_window(){picker.release(ui,signed(l))}
                    else{ui.up(x,y)}
                    if clip||pick{cursors.update(ui,x,y)}
                    if !smoke&&!ui.window_pressed(){release_pointer(hwnd)}
                }
                WM_MOUSEWHEEL=>{
                    let (sx,sy)=signed(l);let mut pt=POINT{x:sx,y:sy};unsafe{ScreenToClient(hwnd,&mut pt);}
                    ui.wheel((w>>16)as i16 as f32/120.,pt.x as f32/ui.dpi,pt.y as f32/ui.dpi,w&0xffff);
                }
                WM_KEYDOWN|WM_SYSKEYDOWN if (l & (1<<30))==0||ui.command_repeats(w as u32)=>{
                    ui.key(w as u32);
                    if w==VK_ESCAPE as usize{cursors.reset()}
                }
                WM_KEYUP if w==16=>ui.shift_drawing(false),
                WM_CAPTURECHANGED|WM_CANCELMODE=>{ui.abort();cursors.reset()},
                WM_DROPFILES=>if let Some(path)=unsafe{first_drop(w)}{ui.file(path)},
                0x8002 if !smoke&&!HUD.get()&&ui.awaiting_hud()=>{
                    dock.leave(hwnd);
                    let bar = crate::recording::hud::initial(&ui.host.recorder)
                        .and_then(|(source, centered)| recording_bar::Bar::open(hwnd, source, centered));
                    match bar {
                        Ok(bar)=>{
                            recording_bar=Some(bar);
                            ui.begin_hud();
                            size=update(ui);
                            crate::recording::hud_ready(&ui.host.recorder);
                        }
                        Err(e)=>{
                            crate::recording::discard_take(&ui.host.recorder);
                            chrome.transition(hwnd,false);
                            size=update(ui);
                            ui.hud_error(&e)
                        }
                    }
                }
                0x8004=>{
                    drop(recording_bar.take());
                    if !smoke{
                        if w==1 {dock.leave(hwnd);}
                        chrome.transition(hwnd,w==1)
                    }
                    size=update(ui);
                }
                WM_SETTINGCHANGE|WM_THEMECHANGED=>{
                    SYSTEM_LIGHT.set(None);chrome.invalidate();ui.sync_motion();ui.dirty=true
                }
                WM_PAINT=>ui.dirty=true,
                _=>{}
            }
        }
        if ui.exit{break}
        ui.tick_scheduled(motion.due());
        picker.refresh(ui);
        // Completion may enqueue a transition from inside tick(). Restore
        // full bounds before drawing its notice or the first editor frame.
        if !ui.hud()&&let Some(bar)=recording_bar.take(){
            if ui.editing()&&!smoke{chrome.open_recording(bar)}else{drop(bar)}
            size=update(ui);
        }
        if let Some(bar) = &mut recording_bar
            && bar.sync_phase(ui.hud_centered()) {
            size=update(ui);
        }
        if dock.sync(ui){size=update(ui);}
        if !smoke {ui.sync_area_guide(recording_bar.as_ref().map(|bar| &bar.source));}
        LIBRARY.set(ui.library_visible());
        EDITOR.set(ui.editing());
        TITLE.set(ui.title_blocked());
        if smoke{probe.advance(ui,slot.as_ref().unwrap())?;}
        if ui.force_reset{
            ui.force_reset=false;ui.resets+=1;
            // A top-level HWND may own only one DComp target per z-order.
            slot.take();
            let inject=smoke&&!ui.injected_create&&std::env::var_os("MIO_PROBE_REMOVAL").is_some();
            *slot=Some(make_painter(hwnd,&mut fail,inject)?);
            ui.injected_create|=inject&&fail>0;
            video=None;ui.dirty=true;
        }
        let layer=ui.host.preview.layer.lock().unwrap().clone();
        if video!=layer{video=layer;ui.dirty=true}
        if (ui.dirty||ui.pin_dirty)&&unsafe{IsIconic(hwnd)}==0{
            if ui.dirty{chrome.sync(ui)}
            let chrome_changed=ui.dirty;
            let start=Instant::now();
            if let Err(e)=resize::draw(ui,slot.as_mut().unwrap(),size,video.clone(),false){
                fail+=1;if fail>3{return Err(format!("界面设备恢复失败 {e}"))}
                ui.force_reset=true;continue
            }
            fail=0;
            if let Some(bar) = &mut recording_bar {
                if COUNTDOWN.get() {
                    COUNTDOWN_HIT.set(ui.hits.iter().find(|h| h.id=="stop_capture").map(|h|h.r));
                }
                bar.reveal();
            }
            if first{first=false;unsafe{
                ShowWindow(hwnd,if smoke{SW_SHOWNOACTIVATE}else{SW_SHOW});
                if IsWindowVisible(hwnd)==0{ShowWindow(hwnd,SW_SHOWNOACTIVATE);}
            }}
            entry.sync(ui);
            if smoke{probe.rendered(start.elapsed(),ui)}
            else if chrome_changed{motion.after_draw(hwnd,start,ui.motion_pending())}
            last=Instant::now();
        }
        #[cfg(all(test,feature="capture-check"))]
        crate::recording::joint::advance(ui);
        let visible=unsafe{IsIconic(hwnd)==0 && IsWindowVisible(hwnd)!=0};
        let ms=if smoke{5}else if ui.picking_window(){16}else if ui.hud()||!ui.editing(){ui.home_wait()}
            else if ui.gesture_pending()&&visible{12}
            else if ui.playing(){80}
            else if last.elapsed().as_millis()>2000{220}else{120};
        motion.wait(if visible{ui.hint_wait(ms)}else{ms},visible);
    }
    Ok(())
}

#[cfg(test)]
mod recovery_tests{
    use super::retry_painter;
    #[test]
    fn creation_and_first_draw_share_a_bounded_recovery_budget(){
        let mut attempted=Vec::new();
        let mut failures=0;
        let first=retry_painter(&mut failures,|tier|{
            attempted.push(tier);
            if tier==0 {Err("target temporarily unavailable")} else {Ok(tier)}
        });
        assert_eq!(first.unwrap(),1);
        failures+=1; // first composition failed on the recreated device
        let second=retry_painter(&mut failures,|tier|{
            attempted.push(tier);
            if tier==2 {Err("other adapter failed")} else {Ok(tier)}
        });
        assert_eq!(second.unwrap(),3);
        assert_eq!(attempted,[0,1,2,3]);
        let mut failures=1;
        attempted.clear();
        let exhausted=retry_painter(&mut failures,|tier|{
            attempted.push(tier);
            Err::<(),_>("no compositor")
        });
        assert!(exhausted.unwrap_err().contains("no compositor"));
        assert_eq!(attempted,[1,2,3]);
    }
}
