//! Reopen only the bundled Tour on an isolated --smoke instance.
//! Observe the previous editor through a weak pointer. Never keep its
//! document, media, DComp surfaces or thumbnail work alive for the probe.
use super::*;
use std::sync::Weak;
use windows_sys::Win32::System::{Threading::*,ProcessStatus::*};

pub(super) struct Monitor{
    cycles:usize,phase:u8,at:Instant,rows:Vec<Value>,
    previous:Weak<mio_core::model::Model>,
}

fn snapshot(gpu:&crate::view::Painter)->Result<Value,String>{
    unsafe{
        let p=GetCurrentProcess();
        let mut handles=0;
        let mut mem=PROCESS_MEMORY_COUNTERS_EX::default();
        mem.cb=std::mem::size_of_val(&mem)as u32;
        if GetProcessHandleCount(p,&mut handles)==0||K32GetProcessMemoryInfo(p,std::ptr::from_mut(&mut mem).cast(),mem.cb)==0{
            return Err(std::io::Error::last_os_error().to_string())
        }
        let [local,shared]=gpu.memory();
        #[cfg(not(feature="acceptance"))]
        let counts=Value::Null;
        #[cfg(feature="acceptance")]
        let counts=owned_handle_types().unwrap_or_default();
        Ok(json!({"types":counts,"handles":handles,"gdi":GetGuiResources(p,GR_GDIOBJECTS),"user":GetGuiResources(p,GR_USEROBJECTS),
            "private":mem.PrivateUsage,"resident":mem.WorkingSetSize,"gpuLocal":local,"gpuNonLocal":shared}))
    }
}

impl Monitor{
    pub(super) fn new(ui:&Ui)->Option<Self>{
        if !ui.host.smoke{return None}
        let cycles=std::env::var("MIO_DESKTOP_LIFETIME").ok()?.parse::<usize>().ok()?.clamp(2,100);
        Some(Self{cycles,phase:0,at:Instant::now(),rows:vec![],previous:Weak::new()})
    }
    pub(super) fn advance(&mut self,ui:&mut Ui,gpu:&crate::view::Painter)->Result<(),String>{
        let ms=self.at.elapsed().as_millis();
        if ms>12000||!ui.status_error.is_empty(){
            return Err(format!("Release check {} phase {} failed: {} refs={}",self.rows.len(),self.phase,ui.status_error,self.previous.strong_count()))
        }
        if ui.busy{return Ok(())}
        let ready=ui.status()["ready"]==true;
        match self.phase{
            0 if ms>200&&!ui.editing()&&target(ui,"search").is_ok()=>ui.proof_open_tour()?,
            1 if ready&&ui.editing()&&ms>=160&&target(ui,"play").is_ok()=>{
                let editor=ui.host.editor.lock().map_err(|_|"editor")?;
                let model=editor.as_ref().ok_or("missing session")?.history.current();
                self.previous=Arc::downgrade(model);
                click(ui,"play")?;
            }
            2 if ready&&ui.playing()&&ui.time()>0.18=>{
                self.rows.push(json!({"active":snapshot(gpu)?}));
                click(ui,"panel:presets")?;
            }
            3 if !ui.playing()&&target(ui,"preset_save").is_ok()=>key(ui,27),
            4 if target(ui,"preset_save").is_err()&&ms>=140=>click(ui,"home")?,
            5 if !ui.editing()&&ms>520&&target(ui,"search").is_ok()&&self.previous.strong_count()==0=>{
                if !ui.editor_released()||ui.host.editor.lock().unwrap().is_some()||
                    ui.host.preview.layer.lock().unwrap().is_some()||ui.host.clipboard.lock().unwrap().is_some(){
                    return Err("Retained editor resources after returning home".into())
                }
                let idle=snapshot(gpu)?;
                let row=self.rows.last_mut().unwrap();
                row["home"]=idle;
                row["releaseMs"]=json!(ms);
                row["modelRefs"]=json!(self.previous.strong_count());
                if self.rows.len()==self.cycles{
                    self.phase=6;
                    self.at=Instant::now();
                    return Ok(())
                }
                self.phase=0;
                self.at=Instant::now();
                return Ok(())
            }
            6 if !ui.editing()&&ms>5200=>{
                    let data=json!({"adapter":gpu.name,"cycles":self.rows,"resets":ui.resets,"idle":snapshot(gpu)?});
                    std::fs::write(ui.host.profile().join("lifetime.json"),serde_json::to_vec_pretty(&data).unwrap()).map_err(|e|e.to_string())?;
                    ui.exit=true;
            }
            _=>return Ok(())
        }
        self.phase+=1;self.at=Instant::now();
        Ok(())
    }
}

// Only count object types in the current generated process. No object names,
// key data, memory pages or other processes are requested or recorded.
#[cfg(feature="acceptance")]
fn owned_handle_types()->Option<Value>{
    use windows_sys::Win32::System::Diagnostics::ProcessSnapshotting::*;
    use std::ptr::{null,null_mut};
    let mut counts=[0u32;7];
    unsafe{
        let process=GetCurrentProcess();
        let mut snapshot=null_mut();
        if PssCaptureSnapshot(process,PSS_CAPTURE_HANDLES|PSS_CAPTURE_HANDLE_BASIC_INFORMATION|PSS_CAPTURE_HANDLE_TYPE_SPECIFIC_INFORMATION,0,&mut snapshot)!=0{return None}
        let mut walk=null_mut();
        if PssWalkMarkerCreate(null(),&mut walk)!=0{PssFreeSnapshot(process,snapshot);return None}
        let mut entry=PSS_HANDLE_ENTRY::default();
        loop{
            let error=PssWalkSnapshot(snapshot,PSS_WALK_HANDLES,walk,std::ptr::from_mut(&mut entry).cast(),std::mem::size_of_val(&entry)as u32);
            if error!=0{break}
            let i=entry.ObjectType as usize;
            counts[if i<7{i}else{0}]+=1;
        }
        PssWalkMarkerFree(walk);PssFreeSnapshot(process,snapshot);
    }
    Some(json!({"other":counts[0],"process":counts[1],"thread":counts[2],"mutex":counts[3],"event":counts[4],"section":counts[5],"semaphore":counts[6]}))
}
