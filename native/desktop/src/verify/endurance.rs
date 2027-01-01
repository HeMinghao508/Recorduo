//! Only a generated clip in the disposable --smoke package is opened here.
use super::*;
impl Probe {
    pub(super) fn endurance(&mut self,ui:&mut Ui,ms:u64,cycles:usize)->Result<(),String> {
        if !ui.host.smoke||self.observer.is_some()||ms>24000||!ui.status_error.is_empty() {
            return Err(format!("4K phase {} failed: {} {}",self.phase,ui.status_error,ui.status()));
        }
        let ready=ui.status()["ready"]==true&&!ui.busy;
        match self.phase {
            0 if ms>300=>{
                self.base=resources();
                ui.file(ui.host.home.join("Tour/endurance.mp4").to_string_lossy().into_owned());
            }
            1 if ready&&ui.editing()=>{
                if ui.status()["backend"]!="D3D11 / HLSL"{return Err("native renderer unavailable".into())}
                let size=ui.host.preview.layer.lock().unwrap().as_ref().map(|(_,w,h)|(*w,*h));
                if size!=Some((3840,2160)){return Err(format!("unexpected output dimensions {size:?}"))}
                click(ui,"play")?;
            }
            p if p>=2 && p%2==0 && ms>=500 && ready&&!ui.playing()&&ui.time()>=ui.duration()-0.002=>{
                let cadence=ui.host.preview.cadence();
                if cadence["intervals"].as_u64().unwrap_or(0)<1 {return Err("No playback timing samples".into())}
                self.next(ui);
                self.marks.last_mut().unwrap()["cadence"]=cadence;
                return Ok(())
            }
            p if p>2 && p%2==1 && (ms>=if p as usize>2*cycles{11000}else{4800})=>{
                self.next(ui);
                if p as usize>2*cycles {
                    let data=json!({"width":3840,"height":2160,"rate":60,"duration":ui.duration(),"adapter":self.gpu,
                        "elapsedMs":self.start.elapsed().as_millis()as u64,"peakMiB":self.peak,"idleMiB":resources().1,
                        "cycles":cycles,"resets":ui.resets,"phases":self.marks});
                    std::fs::write(ui.host.profile().join("endurance.json"),serde_json::to_vec_pretty(&data).unwrap()).map_err(|e|e.to_string())?;
                    ui.exit=true;
                }else{
                    click(ui,"play")?;
                }
                return Ok(())
            }
            _=>return Ok(())
        }
        self.next(ui);
        Ok(())
    }
}
