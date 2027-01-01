//! An isolated, input-driven walk through the editor. Only existing test
//! controls receive window messages. No recording, download or external link.
use super::*;
pub(super) fn switch_tracks(ui:&Ui,compact:bool)->Result<(),String>{
    track_menu_item(ui,usize::from(compact))
}
pub(super) fn reveal_marks(probe:&mut Probe,ui:&Ui,ms:u64)->Result<bool,String>{
    // A posted click takes effect on a later frame. Never toggle the drawer twice.
    if probe.last==0{
        if target(ui,"rail_tool:loupe").is_ok(){return Ok(false)}
        click(ui,"rail_marks")?;
        probe.last=ms;
    }
    Ok(ms<probe.last+300||target(ui,"rail_tool:loupe").is_err())
}
fn track_menu_item(ui:&Ui,index:usize)->Result<(),String>{
    if target(ui,"mini").is_ok(){
        click(ui,"mini")?;
    }else{
        let r=target(ui,"fit")?;
        post(ui,WM_RBUTTONDOWN,r.x(),r.y());post(ui,WM_RBUTTONUP,r.x(),r.y());
    }
    // Home avoids depending on the selected view or optional audio row.
    key(ui,36);
    for _ in 0..index{key(ui,40);}
    key(ui,13);
    Ok(())
}
fn tap(ui:&Ui,id:&str,u:f32)->Result<(),String>{
    let r=target(ui,id)?;
    let x=r.0+r.2*u;
    post(ui,WM_LBUTTONDOWN,x,r.y());post(ui,WM_LBUTTONUP,x,r.y());Ok(())
}
fn drag(ui:&Ui,id:&str,from:(f32,f32),to:(f32,f32))->Result<(),String>{
    let r=target(ui,id)?;
    for(m,u,v)in [(WM_LBUTTONDOWN,from.0,from.1),(WM_MOUSEMOVE,to.0,to.1),(WM_LBUTTONUP,to.0,to.1)]{post(ui,m,r.0+r.2*u,r.1+r.3*v)}
    Ok(())
}
pub(super) fn enter(ui:&Ui,value:&str)->Result<(),String>{
    use std::ptr::null_mut;
    if ui.popup()!="input"{return Err("Input dialog absent".into())}
    unsafe{
        let h=FindWindowExW(ui.hwnd(),null_mut(),windows_sys::w!("EDIT"),std::ptr::null());
        if h.is_null(){return Err("No input control".into())}
        let input:Vec<u16>=value.encode_utf16().chain([0]).collect();
        if SetWindowTextW(h,input.as_ptr())==0{return Err("Cannot input text".into())}
        if ui.input_kind()=="frame_entry"{
            if PostMessageW(h,WM_KEYDOWN,13,0)==0{return Err("Cannot commit frame entry".into())}
            return Ok(())
        }
    }
    click(ui,"ok")
}
pub(super) fn reveal(probe:&mut Probe,ui:&Ui,ms:u64,tab:&str,id:&str)->Result<bool,String>{
    // A numeric gesture uses both the readout and the scale below it.
    // A sliver at the inspector's lower edge cannot host the native EDIT.
    let visible=match id{
        "number:scene:Padding"=>target(ui,id).is_ok_and(|r|r.3>=20.)
            &&target(ui,"slide:scene:Padding").is_ok_and(|r|r.3>=18.),
        "keys_dialog"=>target(ui,id).is_ok_and(|r|r.3>=20.),
        _=>target(ui,id).is_ok_and(|r|r.3>=10.),
    };
    if visible{return Ok(false)}
    if ms>=2100{return Err(format!("phase {} cannot reveal {id} in {tab}",probe.phase))}
    if probe.last==0||ms>=probe.last+100{
        probe.last=ms;
        let r=target(ui,&tab.replacen("panel:","panel_close:",1)).or_else(|_|target(ui,tab))?;
        let mut point=windows_sys::Win32::Foundation::POINT{x:(r.x()*ui.dpi)as i32,y:((r.y()+54.)*ui.dpi)as i32};
        unsafe{
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(ui.hwnd(),&mut point);
            PostMessageW(ui.hwnd(),WM_MOUSEWHEEL,(-120i16 as u16 as usize)<<16,((point.y as isize)<<16)|(point.x as isize&65535));
        }
    }
    Ok(true)
}
pub fn step(probe:&mut Probe,ui:&mut Ui,ms:u64)->Result<bool,String>{
    if ms<260||ui.busy{return Ok(false)}
    let p=probe.phase;
    let state=ui.proof();
    let check=|condition:bool,what:&str|if condition{Ok(())}else{Err(format!("step {p}: {what}, controls {state}"))};
    let newer=|last:u64|check(ui.rev()>last,"edit did not commit");
    // At the minimum window height the padding readout can be below the
    // inspector fold. Scroll the real control into view before dragging it.
    if p==37&&reveal(probe,ui,ms,"panel:scene","slide:scene:Padding")?{return Ok(false)}
    match p{
        28=>{check(ui.light()&&ui.popup().is_empty(),"theme")?;click(ui,"panel:caption")?}
        29=>click(ui,"panel:scene")?,
        30=>{probe.serial=ui.rev();click(ui,"option:scene:Background:solid")?}
        31=>{newer(probe.serial)?;check(state["background"]=="solid","solid background")?;probe.serial=ui.rev();click(ui,"color:scene:Color")?}
        32=>{check(ui.popup()=="color","HSV")?;drag(ui,"hue",(0.3,0.5),(0.72,0.5))?}
        33=>drag(ui,"sat",(0.1,0.8),(0.79,0.38))?,
        34=>click(ui,"ok")?,
        35=>{newer(probe.serial)?;probe.serial=ui.rev();click(ui,"undo")?}
        36=>{newer(probe.serial)?;probe.serial=ui.rev();click(ui,"redo")?}
        37=>{newer(probe.serial)?;probe.serial=ui.rev();drag(ui,"slide:scene:Padding",(0.3,0.5),(0.57,0.5))?}
        38=>{newer(probe.serial)?;check(state["padding"].as_f64().is_some_and(|v|v>0.13&&v<0.20),"padding")?;click(ui,"panel:cursor")?}
        39=>click(ui,"panel:library")?,
        40=>{
            if probe.last==0{
                check(ui.popup()=="cursor_library" && state["right"]=="cursor","cursor library dialog")?;
                if state["roles"]!=10 && ms<2800{return Ok(false)}
                check(state["roles"]==10 && target(ui,"panel:input").is_err(),"cursor library")?;
                click(ui,"ok")?;
                probe.last=ms;
                return Ok(false)
            }
            if ms<probe.last+80{return Ok(false)}
            check(ui.popup().is_empty() && state["right"]=="cursor","cursor library close")?;
            click(ui,"panel:input")?
        }
        41=>{check(state["right"]=="input","keys")?;click(ui,"panel:inset")?}
        42=>{check(state["right"]=="inset","webcam")?;click(ui,"panel:mix")?}
        43=>{check(state["right"]=="mix","mix")?;click(ui,"panel:motion")?}
        44=>{check(state["curve"]==257,"spring trace")?;click(ui,"panel:presets")?}
        45=>{check(state["presets"]!=0,"preset rows")?;click(ui,"preset_save")?}
        46=>{check(ui.popup()=="input","preset name")?;enter(ui,"Rust UI 测试")?}
        47=>{check(state["right"]=="motion"&&ui.popup().is_empty(),"save closes preset popup")?;click(ui,"panel:speech")?}
        48=>{
            check(state["left"]=="speech","speech inspector")?;
            if ms<340||reveal(probe,ui,ms,"panel:speech","pause_options")?{return Ok(false)}
            click(ui,"pause_options")?;
        }
        49=>tap(ui,"slide:pause:minimum",0.31)?,
        50=>click(ui,"ok")?,
        51=>{check(state["pause"].as_f64().is_some_and(|m|m>0.8&&m<1.3),"pause minimum")?;click(ui,"panel:caption")?}
        52=>{
            check(state["left"]=="caption"&&target(ui,"speech_set:language:auto").is_ok(),"inline speech controls")?;
            click(ui,"speech_model")?
        }
        53=>{
            check(ui.popup().is_empty()&&target(ui,"menu:2").is_ok(),"speech model choices")?;
            key(ui,27)
        }
        54=>{probe.serial=ui.rev();click(ui,"add_caption")?}
        55=>enter(ui,"轻松剪辑\r\nRecorduo")?,
        56=>{newer(probe.serial)?;check(state["caption"]==true,"multiline caption")?;click(ui,"undo")?}
        57=>{check(state["caption"]==false,"undo caption")?;key(ui,27);}
        58=>{probe.serial=ui.rev();click(ui,"split")?}
        59=>{newer(probe.serial)?;check(state["clips"]==5,"split")?;click(ui,"undo")?}
        60=>{check(state["clips"]==4,"undo split")?;click(ui,"in")?}
        61=>{check(state["zoom"].as_f64().unwrap_or_default()>1.,"timeline zoom")?;click(ui,"fit")?}
        62=>{
            check(state["zoom"]==1.,"fit")?;
            check(["snap","duplicate","delete"].iter().all(|id|target(ui,id).is_err()),"compact timeline tools")?;
            track_menu_item(ui,2)?;
        }
        63=>{check(state["noSnap"]==true,"snap")?;switch_tracks(ui,true)?}
        64=>{check(state["mini"]==true,"compact")?;click(ui,"export")?}
        65=>click(ui,"out_set:shortEdge:1440")?,
        66=>{check(state["shortEdge"]==1440,"MP4 resolution")?;click(ui,"out_set:format:gif")?}
        67=>{check(target(ui,"out_set:quality:standard").is_err()&&target(ui,"export:hardware").is_err(),"GIF hides MP4 fields")?;check(state["format"]=="gif"&&state["shortEdge"]==480&&state["fps"]==15,"GIF defaults")?;key(ui,27)}
        68=>if state["right"]!="motion"{click(ui,"panel:motion")?},
        69=>{
            if ms<320||reveal(probe,ui,ms,"panel:motion","keys_dialog")?{return Ok(false)}
            click(ui,"keys_dialog")?
        }
        70=>click(ui,"bind:play")?,
        71=>{
            // Reserved keys may neither move keyboard focus nor close the binding editor.
            if probe.last==0{
                for v in [9,93,20,229]{key(ui,v)}
                probe.last=ms;return Ok(false)
            }
            if ms<probe.last+120{return Ok(false)}
            check(ui.listening_for_shortcut()&&ui.popup()=="keys","reserved keys consumed")?;
            key(ui,117)
        }
        72=>click(ui,"ok")?,
        73=>{check(state["playKey"]=="F6","custom shortcut")?;key(ui,117);}
        74=>{if !ui.playing()&&ms<1400{return Ok(false)}check(ui.playing(),"shortcut playback")?;key(ui,117)}
        75=>{check(!ui.playing(),"shortcut pause")?;click(ui,"home")?}
        76=>{check(ui.popup()=="unsaved","unsaved prompt")?;click(ui,"cancel")?}
        77=>{check(ui.popup().is_empty()&&ui.editing(),"stay")?;click(ui,"home")?}
        78=>click(ui,"discard")?,
        79=>{check(!ui.editing(),"return home")?;click(ui,"countdown")?}
        80=>click(ui,"menu:2")?,
        81=>{check(state["countdown"]==5,"countdown")?;click(ui,"keys")?}
        82=>{check(state["keys"]==true,"capture preference")?;click(ui,"search")?}
        83=>enter(ui,"演示")?,
        84=>{check(state["searched"]==true,"project search")?;click(ui,"feedback")?}
        85=>{
            check(ui.popup()=="feedback","feedback")?;
            for (id,_,_) in crate::feedback::CONTACTS{
                target(ui,&format!("link:{id}"))?;target(ui,&format!("copy_contact:{id}"))?;
            }
            key(ui,27)
        }
        86=>{check(ui.popup().is_empty()&&target(ui,"link:mail").is_err(),"leave feedback")?;ui.proof_hud("countdown")}
        87=>{check(target(ui,"pause_capture").is_err()&&target(ui,"stop_capture").is_ok(),"countdown")?;ui.proof_hud("recording")}
        88=>{check(target(ui,"pause_capture").is_ok(),"recording controls")?;click(ui,"discard_capture")?}
        89=>{check(ui.popup()=="confirm","discard guard")?;click(ui,"cancel")?}
        90=>{check(ui.popup().is_empty(),"continue recording")?;ui.proof_hud("paused")}
        91=>{check(target(ui,"pause_capture").is_ok(),"resume available")?;ui.proof_hud("finalizing")}
        92=>{check(target(ui,"stop_capture").is_err()&&target(ui,"discard_capture").is_err(),"no destructive action during save")?;ui.proof_hud("")}
        93=>click(ui,"search_clear")?,
        94=>{check(state["searched"]==false&&target(ui,"search_clear").is_err(),"clear search")?;ui.proof_open_tour()?}
        95=>{
            if (ui.status()["ready"]!=true||target(ui,"clip:0:0").is_err())&&ms<4000{return Ok(false)}
            tap(ui,"clip:0:0",0.48)?
        }
        96=>{
            check(state["right"]=="video","open clip settings")?;
            probe.serial=ui.rev();
            click(ui,if state["firstSpeed"]==1.0{"rate:0:2"}else{"rate:0:0"})?
        }
        97=>{check(state["firstSpeed"]==1.0,"speed applied")?;newer(probe.serial)?;probe.serial=ui.rev();click(ui,"undo")?}
        98=>{newer(probe.serial)?;check(state["clips"]==4&&state["firstSpeed"]==1.5,"speed undo")?;
            check(state["right"]=="inset"&&state["selectedLane"].is_null(),"undo returns to previous inspector")?}
        103=>click(ui,"panel:mark")?,
        104=>{
            if reveal_marks(probe,ui,ms)?{return Ok(false)}
            click(ui,"rail_tool:rect")?;
        }
        105=>{probe.serial=ui.rev();drag(ui,"stage",(0.30,0.31),(0.50,0.49))?}
        106=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            check(ui.rev()==probe.serial+1,"rectangle committed once")?;
            probe.serial=ui.rev();
            key(ui,27);
            click(ui,"panel_close:mark")?;
        }
        107|110=>{
            if ms<460||ui.status()["ready"]!=true{return Ok(false)}
            check(state["right"]==""&&ui.rev()==probe.serial,"collapsed inspector before first grab")?;
            let r=target(ui,"stage")?;
            probe.rect=r;
            post(ui,WM_LBUTTONDOWN,r.0+r.2*0.4,r.1+r.3*0.4);
            post(ui,WM_MOUSEMOVE,r.0+r.2*0.46,r.1+r.3*0.48);
        }
        108|111=>{
            let r=probe.rect;
            check(ui.drag()=="stage"&&r==target(ui,"stage")?,"stage moved under captured pointer")?;
            check(ui.rev()==probe.serial,"draft escaped into history")?;
            if p==108{key(ui,27)}
            post(ui,WM_LBUTTONUP,r.0+r.2*0.54,r.1+r.3*0.47);
        }
        109=>check(ui.drag().is_empty()&&ui.rev()==probe.serial&&state["right"]=="","Esc restores selection and layout")?,
        112=>{
            if ui.status()["ready"]!=true||ms<440{return Ok(false)}
            check(ui.rev()==probe.serial+1&&state["right"]=="mark","release commits once and reveals inspector")?;
            let [x,y]=ui.proof_mark_center().ok_or("selected mark not projected")?;
            check((x-0.54).abs()<0.012&&(y-0.47).abs()<0.012,"first grab lost its anchor")?;
            probe.serial=ui.rev();
            click(ui,"crop")?;
        }
        113=>{
            if target(ui,"crop_box").is_err(){return Ok(false)}
            click(ui,"crop_reset")?;
        }
        114=>{
            let r=target(ui,"crop_box")?;
            post(ui,WM_LBUTTONDOWN,r.0+10.,r.1+10.);
            post(ui,WM_MOUSEMOVE,r.0+r.2*0.25,r.1+r.3*0.21);
        }
        115=>{
            let r=target(ui,"crop_box")?;
            check(ui.drag()=="crop_box"&&ui.proof_crop()[0]>0.2,"crop draft did not move")?;
            key(ui,27);
            post(ui,WM_LBUTTONUP,r.x(),r.y());
        }
        116=>{
            check(ui.popup()=="crop"&&ui.proof_crop()==[0.,0.,1.,1.]&&ui.rev()==probe.serial,"Esc did not undo crop draft")?;
            key(ui,27);
        }
        _=>return Err("invalid control step".into())
    }
    Ok(true)
}
