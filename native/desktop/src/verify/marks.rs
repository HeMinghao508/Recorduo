//! All nine tools run through their actual menu, inspector and stage hit boxes.
//! Every inserted layer is undone before advancing to the next tool.
use super::*;
const TOOLS:[&str;9]=["text","arrow","line","rect","ellipse","dashed","blur","spotlight","loupe"];

fn draw(ui:&Ui,r:R,shift:bool,release:bool){
    let (x,y)=(r.0+0.63*r.2,r.1+0.49*r.3);
    post(ui,WM_LBUTTONDOWN,r.0+0.42*r.2,r.1+0.28*r.3);
    post(ui,WM_MOUSEMOVE,x,y);
    if shift{key(ui,16)}
    if release{
        let point=(((y*ui.dpi).round()as isize)<<16)|((x*ui.dpi).round()as isize&65535);
        unsafe{PostMessageW(ui.hwnd(),WM_LBUTTONUP,if shift{4}else{0},point);}
        if shift{unsafe{PostMessageW(ui.hwnd(),WM_KEYUP,16,0);}}
    }
}
pub(super) fn step(p:&mut Probe,ui:&mut Ui,ms:u64)->Result<bool,String>{
    if ui.busy||ms<100{return Ok(false)}
    let s=ui.proof();
    let check=|ok:bool,what:&str|if ok{Ok(())}else{Err(format!("annotation {} {what}: {s}",p.phase))};
    match p.phase{
        210=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            p.serial=ui.rev();p.frames=s["layerCount"].as_u64().ok_or("No layer count")?;
            let r=target(ui,"stage")?;
            post(ui,WM_RBUTTONDOWN,r.x(),r.y());
            post(ui,WM_RBUTTONUP,r.x(),r.y());
        }
        211=>{
            check(!ui.playing()&&s["markTools"]==json!(TOOLS),"preview menu order")?;
            click(ui,"menu:0")?;
        }
        212=>{
            if ms<320{return Ok(false)}
            check(s["tool"]==""&&s["right"]=="mark"&&ui.input_kind()=="mark_text"&&ui.field().is_some(),"direct text entry without a stage click")?;
        }
        213=>{
            let r=target(ui,"edit_text")?;
            let (_,field)=ui.field().ok_or("Missing inline annotation editor")?;
            check(ui.popup()=="input"&&ui.input_kind()=="mark_text"&&r.contains(field.x(),field.y())&&r.3>=60.&&r.3<=152.,"text box position")?;
            unsafe{
                let h=FindWindowExW(ui.hwnd(),std::ptr::null_mut(),windows_sys::w!("EDIT"),std::ptr::null());
                if h.is_null(){return Err("Text annotation EDIT missing".into())}
                check(windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus()==h,"text receives focus without a second click")?;
                check(GetWindowLongW(h,GWL_STYLE) as u32&WS_VSCROLL==0,"annotation editor must not show the system scrollbar")?;
                let mut start=0u32;let mut end=0u32;
                SendMessageW(h,0x00b0,(&mut start as *mut u32)as usize,(&mut end as *mut u32)as isize);
                check(start==0&&end>0&&end==GetWindowTextLengthW(h)as u32,"placeholder selected")?;
                SendMessageW(h,WM_CHAR,'M' as usize,1);
                check(GetWindowTextLengthW(h)==1,"first character replaces the placeholder")?;
                SendMessageW(h,windows_sys::Win32::UI::Controls::EM_REPLACESEL,1,windows_sys::w!("ioStudio\r\n多行文字") as isize);
            }
        }
        214=>{
            if s["fieldPreview"]!=true&&ms<1000{return Ok(false)}
            check(s["fieldPreview"]==true&&ui.rev()==p.serial&&s["layerCount"]==p.frames,"text draft escaped into history")?;
            click(ui,"ok")?;
        }
        215=>{
            if ui.rev()==p.serial||target(ui,"undo").is_err()&&ms<1000{return Ok(false)}
            check(ui.rev()==p.serial+1&&s["layerCount"]==p.frames+1&&s["markKind"]=="text"&&s["textLines"]==2,"single multiline insertion")?;
            click(ui,"undo")?;
        }
        216=>{
            if ui.rev()<p.serial+2{return Ok(false)}
            check(ui.rev()==p.serial+2&&s["layerCount"]==p.frames,"one undo removes new text")?;
            if s["right"]!="mark"{click(ui,"panel:mark")?}
        }
        217=>{
            if target(ui,"tool:ellipse").is_err()||controls::reveal_marks(p,ui,ms)?{return Ok(false)}
            for tool in TOOLS{
                target(ui,&format!("tool:{tool}"))?;
                if tool!="dashed"{target(ui,&format!("rail_tool:{tool}"))?;}
            }
            p.serial=ui.rev();
            click(ui,"rail_tool:ellipse")?;
        }
        218=>{
            check(s["tool"]=="ellipse","ellipse armed")?;
            draw(ui,target(ui,"stage")?,true,false);
        }
        219=>{
            check(ui.drag()=="stage"&&ui.rev()==p.serial,"constrained draft should not be committed")?;
            post(ui,WM_CAPTURECHANGED,0.,0.);
            post(ui,WM_LBUTTONUP,0.,0.);
            unsafe{PostMessageW(ui.hwnd(),WM_KEYUP,16,0);}
        }
        220=>{
            if p.last==0{check(ui.drag().is_empty()&&s["tool"]==""&&ui.rev()==p.serial,"capture loss cancels draft")?}
            let tool=TOOLS[1+(p.last/4)as usize];
            match p.last%4{
                0=>{
                    let id=format!("tool:{tool}");
                    if target(ui,&id).is_err(){return Ok(false)}
                    p.serial=ui.rev();click(ui,&id)?;
                    p.last+=if matches!(tool,"spotlight"|"loupe"){2}else{1};
                }
                1=>{
                    if s["tool"]!=tool{return Ok(false)}
                    draw(ui,target(ui,"stage")?,matches!(tool,"rect"|"ellipse"|"dashed"|"blur"),true);
                    p.last+=1;
                }
                2=>{
                    if ui.rev()==p.serial{return Ok(false)}
                    check(ui.rev()==p.serial+1&&s["markKind"]==tool&&s["layerCount"]==p.frames+1&&s["tool"]=="","each mark commits once")?;
                    // Probe::advance precedes the draw. The revision can already
                    // have changed while the previous frame still has Undo disabled.
                    if target(ui,"undo").is_err()&&ms<11_000{return Ok(false)}
                    if tool=="blur"{
                        // The inspector hit list also arrives a frame after the inserted layer.
                        if target(ui,"slide:mark:BlurStrength").is_err()&&ms<11_000{return Ok(false)}
                        target(ui,"slide:mark:CornerRadius")?;
                        target(ui,"slide:mark:BlurStrength")?;
                        check(["Width","Height","ShadowSoftness","ShadowDistance"].iter()
                            .all(|k|target(ui,&format!("slide:mark:{k}")).is_err()),"blur inspector shows redundant sliders")?;
                    }
                    if matches!(tool,"rect"|"ellipse"|"dashed"|"blur"|"loupe"){
                        let a=s["markWidth"].as_f64().ok_or("No width")?;
                        let b=s["markHeight"].as_f64().ok_or("No height")?;
                        check(a>0.&&(a-b).abs()<0.0001,"physical aspect of constrained mark")?;
                    }
                    click(ui,"undo")?;p.last+=1;
                }
                _=>{
                    if ui.rev()<p.serial+2{return Ok(false)}
                    check(ui.rev()==p.serial+2&&s["layerCount"]==p.frames,"per-tool undo must restore baseline")?;
                    p.last+=1;
                }
            }
            if p.last<32{return Ok(false)}
        }
        221=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            check(s["clips"]==4&&s["layerCount"]==p.frames&&!ui.playing()&&ui.popup().is_empty()&&s["tool"]==""&&ui.drag().is_empty(),"paused scene restored")?;
        }
        _=>return Err("Invalid mark phase".into())
    }
    Ok(true)
}
