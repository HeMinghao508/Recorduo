//! Numeric drag, thumb, and capture paths on the isolated demo inspector.
use super::*;

const VALUE:&str="number:scene:Padding";
const SLIDER:&str="slide:scene:Padding";
fn parameter(ui:&Ui,id:&str,index:usize)->Result<f64,String>{
    ui.hits.iter().find(|h|h.id==id).and_then(|h|h.meta[index].as_f64())
        .ok_or_else(||format!("missing {id} parameter {index}"))
}
fn readout(ui:&Ui,sign:f64,fine:bool,release:bool)->Result<(),String>{
    let r=target(ui,VALUE)?;
    let dx=(sign*0.05*parameter(ui,VALUE,5)?.max(150.)/0.28)as f32;
    let point=(((r.y()*ui.dpi).round()as isize)<<16)|(((r.x()+dx)*ui.dpi).round()as isize&65535);
    post(ui,WM_LBUTTONDOWN,r.x(),r.y());
    unsafe{
        let shift=if fine{4}else{0};
        PostMessageW(ui.hwnd(),WM_MOUSEMOVE,shift|1,point);
        if release{PostMessageW(ui.hwnd(),WM_LBUTTONUP,shift,point);}
    }
    Ok(())
}
fn lose_capture(ui:&Ui){
    post(ui,WM_CAPTURECHANGED,0.,0.);
    post(ui,WM_LBUTTONUP,0.,0.);
}
fn gap_double_click(ui:&Ui,r:R,flags:usize){
    let point=(((r.y()*ui.dpi).round()as isize)<<16)|((r.x()*ui.dpi).round()as isize&65535);
    unsafe{
        PostMessageW(ui.hwnd(),WM_MOUSEMOVE,flags,point);
        PostMessageW(ui.hwnd(),WM_LBUTTONDOWN,flags|1,point);
        PostMessageW(ui.hwnd(),WM_LBUTTONUP,flags,point);
        PostMessageW(ui.hwnd(),WM_LBUTTONDBLCLK,flags|1,point);
        PostMessageW(ui.hwnd(),WM_LBUTTONUP,flags,point);
    }
}
pub(super) fn step(p:&mut Probe,ui:&mut Ui,ms:u64)->Result<bool,String>{
    if ui.busy||ms<135{return Ok(false)}
    let s=ui.proof();
    let phase=p.phase;
    let check=|ok:bool,what:&str|if ok{Ok(())}else{Err(format!("range {phase} {what}: {s}"))};
    let initial=f64::from_bits(p.frames);
    let sign=if initial<=0.14{1.}else{-1.};
    let now=s["padding"].as_f64().unwrap_or(-1.);
    let default=mio_core::preferences::Scene::default().padding as f64;
    match p.phase{
        254=>if s["right"]!="scene"{click(ui,"panel:scene")?},
        255=>{
            if ms<320{return Ok(false)}
            if s["background"]!="solid"{click(ui,"option:scene:Background:solid")?}
        }
        256=>{
            if controls::reveal(p,ui,ms,"panel:scene",VALUE)?{return Ok(false)}
            check((parameter(ui,VALUE,3)?-now).abs()<0.00001,"readout reflects stored value")?;
            p.frames=now.to_bits();p.serial=ui.rev();
            p.rect.0=s["radius"].as_f64().ok_or("Missing corner radius")? as f32;
            readout(ui,if now<=0.14{1.}else{-1.},false,false)?;
        }
        257=>{
            check(ui.drag()==VALUE&&ui.rev()==p.serial&&now==initial,"readout preview changed history")?;
            check(((parameter(ui,VALUE,3)?-initial)*sign-0.05).abs()<0.004,"readout uses full slider width")?;
            lose_capture(ui);
        }
        258=>{
            check(ui.drag().is_empty()&&ui.rev()==p.serial&&now==initial&&parameter(ui,VALUE,3)?==now,"lost capture must discard readout preview")?;
            readout(ui,sign,false,true)?;
        }
        259=>{
            if ui.rev()==p.serial||(parameter(ui,VALUE,3)?-now).abs()>0.00001{return Ok(false)}
            check(ui.rev()==p.serial+1&&((now-initial)*sign-0.05).abs()<0.004,"coarse drag must commit once")?;
            p.serial=ui.rev();p.rect.1=now as f32;
            readout(ui,sign,true,true)?;
        }
        260=>{
            if ui.rev()==p.serial{return Ok(false)}
            check(ui.rev()==p.serial+1&&((now-p.rect.1 as f64)*sign-0.005).abs()<0.00001,"Shift drag should change one tenth as much")?;
            p.serial=ui.rev();
            let r=target(ui,"reset:scene:Padding")?;
            post(ui,WM_LBUTTONDOWN,r.x(),r.y());post(ui,WM_LBUTTONUP,r.x(),r.y());
            post(ui,WM_LBUTTONDBLCLK,r.x(),r.y());post(ui,WM_LBUTTONUP,r.x(),r.y());
        }
        261=>{
            if ui.rev()==p.serial||controls::reveal(p,ui,ms,"panel:scene",SLIDER)?{return Ok(false)}
            if (parameter(ui,SLIDER,3)?-now).abs()>0.00001{return Ok(false)}
            check(ui.rev()==p.serial+1&&(now-default).abs()<0.00001&&s["background"]=="solid"
                &&s["radius"].as_f64().map(|v|v as f32)==Some(p.rect.0),"double-click resets only Padding")?;
            p.serial=ui.rev();
            let r=target(ui,SLIDER)?;
            let x=r.0+19.+(r.2-38.)*(now/0.28)as f32+13.;
            post(ui,WM_LBUTTONDOWN,x,r.y());post(ui,WM_LBUTTONUP,x,r.y());
        }
        262=>{
            check(ui.rev()==p.serial&&(now-default).abs()<0.00001,"thumb press rounded off-grid 6.7%")?;
            let r=target(ui,SLIDER)?;
            post(ui,WM_LBUTTONDOWN,r.0+r.2*0.78,r.y());
        }
        263=>{
            check(ui.drag()==SLIDER&&parameter(ui,SLIDER,3)?>0.18&&ui.rev()==p.serial,"track press did not preview")?;
            lose_capture(ui);
        }
        264=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            check(ui.drag().is_empty()&&ui.rev()==p.serial&&ui.popup().is_empty()&&!ui.playing()
                &&(parameter(ui,SLIDER,3)?-default).abs()<0.00001,"lost capture did not restore slider")?;
            click(ui,VALUE)?;
        }
        265=>{
            let h=widgets::edit(ui)?;
            let (mut start,mut end)=(0u32,0u32);
            unsafe{
                SendMessageW(h,0x00b0,(&mut start as *mut u32)as usize,(&mut end as *mut u32)as isize);
                check(start==0&&end>0&&end==GetWindowTextLengthW(h)as u32,"click selects entire number")?;
            }
            widgets::write(ui,"NaN")?;widgets::edit_key(ui,13)?;
        }
        266=>{
            check(ui.rev()==p.serial&&ui.popup().is_empty()&&(now-default).abs()<0.00001,"invalid input changed padding")?;
            click(ui,VALUE)?;
        }
        267=>{
            widgets::write(ui,"13%")?;
            let r=target(ui,"reset:scene:Padding")?;
            post(ui,WM_LBUTTONDOWN,r.x(),r.y());post(ui,WM_LBUTTONUP,r.x(),r.y());
        }
        268=>{
            if ui.rev()==p.serial&&ms<900{return Ok(false)}
            check(ui.popup().is_empty()&&ui.rev()==p.serial+1&&(now-0.13).abs()<0.00001,"blur commits percentage once")?;
            key(ui,36);
        }
        269=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            let band=target(ui,"zoom_gap")?;
            // Choose the midpoint of a visible gap, away from clip handles.
            let mut best=0;let mut len=0;
            for i in 8..band.2 as i32-8{
                let x=band.0+i as f32;
                if ui.hit(x,band.y()).is_some_and(|h|h.id=="zoom_gap"){
                    len+=1;
                    if len>best{best=len;p.rect=R(x-len as f32*0.5,band.y(),0.,0.);}
                }else{len=0}
            }
            check(best>5,"no visible zoom gap")?;
            p.serial=ui.rev();p.frames=s["layerCount"].as_u64().ok_or("no layers")?;
            gap_double_click(ui,p.rect,8);
        }
        270=>{
            check(ui.rev()==p.serial&&s["layerCount"]==p.frames,"Ctrl inserted a zoom")?;
            gap_double_click(ui,p.rect,4);
        }
        271=>{
            check(ui.rev()==p.serial&&s["layerCount"]==p.frames,"Shift inserted a zoom")?;
            gap_double_click(ui,p.rect,0);
        }
        272=>{
            if ui.rev()==p.serial&&ms<950{return Ok(false)}
            check(ui.rev()==p.serial+1&&s["selectedLane"]==1&&s["layerCount"]==p.frames+1,"double-click inserts exactly one zoom")?;
            click(ui,"undo")?;
        }
        273=>{
            if ui.status()["ready"]!=true{return Ok(false)}
            check(ui.rev()==p.serial+2&&s["layerCount"]==p.frames&&ui.drag().is_empty()&&ui.popup().is_empty(),"undo gap insertion")?;
        }
        _=>return Err("Invalid range phase".into())
    }
    Ok(true)
}
