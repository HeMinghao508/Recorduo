//! Isolated input walk. Works on the bundled four-clip demo, never calls a
//! command directly, and checks that each accepted edit can be undone once.
use super::*;
fn context(ui:&Ui)->Result<(),String>{
    let r=target(ui,"clip:0:0")?;
    let x=r.0+r.2*0.48;
    post(ui,WM_RBUTTONDOWN,x,r.y());post(ui,WM_RBUTTONUP,x,r.y());
    Ok(())
}
fn invoke_item(ui:&Ui,op:&str)->Result<(),String>{
    click(ui,&ui.proof_menu(op).ok_or_else(||format!("Missing menu action {op}"))?)
}
pub(super) fn step(p:&mut Probe,ui:&mut Ui,ms:u64)->Result<bool,String>{
    if ms<170||ui.busy{return Ok(false)}
    let s=ui.proof();
    let check=|pass:bool,what:&str|if pass{Ok(())}else{Err(format!("timeline {} {what} {s}",p.phase))};
    let restored=||ui.rev()==p.serial+2&&s["clips"]==4&&(ui.duration()-p.requested).abs()<1e-6;
    let fps=s["rate"].as_f64().unwrap_or(30.);
    match p.phase{
        222=>{
            if ms<400||ui.status()["ready"]!=true{return Ok(false)}
            check(s["clips"]==4&&!ui.playing(),"initial clips")?;
            p.serial=ui.rev();p.requested=ui.duration();
            click(ui,"row:0:0")?;
        }
        223=>{check(s["selectedCount"]==4,"select video row")?;key(ui,27)}
        224=>{check(s["selectedCount"]==0,"clear selection")?;context(ui)?}
        225=>{
            check(s["selectedCount"]==1&&s["selectedIndex"]==0,"context selection")?;
            check(ui.proof_menu("paste").is_none()&&ui.proof_menu("trimLeft").is_some(),"no empty paste action")?;
            check((ui.time()*fps-(ui.time()*fps).round()).abs()<0.0001,"context frame alignment")?;
            invoke_item(ui,"copy")?;
        }
        226=>{check(ui.rev()==p.serial&&s["clips"]==4,"copy leaves history clean")?;context(ui)?}
        227=>invoke_item(ui,"paste")?,
        228=>{
            check(ui.rev()==p.serial+1&&s["selectedCount"]==1&&s["right"]=="video"&&ui.duration()>p.requested,"paste at playhead")?;
            click(ui,"undo")?;
        }
        229=>{check(restored(),"undo paste")?;p.serial=ui.rev();context(ui)?}
        230=>invoke_item(ui,"duplicate")?,
        231=>{
            check(s["clips"]==5&&s["selectedIndex"]==1&&ui.rev()==p.serial+1,"duplicate after source")?;
            click(ui,"undo")?;
        }
        232=>{check(restored(),"undo duplicate")?;p.serial=ui.rev();context(ui)?}
        233=>invoke_item(ui,"split")?,
        234=>{
            check(s["clips"]==5&&s["selectedIndex"]==1&&ui.rev()==p.serial+1,"split selects right clip")?;
            click(ui,"undo")?;
        }
        235=>{check(restored(),"undo split")?;p.serial=ui.rev();key(ui,36)}
        236=>{check(ui.time()<1e-6,"Home to zero")?;key(ui,81)}
        237=>{check(ui.rev()==p.serial,"Q on boundary is inert")?;key(ui,40)}
        238=>{
            let cut=s["cut"].as_f64().ok_or("no first cut")?;
            check((ui.time()-cut).abs()<=0.51/fps,"next cut")?;
            context(ui)?;
        }
        239=>{key(ui,27);key(ui,81)}
        240=>{check(ui.rev()==p.serial+1&&ui.duration()<p.requested,"trim left")?;click(ui,"undo")?}
        241=>{check(restored(),"undo trim left")?;p.serial=ui.rev();context(ui)?}
        242=>{key(ui,27);key(ui,87)}
        243=>{check(ui.rev()==p.serial+1&&ui.duration()<p.requested,"trim right")?;click(ui,"undo")?}
        244=>{check(restored(),"undo trim right")?;p.serial=ui.rev();key(ui,36);key(ui,73);key(ui,39)}
        245=>{check(s["rangeEnds"]==1&&s["frame"]==1,"in point and advance")?;key(ui,79)}
        246=>{check(s["rangeEnds"]==2,"one-frame range")?;key(ui,46)}
        247=>{
            check(ui.time()<1e-6&&s["rangeEnds"]==0&&ui.rev()==p.serial+1&&((p.requested-ui.duration())*fps-1.).abs()<0.01,"ripple delete")?;
            click(ui,"undo")?;
        }
        248=>{check(restored(),"undo ripple")?;key(ui,187)}
        249=>{check(s["zoom"]==1.5,"zoom in")?;key(ui,189)}
        250=>{check(s["zoom"]==1.,"zoom out")?;key(ui,35)}
        251=>{check(ui.duration()-ui.time()<=1.01/fps,"last frame")?;key(ui,38)}
        252=>{check(ui.time()<ui.duration()-1.01/fps,"previous cut")?;key(ui,70)}
        253=>check(restored()&&s["zoom"]==1.&&ui.drag().is_empty()&&ui.popup().is_empty(),"fit and no pending gesture")?,
        _=>return Err("Invalid timeline phase".into())
    }
    Ok(true)
}
