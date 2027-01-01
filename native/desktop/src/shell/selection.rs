//! Keep the Win32 EDIT (caret, IME, bidi shaping, hit-testing, undo). Only
//! composite its selection background into the app theme. No screen reads
//! or changes to global Windows colours.
use super::*;
use super::dib::Dib;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON,HIGHCONTRASTW};
use windows_sys::Win32::UI::{Controls::{EM_GETSEL, EM_SETSEL, EM_SETMARGINS},
    Shell::{SetWindowSubclass, DefSubclassProc, RemoveWindowSubclass}};

pub(super) fn attach(hwnd:HWND){
    unsafe{
        SendMessageW(hwnd, EM_SETMARGINS, (EC_LEFTMARGIN|EC_RIGHTMARGIN) as usize,0);
        SetWindowSubclass(hwnd,Some(paint),1,0);
    }
}

fn high_contrast()->bool{
    unsafe{
        let mut value=HIGHCONTRASTW{cbSize:std::mem::size_of::<HIGHCONTRASTW>() as u32,..Default::default()};
        SystemParametersInfoW(SPI_GETHIGHCONTRAST,value.cbSize,std::ptr::from_mut(&mut value).cast(),0)==0||
            value.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

fn selected(hwnd:HWND)->bool{
    unsafe{
        if GetFocus()!=hwnd{return false}
        let (mut a,mut b)=(0u32,0u32);
        SendMessageW(hwnd,EM_GETSEL,std::ptr::from_mut(&mut a)as usize,std::ptr::from_mut(&mut b)as isize);
        a!=b
    }
}

unsafe extern "system" fn paint(hwnd:HWND,msg:u32,w:usize,l:isize,id:usize,_:usize)->isize{
    unsafe{
        if msg==WM_SETCURSOR && l as u16==HTCLIENT as u16 {
            SetCursor(LoadCursorW(null_mut(),IDC_IBEAM));
            return 1
        }
        if matches!(msg,WM_IME_STARTCOMPOSITION|WM_IME_ENDCOMPOSITION|WM_IME_NOTIFY|
            WM_IME_SETCONTEXT|WM_IME_COMPOSITION|WM_INPUTLANGCHANGE|WM_KILLFOCUS|WM_NCDESTROY){
            edit::ime_event(hwnd,msg,w,l);
        }
        if msg==WM_NCDESTROY{RemoveWindowSubclass(hwnd,Some(paint),id);}
        if matches!(msg,WM_PAINT|WM_PRINTCLIENT)&&selected(hwnd)&&!high_contrast()
            &&let Some(mut dib)=Dib::for_client(hwnd){
            // WM_PRINTCLIENT asks the original EDIT to paint to our own DIB.
            // Do this before BeginPaint so a failure can use the system painter.
            // EDIT may leave the space below the last full line untouched.
            dib.pixels().fill(crate::ui::Theme::new(LIGHT_FIELD.get()).field);
            let flags=PRF_CLIENT|PRF_ERASEBKGND;
            DefSubclassProc(hwnd,WM_PRINTCLIENT,dib.dc as usize,flags as isize);
            let old=GetSysColor(COLOR_HIGHLIGHT).swap_bytes()>>8;
            let accent=crate::ui::accent(LIGHT_FIELD.get());
            for pixel in dib.pixels(){
                if *pixel&0xffffff==old{*pixel=accent}
            }
            let mut ps=PAINTSTRUCT::default();
            let begin=msg==WM_PAINT&&w==0;
            let target=if begin{BeginPaint(hwnd,&mut ps)}else{w as HDC};
            if !target.is_null(){BitBlt(target,0,0,dib.width,dib.height,dib.dc,0,0,SRCCOPY);}
            if begin{EndPaint(hwnd,&ps);}
            return 0
        }
        let value=DefSubclassProc(hwnd,msg,w,l);
        if (matches!(msg,EM_SETSEL|WM_LBUTTONDOWN|WM_LBUTTONDBLCLK|WM_KEYDOWN|WM_SETFOCUS)||
            (msg==WM_MOUSEMOVE&&w&1!=0))&&selected(hwnd){
            InvalidateRect(hwnd,std::ptr::null(),0);
        }
        value
    }
}

#[cfg(test)]
pub(super) fn count(hwnd:HWND, rgb:u32)->usize{
    let mut surface=Dib::for_client(hwnd).unwrap();
    unsafe{SendMessageW(hwnd,WM_PRINTCLIENT,surface.dc as usize,(PRF_CLIENT|PRF_ERASEBKGND)as isize);}
    surface.pixels().iter().filter(|&&v| v&0xffffff==rgb).count()
}
