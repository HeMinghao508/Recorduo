//! End-to-end exercise restricted to the --smoke profile and synthetic/demo media.
pub(crate) mod observe;
mod divider;
mod controls;
mod endurance;
mod lifetime;
mod workspace;
mod parity;
mod widgets;
mod timeline;
mod ranges;
mod marks;
use crate::{ui::Ui,layout::R};
use serde_json::{Value,json};
use std::{sync::{Arc,atomic::{AtomicU32,Ordering}},time::{Instant,Duration},thread::JoinHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
fn resources() -> (u64, usize) {
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::*};
    unsafe {
        let me = GetCurrentProcess();
        let (mut a, mut b, mut k, mut u) = (
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
        );
        let mut mem: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        mem.cb = std::mem::size_of_val(&mem) as u32;
        if GetProcessTimes(me, &mut a, &mut b, &mut k, &mut u) == 0
            || K32GetProcessMemoryInfo(me, &mut mem, mem.cb) == 0
        {
            return (0, 0);
        }
        let ticks = |t: windows_sys::Win32::Foundation::FILETIME| {
            (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
        };
        ((ticks(k) + ticks(u)) / 10_000, mem.WorkingSetSize / 1048576)
    }
}

type Sample=(u32,u32,usize,u64,(usize,usize,usize));
type Watch=JoinHandle<Result<Vec<Sample>,String>>;
pub struct Probe{
    lifetime:Option<lifetime::Monitor>,
    cycles:Option<usize>,phase:u32,entered:Instant,start:Instant,frames:u64,base:(u64,usize),peak:usize,
    gpu:String,marks:Vec<Value>,costs:Vec<f64>,rect:R,serial:u64,observer:Option<Watch>,token:Arc<AtomicU32>,
    layouts:usize,reloading:usize,aspect:f32,drift:f32,
    last:u64,compare:bool,synthetic:bool,check:bool,requested:f64,scrub_target:f64,
}
fn post(ui:&Ui,msg:u32,x:f32,y:f32){
    let point=(((y*ui.dpi).round()as isize)<<16)|((x*ui.dpi).round()as isize&65535);
    unsafe{PostMessageW(ui.hwnd(),msg,usize::from(msg!=WM_LBUTTONUP),point);}
}
fn target(ui:&Ui,id:&str)->Result<R,String>{
    ui.hits.iter().find(|h|h.id==id).map(|h|h.r).ok_or_else(||format!("missing control {id}"))
}
fn click(ui:&Ui,id:&str)->Result<(),String>{
    let r=target(ui,id)?;post(ui,WM_MOUSEMOVE,r.x(),r.y());post(ui,WM_LBUTTONDOWN,r.x(),r.y());post(ui,WM_LBUTTONUP,r.x(),r.y());Ok(())
}
fn key(ui:&Ui,v:usize){unsafe{PostMessageW(ui.hwnd(),WM_KEYDOWN,v,0);}}
impl Probe{
    pub fn new(ui:&Ui,gpu:&str)->Self{
        let token=Arc::new(AtomicU32::new(0));
        let observer=if ui.host.smoke&&std::env::var_os("MIO_DESKTOP_OBSERVE").is_some(){
            let hwnd=ui.hwnd()as isize;let folder=ui.host.profile();let t=token.clone();
            Some(std::thread::spawn(move||observe::watch(hwnd,folder,t)))
        }else{None};
        let cycles=std::env::var("MIO_DESKTOP_ENDURANCE").ok().and_then(|v|v.parse::<usize>().ok()).map(|v|v.clamp(1,20));
        Self{lifetime:lifetime::Monitor::new(ui),cycles,phase:0,entered:Instant::now(),start:Instant::now(),base:resources(),peak:0,gpu:gpu.into(),frames:0,marks:vec![],costs:vec![],rect:R::default(),serial:0,layouts:0,reloading:0,aspect:0.,drift:0.,observer,token,last:0,
        compare:std::env::var_os("MIO_DESKTOP_COMPARE").is_some(),synthetic:std::env::var_os("MIO_DESKTOP_BENCH").is_some(),check:false,requested:0.,scrub_target:0.}
    }
    pub fn rendered(&mut self,d:Duration,ui:&Ui){
        if self.phase==4{self.costs.push(d.as_secs_f64()*1000.)}
        if matches!(self.phase,6|8){
            self.layouts+=1;
            if ui.status()["ready"]!=true{self.reloading+=1}
            if let Ok(r)=target(ui,"stage"){self.drift=self.drift.max((r.2/r.3-self.aspect).abs())}
        }
    }
    fn next(&mut self,ui:&Ui){
        let(cpu,mem)=resources();
        self.marks.push(json!({"phase":self.phase,"durationMs":self.entered.elapsed().as_millis()as u64,"time":ui.time(),"presented":ui.status()["time"],"ready":ui.status()["ready"],"revision":ui.rev(),"workingMiB":mem,"cpuMs":cpu-self.base.0,"pin":ui.pin_count,"full":ui.frame_count,"stats":ui.host.preview.metrics()}));
        self.entered=Instant::now();self.phase+=1;self.last=0;
        self.token.store(self.phase,Ordering::Release);
        let _=std::fs::write(ui.host.profile().join("phase.txt"),self.phase.to_string());
    }
    pub fn advance(&mut self,ui:&mut Ui,gpu:&crate::view::Painter)->Result<(),String>{
        if let Some(run)=&mut self.lifetime{return run.advance(ui,gpu)}
        let ms=self.entered.elapsed().as_millis()as u64;
        // Release smoke checks use a disposable profile without demo footage.
        if self.phase == 0 && std::env::var_os("RECORDUO_STARTUP_ONLY").is_some() {
            if ui.frame_count > 0 {
                std::fs::write(ui.host.profile().join("startup-ok.txt"), &self.gpu)
                    .map_err(|e| e.to_string())?;
                ui.exit = true;
            } else if ms > 8000 {
                return Err("No startup frame rendered".into());
            }
            return Ok(());
        }
        self.peak=self.peak.max(resources().1);
        if let Some(n)=self.cycles{return self.endurance(ui,ms,n)}
        if ms>=180&&ms<215&&matches!(self.phase,0|2|7|11|13|16|18|22|24|26|34|40|42|44|45|49|55|67|72|76|81){ui.dirty=true}
        if ms>14000||self.start.elapsed().as_secs()>100{return Err(format!("step {} timeout, status {}, error {}",self.phase,ui.status(),ui.status_error))}
        let ready=ui.status()["ready"]==true&&!ui.busy;
        if !ui.status_error.is_empty(){return Err(format!("phase {} failed: {}",self.phase,ui.status_error))}
        match self.phase{
            0 if ms>450=>{
                if self.compare{ui.file(ui.host.home.join("Tour/compare.recorduo").to_string_lossy().into_owned())}else if self.synthetic{ui.file(ui.host.home.join("Tour/bench.mp4").to_string_lossy().into_owned())}
                else if std::env::var_os("MIO_DESKTOP_CONTROLS").is_some(){
                    ui.file(ui.host.home.join("Tour/controls.recorduo").to_string_lossy().into_owned())
                }else{ui.proof_open_tour()?}
            }
            1 if ready&&ui.editing()&&ms>100=>{self.serial=ui.rev();self.check=ui.status()["backend"]=="D3D11 / HLSL";if std::env::var_os("MIO_PROBE_REMOVAL").is_some(){ui.force_reset=true;}}
            2 if ms>600&&ready=>{
                self.rect=target(ui,"scrub")?;
                post(ui,WM_LBUTTONDOWN,self.rect.0+self.rect.2*0.15,self.rect.y());
            }
            3 if ms>250&&ui.drag()=="scrub"=>{self.frames=ui.pin_count;self.base=resources();self.peak=self.base.1;}
            4=>{
                let u=ms as f32/2880.;
                if self.last<180{
                    if ms>=self.last*16{
                        self.last+=1;
                        let t=(self.last%60)as f32/30.;
                        let pos=0.15+0.70*(1.-(t-1.).abs());
                        post(ui,WM_MOUSEMOVE,self.rect.0+self.rect.2*pos,self.rect.y());
                    }
                    return Ok(())
                }
                if u<1.{return Ok(())}
                self.scrub_target=ui.duration()*0.15;
                post(ui,WM_LBUTTONUP,self.rect.0+self.rect.2*0.15,self.rect.y());
            }
            5 if ready&&ui.drag().is_empty()&&(ui.time()-self.scrub_target).abs()<0.065=>{
                if ui.pin_count-self.frames<10{return Err("playhead updates stalled".into())}
                if (ui.status()["time"].as_f64().unwrap_or(-1.)-ui.time()).abs()>0.0001{return Err("released frame time mismatch".into())}
                if self.compare{
                    self.next(ui);
                    self.phase=27;
                    self.token.store(27,Ordering::Release);
                    return Ok(())
                }
                let r=target(ui,"stage")?;self.aspect=r.2/r.3;
                self.rect=target(ui,"right_div")?;
                post(ui,WM_LBUTTONDOWN,self.rect.x(),self.rect.y());
            }
            6|8=>{
                if ms<680{if ms<self.last+8{return Ok(())}self.last=ms;
                    let delta=(ms as f32*0.013).sin()*49.;
                    post(ui,WM_MOUSEMOVE,self.rect.x()+if self.phase==6{delta}else{0.},self.rect.y()+if self.phase==8{delta}else{0.});
                    return Ok(())
                }
                post(ui,WM_LBUTTONUP,self.rect.x(),self.rect.y());
            }
            7 if ms>320=>{self.rect=target(ui,"timeline_div")?;post(ui,WM_LBUTTONDOWN,self.rect.x(),self.rect.y());}
            9 if ms>120=>click(ui,"play")?,
            10 if ms>1650=>{if !ui.playing()&&ui.time()+0.01<ui.duration(){return Err("playback stopped".into())}key(ui,32)}
            11 if ms>330&&ready&&!ui.playing()=>click(ui,"panel:mark")?,
            12 if ms>310=>click(ui,"tool:rect")?,
            13 if ms>260=>{
                self.rect=target(ui,"stage")?;
                post(ui,WM_LBUTTONDOWN,self.rect.0+self.rect.2*0.3,self.rect.1+self.rect.3*0.31);
                post(ui,WM_MOUSEMOVE,self.rect.x(),self.rect.y());
                post(ui,WM_LBUTTONUP,self.rect.x(),self.rect.y());
            }
            14 if ready&&ui.rev()>self.serial&&ms>90=>{
                self.serial=ui.rev();
                post(ui,WM_LBUTTONDOWN,self.rect.0+self.rect.2*0.4,self.rect.1+self.rect.3*0.4);
            }
            15=>{
                if ms<950{if ms<self.last+8{return Ok(())}self.last=ms;
                    let x=self.rect.0+self.rect.2*(0.4+ms as f32/6000.);
                    let y=self.rect.1+self.rect.3*(0.4+(ms as f32/160.).sin()*0.1);
                    post(ui,WM_MOUSEMOVE,x,y);return Ok(())
                }
                post(ui,WM_LBUTTONUP,self.rect.0+self.rect.2*0.56,self.rect.1+self.rect.3*0.38);
            }
            16 if ready&&ui.rev()>self.serial&&ms>350=>{self.serial=ui.rev();click(ui,"undo")?}
            17 if ready&&ui.rev()>self.serial&&ms>80=>{click(ui,"panel:caption")?;}
            18 if ms>440=>click(ui,"crop")?,
            19 if ms>100&&ui.hits.iter().any(|h|h.id=="crop_box")=>{key(ui,27)}
            20 if ms>120&&ui.popup().is_empty()=>{ui.force_reset=true;}
            21 if ms>160&&ui.resets>0&&ready=>click(ui,"export")?,
            22 if ms>310&&ui.popup()=="export"=>key(ui,27),
            23 if ms>100&&ui.popup().is_empty()=>{
                if ui.proof()["right"]!="motion"{click(ui,"panel:motion")?}
            }
            24 if ms>300=>{
                if controls::reveal(self,ui,ms,"panel:motion","theme")?{return Ok(())}
                click(ui,"theme")?;
            }
            25 if ms>150=>click(ui,"menu:1")?,
            26 if ms>280=>key(ui,27),
            27 if !self.compare&&std::env::var_os("MIO_DESKTOP_CONTROLS").is_some()&&ms>400=>{}
            28..=98=>if !controls::step(self,ui,ms).map_err(|e|format!("control {}: {e}",self.phase))?{return Ok(())}
            99 if ms>400&&ready=>{
                self.rect=target(ui,"stage")?;
                let r=self.rect;
                self.serial=ui.rev();
                post(ui,WM_LBUTTONDOWN,r.0+r.2*0.14,r.1+r.3*0.82);
            }
            100=>{
                let r=self.rect;
                if ms<950{
                    if ms<self.last+8{return Ok(())}
                    self.last=ms;
                    let t=ms as f32/950.;
                    post(ui,WM_MOUSEMOVE,r.0+r.2*(0.14+t*0.55),r.1+r.3*(0.82-t*0.39));return Ok(())
                }
                post(ui,WM_LBUTTONUP,r.0+r.2*0.69,r.1+r.3*0.43);
            }
            101 if ms>450&&ready=>{
                if self.serial+1!=ui.rev()||ui.proof()["corner"]!= -1{return Err(format!("webcam move not committed once ({}, {}, {})",self.serial,ui.rev(),ui.proof()))}
                self.serial=ui.rev();click(ui,"undo")?;
            }
            102 if ms>400&&ready=>{
                if self.serial+1!=ui.rev()||ui.proof()["corner"]!= 2{return Err("webcam undo did not restore placement".into())}
            }
            103..=116=>if !controls::step(self,ui,ms)?{return Ok(())}
            117..=162=>if !workspace::step(self,ui,ms)?{return Ok(())}
            163..=185=>if !parity::step(self,ui,ms)?{return Ok(())}
            186..=209=>if !widgets::step(self,ui,ms)?{return Ok(())}
            210..=221=>if !marks::step(self,ui,ms).map_err(|e|format!("marks phase {} {e}",self.phase))?{return Ok(())}
            222..=253=>if !timeline::step(self,ui,ms).map_err(|e|format!("timeline phase {} {e}",self.phase))?{return Ok(())}
            254..=273=>if !ranges::step(self,ui,ms).map_err(|e|format!("range phase {} {e}",self.phase))?{return Ok(())}
            27|274 if ms>if self.compare||self.phase>=274{160}else{4300}=>{
                self.token.store(u32::MAX,Ordering::Release);
                let mut visual=json!(null);
                if let Some(worker)=self.observer.take(){
                    let samples=worker.join().map_err(|_|"WGC failed")??;
                    let changes=|phase:u32,video:bool|{
                        let mut n=0;let mut last=None;
                        for (_,_,x,v,_)in samples.iter().filter(|s|s.0==phase){
                            let val=if video{*v}else{*x as u64};
                            if val!=0||video{if let Some(v)=last{if val.abs_diff(v)>if video{0}else{4}{n+=1;last=Some(val)}}else{last=Some(val)}}
                        }n
                    };
                    let mut frames=0;let mut empty=0;let mut seams=0;let mut aspect=0f64;
                    for &(_,_,_,_,(w,h,holes)) in samples.iter().filter(|s|matches!(s.0,6|8)&&ui.w==1280.&&ui.h==800.){
                        frames+=1;
                        if w==0||h==0{empty+=1;continue}
                        aspect=aspect.max((w as f64/h as f64-4./3.).abs());
                        if holes>0{seams+=1}
                    }
                    let mut gaps=Vec::new();let mut before=None;let mut old=0;
                    for &(_,t,x,_,_) in samples.iter().filter(|s|s.0==4&&s.2!=0){
                        if x.abs_diff(old)>4{if let Some(at)=before{gaps.push(t-at)}before=Some(t);old=x;}
                    }
                    gaps.sort_unstable();
                    visual=json!({"samples":samples.len(),"pinIntervalP95ms":gaps.get(gaps.len()*95/100),"resizeFrames":frames,"emptyFrames":empty,"darkLines":seams,"imageAspectDelta":aspect,"pinChanges":changes(4,false),"scrubPreview":changes(4,true),"playback":changes(10,true),"stageDrag":changes(15,true),"cameraDrag":changes(100,true)});
                    let _=std::fs::write(ui.host.profile().join("samples.json"),serde_json::to_vec(&samples).unwrap());
                }
                self.costs.sort_by(|a,b|a.total_cmp(b));
                let p95=self.costs.get(self.costs.len()*95/100).copied();
                let metrics=json!({"adapter":self.gpu,"compare":self.compare,"controls":self.phase==274&&self.marks.len()==274,"playbackTiming":ui.host.preview.cadence(),"cpuMs":resources().0.saturating_sub(self.base.0),"native":self.check,"backend":ui.status()["backend"],"synthetic":self.synthetic,"workingPeakMiB":self.peak,"idleMiB":resources().1,"baseMiB":self.base.1,"uiSubmitP95ms":p95,"count":self.costs.len(),"resets":ui.resets,"injectedCreate":ui.injected_create,"resizeLayouts":self.layouts,"resizeLoading":self.reloading,"layoutAspectDelta":self.drift,"timelineTarget":self.scrub_target,"visual":visual,"phases":self.marks});
                std::fs::write(ui.host.profile().join("desktop.json"),serde_json::to_vec_pretty(&metrics).unwrap()).map_err(|e|e.to_string())?;
                ui.exit=true;return Ok(())
            }
            _=>return Ok(())
        }
        self.next(ui);
        if self.phase==2&&std::env::var_os("MIO_DESKTOP_WIDGETS").is_some(){
            self.phase=186;self.token.store(186,Ordering::Release);
        }else if self.phase==2&&std::env::var_os("MIO_DESKTOP_TIMELINE").is_some(){
            self.phase=222;self.token.store(222,Ordering::Release);
        }else if self.phase==2&&std::env::var_os("MIO_DESKTOP_MARKS").is_some(){
            self.phase=210;self.token.store(210,Ordering::Release);
        }else if self.phase==2&&std::env::var_os("MIO_DESKTOP_RANGES").is_some(){
            self.phase=254;self.token.store(254,Ordering::Release);
        }
        Ok(())
    }
}
impl Drop for Probe{fn drop(&mut self){self.token.store(u32::MAX,Ordering::Release);if let Some(worker)=self.observer.take(){let _=worker.join();}}}

