use super::*;
mod hud;
mod devices;
pub(super) use devices::Prepare;
mod toolbar;
pub(super) use toolbar::{WindowBadge, read_window_badge};
mod toolbar_icons;
pub(super) use toolbar_icons::DeviceSwitch;
#[cfg(test)] mod contract;
mod polling;
mod shelf;
pub(super) mod history;
pub(super) use shelf::{CoverPlan, ProjectTransition};
// Match the original 16/6/16/16 viewport. Only the contents scale.
struct HomeLayout{scale:f32,recorder:R,shelf:R,logo:R,source:R,options:R,keys:R,record:R}
impl HomeLayout{
    fn new(width:f32,height:f32)->Self{
        let viewport=R(16.,46.,(width-32.).max(1.),(height-62.).max(1.));
        let scale=(viewport.2/1120.).min(viewport.3/660.).clamp(1.,1.25);
        let content=viewport.2/scale-14.;
        let side=(content/2.65).max(322.);
        let recorder=R(16.,46.,content-side,viewport.3/scale);
        let shelf=R(recorder.right()+14.,46.,side,recorder.3);
        let x=recorder.0+20.;let w=recorder.2-40.;
        let record=R(x,recorder.bottom()-62.,w,44.);
        let free=(record.1-recorder.1-8.-12.-11.).max(1.);
        let key_height=(free/8.65).min(74.);
        let row=(free-key_height)/7.65;
        let keys=R(x,record.1-12.-key_height,w,key_height);
        let options=R(x,keys.1-4.*row,w,row);
        let source=R(x,options.1-11.-1.15*row,w,1.15*row);
        let size=(2.5*row-34.).clamp(24.,62.);
        let logo=R(recorder.x()-size*0.5,recorder.1+11.+(2.5*row-size)*0.5,size,size);
        Self{scale,recorder,shelf,logo,source,options,keys,record}
    }
    fn hit(&self,r:R)->R{
        R(16.+(r.0-16.)*self.scale,46.+(r.1-46.)*self.scale,r.2*self.scale,r.3*self.scale)
    }
}
fn source_index(previous:Option<&Value>,old:usize,targets:&[Value])->usize{
    // Window titles and display bounds can change while the picker is open.
    // Losing a window must not silently retarget recording to a full display.
    let Some(previous)=previous else{
        if old==usize::MAX{return old}
        // Displays are enumerated primary first. Never default to a window.
        return targets.iter().position(|t|t["source"]["kind"]=="display").unwrap_or(usize::MAX)
    };
    let a=&previous["source"];
    targets.iter().position(|target|{
        let b=&target["source"];
        a["kind"]==b["kind"]&&match strv(&a["kind"]){
            "window"=>a["owner"]==b["owner"]&&a["handle"]==b["handle"],
            "display"=>a["device"]==b["device"]&&a["monitor"]==b["monitor"],
            "region"=>a==b,
            _=>false
        }
    }).unwrap_or(usize::MAX)
}
fn current_device(devices:&[Value],chosen:&Value)->Option<usize>{
    if !chosen.is_object(){return Some(0)}
    let id=chosen["id"].as_str()?;
    devices.iter().position(|d|d["id"]==id).map(|i|i+1)
}
fn sample_needed(chosen:&Value,levels:&Value)->bool{
    ["speakers","microphone"].iter().any(|k|chosen[*k].is_object()&&levels[*k]["state"]!="unavailable")
}
fn source_title(target:&Value,lang:Locale)->String{
    let name=strv(&target["name"]).replace(['|','\t','\r','\n']," ");
    match strv(&target["source"]["kind"]){
        "window"=>format!("{}  ·  {name}",tr("窗口|Window",lang)),
        "region"=>format!("{}  ·  {name}",tr("区域|Region",lang)),
        _=>name,
    }
}
fn meter_history(history:&mut [f32;5],sample:&Value){
    if sample["state"]!="ready"{history.fill(0.);return}
    history.rotate_left(1);
    history[4]=num(&sample["peak"]).clamp(0.,1.).sqrt() as f32;
}
fn meter_height(index:usize,level:f32)->f32{
    3.+13.*[0.55,0.85,1.,0.85,0.55][index]*level
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn viewport_keeps_gutters_rows_and_pointer_targets_across_sizes(){
        let close=|a:f32,b:f32|assert!((a-b).abs()<0.001,"{a} != {b}");
        for (w,h)in [(840.,480.),(912.,520.),(1152.,722.),(1280.,800.),(1600.,960.),(3440.,1440.)]{
            let l=HomeLayout::new(w,h);
            let left=l.hit(l.recorder);let right=l.hit(l.shelf);
            close(left.0,16.);close(left.1,46.);
            close(w-right.right(),16.);close(h-right.bottom(),16.);
            close(right.0-left.right(),14.*l.scale);
            assert!(l.shelf.2>=322.);
            if l.shelf.2>322.{close(l.recorder.2/l.shelf.2,1.65)}
            assert!(l.logo.bottom()<l.source.1&&l.source.bottom()<l.options.1);
            assert!(l.options.3>30.&&l.keys.3<=74.);
            close(l.options.1+l.options.3*4.,l.keys.1);
            close(l.keys.bottom()+12.,l.record.1);
            close(l.record.3,44.);
            close(l.recorder.bottom()-l.record.bottom(),18.);
            let options=l.hit(l.options);
            let countdown_y=options.1+3.5*options.3;
            assert!(left.contains(options.x(),countdown_y));
            assert!(!l.hit(l.keys).contains(options.x(),countdown_y));
            assert!(left.contains(l.hit(l.record).x(),l.hit(l.record).y()));
        }
        assert_eq!(HomeLayout::new(840.,480.).scale,1.);
        assert_eq!(HomeLayout::new(3440.,1440.).scale,1.25);
    }
    #[test]
    fn window_title_change_and_missing_target_never_select_a_different_source(){
        let first=json!({"name":"Screen","source":{"kind":"display","device":"demo","monitor":2}});
        let old=json!({"name":"Title","source":{"kind":"window","owner":1,"handle":9}});
        let mut window=old.clone();
        window["name"]=json!("Revised | editor");
        let mut targets=vec![first.clone(),window.clone()];
        assert_eq!(source_index(None,0,&targets),0);
        assert_eq!(source_index(Some(&old),0,&targets),1);
        assert_eq!(source_title(&window,true.into()),"Window  ·  Revised   editor");
        assert_eq!(source_title(&first,false.into()),"Screen");
        targets[1]["source"]["owner"]=json!(2);
        let missing=source_index(Some(&old),1,&targets);
        assert!(targets.get(missing).is_none());
        assert!(targets.get(source_index(None,missing,&targets)).is_none());
        targets.swap(0,1);
        assert_eq!(source_index(None,0,&targets),1);
        assert_eq!(source_index(None,0,&targets[..1]),usize::MAX);
        targets[1]["source"]["screen"]=json!([0,0,1920,1080]);
        assert_eq!(source_index(Some(&first),0,&targets),1);
    }
    #[test]
    fn menu_identity_and_meter_polling_are_independent_for_two_endpoints(){
        let a=json!({"id":"a","name":"Test"});
        let b=json!({"id":"b","name":"Test"});
        let list=[a.clone(),b.clone()];
        assert_eq!(current_device(&list,&Value::Null),Some(0));
        assert_eq!(current_device(&list,&b),Some(2));
        assert_eq!(current_device(&[],&b),None);
        let mut chosen=json!({"speakers":a});
        let mut levels=json!({"speakers":{"state":"unavailable"}});
        assert!(!sample_needed(&chosen,&levels));
        chosen["microphone"]=b;
        for state in ["starting","ready","muted"]{
            levels["microphone"]=json!({"state":state});
            assert!(sample_needed(&chosen,&levels));
        }
        levels["microphone"]=json!({"state":"unavailable"});
        assert!(!sample_needed(&chosen,&levels));
        assert!(!sample_needed(&Value::Null,&Value::Null));
    }
    #[test]
    fn bounded_meter_history_and_muted_dots(){
        let mut history=[0.;5];
        for v in [-1.,0.,0.25,1.,2.,0.0625]{
            meter_history(&mut history,&json!({"state":"ready","peak":v}));
        }
        assert_eq!(history,[0.,0.5,1.,1.,0.25]);
        assert_eq!(meter_height(2,history[2]),16.);
        assert!((meter_height(0,1.)-10.15).abs()<1e-5);
        for state in ["muted","unavailable","starting"]{
            meter_history(&mut history,&json!({"state":state,"peak":1.}));
            assert_eq!(history,[0.;5]);
            assert_eq!(meter_height(2,history[2]),3.);
        }
    }
}
fn picker(b:&mut Board,r:R,id:&str,title:&str,value:&str,tip:&str){
    b.button(r,id,"",1,tip,Value::Null);
    if access::listening(){b.name(id,&format!("{title} · {value}"),access::Kind::Button)}
    let alpha=1.-0.32*b.phase(id).1;
    let _=b.k.text(value,R(r.0+9.,r.1,r.2-37.,r.3),13.,false,0,b.t.text,alpha);
    let scale=b.icon_scale(id);
    b.k.icon_scaled("chevronDown",R(r.right()-20.,r.1+0.5,12.,r.3),12.,scale,b.t.muted,alpha);
}
impl Ui{
    // Smoke checks use the bundled fixture without adding a home action.
    pub(crate) fn proof_open_tour(&mut self) -> Result<(), String> {
        if !self.host.smoke || self.editing() || self.hud() || self.busy || !self.popup().is_empty() {
            return Err("Tour fixture requires an idle smoke home".into());
        }
        self.enqueue("open_demo", Value::Null);
        if !self.busy { return Err("Could not queue Tour fixture".into()) }
        Ok(())
    }

    pub(super) fn countdown_label(&self, seconds: u64) -> String {
        if seconds == 0 { self.text("关闭|Off").to_owned() } else { format!("{seconds} s") }
    }
    pub(super) fn brand(&self,b:&Board,r:R){
        let size=if r.2==24.{13.}else if r.2==30.{16.}else{r.2*27./48.};
        let width=b.k.text_width("Recorduo",size,true)+2.;
        let gap=r.2/3.;
        let r=if r.2>30.{R(r.0-(gap+width)*0.5,r.1,r.2,r.3)}else{r};
        if let Some(logo)=self.images.get("logo"){logo.draw_alpha(b.k,&b.k.rt,r,b.opacity);}
        b.txt(R(r.right()+gap,r.1,width,r.3),"Recorduo",size,true,0,b.t.text)
    }
    pub(super) fn home(&mut self,b:&mut Board){
        if self.lobby.toolbar {
            self.project_home(b);
            return
        }
        b.txt(R(16.,0.,220.,40.),"新建录制|New recording",17.,true,0,b.t.text);
        let open=tr("打开工程或视频|Open project or video",b.lang);
        let feedback=tr("反馈与关于|Feedback & about",b.lang);
        let label=b.k.text_width(feedback,12.,false);
        let fw=38.+label;
        let ow=40.+b.k.text_width(open,13.,false);
        let fx=self.w-109.-fw;
        let left=fx-44.-ow;
        HOME_TOOLS.set(self.w-left);
        b.button(R(left,6.,ow,28.),"open","\u{e8e5}打开工程或视频|Open project or video",1,open,Value::Null);
        b.button(R(fx-36.,4.5,31.,31.),"settings","\u{e713}",0,"设置|Settings",Value::Null);
        b.button(R(fx,6.,fw,28.),"feedback","",0,feedback,Value::Null);
        let scale=b.icon_scale("feedback");
        b.k.icon_scaled("contact",R(fx+8.,6.,16.,28.),16.,scale,b.t.muted,b.opacity);
        b.txt(R(fx+29.,6.,label,28.),feedback,12.,false,0,b.t.text);
        let layout=HomeLayout::new(self.w,self.h);
        let count=b.hits.len();
        let scale=layout.scale;
        if scale>1.{
            unsafe{b.k.rt.SetTransform(&windows_numerics::Matrix3x2{
                M11:scale,M22:scale,M31:16.*(1.-scale),M32:46.*(1.-scale),..Default::default()
            })}
        }
        for card in [layout.recorder,layout.shelf]{
            b.k.surface(card,17.,Some(b.t.panel),Some(b.t.edge),1.)
        }
        self.brand(b,layout.logo);
        let R(x,top,w,row)=layout.source;
        let shelf=&self.lobby.shelf;
        let src=self.lobby.sources.get(self.lobby.source).map_or(self.text("选择录制来源|Select source"),|v|strv(&v["name"]));
        let src=src.replace(['|','\t','\r','\n']," ");
        b.txt(R(x,top,108.,row),"录制来源|Source",14.,true,0,b.t.text);
        let sw=(w-202.).clamp(84.,229.).min((b.k.text_width(&src,13.,false)+37.).max(84.));
        let y=top+(row-30.)*0.5;
        picker(b,R(x+w-92.-sw,y,sw,30.),"source",self.text("录制来源|Source"),&src,&src);
        let fps=format!("{} fps",shelf["fps"].as_i64().unwrap_or(60));
        picker(b,R(x+w-84.,y,84.,30.),"capture_fps",self.text("帧率|Frame rate"),&fps,&fps);
        b.k.rect(R(x,(top+row+4.).round(),w,1.),b.t.edge,1.,0.);
        for (i,(label,key)) in [("系统声音|System audio","speakers"),("麦克风|Microphone","microphone"),("摄像头 · 叠加|Camera overlay","camera"),("倒计时|Countdown","countdown"),("显示所有按键|Show all keys","keys")].iter().enumerate(){
            let (y,row)=if i==4{(layout.keys.1,layout.keys.3)}else{(layout.options.1+i as f32*layout.options.3,layout.options.3)};
            let name=tr(label,b.lang);
            let active=self.lobby.configured(key).is_object();
            let glyph=["soundOn","micIcon","webcamIcon","timerIcon","keysIcon"][i];
            b.k.icon(glyph,R(x,y,18.,row),18.,if active{b.t.bright}else{b.t.muted},b.opacity);
            if i<4{
                let audio=i<2&&active;
                let state=if audio{strv(&self.lobby.levels[*key]["state"])}else{""};
                let message=match state{
                    "muted"=>"已静音|Muted","unavailable"=>"不可用|Unavailable",
                    _ if i==2&&self.lobby.chosen[*key].is_object()&&self.lobby.camera.as_ref().is_none_or(|c|!c.ready())=>"连接中…|Connecting…",
                    _=>""
                };
                let bars=audio&&matches!(state,"starting"|"ready");
                let warning=tr(message,b.lang);
                let label=b.k.text_width(name,13.,false);
                let icon_x=x+28.+label+10.;
                let indicator=if bars{29.}else if warning.is_empty(){0.}else{10.+b.k.text_width(warning,11.,false)};
                b.txt(R(x+28.,y,label+2.,row),name,13.,false,0,b.t.text);
                if !warning.is_empty(){
                    b.txt(R(icon_x,y,indicator,row),warning,11.,false,0,if self.light(){0xa44802}else{0xffc17a});
                }
                let title=if warning.is_empty(){name.to_owned()}else{format!("{name} · {warning}")};
                let name=if i==3{self.countdown_label(shelf["countdown"].as_u64().unwrap_or(3))}
                    else if self.lobby.standby[*key].is_object(){self.text("录制时启用|Enabled when recording").into()}
                    else{self.lobby.chosen[*key]["name"].as_str().unwrap_or(self.text("关闭|Off")).to_string()};
                let name=name.replace(['|','\t','\r','\n']," ");
                let room=w-28.-label-indicator-55.;
                let text=b.k.text_width(&name,13.,false).min(room.clamp(64.,190.));
                let len=(text+37.).max(84.).min((w-178.).max(84.));
                let tip=if i==2{
                    format!("{}\n{}",name,self.text("拖动小窗定位，滚轮调大小。开录时隐藏。|Drag to position, scroll to resize. Hidden during recording."))
                }else{name.clone()};
                picker(b,R(x+w-len,y+(row-30.)*0.5,len,30.),key,&title,&name,&tip);
                if bars{
                    for (n,v) in self.lobby.meters[i].iter().enumerate(){
                        let h=meter_height(n,*v);
                        b.k.rect(R(icon_x+n as f32*4.,y+row*0.5-h*0.5,2.6,h),if self.light(){0x008568}else{0x58dbb5},1.,1.3);
                    }
                }
                b.k.rect(R(x,(y+row).round()-1.,w,1.),b.t.edge,0.45,0.);
            }else{
                b.toggle(R(x+28.,y,w-28.,row),key,name,flag(&shelf[*key]));
                if let Some(hit)=b.hits.last_mut().filter(|h|h.id=="keys"){
                    hit.tip=self.text("录制时会保存单键和组合键的键名，最小化时暂停保存普通键名。|Saves key names and shortcuts. Minimize to pause saving ordinary keys.").into();
                }
            }
        }
        let r=layout.record;
        b.hit(r,"record","开始录制|Start recording",Value::Null);
        b.name("record","开始录制|Start recording",access::Kind::Button);
        let (hot,press,_)=b.anim("record",None);
        let glow=if b.focus=="record"{1.}else{hot};
        let alpha=1.-0.3*press;
        b.k.button_fill(r.pad(press),blend_rgb(0xda464a,0xe95154,glow),alpha);
        let label=b.k.text_width(self.text("开始录制|Start recording"),15.,true);
        let radius=6.5*b.icon_scale("record");
        b.k.circle(r.x()-(label+10.)*0.5,r.y(),radius,0xffffff,alpha);
        b.txt(R(r.x()+11.5-label*0.5,r.1,label+4.,r.3),"开始录制|Start recording",15.,true,0,0xffffff);
        self.draw_shelf(b,layout.shelf);
        if scale>1.{
            unsafe{b.k.rt.SetTransform(&windows_numerics::Matrix3x2::identity())}
            for hit in &mut b.hits[count..]{hit.r=layout.hit(hit.r)}
        }

    }
    pub(super) fn refresh_sources(&mut self,targets:&Value){
        let l=&mut self.lobby;
        let mut next=array(targets).to_vec();
        // Enumeration only returns displays and windows. Keep one session-local
        // selection while the physical display still has the same coordinates.
        if let Some(area)=l.sources.iter().find(|v|v["source"]["kind"]=="region"){
            let a=&area["source"];
            if next.iter().any(|v|{
                let s=&v["source"];
                s["kind"]=="display" && s["device"]==a["device"] &&
                    s["monitor"]==a["monitor"] && s["screen"]==a["screen"]
            }){
                next.push(area.clone());
            }
        }
        l.source=source_index(l.sources.get(l.source),l.source,&next);
        l.sources=next;
    }
    pub(super) fn device_menu(&mut self,key:&str){
        if self.exit||self.lobby.started||self.editing()||self.hud()||!self.pop.dialog.is_empty(){return}
        let src=key=="source";let mut choices=vec![];
        if !src{choices.push(("关闭|Off".to_string(),format!("device:{key}"),Value::Null))}
        let list=if src{&self.lobby.sources[..]}else{array(&self.lobby.devices[key]["list"])};
        for(i,d)in list.iter().enumerate(){
            choices.push((source_title(d,self.locale()),format!("device:{key}"),if src{json!(i)}else{d.clone()}));
        }
        if src&&list.is_empty(){self.toast("无可用录制来源|No source available");return}
        if !src&&list.is_empty(){
            choices.push(("未检测到设备|No device available".into(),"dismiss".into(),Value::Null));
        }
        let index=if src{(self.lobby.source<list.len()).then_some(self.lobby.source)}
            else{current_device(list,self.lobby.configured(key))};
        self.menu(key,choices);
        self.pop.checked=index;
        self.pop.selected=index.unwrap_or(0);
        self.reveal_option();
        // The device enumeration may finish well after the original release.
        self.pop.locked=unsafe{windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(1)>=0};
    }
    pub(super) fn device_done(&mut self,a:&Value,ok:bool){
        let key=strv(&a["kind"]);
        self.clear_device(key);
        if !ok{self.lobby.prepare=None;return}
        self.lobby.standby[key]=Value::Null;
        if !a["device"].is_object(){return}
        self.lobby.remembered[key]=a["device"].clone();
        self.lobby.chosen[key]=a["device"].clone();
        if key!="camera"{self.lobby.levels[key]=json!({"state":"starting"})}
    }
    pub(super) fn stop_devices(&mut self){
        self.lobby.prepare=None;
        self.lobby.standby=Value::Null;
        for key in ["camera","microphone","speakers"]{self.stop_device(key)}
        self.lobby.chosen=Value::Null;self.lobby.levels=Value::Null;
    }
    pub fn release_overlay(&mut self){
        if let Some(mut cam)=self.lobby.camera.take()&&let Err(err)=cam.save(&self.host){self.error(&err)}
    }
    pub(super) fn monitor_devices(&mut self){
        if self.host.smoke||self.lobby.started{return}
        if self.compact_home(){self.sync_window_badge()}
        if sample_needed(&self.lobby.chosen,&self.lobby.levels) {
            let visible=self.home_visible();
            self.dirty|=self.lobby.sample_meters(Instant::now(),visible,||crate::recording::capture_levels(&self.host.recorder));
        }
        if self.lobby.chosen["camera"].is_object()&&self.poll.elapsed()>=polling::CAMERA{
            self.poll=Instant::now();
            let avatar=self.compact_home()&&self.home_visible();
            let lang=self.locale();
            let l=&mut self.lobby;
            let previous=l.camera.as_ref().map(floating::Floating::home_status);
            let tick=(||->Result<bool,String>{
                let src=l.sources.get(l.source).ok_or("请选择录制来源")?;
                if l.camera.is_none(){l.camera=Some(floating::Floating::new(&self.host)?);}
                let camera=l.camera.as_mut().unwrap();
                camera.enable_avatar(avatar);
                camera.refresh(&self.host,&src["source"],lang)
            })();
            self.dirty|=previous!=l.camera.as_ref().map(floating::Floating::home_status);
            if !matches!(tick,Ok(true)){
                self.dirty=true;
                self.lobby.prepare=None;
                self.stop_device("camera");
                if let Err(e)=tick{self.error(&e);}
            }
        }
        self.prepare_devices();
    }
    fn capture_options(&self)->Result<Value,&'static str>{
        let l=&self.lobby;
        let v=l.sources.get(l.source).ok_or("请选择录制来源|Select a source")?;
        if l.next_standby().is_some(){return Err("正在连接上次使用的设备|Connecting previous devices")}
        if l.chosen["camera"].is_object()&&l.camera.as_ref().is_none_or(|c|!c.ready()){
            return Err("摄像头正在连接，请稍候或关闭摄像头。|Wait for the camera to connect or turn it off.")
        }
        if ["speakers","microphone"].iter().any(|k|l.chosen[*k].is_object()&&!matches!(strv(&l.levels[*k]["state"]),"ready"|"muted")){
            return Err("音频设备未就绪，请稍候或切换设备。|Wait for audio or choose another device.")
        }
        let q=json!({"options":{"source":v["source"],"camera":l.chosen["camera"],"microphone":l.chosen["microphone"]["id"],"speakers":l.chosen["speakers"]["id"],"displayKeys":l.shelf["keys"],"fps":l.shelf["fps"],"countdown":l.shelf["countdown"],"language":if self.locale().wide(){"en"}else{"zh"},"theme":if self.light(){"light"}else{"dark"}}});
        Ok(q)
    }
    pub(super) fn record(&mut self){
        if self.window_pressed(){return}
        if self.busy||self.host.smoke||self.lobby.started{return}
        if self.lobby.next_standby().is_some() && self.lobby.sources.get(self.lobby.source).is_some(){
            self.lobby.prepare=Some(Prepare::Record(Instant::now()));
            self.prepare_devices();
            return
        }
        let q=match self.capture_options(){Ok(v)=>v,Err(msg)=>{self.toast(msg);return}};
        self.release_overlay();
        self.host.shelf.stop();
        self.enqueue("capture_start",q);
        self.lobby.started=self.busy;
    }
    pub(crate) fn awaiting_hud(&self)->bool{
        self.lobby.started&&crate::recording::hud::capture_status(&self.host.recorder).is_ok()
    }
    pub(crate) fn hud_error(&mut self,message:&str){
        self.error(message);
    }
    pub fn begin_hud(&mut self){
        self.lobby.hud=true;self.lobby.camera=None;self.lobby.chosen=Value::Null;
        self.refresh_hud();
        self.dirty=true;
    }
}

