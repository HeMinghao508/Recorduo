//! HWND state stays local to the message thread. The editor can be reopened
//! repeatedly or entered through the recording HUD without losing home bounds.
use super::*;
use windows::Win32::{Foundation::HWND as Window, Graphics::Dwm::*};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use std::path::Path;

#[derive(Default)]
pub(super) struct Frame {
    home:Option<WINDOWPLACEMENT>,
    theme:Option<bool>,
    caption:Option<String>,
    hud:bool,
    compact:bool,
}
pub(super) fn initial(work: RECT,d:f32)->RECT{
    let width=((912.*d).round()as i32).min(work.right-work.left);
    let height=((520.*d).round()as i32).min(work.bottom-work.top);
    let left=work.left+(work.right-work.left-width)/2;
    let top=work.top+(work.bottom-work.top-height)/2;
    RECT{left,top,right:left+width,bottom:top+height}
}

pub(crate) fn project_name(file:&str)->String{
    let mut local=Default::default();
    unsafe{GetLocalTime(&mut local)};
    mio_core::preferences::project_title(Path::new(file),local.wYear)
}

pub(super) fn appearance(hwnd:HWND,light:bool,hud:bool)->[windows::core::Result<()>;2]{
    let set=|attribute,value:i32|unsafe{
        DwmSetWindowAttribute(Window(hwnd),attribute,std::ptr::from_ref(&value).cast(),std::mem::size_of::<i32>()as u32)
    };
    [set(DWMWA_USE_IMMERSIVE_DARK_MODE,i32::from(!light)),
     set(DWMWA_WINDOW_CORNER_PREFERENCE,if hud{DWMWCP_DONOTROUND.0}else{DWMWCP_ROUND.0})]
}

impl Frame {
    pub(super) fn invalidate(&mut self){self.theme=None}
    pub(super) fn sync(&mut self,ui:&Ui){
        let (hwnd,light,hud)=(ui.hwnd(),ui.light(),ui.hud());
        let compact=ui.compact_home();
        if self.theme!=Some(light)||self.hud!=hud||self.compact!=compact{
            if self.compact!=compact || self.hud!=hud {
                // Win11 applies a system border to the entire HWND even
                // when its visible region is made up of disjoint islands.
                let color:u32=if compact||hud{0xffff_fffe}else{0xffff_ffff};
                unsafe {
                    let _=DwmSetWindowAttribute(Window(hwnd),DWMWA_BORDER_COLOR,
                        std::ptr::from_ref(&color).cast(),size_of::<u32>() as u32);
                }
                self.compact=compact;
            }
            for result in appearance(hwnd,light,hud||compact){
                if let Err(e)=result{
                    crate::launch::log(&ui.host.profile(),&format!("Window appearance HRESULT {:#x}",e.code().0))
                }
            }
            self.theme=Some(light);
        }
        let title=ui.document_file();
        if self.hud!=hud || self.caption.as_deref()!=Some(title){
            let label=if hud{"Recorduo • REC".to_owned()}else if title.is_empty(){"Recorduo".to_owned()}else{
                format!("{} • Recorduo",project_name(title))
            };
            if unsafe{SetWindowTextW(hwnd,wide(&label).as_ptr())}!=0{
                self.caption=Some(title.to_owned());
            }
        }
        self.hud=hud;
    }
    pub(super) fn open_recording(&mut self,bar:recording_bar::Bar){
        // Preserve the pre-recording placement before the queued editor
        // notification arrives. Its normal IsZoomed guard handles this case.
        EDITOR.set(true);
        self.home.get_or_insert(bar.into_editor());
    }
    pub(super) fn transition(&mut self,hwnd:HWND,editing:bool){
        unsafe{
            EDITOR.set(editing);
            if editing{
                if self.home.is_none(){
                    let mut p=WINDOWPLACEMENT{length:std::mem::size_of::<WINDOWPLACEMENT>()as _,..Default::default()};
                    if GetWindowPlacement(hwnd,&mut p)!=0{
                        // Never return to a minimized window after closing the editor.
                        if p.showCmd!=SW_SHOWMAXIMIZED as u32{p.showCmd=SW_SHOWNORMAL as u32;}
                        self.home=Some(p);
                    }
                }
                if IsZoomed(hwnd)==0{ShowWindow(hwnd,SW_MAXIMIZE);}
            }else if let Some(previous)=self.home.take(){
                if SetWindowPlacement(hwnd,&previous)==0{ShowWindow(hwnd,SW_RESTORE);}
            }else if IsIconic(hwnd)!=0||IsWindowVisible(hwnd)==0{
                ShowWindow(hwnd,SW_RESTORE);
            }
        }
    }
}
