//! Continue the same isolated project. Use messages, including for native EDIT.
use super::*;
pub(super) fn step(p:&mut Probe,ui:&mut Ui,ms:u64)->Result<bool,String>{
    if ui.busy||ms<190{return Ok(false)}
    let state=ui.proof();
    let check=|ok:bool,what:&str|if ok{Ok(())}else{Err(format!("parity {} {what}: {state}",p.phase))};
    match p.phase{
        163=>{click(ui,"frame_entry")?}
        164=>controls::enter(ui,"30")?,
        165=>{
            check(!ui.playing()&&state["frame"]==30,"go to frame")?;
            click(ui,"next")?;
        }
        166=>{check(state["frame"]==31,"step forward")?;click(ui,"prev")?}
        167=>{
            check(state["frame"]==30,"step back")?;
            if state["right"]=="motion"{click(ui,"panel:scene")?}
        }
        168=>{p.serial=ui.rev();click(ui,"panel:motion")?}
        169=>{
            if ms<340{return Ok(false)}
            check(state["right"]=="motion"&&ui.rev()==p.serial,"read-only motion panel")?;
            key(ui,35)
        }
        170=>{check(state["focus"]=="panel:motion","End on rail")?;key(ui,36)}
        171=>{check(state["focus"]=="panel:scene","Home on rail")?;key(ui,40)}
        172=>{
            let columns=(target(ui,"panel:scene")?.0-target(ui,"panel:cursor")?.0).abs()>1.;
            check(state["focus"]==if columns{"panel:input"}else{"panel:cursor"},"rail column")?;
            key(ui,38)
        }
        173=>{
            check(state["focus"]=="panel:scene","rail reverse")?;
            if controls::reveal(p,ui,ms,"panel:motion","motion_page:1")?{return Ok(false)}
            click(ui,"motion_page:1")?;
        }
        174=>{
            check(state["motionPage"]==1&&state["curve"]==257,"timing graph")?;
            if controls::reveal(p,ui,ms,"panel:motion","motion_page:2")?{return Ok(false)}
            click(ui,"motion_page:2")?
        }
        175=>{check(state["motionPage"]==2,"follow settings")?;click(ui,"panel:input")?}
        176=>{check(state["right"]=="input","input panel")?;click(ui,"panel:motion")?}
        177=>{
            check(state["motionPage"]==2&&state["right"]=="motion","restored developer page")?;
            if ms<340||controls::reveal(p,ui,ms,"panel:motion","motion_page:0")?{return Ok(false)}
            click(ui,"motion_page:0")?;
        }
        178=>{
            check(state["motionPage"]==0&&ui.rev()==p.serial,"tabs leave history unchanged")?;
            if controls::reveal(p,ui,ms,"panel:motion","keys_dialog")?{return Ok(false)}
        }
        179=>{
            // Click a usable area after the inspector has scrolled. Check the
            // same pixel-rounded coordinates the native message pump receives.
            let r=target(ui,"keys_dialog")?;
            let round=|p:f32|(p*ui.dpi).round()/ui.dpi;
            let hit=ui.hit(round(r.x()),round(r.y())).map(|h|h.id);
            check(hit.as_deref()==Some("keys_dialog"),&format!("shortcut button covered by {hit:?}"))?;
            click(ui,"keys_dialog")?
        }
        180=>{
            // Probe::advance runs before painting. The dialog may be open
            // while the last rendered hit list still belongs to the inspector.
            if ui.popup()=="keys" && target(ui,"bind:play").is_err() && ms<900 {
                return Ok(false)
            }
            check(ui.popup()=="keys" && target(ui,"bind:play").is_ok(),&format!("playback group, dialog={}",ui.popup()))?;
            click(ui,"page_next")?
        }
        181=>{check(target(ui,"bind:split").is_ok(),"timeline group")?;click(ui,"page_next")?}
        182=>{check(target(ui,"bind:trimLeft").is_ok(),"timeline continued")?;click(ui,"page_next")?}
        183=>{check(target(ui,"bind:tool:arrow").is_ok(),"annotation group")?;click(ui,"key_reset")?}
        184=>key(ui,27),
        185=>check(ui.popup().is_empty()&&state["playKey"]=="F6"&&ui.rev()==p.serial,"cancel shortcut reset")?,
        _=>return Err("Invalid parity phase".into())
    }
    Ok(true)
}
