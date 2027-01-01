//! Extra window-message assertions for row edits, panning and monitor settings.
use super::*;
pub(super) fn step(p:&mut Probe,ui:&mut Ui,ms:u64)->Result<bool,String>{
    if ui.busy||ms<180{return Ok(false)}
    let state=ui.proof();
    let check=|ok:bool,what:&str|if ok{Ok(())}else{Err(format!("workspace {} {what}: {state}",p.phase))};
    let value=|name:&str|state[name].as_f64().unwrap_or(-1.);
    let drag=|r:R,dy:f32,finish:bool|{
        post(ui,WM_LBUTTONDOWN,r.x(),r.y());
        post(ui,WM_MOUSEMOVE,r.x(),r.y()+dy);
        if finish{post(ui,WM_LBUTTONUP,r.x(),r.y()+dy)}
    };
    match p.phase{
        117=>{
            check(ui.popup().is_empty()&&ui.rev()==p.serial,"cancel crop")?;
            check(value("videoHeight")==65.,"thumbnail default")?;
            drag(target(ui,"row_size:0:0")?,17.,true);
        }
        118=>{check(value("videoHeight")==82.,"resize video")?;controls::switch_tracks(ui,true)?;}
        119=>{check(value("videoHeight")==34.,"compact default")?;drag(target(ui,"row_size:compact")?,14.,false);}
        120=>{check(value("videoHeight")==48.,"compact draft")?;key(ui,27);}
        121=>{check(value("videoHeight")==34.,"Esc row height")?;controls::switch_tracks(ui,false)?;}
        122=>{
            check(value("videoHeight")==82.,"independent heights")?;
            let r=target(ui,"row_size:0:0")?;post(ui,WM_LBUTTONDBLCLK,r.x(),r.y());post(ui,WM_LBUTTONUP,r.x(),r.y());
        }
        123=>{check(value("videoHeight")==65.,"reset video")?;click(ui,"in")?;}
        124=>{
            check(value("zoom")>1.,"zoom")?;
            let r=target(ui,"t_scroll")?;
            post(ui,WM_LBUTTONDOWN,r.right()-5.,r.y());post(ui,WM_LBUTTONUP,r.right()-5.,r.y());
        }
        125=>{
            check(value("scroll")>0.,"scroll track click")?;
            p.requested=value("scroll");
            let r=target(ui,"scrub")?;
            post(ui,WM_MBUTTONDOWN,r.x(),r.y());
            post(ui,WM_MOUSEMOVE,r.x()+45.,r.y()-33.);
            post(ui,WM_MBUTTONUP,r.x()+45.,r.y()-33.);
        }
        126=>{
            check(value("scroll")<p.requested&&value("vertical")>0.,"middle-button pan")?;
            let r=target(ui,"v_scroll")?;
            post(ui,WM_LBUTTONDOWN,r.x(),r.1+1.);post(ui,WM_MOUSEMOVE,r.x(),r.1-50.);post(ui,WM_LBUTTONUP,r.x(),r.1-50.);
        }
        127=>{
            check(value("vertical")==0.,"vertical thumb")?;
            click(ui,"fit")?;
            if state["right"]!="motion"{click(ui,"panel:motion")?}
        }
        128=>{
            if ms<360||controls::reveal(p,ui,ms,"panel:motion","slide:monitor")?{return Ok(false)}
            click(ui,"slide:monitor")?;
        }
        129=>{
            check((value("gain")-0.5).abs()<0.02,"monitor gain")?;
            if controls::reveal(p,ui,ms,"panel:motion","mute_monitor")?{return Ok(false)}
            click(ui,"mute_monitor")?;
        }
        130=>{check(value("gain")==0.,"mute")?;click(ui,"mute_monitor")?;}
        131=>{
            check((value("gain")-0.5).abs()<0.02&&ui.rev()==p.serial,"monitor restore, unchanged history")?;
            p.requested=ui.time();
            let r=target(ui,"scrub")?;
            post(ui,WM_LBUTTONDOWN,r.x(),r.y());post(ui,WM_MOUSEMOVE,r.right()-10.,r.y());
        }
        132=>{check(ui.drag()=="scrub","scrub capture")?;post(ui,WM_CANCELMODE,0.,0.);}
        133=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            check(ui.drag().is_empty()&&(ui.time()-p.requested).abs()<0.009&&ui.rev()==p.serial,"cancel scrub restores playhead")?;
            // Return to Markup so Settings reopens above the preview controls for the curve check.
            if state["right"]=="motion"{click(ui,"panel:mark")?}
        }
        134=>{if state["right"]!="motion"{click(ui,"panel:motion")?}}
        135=>{
            if ms<360||controls::reveal(p,ui,ms,"panel:motion","response_curve")?{return Ok(false)}
            let r=target(ui,"response_curve")?;
            post(ui,WM_MOUSEMOVE,r.x(),r.y());
        }
        136=>{
            check(state["curveActive"]==true,"motion response hover")?;
            p.rect=target(ui,"stage")?;
            click(ui,"panel:presets")?;
        }
        137=>{
            if ms<330{return Ok(false)}
            let a=target(ui,"stage")?;
            check((a.2-p.rect.2).abs()<1.&&(a.0-p.rect.0).abs()<1.,"preset popup shifted stage")?;
            check(state["saved"]==true,"preset persistence")?;
            let row=state["presetName"].as_u64().ok_or("temporary preset missing")?;
            click(ui,&format!("preset:rename:{row}"))?;
        }
        138=>controls::enter(ui,"Mio 临时预设")?,
        139=>{
            check(state["presetName"].is_null()&&state["renamed"].is_number(),"rename persistence")?;
            key(ui,46);
        }
        140=>{check(state["confirmPreset"]=="delete","delete confirmation")?;key(ui,27);}
        141=>{
            check(state["confirmPreset"].is_null()&&state["renamed"].is_number(),"cancel delete")?;
            let row=state["renamed"].as_u64().unwrap();
            click(ui,&format!("preset:update:{row}"))?;
        }
        142=>{check(state["confirmPreset"]=="update","update confirmation")?;key(ui,13);}
        143=>{
            check(state["confirmPreset"].is_null()&&state["renamed"].is_number(),"update")?;
            key(ui,46);
        }
        144=>{check(state["confirmPreset"]=="delete","second delete confirmation")?;key(ui,13);}
        145=>{
            check(state["confirmPreset"].is_null()&&state["renamed"].is_null(),"delete persistence")?;
            key(ui,27);
        }
        146=>{
            check(state["right"]=="motion"&&ui.rev()==p.serial,"restored motion inspector and history")?;
            click(ui,"panel:presets")?;
        }
        147=>{
            check(state["right"]=="presets"&&state["renamed"].is_null()&&state["presetName"].is_null(),"reopen")?;
            key(ui,27);
        }
        148=>{
            if ms<300{return Ok(false)}
            let r=target(ui,"scrub")?;
            post(ui,WM_LBUTTONDOWN,r.0+0.12*r.2,r.y());post(ui,WM_LBUTTONUP,r.0+0.12*r.2,r.y());
        }
        149=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            key(ui,73);
            let r=target(ui,"scrub")?;
            post(ui,WM_LBUTTONDOWN,r.0+0.75*r.2,r.y());post(ui,WM_LBUTTONUP,r.0+0.75*r.2,r.y());
        }
        150=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            check(value("rangeEnds")==1.,"single in point")?;
            key(ui,79);
        }
        151=>{
            check(value("rangeEnds")==2.,"timeline range")?;
            let s=target(ui,"scrub")?;
            let r=ui.hits.iter().find(|h|h.id.starts_with("clip:1:")&&h.r.2>24.&&h.r.x()<s.0+s.2*0.62)
                .ok_or("zoom layer not visible")?.r;
            p.rect=r;
            post(ui,WM_LBUTTONDOWN,r.x(),r.y());post(ui,WM_MOUSEMOVE,r.x()+9.,r.y());
        }
        152=>{
            check(value("rangeEnds")==0.,"old range takes priority over selected clip")?;
            key(ui,27);post(ui,WM_LBUTTONUP,p.rect.x()+9.,p.rect.y());
        }
        153=>{
            check(value("rangeEnds")==2.&&ui.rev()==p.serial,"cancel restores range")?;
            post(ui,WM_LBUTTONDOWN,p.rect.x(),p.rect.y());post(ui,WM_LBUTTONUP,p.rect.x(),p.rect.y());
        }
        154=>{
            check(value("rangeEnds")==0.&&value("selectedLane")==1.,"select zoom instead of range")?;
            p.requested=ui.duration();p.frames=value("layerCount")as u64;
            key(ui,46);
        }
        155=>{
            check(ui.rev()==p.serial+1&&ui.duration()==p.requested&&value("layerCount")+1.==p.frames as f64,"delete removes only the selected zoom")?;
            click(ui,"undo")?;
        }
        156=>{
            check(ui.rev()==p.serial+2&&ui.duration()==p.requested&&value("layerCount")==p.frames as f64,"restore deleted zoom")?;
        }
        157=>{
            // 32 quarter-notches in both directions. No physical modifier key is touched.
            if p.last==0{p.frames=0;p.serial=ui.rev()}
            let r=target(ui,"scrub")?;
            let x=((r.0+r.2*0.42)*ui.dpi).round();
            let fraction=((x/ui.dpi-r.0)/r.2) as f64;
            let zoom=value("zoom");
            let anchored=value("scroll")+ui.duration()*fraction/zoom;
            let n=p.frames.min(32-p.frames);
            check((zoom-1.33f64.powf(n as f64*0.25)).abs()<1e-5,"precision wheel zoom")?;
            check((anchored-ui.duration()*fraction).abs()<0.0001,"wheel anchor drift")?;
            if p.frames<32{
                if ms>=p.last+12{
                    p.last=ms;
                    let mut point=windows_sys::Win32::Foundation::POINT{x:x as i32,y:(r.y()*ui.dpi).round()as i32};
                    let delta=if p.frames<16{30i16}else{-30};
                    unsafe{
                        windows_sys::Win32::Graphics::Gdi::ClientToScreen(ui.hwnd(),&mut point);
                        PostMessageW(ui.hwnd(),WM_MOUSEWHEEL,((delta as u16 as usize)<<16)|8,((point.y as isize)<<16)|(point.x as isize&65535));
                    }
                    p.frames+=1;
                }
                return Ok(false)
            }
            check(ui.rev()==p.serial&&value("scroll")<1e-6,"return to fit")?;
        }
        158=>{if ui.status()["ready"]!=true{return Ok(false)}click(ui,"crop")?;}
        159=>{
            if target(ui,"crop_ratio").is_err(){return Ok(false)}
            click(ui,"crop_ratio")?;
            post(ui,WM_CAPTURECHANGED,0.,0.);
        }
        160=>{
            check(ui.popup()=="crop"&&target(ui,"menu:1").is_ok(),"capture release cancelled ratio menu")?;
            key(ui,36);key(ui,40);key(ui,13);
        }
        161=>{
            check(ui.popup()=="crop"&&target(ui,"menu:1").is_err(),"ratio menu keyboard commit")?;
            key(ui,27);
        }
        162=>check(ui.popup().is_empty()&&ui.rev()==p.serial,"cancel crop after ratio change")?,
        _=>return Err("Invalid workspace phase".into())
    }
    Ok(true)
}
