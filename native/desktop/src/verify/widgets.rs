//! Exercise the native child EDIT and pointer capture paths through window
//! messages. Only the isolated smoke profile and the built-in demo are used.
use super::*;
use std::ptr::{null,null_mut};
use windows_sys::Win32::Foundation::HWND;

pub(super) fn edit(ui:&Ui)->Result<HWND,String>{
    if ui.popup()!="input"{return Err("Expected active text entry".into())}
    let h=unsafe{FindWindowExW(ui.hwnd(),null_mut(),windows_sys::w!("EDIT"),null())};
    if h.is_null(){Err("Native EDIT missing".into())}else{Ok(h)}
}
pub(super) fn write(ui:&Ui,value:&str)->Result<(),String>{
    let h=edit(ui)?;
    let text=value.encode_utf16().chain([0]).collect::<Vec<_>>();
    if unsafe{SetWindowTextW(h,text.as_ptr())}==0{return Err("Cannot write test text".into())}
    Ok(())
}
pub(super) fn edit_key(ui:&Ui,key:usize)->Result<(),String>{
    let h=edit(ui)?;
    if unsafe{PostMessageW(h,WM_KEYDOWN,key,0)}==0{return Err("Cannot send EDIT key".into())}
    Ok(())
}
pub(super) fn step(p:&mut Probe,ui:&mut Ui,ms:u64)->Result<bool,String>{
    if ms<165||ui.busy{return Ok(false)}
    let s=ui.proof();
    let check=|ok:bool,what:&str|if ok{Ok(())}else{Err(format!("widget {} {what}: {s}",p.phase))};
    let color=||ui.hits.iter().find(|h|h.id=="hexfield:scene:Color").and_then(|h|h.meta.as_str());
    match p.phase{
        186=>{
            p.serial=ui.rev();
            if controls::reveal(p,ui,ms,"panel:motion","theme")?{return Ok(false)}
        }
        187=>{
            let r=target(ui,"theme")?;p.rect=r;
            post(ui,WM_LBUTTONDOWN,r.0+3.,r.y());
            post(ui,WM_LBUTTONUP,r.right()+3.,r.y());
        }
        188=>{
            check(target(ui,"menu:1").is_ok(),"release within the trigger's five-DIP margin")?;
            // The open menu owns the hit list. Click the anchor captured at press time.
            let r=p.rect;
            post(ui,WM_LBUTTONDOWN,r.x(),r.y());post(ui,WM_LBUTTONUP,r.x(),r.y());
        }
        189=>{
            check(target(ui,"menu:1").is_err()&&s["focus"]=="theme","same trigger must close once")?;
            key(ui,40);key(ui,46);
        }
        190=>{
            check(target(ui,"menu:1").is_ok(),"Del must leave a non-deletable choice open")?;
            key(ui,27);
            let r=target(ui,"menu:1")?;
            p.rect=r;
        }
        191=>{
            let r=target(ui,"theme")?;
            post(ui,WM_LBUTTONDOWN,r.x(),r.y());
            post(ui,WM_MOUSEMOVE,p.rect.x(),p.rect.y());
            post(ui,WM_CAPTURECHANGED,0.,0.);
            post(ui,WM_LBUTTONUP,p.rect.x(),p.rect.y());
        }
        192=>{
            check(ui.popup().is_empty()&&s["right"]=="motion"&&target(ui,"menu:1").is_err()&&ui.rev()==p.serial,"capture loss closes only the menu")?;
            key(ui,27);
        }
        193=>click(ui,"panel:scene")?,
        194=>{
            if ms<350{return Ok(false)}
            check(s["right"]=="scene","scene inspector")?;
            click(ui,"option:scene:Background:solid")?;
        }
        195=>{
            if target(ui,"hexfield:scene:Color").is_err()&&ms<1000{return Ok(false)}
            p.serial=ui.rev();
            click(ui,"hexfield:scene:Color")?;
        }
        196=>{
            let r=target(ui,"hexfield:scene:Color")?;
            let (_,field)=ui.field().ok_or("Inline hex input missing")?;
            check(r.contains(field.x(),field.y()),"hex editor must be inside inspector")?;
            write(ui,"a1b2c3")?;
        }
        197=>{
            check(color()==Some("#A1B2C3")&&ui.rev()==p.serial,"valid hex previews immediately")?;
            write(ui,"#DE")?;edit_key(ui,13)?;
        }
        198=>{
            if ui.rev()==p.serial&&ms<900{return Ok(false)}
            check(ui.popup().is_empty()&&color()==Some("#A1B2C3")&&ui.rev()==p.serial+1,"Enter keeps last valid hex in one edit")?;
            p.serial=ui.rev();
            click(ui,"hexfield:scene:Color")?;
        }
        199=>{write(ui,"#334455")?;edit_key(ui,27)?}
        200=>{
            if p.last==0{check(ui.popup().is_empty()&&color()==Some("#A1B2C3")&&ui.rev()==p.serial,"Esc restores previous color")?}
            if controls::reveal(p,ui,ms,"panel:scene","number:scene:Padding")?{return Ok(false)}
            click(ui,"number:scene:Padding")?
        }
        201=>{
            let r=target(ui,"number:scene:Padding")?;
            let (_,field)=ui.field().ok_or("Inline number missing")?;
            check(r.contains(field.x(),field.y()),"numeric entry must be on readout")?;
            write(ui,"14,5%")?;edit_key(ui,13)?;
        }
        202=>{
            if ui.rev()==p.serial&&ms<900{return Ok(false)}
            check((s["padding"].as_f64().unwrap_or_default()-0.145).abs()<0.0001&&ui.rev()==p.serial+1,"localized percentage committed once")?;
            p.serial=ui.rev();
            click(ui,"number:scene:Padding")?;
        }
        203=>{write(ui,"23%")?;edit_key(ui,27)?}
        204=>{
            if p.last==0{
                check(ui.popup().is_empty()&&s["focus"]=="slide:scene:Padding"&&ui.rev()==p.serial,"Esc restores slider focus")?;
                p.rect=target(ui,"next")?;
                p.frames=s["frame"].as_u64().unwrap_or_default();
                p.last=ms;
                post(ui,WM_LBUTTONDOWN,p.rect.x(),p.rect.y());
                return Ok(false)
            }
            if ms<p.last+710{return Ok(false)}
            check(ui.drag()=="next"&&s["frame"].as_u64().is_some_and(|v|v>=p.frames+3),"long hold repeats frame advance")?;
            post(ui,WM_LBUTTONUP,p.rect.x(),p.rect.y());
        }
        205=>{check(ui.drag().is_empty()&&!ui.playing()&&ui.rev()==p.serial,"release leaves no active stepper")?;click(ui,"home")?}
        206=>{check(ui.popup()=="unsaved","isolated edits should trigger save guard")?;click(ui,"discard")?}
        207=>{if ui.editing(){return Ok(false)}click(ui,"search")?}
        208=>{
            write(ui,"  演示  ")?;
            unsafe{SendMessageW(edit(ui)?,0x00b1,6,6);}
            edit_key(ui,46)?;
        }
        209=>{
            match p.last{
                0=>{
                    check(s["searched"]==true&&ui.popup()=="input"&&target(ui,"search_field").is_ok()
                        &&!ui.hits.iter().any(|h|h.id.starts_with("recent:")),"live search must trim and filter before Enter")?;
                    edit_key(ui,27)?;p.last=1;return Ok(false)
                }
                1=>{
                    if !ui.popup().is_empty()||target(ui,"search").is_err(){return Ok(false)}
                    check(s["searched"]==false&&s["focus"]=="search"&&target(ui,"search_field").is_err(),"Esc collapses search and restores focus")?;
                    ui.proof_open_tour()?;p.last=2;return Ok(false)
                }
                _=>{
                    if !ui.editing()||ui.status()["ready"]!=true{return Ok(false)}
                    check(ui.popup().is_empty()&&!ui.playing()&&ui.drag().is_empty(),"paused editor after widget checks")?;
                }
            }
        }
        _=>return Err("Invalid widget phase".into())
    }
    Ok(true)
}
