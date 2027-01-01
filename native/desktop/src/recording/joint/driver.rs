use super::*;
use crate::ui::Ui;
use std::{cell::RefCell,os::windows::process::CommandExt,process::Command};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

struct Driver {
    step:u8,
    restart_step:u8,
    device_step:u8,
    ready_since:Option<Instant>,
    export_step:u8,
    project:PathBuf,
    split:f64,
    since:Instant,
    count:Vec<u64>,
    paused:f64,
}

thread_local!{
    static RUN:RefCell<Driver>=RefCell::new(Driver{step:0,restart_step:0,device_step:0,ready_since:None,export_step:0,project:PathBuf::new(),split:0.,since:Instant::now(),count:vec![],paused:0.});
}

pub(crate) fn advance(ui:&mut Ui){
    if active(){ RUN.with_borrow_mut(|d|d.tick(ui)) }
}
pub(super) fn completed(){
    let expected=if restart_only(){(14,4,0,0)}else{(19,0,10,if with_audio(){4}else{0})};
    RUN.with_borrow(|d|assert_eq!((d.step,d.restart_step,d.export_step,d.device_step),expected));
    assert!(!devices::armed());
}

fn style(ui:&Ui,bar:bool){
    let mut affinity=0;
    unsafe{
        assert_ne!(GetWindowDisplayAffinity(ui.hwnd(),&mut affinity),0);
        assert_eq!(GetWindowLongW(ui.hwnd(),GWL_EXSTYLE)as u32 & WS_EX_TOPMOST !=0,bar||ui.compact_home());
    }
    assert_eq!(affinity,if bar{0x11}else{0});
    assert_eq!(ui.hud(),bar);
}
fn click(ui:&Ui,id:&str){
    press(ui,id,WM_LBUTTONDOWN)
}
fn press(ui:&Ui,id:&str,down:u32){
    let r=ui.hits.iter().find(|h|h.id==id).unwrap_or_else(||panic!("Missing {id}")).r;
    assert_eq!(ui.hit(r.x(),r.y()).unwrap().id,id);
    let point=((r.y()*ui.dpi).round()as isize)<<16|(r.x()*ui.dpi).round()as isize;
    for (m,w) in [(down,1),(WM_LBUTTONUP,0)] {
        assert_ne!(unsafe{PostMessageW(ui.hwnd(),m,w,point)},0);
    }
}

impl Driver{
    // Menu rows replace home hits while open. Off is row 0, the only
    // generated endpoint is row 1. Wait for both asynchronous selections.
    fn select_audio(&mut self,ui:&Ui,home:bool)->bool {
        if ui.busy || ui.editing() || ui.hud() || !ui.popup().is_empty(){return false}
        let picker=|key:&str|ui.proof_menu(key).as_deref()==Some("menu:0")
            && ui.hits.iter().any(|h|h.id=="menu:1");
        match self.device_step{
            0 if home=>{devices::arm(true);click(ui,"speakers");}
            1 if picker("device:speakers")=>click(ui,"menu:1"),
            2 if home && devices::ready(ui,Kind::Speakers)=>click(ui,"microphone"),
            3 if picker("device:microphone")=>click(ui,"menu:1"),
            4 if home && devices::ready(ui,Kind::Speakers) && devices::ready(ui,Kind::Microphone)=>{
                // Leave two 45-ms UI meter polls after the endpoint is ready.
                if self.ready_since.get_or_insert_with(Instant::now).elapsed()<Duration::from_millis(100){return false}
                eprintln!("Generated meters ready: {}",capture_levels(&ui.host.recorder));
                return true
            }
            _=>return false
        }
        self.device_step+=1;
        false
    }
    // Preserve the recorder checkpoints. Extend the interval after Undo,
    // including a real save, recent-row double click and export window.
    fn edit_and_export(&mut self,ui:&Ui,elapsed:u128,home:bool) {
        if ui.busy{return}
        let proof=ui.proof();
        let has=|id:&str|ui.hits.iter().any(|h|h.id==id);
        let editor=ui.editing() && ui.popup().is_empty();
        match self.export_step{
            0 if editor && ui.time()>0.2 && ui.time()<ui.duration()-0.2=>{
                assert_eq!(proof["clips"],1);
                click(ui,"split");
            }
            1 if editor && proof["clips"]==2=>{
                let lock=ui.host.editor.lock().unwrap();
                let e=lock.as_ref().unwrap();
                // Save must be in place. Never invoke a Save As dialog.
                assert!(e.dirty());
                assert_eq!(e.destination.as_ref(),Some(&e.path));
                assert_eq!(e.path.parent(),ui.host.videos.as_deref());
                self.project=e.path.clone();
                self.split=proof["cut"].as_f64().unwrap();
                assert!((self.split-ui.duration()*0.5).abs()<0.03);
                click(ui,"save");
            }
            2 if editor=>{
                let lock=ui.host.editor.lock().unwrap();
                let e=lock.as_ref().unwrap();
                assert!(!e.dirty());
                assert_eq!(self.project,e.path);
                let saved=store::load(&self.project).unwrap();
                assert_eq!(saved.timeline.clips().len(),2);
                assert!((saved.timeline.start_of(1)-self.split).abs()<1e-6);
                assert!(!ui.host.recovery().exists());
                click(ui,"home");
            }
            3 if home && ui.compact_home() && has("library")=>{
                click(ui,"library");
                return
            }
            3 if home && elapsed>120 && has("recent:0")=>{
                let h=ui.hits.iter().find(|h|h.id=="recent:0").unwrap();
                assert_eq!(Path::new(&h.tip),self.project);
                assert!(self.project.is_file());
                click(ui,"recent:0");
                press(ui,"recent:0",WM_LBUTTONDBLCLK);
            }
            4 if editor && ui.status()["ready"]==true=>{
                assert_eq!(proof["clips"],2);
                assert!((proof["cut"].as_f64().unwrap()-self.split).abs()<1e-6);
                assert_eq!(ui.host.editor.lock().unwrap().as_ref().unwrap().path,self.project);
                click(ui,"export");
            }
            5 if ui.popup()=="export" && has("out_set:shortEdge:720")=>{
                assert_eq!(proof["format"],"mp4");
                assert_eq!(proof["shortEdge"],1080);
                assert_eq!(proof["fps"],60);
                click(ui,"out_set:shortEdge:720");
            }
            6 if ui.popup()=="export" && proof["shortEdge"]==720=>{
                assert_eq!(proof["format"],"mp4");
                assert_eq!(proof["fps"],60);
                click(ui,"ok");
            }
            7 if ui.popup()=="progress"=>{
                let v=crate::movie::export_status(&ui.host);
                assert!(matches!(v["state"].as_str(),Some("running"|"done")),"{v}");
                if v["state"]!="done" || !has("cancel"){return}
                assert_eq!(v["progress"],1.);
                assert_eq!(v["path"],json!(ui.host.home.join("joint-export.mp4")));
                assert_eq!(v["report"]["has_audio"],with_audio());
                assert_eq!(v["report"]["frames"],mio_export::frame_count(ui.duration(),60));
                eprintln!("export report {} frames via {} audio={}",v["report"]["frames"],v["report"]["codec"],v["report"]["has_audio"]);
                // Done closes the modal. The other action would launch Explorer.
                click(ui,"cancel");
            }
            8 if editor=>{
                verify_export(&ui.host,&self.project);
                click(ui,"home");
            }
            9 if home && elapsed>120=>{
                assert!(ui.host.editor.lock().unwrap().is_none());
                assert!(ui.editor_released());
                self.device_step=0;
                self.ready_since=None;
            }
            _=>return
        }
        eprintln!("recorder_hud export_step {} +{} ms",self.export_step,elapsed);
        self.export_step+=1;
        self.since=Instant::now();
    }
    // Restart stays in the same HUD. Change the generated window only after
    // the first take was closed, so leaked frames in the new file are visible.
    fn restart(&mut self,ui:&Ui,status:&Value,seconds:f64){
        let has=|id:&str|ui.hits.iter().any(|h|h.id==id);
        match self.restart_step {
            0 if status["stage"]=="recording" && seconds>0.9 && has("restart_capture")=>{
                assert_eq!(self.count,[3,2,1]);
                style(ui,true);
                click(ui,"restart_capture");
            }
            1 if ui.popup()=="confirm" && has("ok") && has("cancel")=>{
                assert_eq!(ui.proof()["focus"],"cancel");
                self.count.clear();
                click(ui,"ok");
            }
            2 if status["countdown"]==3 && ui.popup().is_empty() && has("stop_capture")
                && !has("pause_capture") && !has("restart_capture")=>{
                style(ui,true);
                assert_eq!(seconds,0.);
                let mut files=fs::read_dir(ui.host.videos.as_ref().unwrap()).unwrap()
                    .map(|v|v.unwrap().path()).filter(|p|p.extension().is_some_and(|e|e=="mp4"));
                let video=files.next().expect("first take retained during restart");
                assert!(files.next().is_none() && fs::metadata(&video).unwrap().len()>0);
                self.project=video.with_extension("recorduo");
                source::send(source::GREEN);
            }
            3 if status["stage"]=="recording" && seconds>0. && has("restart_capture")=>{
                assert_eq!(self.count,[3,2,1]);
                assert!(self.project.with_extension("mp4").is_file());
                style(ui,true);
            }
            _=>return
        }
        eprintln!("recorder_hud restart_step {} stage={} countdown={} active={seconds:.3}",self.restart_step,status["stage"],status["countdown"]);
        self.restart_step+=1;
        self.since=Instant::now();
    }
    fn tick(&mut self,ui:&mut Ui){
        assert!(!ui.playing(),"Generated recording test never plays or auditions");
        let elapsed=self.since.elapsed().as_millis();
        let status=hud::capture_status(&ui.host.recorder).unwrap_or(Value::Null);
        if let Some(n)=status["countdown"].as_u64(){
            assert_eq!(status["hotkeys"],0);
            if n>0 && self.count.last()!=Some(&n){ self.count.push(n); }
        }
        let running=status["stage"]=="recording";
        let seconds=status["elapsed"].as_f64().unwrap_or_default();
        let has=|id:&str|ui.hits.iter().any(|h|h.id==id);
        let home=!ui.busy&&!ui.editing()&&!ui.hud()&&ui.popup().is_empty()
            &&ui.hits.iter().any(|h|h.id=="source" && h.tip==target().unwrap().name);
        assert!(elapsed<15000 && ui.status_error.is_empty(),
            "Step {} restart {} timeout/error: {} {:?} {}",self.step,self.restart_step,ui.status_error,status,ui.popup());
        if self.step==5 && self.restart_step<4 && restart_only(){
            self.restart(ui,&status,seconds);
            return
        }
        if self.step==16 && self.export_step<10{
            self.edit_and_export(ui,elapsed,home);
            return
        }
        if ((self.step==4 && elapsed>150) || (self.step==16 && elapsed>120))
            && with_audio() && !self.select_audio(ui,home){return}
        let before_pause=if with_audio(){2.6}else{0.7};
        let after_pause=if with_audio(){2.6}else{0.65};
        match self.step{
            0 if home && ui.proof()["countdown"]==3=>{
                assert_eq!(ui.proof()["keys"],false);
                click(ui,"record");
            }
            1 if ui.hud() && status["countdown"]==3 && has("stop_capture")=>{
                style(ui,true);
                assert!(!has("pause_capture"));
                click(ui,"stop_capture");
            }
            2 if home && elapsed>100=>{
                style(ui,false);
                self.count.clear();
                click(ui,"record");
            }
            3 if !ui.busy && ui.popup()=="capture_notice" && has("ok")=>{
                assert_eq!(self.count,[3,2,1]);
                assert!(!ui.editing());
                style(ui,false);
                let dir=ui.host.videos.as_ref().unwrap();
                assert_eq!(fs::read(dir).unwrap(),b"occupied");
                fs::rename(dir,ui.host.home.join("occupied-test-name")).unwrap();
                click(ui,"ok");
            }
            4 if home && elapsed>150=>{
                self.count.clear();
                click(ui,"record");
            }
            5 if running && seconds>before_pause && has("pause_capture")=>{
                assert_eq!(self.count,[3,2,1]);
                if with_audio(){
                    devices::arm(false);
                    assert!(ui.host.recorder.meters.lock().unwrap().iter().all(Option::is_none));
                }
                style(ui,true);
                click(ui,"pause_capture");
            }
            6 if status["stage"]=="paused" && status["changing"]==false && has("pause_capture")=>{
                self.paused=seconds;
                source::send(source::RED);
                click(ui,"min");
            }
            7 if unsafe{IsIconic(ui.hwnd())}!=0 && elapsed>420=>{
                assert_eq!(self.paused,seconds);
                source::send(source::GREEN);
                hud::toggle_window(&(ui.hwnd()as isize));
            }
            8 if unsafe{IsIconic(ui.hwnd())}==0 && elapsed>140 && has("pause_capture")=>{
                assert_eq!(self.paused,seconds);
                style(ui,true);
                click(ui,"pause_capture");
            }
            9 if running && seconds>self.paused+after_pause && has("discard_capture")=>{
                click(ui,"discard_capture");
            }
            10 if ui.popup()=="confirm" && has("cancel")=>{
                assert_eq!(ui.proof()["focus"],"cancel");
                click(ui,"cancel");
            }
            11 if ui.popup().is_empty() && running && has("stop_capture")=>{
                click(ui,"stop_capture");
            }
            12 if ui.editing() && !ui.busy && ui.popup().is_empty() && ui.status()["ready"]==true=>{
                style(ui,false);
                assert_eq!(ui.proof()["right"],"cursor");
                assert_eq!(ui.proof()["clips"],1);
                {
                    let editor=ui.host.editor.lock().unwrap();
                    let e=editor.as_ref().unwrap();
                    verify_tracks(e.history.current(),&e.path,with_audio());
                    if restart_only(){
                        assert_ne!(e.path,self.project);
                        for ext in ["mp4","recorduo","miopointer"] {
                            assert!(!self.project.with_extension(ext).try_exists().unwrap());
                        }
                    }
                }
                click(ui,if restart_only(){"home"}else{"scrub"});
            }
            13 if restart_only() && home && elapsed>120 && has("record")=>{
                assert!(ui.compact_home() && ui.editor_released());
                assert!(ui.host.recorder.current().is_err() && ui.host.editor.lock().unwrap().is_none());
                style(ui,false);
                ui.exit=true;
            }
            13 if !restart_only() && ui.time()>0.2 && ui.time()<ui.duration()-0.2=>click(ui,"split"),
            14 if !ui.busy && ui.proof()["clips"]==2=>click(ui,"undo"),
            15 if !ui.busy && ui.proof()["clips"]==1=>click(ui,"scrub"),
            16 if home && elapsed>120=>{
                self.count.clear();
                click(ui,"record");
            }
            17 if running && seconds>=3.05=>{
                assert_eq!(self.count,[3,2,1]);
                if with_audio(){
                    devices::arm(false);
                    assert!(ui.host.recorder.meters.lock().unwrap().iter().all(Option::is_none));
                }
                source::send(source::END);
            }
            18 if !ui.busy && ui.editing() && ui.popup()=="capture_notice" && has("ok")=>{
                assert!(ui.duration()>1.);
                style(ui,false);
                ui.exit=true;
            }
            _=>return
        }
        eprintln!("recorder_hud step {} +{} ms stage={} active={seconds:.3}",self.step,elapsed,status["stage"]);
        self.step+=1;
        self.since=Instant::now();
    }
}

fn verify_tracks(model:&Model,project:&Path,audio:bool) {
    let d=&model.metadata;
    assert_eq!(d["HasAudio"],audio);
    assert_eq!(d["SystemAudio"],audio);
    assert!(d["Webcam"].is_null());
    let mic=mio_capture::files::microphone(&project.with_extension("mp4"));
    if audio {
        assert_ne!(d["SourceMuted"],true);
        assert_eq!(d["Volume"].as_f64().unwrap_or(1.),1.);
        assert_eq!(d["Microphone"]["Path"],json!(mic));
        assert_eq!(d["Microphone"]["Muted"],false);
        assert_eq!(d["Microphone"]["Volume"].as_f64(),Some(1.));
        assert!(mic.is_file() && fs::metadata(&mic).unwrap().len()>0);
    }else{
        assert!(d["Microphone"].is_null());
        assert!(!mic.try_exists().unwrap());
    }
}

pub(super) fn verify(host:&Host){
    let folder=host.videos.as_ref().unwrap();
    let mut docs:Vec<_>=fs::read_dir(folder).unwrap().map(|v|v.unwrap().path())
        .filter(|v|v.extension().is_some_and(|e|e=="recorduo")).collect();
    docs.sort();
    assert_eq!(docs.len(),if restart_only(){1}else{2});
    for (i,p) in docs.iter().enumerate(){
        let video=p.with_extension("mp4");
        let model=store::load(p).unwrap();
        assert_eq!(model.metadata["Source"],json!(video));
        verify_tracks(&model,p,with_audio());
        assert_eq!(model.metadata["Scene"]["Padding"].as_f64(),Some(0.));
        assert_ne!(model.metadata["ShowAllKeys"],true);
        assert!(model.visual[0].is_empty());
        assert_eq!(mio_pointer::load(&p.with_extension("miopointer"),model.source_duration).unwrap(),pointer());
        assert_eq!(model.timeline.clips().len(),if i==0 && !restart_only(){2}else{1});
        if i==1 || restart_only(){
            let recovered=frames(host,&video,(320,180),with_audio());
            if with_audio(){super::audio::verify_recovery(host,p,recovered.len())}
            assert!(recovered.len()>60 && recovered.iter().all(|&c|c==1));
        }
    }
}

fn verify_export(host:&Host,project:&Path){
    let source=frames(host,&project.with_extension("mp4"),(320,180),with_audio());
    let output=frames(host,&host.home.join("joint-export.mp4"),(1280,720),with_audio());
    let change=source.partition_point(|&color|color==0);
    assert!(change>=15 && change+15<=source.len());
    assert!(source[change..].iter().all(|&color|color==1));
    // The second split is saved at normal speed with no removed time.
    // Compare every decoded frame, including both sides of the edit.
    assert_eq!(source,output,"frame count or color transition changed after export");
    if with_audio(){super::audio::verify(host,project,change,source.len())}
}

fn frames(host:&Host,video:&Path,size:(u32,u32),audio:bool)->Vec<u8>{
    let media=host.codecs().unwrap().probe(video).unwrap();
    assert_eq!(media.has_audio,audio);
    assert!((media.fps-60.).abs()<0.1);
    assert_eq!((media.width,media.height),size);
    let ffmpeg=host.ffmpeg_dir();
    let out=Command::new(ffmpeg.join("ffmpeg.exe")).creation_flags(0x08000000)
        .current_dir(&ffmpeg).env_remove("FFREPORT")
        .args(["-v","error","-nostdin","-protocol_whitelist","file","-i"]).arg(video)
        .args(["-vf","crop=32:32,scale=1:1","-pix_fmt","rgb24","-fps_mode","passthrough",
            "-frames:v","480","-f","rawvideo","pipe:1"])
        .output().unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout.len()%3,0);
    let mut count=[0;3];
    let labels:Vec<u8>=out.stdout.chunks_exact(3).map(|rgb|{
        let index=match rgb{
            [0..=50,0..=50,200..=255]=>0,
            [0..=50,200..=255,0..=50]=>1,
            [200..=255,0..=50,0..=50]=>2,
            _=>panic!("Unexpected generated frame: {rgb:?}")
        };
        count[index]+=1;
        index as u8
    }).collect();
    eprintln!("{size:?} 60 fps {:.3} s · blue/green/paused red {count:?}",media.duration);
    assert!(count[1]>=15 && count[2]==0);
    assert!(labels.len()<480 && (media.duration*60.-labels.len()as f64).abs()<0.05);
    labels
}
