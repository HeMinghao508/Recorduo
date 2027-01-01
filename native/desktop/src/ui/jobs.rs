use super::*;
use std::sync::mpsc::{sync_channel,Receiver,SyncSender};
use std::thread::JoinHandle;
// IDs are unique for the lifetime of a descriptor. A cut that keeps its
// original media can reuse its waveform, even across undo and redo.
const MAX_VISIBLE:usize=256;
const CONCURRENT_READS:usize=2;
#[derive(Default)]
pub(super) struct WavePlan{
    wanted:Vec<u64>, queued:Vec<u64>, failed:Vec<u64>,
}
impl WavePlan{
    pub(super) fn begin(&mut self,index:&Value){
        self.wanted.clear();
        if let Some(id)=index["film"].as_u64(){self.want(id)}
        for channel in array(&index["recorded"]){
            if let Some(id)=channel["id"].as_u64(){self.want(id)}
        }
    }
    pub(super) fn want(&mut self,id:u64){
        if self.wanted.len()<MAX_VISIBLE&&!self.wanted.contains(&id){self.wanted.push(id)}
    }
    pub(super) fn done(&mut self,id:u64,ok:bool)->bool{
        if !self.queued.contains(&id){return false}
        self.queued.retain(|&n|n!=id);
        if !ok&&self.wanted.contains(&id){self.failed.push(id)}
        ok&&self.wanted.contains(&id)
    }
}
impl LaneState {
    pub(super) fn queue_media(&mut self,mut send:impl FnMut(u64)->bool){
        let plan=&mut self.reads;
        plan.failed.retain(|id|plan.wanted.contains(id));
        if self.waves.len()>=MAX_VISIBLE-CONCURRENT_READS {
            self.waves.retain(|id,_|plan.wanted.contains(id));
        }
        for &id in &plan.wanted {
            if plan.queued.len()>=CONCURRENT_READS { break }
            if plan.failed.contains(&id)||plan.queued.contains(&id)||self.waves.contains_key(&id)
                || self.index["film"]==id&&!self.atlas.is_empty(){continue}
            if !send(id){break}
            plan.queued.push(id);
        }
    }
}
pub struct Request{op:String,args:Value,block:bool}
impl Request{
    fn document(&self)->bool{
        matches!(self.op.as_str(),"open_file"|"open_demo"|"open_given"|"open_recent"|"save_document")
    }
}
pub struct Answer{job:Request,result:Result<Value,String>,bytes:Vec<u8>}

#[derive(Default)]
struct WallpaperRead {
    pending: bool,
    failures: u8,
}
fn read_wallpaper(host:&crate::Host, key:&str, pixels:&mut Vec<u8>)->Result<Value,String>{
    use std::io::Read;
    let Some(&(name,_,_))=mio_scene::native::WALLPAPERS.iter().find(|v|v.0==key)else{return Err("无效壁纸".into())};
    let mut encoded=Vec::new();
    std::fs::File::open(host.home.join("Wallpapers").join(format!("{name}.jpg")))
        .and_then(|f|f.take(64*1024*1024+1).read_to_end(&mut encoded)).map_err(|e|e.to_string())?;
    let (w,h,bgra)=mio_skia::decode_bgra(&encoded,[144,144]).map_err(|e|e.to_string())?;
    if !(1..=2048).contains(&w)||!(1..=2048).contains(&h)||bgra.len()!=(w*h*4)as usize{
        return Err("壁纸缩略图无效".into());
    }
    *pixels=bgra;
    Ok(json!([w,h]))
}

// One optional decode on the existing media thread. Changing the requested
// revision cancels queued reads and invalidates a result already in flight.
#[derive(Default)]
struct ScenePlan{
    active:std::sync::Arc<std::sync::atomic::AtomicU64>,pending:Option<u64>,
    cached:Option<u64>,failed:Option<u64>,
    wallpapers:[WallpaperRead;mio_scene::native::WALLPAPERS.len()],
}
impl ScenePlan{
    fn target(&mut self,revision:u64,tag:Option<u64>)->bool{
        let target=if tag.is_some(){revision}else{0};
        if self.active.swap(target,std::sync::atomic::Ordering::Release)!=target{self.failed=None}
        if self.cached!=tag{self.cached=None}
        self.cached.is_some()
    }
    fn queue(&mut self,mut send:impl FnMut(u64)->bool){
        let rev=self.active.load(std::sync::atomic::Ordering::Acquire);
        if rev>0&&self.cached.is_none()&&self.pending.is_none()&&self.failed!=Some(rev)&&send(rev){
            self.pending=Some(rev);
        }
    }
    fn finish(&mut self,rev:u64,tag:Option<u64>,ok:bool)->bool{
        if self.pending!=Some(rev){return false}
        self.pending=None;
        if self.active.load(std::sync::atomic::Ordering::Acquire)!=rev{return false}
        if !ok{self.failed=Some(rev);return false}
        self.cached=tag;
        tag.is_some()
    }
}
fn scene_pixels(pixels:&mut [u8])->bool{
    if pixels.len()!=144*88*4{return false}
    for p in pixels.chunks_exact_mut(4){
        p.swap(0,2);
        let a=p[3]as u16;
        for c in &mut p[..3]{*c=((*c as u16*a+127)/255)as u8}
    }
    true
}
#[cfg(test)]
mod clip_speed;
#[cfg(test)]
mod media;
#[test]
fn stalled_model_worker_does_not_hold_edits_or_release_their_busy_state() {
    let (host, _) = crate::captions::test_files::generated_project();
    let mut ui = Ui::new(host.clone()).unwrap();
    let receive = |ui: &Ui| ui.jobs.rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(receive(&ui).job.op, "shelf_list");
    ui.screen.doc = host.editor.lock().unwrap().as_mut().unwrap().session();
    let revision = ui.rev();

    // Stall the real model worker before any I/O. The smoke host forbids network use.
    let gate = host.profile_lock.lock().unwrap();
    ui.start_speech("download");
    assert!(!ui.busy);
    ui.enqueue("caption", json!({"index":-1,"start":0.,"end":1.,"text":"editing"}));
    let edit = receive(&ui);
    assert_eq!(edit.job.op, "caption");
    assert_ne!(edit.result.as_ref().unwrap()["revision"], revision);
    drop(gate);
    let model = receive(&ui);
    assert_eq!(model.result.as_ref().unwrap_err(), "自动测试不联网");
    ui.finish(model);
    assert!(ui.busy && ui.screen.progress.is_null());
    ui.finish(edit);
    assert!(!ui.busy && ui.rev() != revision);
    ui.shutdown();
}
#[cfg(test)]
mod scene_tests{
    use super::*;
    #[test]
    fn scene_tile_single_pending_undo_and_project_switch(){
        let mut plan=ScenePlan::default();
        assert!(!plan.target(1,Some(10)));
        plan.queue(|_|false);
        plan.queue(|r|r==1);
        assert!(!plan.target(2,Some(20)));
        plan.queue(|_|panic!("only one pending thumbnail"));
        assert!(!plan.finish(1,Some(10),true));
        plan.queue(|r|r==2);
        assert!(plan.finish(2,Some(20),true));
        assert!(plan.target(3,Some(20)));
        plan.queue(|_|panic!("same background on a new edit"));
        assert!(!plan.target(4,Some(10)));
        plan.queue(|_|true);
        assert!(!plan.target(0,None));
        assert!(!plan.finish(4,Some(10),true));
        assert!(!plan.target(5,Some(10)));
        plan.queue(|_|true);
        assert!(!plan.finish(5,Some(10),false));
        plan.queue(|_|panic!("no retry loop after a decode failure"));
        assert!(!plan.target(6,Some(10)));
        plan.queue(|r|r==6);
        assert!(plan.finish(6,Some(10),true));
    }
    #[test]
    fn scene_tile_rejects_wrong_size_and_premultiplies_bgra(){
        assert!(!scene_pixels(&mut [0;12]));
        let mut bytes=[255,127,63,128].repeat(144*88);
        bytes[7]=0;
        assert!(scene_pixels(&mut bytes));
        assert_eq!(&bytes[..8],&[32,64,128,128,0,0,0,0]);
    }
}
fn first_camera(doc:&Value)->Option<(usize,f64)>{
    array(&doc["layers"]).iter().filter(|v|super::timeline::lane(v)==1)
        .map(|v|(num(&v["index"])as usize,num(&v["start"]))).min_by(|a,b|a.1.total_cmp(&b.1))
}
// A pointer release and Ctrl+Z can arrive in one Win32 message batch.
// Only replay that undo after the corresponding edit really changed history.
pub(super) struct CanvasCommit {
    revision: u64,
    pub(super) undo: bool,
}
fn canvas_revision(op: &str, args: &Value) -> Option<u64> {
    match op {
        "stage_move" if args["commit"] == true => args["view"]["revision"].as_u64(),
        "create_mark" => args["revision"].as_u64(),
        "inspect_look" if args["section"] == "inset" && args["op"] == "Move" => args["revision"].as_u64(),
        _ => None,
    }
}

pub struct Queue{
    scene:ScenePlan,
    work:Option<SyncSender<Request>>,media:Option<SyncSender<Request>>,
    model:Option<SyncSender<Request>>,
    pub rx:Receiver<Answer>,workers:Vec<JoinHandle<()>>,
}
impl Queue{
    pub fn new(h:&Shared)->Result<Self,String>{
        let (tx,rx)=sync_channel(16);
        let mut workers=vec![];
        let scene=ScenePlan::default();
        let mut start=|name:&str,bound|{
            let (send,inbox)=sync_channel::<Request>(bound);
            let host=h.clone();let tx=tx.clone();
            let active=scene.active.clone();
            let worker=std::thread::Builder::new().name(name.into()).spawn(move||{
                while let Ok(job)=inbox.recv(){
                    let mut bytes=vec![];
                    let result=crate::launch::guard(||match job.op.as_str(){
                        "window_badge"=>Ok(home::read_window_badge(&job.args,&mut bytes)),
                        "scene_tile" if job.args["revision"]!=active.load(std::sync::atomic::Ordering::Acquire)=>Ok(Value::Null),
                        "timeline_data"|"shelf_cover"|"crop_frame"|"cursor_tile"|"scene_tile"|"cursor_tool_tile"=>
                            commands::binary(&host,&job.op,job.args.clone()).map(|v|{bytes=v;Value::Null}),
                        "capture_camera"=>serde_json::from_value(job.args["device"].clone()).map_err(|e|e.to_string()).and_then(|v|crate::recording::camera::change(&host,v)).map(|_|Value::Null),
                        "wallpaper"=>read_wallpaper(&host,strv(&job.args["key"]),&mut bytes),
                        _=>commands::invoke(&host,&job.op,job.args.clone())
                    });
                    if job.document()&&let Err(e)=&result{
                        crate::launch::report_error(&host,e.clone(),Some(job.op.clone()))
                    }
                    if tx.send(Answer{job,result,bytes}).is_err(){break}
                    unsafe{PostMessageW(host.window.load(std::sync::atomic::Ordering::Acquire) as _,0x8003,0,0);}
                }
            }).map_err(|e|e.to_string())?;
            workers.push(worker);
            Ok::<_,String>(Some(send))
        };
        let work=start("native-editor",12)?;let media=start("native-thumbnails",32)?;
        // Network and model checks must not hold up edits or thumbnail reads.
        let model=start("native-speech-model",1)?;
        Ok(Self{work,media,model,rx,workers,scene})
    }
    pub fn close(&mut self){
        self.scene.target(0,None);
        self.model.take();self.media.take();self.work.take();
        while self.workers.iter().any(|h|!h.is_finished()){let _=self.rx.recv_timeout(Duration::from_millis(20));}
        for h in self.workers.drain(..){let _=h.join();}
    }
}
impl Ui{
    pub fn shutdown(&mut self){
        self.finish_project_transition();
        self.persist_pauses();
        self.host.recorder.request_exit();
        self.release_overlay();self.host.crop.cancel(None);
        self.host.shelf.stop();
        self.host.speech.cancel(None);
        self.host.movie.cancel(true);
        crate::overview::retire_assets(&self.host);
        self.jobs.close();
    }
    pub(super) fn enqueue(&mut self,op:&str,mut args:Value){
        if matches!(op,"open_file"|"open_given"|"open_recent")&&self.prefs["overrideMotion"]==true
            &&let Some(0|2|3)=self.prefs["motion"].as_i64(){
            args["motion"]=self.prefs["motion"].clone();
        }
        if !self.busy{
            let canvas=canvas_revision(op,&args);
            self.submit(op,args,true);
            if self.busy {
                self.screen.canvas_commit=canvas.map(|revision|CanvasCommit{revision,undo:false});
            }
        }
    }
    pub(super) fn submit(&mut self,op:&str,args:Value,block:bool){
        self.try_submit(op,args,block);
    }
    pub(super) fn try_submit(&mut self,op:&str,mut args:Value,block:bool)->bool{
        if op=="capture_targets"{args["sourceEpoch"]=self.lobby.source_epoch.into()}
        let media=matches!(op,"timeline_data"|"shelf_cover"|"crop_frame"|"wallpaper"|"cursor_tile"|"scene_tile"|"cursor_tool_tile"|"window_badge");
        let model=op=="speech_run"&&crate::speech::model_task(strv(&args["op"]));
        let sender=if model{&self.jobs.model}else if media{&self.jobs.media}else{&self.jobs.work};
        if let Some(tx)=sender{
            if tx.try_send(Request{op:op.into(),args,block}).is_ok(){
                self.busy|=block;
                self.dirty|=op!="window_badge";
                return true
            }
        }
        if block||model{self.toast("请稍后再试|Please try again shortly")}
        if op=="auto_save"{
            // A full queue must not consume the only pending recovery write.
            self.screen.schedule_autosave(Instant::now());
        }
        if op=="crop_frame" {
            self.host.crop.cancel(Some(self.screen.token));
            self.pop.form["failed"]=true.into();self.dirty=true;
        }
        false
    }
    pub(crate) fn home_list(&mut self){
        self.load_home(false);
    }
    fn load_home(&mut self,preview:bool){
        self.submit("shelf_list",Value::Null,false);
        if !self.host.smoke&&!self.lobby.requested{
            self.lobby.requested=true;
            self.submit("capture_targets",json!({"restore":true,"serial":self.lobby.devices["serial"],"preview":preview}),false)
        }
    }
    pub(super) fn queue_cover(&mut self, wanted:Vec<String>){
        self.queue_transition_covers(wanted, &[]);
    }
    pub(super) fn queue_transition_covers(&mut self, wanted:Vec<String>, outgoing:&[String]){
        let plan=&mut self.lobby.cover_plan;
        if let Some(id)=plan.update(wanted, outgoing, &mut self.lobby.covers){
            crate::shelf::stop_cover(&self.host,id);
        }
        if self.editing()||self.lobby.started||self.hud(){return}
        if let Some(tx)=self.jobs.media.as_ref(){
            self.lobby.cover_plan.queue(|id,path|{
                if !self.host.shelf.reserve(id){return false}
                let sent=tx.try_send(Request{op:"shelf_cover".into(),args:json!({"path":path,"request":id}),block:false}).is_ok();
                if !sent{crate::shelf::stop_cover(&self.host,id)}
                sent
            });
        }
    }
    fn load_timeline(&mut self){
        self.screen.timeline.row_counts=self.screen.spans.rebuild(&self.screen.doc);
        self.screen.timeline.sync_order(&self.prefs);
        let Ok((index,duck))=crate::overview::timeline_assets(&self.host,self.rev())else{return};
        let t=&mut self.screen.timeline;
        if t.index["film"]!=index["film"]{t.atlas.clear()}
        t.index=index;
        t.duck=duck;
        t.reads.failed.clear();
    }
    pub(super) fn scene_target(&mut self){
        let pane=&self.screen.right;
        let tag=if pane.page=="scene"{pane.values["tileId"].as_u64()}else{None};
        let revision=self.rev();
        if !self.jobs.scene.target(revision,tag){self.images.remove("asset/scene");}
    }
    // Both the canvas inspector and the preset popover reuse the same assets.
    // A saturated media queue defers work to the next draw without spending
    // the one retry reserved for a read or decode failure.
    pub(super) fn queue_wallpapers(&mut self){
        if !matches!(self.screen.right.page.as_str(),"scene"|"presets"){return}
        let Some(sender)=self.jobs.media.as_ref()else{return};
        for (read,(key,_,_)) in self.jobs.scene.wallpapers.iter_mut().zip(mio_scene::native::WALLPAPERS) {
            if read.pending||read.failures>=2||self.images.contains_key(key){continue}
            let job=Request{op:"wallpaper".into(),args:json!({"key":key}),block:false};
            if sender.try_send(job).is_err(){break}
            read.pending=true;
        }
    }
    pub(super) fn fill_media(&mut self){
        self.queue_wallpapers();
        let t=&mut self.screen.timeline;
        let Some(sender)=self.jobs.media.as_ref()else{return};
        self.screen.cursors.queue(&mut self.images,|op,args|sender.try_send(Request{op:op.into(),args,block:false}).is_ok());
        self.jobs.scene.queue(|revision|sender.try_send(Request{op:"scene_tile".into(),args:json!({"revision":revision}),block:false}).is_ok());
        // 256 waveforms of at most 2600 f32 bins. Re-entering a previously
        // offscreen track will issue a fresh request if it has been evicted.
        t.queue_media(|id| sender.try_send(Request{op:"timeline_data".into(),args:json!({"id":id}),block:false}).is_ok())
    }
    pub(super) fn install(&mut self,mut doc:Value,opening:bool){
        let previous=self.rev();
        if opening{
            self.persist_pauses();
            self.jobs.scene.target(0,None);
            for read in &mut self.jobs.scene.wallpapers{read.failures=0}
            let quality=self.screen.quality.take();
            self.screen=Studio{quality,generation:self.screen.generation,opening_preview:Some(Instant::now()),volume:1.,..Studio::default()};
            self.screen.timeline.zoom=1.;
            self.screen.last_panel=strv(&doc["initial"]).into();
            self.screen.active_panel=self.screen.last_panel.clone();
            self.restore_sizes();
            self.screen.right.set(strv(&doc["initial"]));self.screen.right.amount=1.;self.screen.right.opacity=1.;self.screen.right.elapsed=1.;

            self.pop=Popup::default();
            self.queue_cover(Vec::new());self.images.retain(|k,_|!k.starts_with("asset/"));
            self.stop_devices();
            if !self.host.smoke{unsafe{PostMessageW(self.hwnd(),0x8004,1,0);}}
        }
        if let Some(sel)=doc.get_mut("selection"){
            self.screen.timeline.selection=array(sel).iter().map(|v|(num(&v["lane"]) as usize,num(&v["index"]) as usize)).collect();
            sel.take();
        }
        if (self.duration()-num(&doc["duration"])).abs()>1e-7{self.screen.timeline.range=[None,None]}
        if !opening{
            let selection=&mut self.screen.timeline.selection;
            let mut counts=[array(&doc["clips"]).len(),0,0,0,0];
            if selection.iter().any(|&(l,_)|l!=0){
                for row in array(&doc["layers"]){
                    let l=super::timeline::lane(row);
                    if l>0{counts[l]+=1}
                }
            }
            selection.retain(|&(l,i)|counts.get(l).is_some_and(|&length|i<length));
        }
        self.screen.caption_list=crate::captions::CaptionList::new(&doc);
        if opening||doc["fileName"]!=self.screen.doc["fileName"]{
            self.screen.project_name=crate::shell::project_name(strv(&doc["fileName"]));
        }
        if let Some(error)=doc["warning"].as_str(){self.error(error)}
        self.screen.doc=doc;
        self.sync_sr(false);
        self.screen.clock=self.screen.clock.min(self.duration());
        let changed = opening || self.rev() != previous;
        if self.screen.doc["dirty"] != true {
            self.screen.autosave = None;
            self.screen.autosave_failed = false;
        } else if changed {
            self.screen.schedule_autosave(Instant::now());
        }
        if changed {
            self.screen.stop_audition();
            if self.screen.review.is_object(){
                let valid=crate::speech::review::speech_review(&self.host,self.rev(),"matches".into(),None,self.time());
                if !valid.is_ok_and(|v|v["valid"]==true){
                    self.screen.review=Value::Null;
                    self.screen.review_page=0;
                }
            }
            self.screen.stage=Value::Null;
            self.screen.status=Default::default();
            self.load_timeline();
            self.transport(if self.playing(){"play"}else{"seek"},false);
        }
        self.load_panel();
        self.dirty=true;
    }
    #[cfg(test)]
    pub(super) fn finish_capture_fixture(&mut self,result:Result<Value,String>){
        assert!(self.host.smoke);
        self.finish(Answer{job:Request{op:"capture_start".into(),args:Value::Null,block:true},result,bytes:Vec::new()});
    }
    #[cfg(test)]
    pub(super) fn finish_device_fixture(&mut self,op:&str,key:&str,result:Result<Value,String>){
        // Smoke mode rejects real hardware. Keep the actual request, including its serial.
        assert!(self.host.smoke);
        let mut answer=self.jobs.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(answer.job.op,op);
        assert_eq!(answer.job.args["kind"],key);
        answer.result=result;
        self.finish(answer);
    }
    pub(super) fn finish(&mut self,a:Answer){
        let document=a.job.document();
        let Answer{job:Request{op,args,block},result,bytes}=a;
        if op=="window_badge" {
            self.finish_window_badge(&args,result.unwrap_or_default(),bytes);
            return
        }
        let device_job=matches!(op.as_str(),"capture_devices"|"capture_camera"|"capture_meter");
        if device_job&&!self.lobby.accept_device_job(&args){return}
        // An answer may outlive its cancelled lease. Do not release a newer job's lock.
        if op=="speech_run"{
            if args["generation"]!=self.screen.generation||self.screen.progress["generation"]!=args["generation"]
                ||self.screen.progress["op"]!=args["op"]{return}
            let discarded=self.screen.progress["cancelling"]==true&&
                (args["op"]=="verify"||result.as_ref().is_ok_and(|v|v["vadRequired"]==true));
            self.screen.progress=Value::Null;
            if discarded{if block{self.busy=false}self.dirty=true;return}
        }
        if op=="edit_selection"{self.screen.timeline.pending_shift=None;}
        let undo_after = if block {
            self.busy=false;
            self.screen.pending_value=None;
            self.screen.canvas_commit.take().filter(|pending|
                pending.undo && pending.revision==self.rev()
                    && canvas_revision(&op,&args)==Some(pending.revision)
            ).and_then(|pending|pending.revision.checked_add(1))
        } else {None};
        self.dirty=true;
        if device_job{
            self.finish_device_job(&op,&args,result);
            return
        }
        // The initial target list may have been read before a drag chose a new window.
        if op=="capture_targets"&&args["sourceEpoch"].as_u64().unwrap_or(0)!=self.lobby.source_epoch{return}
        if op=="shelf_cover"{
            self.lobby.cover_plan.finish(args["request"].as_u64().unwrap_or_default(),&bytes,&mut self.lobby.covers);
            return
        }
        if op=="auto_save"{
            if self.editing()&&args["revision"]==self.rev()&&self.screen.doc["dirty"]==true{
                self.screen.autosave_failed=result.is_err();
                if result.is_err(){
                    self.screen.schedule_autosave(Instant::now());
                }
            }
            return
        }
        if op=="feedback_link" {
            if self.pop.dialog=="feedback" && args["request"]==self.pop.form["request"] {
                self.pop.form=if result.is_ok(){
                    json!({"status":"如未跳转，可用右侧按钮复制。|Use the copy button if nothing opens."})
                }else{
                    json!({"status":"无法打开邮件应用，请复制邮箱地址。|Unable to open mail. Copy the address instead.","error":true})
                };
            }
            return
        }
        if op=="wallpaper"{
            let key=strv(&args["key"]);
            if let Some(i)=mio_scene::native::WALLPAPERS.iter().position(|v|v.0==key){
                let read=&mut self.jobs.scene.wallpapers[i];
                read.pending=false;
                if let Ok(size)=result{
                    let (w,h)=(num(&size[0])as u32,num(&size[1])as u32);
                    self.images.insert(key.into(),Picture::new((w,h,bytes)));
                    read.failures=0;
                }else{
                    read.failures=read.failures.saturating_add(1);
                }
            }
            return
        }
        if op=="scene_tile"{
            let rev=args["revision"].as_u64().unwrap_or(0);
            let tag=self.screen.right.values["tileId"].as_u64();
            let mut pixels=bytes;
            let valid=result.is_ok()&&rev==self.rev()&&scene_pixels(&mut pixels);
            if self.jobs.scene.finish(rev,tag,valid){
                self.images.insert("asset/scene".into(),Picture::new((144,88,pixels)));
            }
            return
        }
        if op=="timeline_data" {
            let id=args["id"].as_u64().unwrap_or_default();
            let t=&mut self.screen.timeline;
            if !t.reads.done(id,result.is_ok()&&!bytes.is_empty()){return}
            if t.index["film"]==id {
                t.atlas=images::atlas(&bytes);
                if t.atlas.is_empty(){t.reads.failed.push(id)}
            }else{
                t.waves.insert(id,bytes.chunks_exact(4).take(2600).map(|p|f32::from_le_bytes(p.try_into().unwrap())).collect());
            }
            return
        }
        if op=="capture_start"{
            self.lobby.started=false;
            if !self.lobby.hud{self.stop_devices();}
            self.lobby.chosen=Value::Null;
            // A cancelled take has consumed the live previews, but the
            // selection still belongs to the toolbar. Never save it as a take.
            if !result.as_ref().is_ok_and(|v|v["session"].is_object()) {
                let o=&args["options"];
                self.lobby.remember_devices(&json!({"microphone":o["microphone"],
                    "speakers":o["speakers"],"camera":o["camera"]["id"]}));
            }
            if self.lobby.hud{
                self.lobby.hud=false;self.pop.dialog.clear();self.pop.field.clear();self.lobby.capture=Value::Null;
                // A completed recording goes directly into the editor. Never
                // restore the home window between the HUD and its first frame.
                if !result.as_ref().is_ok_and(|v|v["session"].is_object()){
                    unsafe{PostMessageW(self.hwnd(),0x8004,0,0);}
                }
            }
        }
        let mut v=match result{Ok(v)=>v,Err(e)=>{
            if op=="inspect_look"&&args["section"]=="mark"&&matches!(strv(&args["op"]),"saveStyle"|"clearStyle"){
                self.screen.style_feedback=Some((Instant::now(),"未能写入，请重试|Save failed. Try again.".into(),true));
            }
            if op=="inspect_look"&&matches!(strv(&args["section"]),"presets"|"presets_en"){
                self.preset_error(&args,&e);return
            }
            if op=="speech_run"{
                let cancelled=e=="语音任务已取消";
                let reason=if !cancelled{&e}else if args["op"]=="download"{
                    "已取消模型下载|Model download cancelled"
                }else{"已取消，工程未更改。|Cancelled. Project unchanged."};
                self.screen.speech_result=json!({"channel":args["op"],"message":reason});
                if cancelled{self.toast("已取消|Cancelled");return}
            }
            if op=="crop_frame"&&args["token"]==self.screen.token&&self.pop.dialog=="crop"{self.pop.form["failed"]=true.into()}
            if !matches!(op.as_str(),"timeline_data"|"shelf_cover"|"cursor_tile"|"cursor_tool_tile")&&!(op=="crop_frame"&&args["token"]!=self.screen.token){
                if document&&self.pop.dialog.is_empty(){self.document_error(&e)}
                else{self.error(&e)}
            }
            // A background thumbnail can fail after a scalar commit but before
            // its answer reaches the UI. It must never seek the old revision.
            if matches!(op.as_str(),"inspect_look"|"inspect_camera")&&self.screen.shown_value.take().is_some()&&self.editing(){self.seek(self.time(),false)}
            if op=="save_document"{self.pop.return_action.clear();}
            if op=="shelf_action"&&args["action"]=="rename"{
                self.prompt("重命名|Rename","rename",strv(&args["name"]),args.clone());
            }
            if matches!(op.as_str(),"edit_selection"|"stage_move"|"preview_mark"|"create_mark")&&self.editing(){self.seek(self.time(),false)}

            return;
        }};
        match op.as_str(){
            "shelf_list"=>{
                let selected=self.lobby.selected.and_then(|i|self.lobby.entries.get(i)).map(|v|v["path"].clone());
                self.queue_cover(Vec::new());
                self.lobby.entries=array(&v["entries"]).to_vec();
                self.lobby.selected=selected.and_then(|path|self.lobby.entries.iter().position(|v|v["path"]==path));
                self.lobby.shelf=v;
                self.refresh_library_focus();
            }
            "shelf_action"=>self.home_list(),
            "cursor_tile"|"cursor_tool_tile" if self.editing()&&args["revision"]==self.rev()&&self.screen.cursors.accepts(&args)=>{
                if let Some(pic)=Picture::tile(bytes){
                    self.images.insert(strv(&args["cache"]).into(),pic);
                }
            }
            "cursor_tool" if self.pop.dialog=="cursor_library"&&v.is_object()&&args["revision"]==self.rev()=>{
                let img=serde_json::from_value::<mio_pointer::CursorAsset>(v.clone()).ok().and_then(|a|Picture::read(&a.png,512));
                if let Some(pic)=img{
                    self.remember_cursor_library();
                    self.dialog("hotspot",json!({"id":args["id"],"op":if args["pick"]==true{"replace"}else{"hotspot"},"x":v["HotX"],"y":v["HotY"],"image":v}));
                    self.pop.pointer_image=Some(pic);
                }else{self.error("无法解码光标图像")}
            }
            "crop_frame" if self.pop.dialog=="crop"&&args["token"]==self.screen.token=>{
                self.screen.crop=Picture::read(&bytes,4096);
                if self.screen.crop.is_none(){self.pop.form["failed"]=true.into();self.error("无法解码裁剪画面")}
            }
            "capture_targets"=>{
                self.restore_choices(&args,&v);
                if let Some(kind)=args["toolbar"].as_str(){self.toolbar_sources(kind)}
                else if args["show"]==true{self.device_menu("source")}
            }
            "capture_start"=>{
                if v["session"].is_object(){
                    self.install(v["session"].take(),true);
                    self.screen.recording_arrival=Some(editor::Arrival::default());
                    self.screen.suggest_hint=!v["error"].is_string()&&flag(&self.screen.doc["canSuggest"]);
                }
                if let Some(e)=v["error"].as_str(){
                    self.dialog("capture_notice",json!({"value":e,"title":self.text("录制未能完成|Recording interrupted")}));
                }
                else{
                    let warnings=array(&v["warnings"]).iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
                    if !warnings.is_empty(){
                        self.dialog("capture_notice",json!({"value":warnings,"title":self.text("录制提示|Recording details")}));
                    }
                }
            }
            "open_demo"|"open_file"|"open_given"|"open_recent"=>{if !v.is_null(){self.install(v,true)}}
            "save_document"=>{
                let action=std::mem::take(&mut self.pop.return_action);
                if !v.is_null(){
                    self.install(v,false);
                    if !self.screen.doc["warning"].is_string(){self.toast("已保存|Saved")}
                    if !action.is_empty(){self.run_action(&action,json!("force"))}
                }
            }
            "return_home"=>{
                self.persist_pauses();
                self.jobs.scene.target(0,None);
                self.pop=Popup::default();
                let q=self.screen.quality.take();
                self.screen=Studio{quality:q,generation:self.screen.generation,volume:1.,..Studio::default()};
                self.images.retain(|k,_|!k.starts_with("asset/"));
                self.lobby.requested=false;
                // Wait for source identity and device choices together.
                self.lobby.sources.clear();
                self.lobby.source=0;
                self.lobby.expanded=false;
                self.load_home(true);
                unsafe{PostMessageW(self.hwnd(),0x8004,0,0);}
            }
            "export_start"=>if v==true{
                self.screen.exporting=crate::movie::export_status(&self.host);
                self.dialog("progress",Value::Null)
            },
            "speech_options"=>{
                if args["op"]=="pauses"{self.screen.review=Value::Null;self.screen.speech_result=Value::Null;}
                if args["op"]=="model"{self.screen.speech_result=Value::Null;}
                if self.screen.refresh_speech(&args,v){self.start_speech("verify")}
            }
            "speech_run"|"speech_review"=>{
                if v["vadRequired"]==true{
                    let key=strv(&args["op"]);
                    if args["revision"]==self.rev()&&matches!(key,"review"|"cut"|"duck")&&self.pop.dialog.is_empty(){
                        self.screen.speech["vad"]=false.into();
                        self.confirm_vad(key,true);
                    }
                    return
                }
                if v["session"].is_object(){
                    if matches!(strv(&args["op"]),"cut"|"apply"){
                        self.screen.review=Value::Null;
                        self.screen.review_page=0;
                        self.screen.left.y=0.;
                        let duration=num(&v["session"]["duration"]);
                        self.screen.speech_result=json!({"op":args["op"],"protectedCount":v["protectedCount"],
                            "duration":duration,"removed":(self.duration()-duration).max(0.)});
                        self.screen.timeline.selection.clear();
                        let count=v["protectedCount"].as_u64().unwrap_or(0);
                        self.toast(&self.text("已完成剪辑，保护 {count} 处操作|Edits applied, {count} protected pauses").replace("{count}",&count.to_string()));
                    }
                    self.install(v["session"].take(),false);
                    if let Some(count)=v["count"].as_u64().filter(|n|*n>0){
                        self.screen.speech_result=json!({"op":"recognize","count":count});
                        self.choose(2,0,false,false);
                        self.toast(&self.text("已生成 {count} 条字幕，可撤销|Created {count} captions. Undo available").replace("{count}",&count.to_string()));
                    }
                    self.seek(num(&v["head"]),false);self.follow_clock()
                }
                if v["plan"].is_object(){
                    if matches!(strv(&args["op"]),"review"|"cut"){
                        self.screen.review_page=0;self.seek(num(&v["plan"]["cuts"][0][0]),false);
                    }else if args["op"]=="toggle"&&let Some(i)=args["index"].as_u64(){
                        self.seek(num(&v["plan"]["cuts"][i as usize][0]),false);
                    }
                    self.follow_clock();
                    v["plan"]["selected"]=json!(args["index"].as_u64().unwrap_or(0));
                    self.screen.review=v["plan"].take();
                }
                if v["valid"].is_boolean(){
                    self.screen.speech["valid"]=v["valid"].clone();
                    if let Some(cached)=v["cached"].as_bool().or_else(||v["valid"].as_bool().filter(|v|*v)){
                        self.screen.speech["cached"]=cached.into();
                        let model=self.screen.speech["model"].clone();
                        if let Some(catalog)=self.screen.speech["catalog"].as_array_mut(){
                            for row in catalog{if row["name"]==model{row["cached"]=cached.into();}}
                        }
                    }
                    self.toast(if v["valid"]==true{"模型已就绪|Model ready"}else{"模型不可用|Model unavailable"})
                }
                if let Some(notice)=v["notice"].as_str(){
                    if args["op"]=="recognize"&&notice=="empty"{
                        self.screen.speech_result=json!({"op":"recognize","count":0});
                    }
                    let message=match notice{"empty"=>"未检测到人声|No speech detected","short"=>"没有足够长的停顿|No long pauses",other=>other};
                    if args["op"]!="recognize"||notice!="empty"{
                        self.screen.speech_result=json!({"channel":args["op"],"message":message});
                    }
                    self.toast(message)
                }
                if matches!(strv(&args["op"]),"duck"|"review"|"cut"){self.screen.speech["vad"]=true.into();}
            }
            "inspect_look"|"inspect_camera"=>{
                if args["section"]=="scene"&&args["op"]=="Import"&&v["session"].is_object(){
                    self.jobs.scene.target(0,None);
                }
                if self.screen.shown_value.take().is_some()&&!v["session"].is_object(){self.seek(self.time(),false)}
                if args["section"]=="mark"{self.slot_result(&args,v["session"].is_object())}
                if args["op"]=="motion"&&v["settings"]["motion"].is_number(){
                    self.prefs["motion"]=v["settings"]["motion"].clone();
                    self.prefs["overrideMotion"]=json!(true);
                    self.remember();
                }
                if v["session"].is_object(){
                    self.install(v["session"].take(),false);
                    if args["op"]=="regenerate"{
                        if let Some((i,time))=first_camera(&self.screen.doc){
                            self.screen.timeline.selection=vec![(1,i)];
                            self.seek_event(time);self.show_panel("zoom",false)
                        }
                    }else if args["op"]=="follow"{
                        let (a,z)=(num(&v["settings"]["start"]),num(&v["settings"]["end"]));
                        if self.time()<a||self.time()>=z{self.seek_event(a)}
                    }
                    if args["op"]=="PhysicalShadow"&&args["value"]==true&&args["section"]=="scene"&&self.screen.right.page=="scene"{
                        self.screen.right.y=self.screen.right.max+128.;
                    }
                }
                if matches!(strv(&args["section"]),"presets"|"presets_en"){
                    self.preset_result(&args,v["settings"].take());return
                }
                if args["op"]=="count"{
                    let n=num(&v["count"]) as usize;
                    if v["reason"]=="short"{self.toast("视频不足 2.2 秒，无法生成自动镜头|Auto camera needs at least 2.2 seconds")}
                    else if n>0&&first_camera(&self.screen.doc).is_none(){self.change("motion","regenerate",json!(n))}
                    else if n>0{self.confirm(&self.text("替换为 {n} 个自动镜头？|Replace with {n} camera moves?").replace("{n}",&n.to_string()),"regenerate",json!(n))}
                    else{self.toast("没有可用的运镜建议|No suggestions available")}
                }else if v["settings"].is_object(){
                    let p=strv(&args["section"]);
                    if p=="caption"{self.screen.left.values=v["settings"].take()}
                    else if p==self.screen.right.page{self.screen.right.assign(v["settings"].take())}
                }
            }
            "preview_options"=>{self.screen.quality=v;self.transport("configure",false)}
            _=>{
                if v["session"].is_object(){v=v["session"].take()}
                if v["clips"].is_array(){
                    let action=strv(&args["op"]);
                    if op=="edit_selection"&&action!="copy"||op=="edit"&&matches!(action,"split"|"trimLeft"|"trimRight"){
                        self.screen.timeline.range=[None,None];
                    }
                    if op=="edit"&&action=="speed"{
                        let index=num(&args["index"])as usize;
                        let before=&self.screen.doc["clips"][index];let after=&v["clips"][index];
                        let (a,z)=(num(&before["start"]),num(&before["end"]));
                        let end=num(&after["end"]);
                        let t=self.time();
                        self.screen.clock=if t<a{t}else if t>=z{t+end-z}else{a+(t-a)*(end-a)/(z-a).max(0.00001)};
                    }
                    if op=="edit"&&action!="speed"||op=="remove_caption"{self.screen.timeline.selection.clear();}
                    self.edit_landing(&op,&args,&v);
                    let cue=if matches!(op.as_str(),"caption"|"import_subtitles"){
                        let count=array(&self.screen.doc["layers"]).iter().filter(|row|row["kind"]=="caption").count();
                        Some(args["index"].as_u64().map_or(count,|v|v as usize))
                    }else{None};
                    self.install(v,false);
                    if let Some(i)=cue{self.reveal_caption(i)}
                    if matches!(op.as_str(),"edit_selection"|"edit")&&action!="copy"{
                        self.follow_clock();
                        if op=="edit_selection"{self.reveal_edited_row()}
                    }
                    if matches!(action,"add_zoom"|"insert_zoom"|"fill_mark_gap"|"paste"|"duplicate")&&let Some(&(lane,_))=self.screen.timeline.selection.first(){
                        self.selected_panel(lane);
                    }
                    if op=="create_mark"{self.show_panel("mark",false)}
                    if op=="import_music"{
                        if let Some(row)=array(&self.screen.doc["layers"]).iter().rev().find(|r|r["kind"]=="sound"){
                            self.choose(4,num(&row["index"])as usize,false,false);
                        }
                        self.show_panel("mix",false);self.screen.right.y=0.;
                    }
                    if op=="transform_caption"&&let Some(i)=self.screen.doc["cueIndex"].as_u64(){
                        self.choose(2,i as usize,false,false)
                    }
                }
            }
        }
        if undo_after==Some(self.rev()) && self.editing() && self.pop.dialog.is_empty() {
            self.run_action("undo",Value::Null);
        }
    }
}

