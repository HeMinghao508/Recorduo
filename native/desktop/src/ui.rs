//! All controls, hit testing, text entry and motion are owned by this process.
mod locale;
use locale::Locale;
mod kit;
mod scroll;
mod super_resolution;
pub(crate) mod access;
mod images;
pub(crate) mod icons;
mod loader;
mod home;
mod floating;
mod colors;
mod editor;
mod actions;
mod panel;
mod timeline;
mod jobs;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::raster::Raster;
mod pointer;
mod navigation;
mod popup;
use kit::*;
use images::Picture;
pub use kit::{Hit,clock};
pub(crate) use kit::Theme;
const RECORDING_BAR_OPACITY: f32 = 0.95;
pub(crate) fn accent(light:bool)->u32{Theme::new(light).selected}
use crate::{Shared,commands,ink::Ink,layout::R,view::Stroke};
use serde_json::{Value,json};
use std::{collections::HashMap,time::{Duration,Instant}};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::Win32::Foundation::HWND;

#[derive(Default)]
struct LaneState{
    order:timeline::Order,
    zoom:f64,scroll:f64,vertical:f32,limit:f32,
    tracks:R,rail:R,counter:R,pps:f64,mini:bool,no_snap:bool,
    painted:(f64,f64,f32,bool),
    selection:Vec<(usize,usize)>,range:[Option<f64>;2],
    // Keep the final placement visible until the edit worker returns the new spans.
    pending_shift:Option<[f64;2]>,
    atlas:Vec<Picture>,index:Value,waves:HashMap<u64,Vec<f32>>,
    strips:timeline::Strips,
    reads:jobs::WavePlan,
    duck:Option<mio_audio::Envelope>, expanded:bool, row_counts:[usize;5],
    row_drag:Option<(String,f32)>, scroll_area:R, edges:Vec<f32>, pan_at:Option<Instant>,
}
#[derive(Default)]
struct Dock{
    wheel:scroll::Wheel,
    start_opacity:f32,new_content:bool,
    presets:Option<Box<panel::PresetPopup>>,
    card_motion:popup::CardMotion,
    response:Option<panel::Curve>,
    page:String,last:String,values:Value,amount:f32,start:f32,elapsed:f32,opacity:f32,width:f32,y:f32,max:f32,area:R,
}
impl Dock{
    fn assign(&mut self,values:Value){
        self.response=panel::response(&values);
        self.values=values;
    }
    fn set(&mut self,p:&str){
        if self.page==p{return}
        self.wheel.stop();
        self.new_content=!p.is_empty()&&self.last!=p;
        if p.is_empty(){self.last=std::mem::take(&mut self.page)}
        else if self.last==p{
            self.page=std::mem::take(&mut self.last);
        }else{
            self.page=p.into();self.y=0.;self.assign(Value::Null);self.last.clear()
        }
        self.start=self.amount;self.start_opacity=self.opacity;self.elapsed=0.;
    }
    fn advance(&mut self,dt:f32)->bool{
        let open=!self.page.is_empty();
        let target=if open{1.}else{0.};
        self.elapsed+=dt;
        // The one-DIP cutoff applies once at the start. Rechecking the
        // remaining width each frame prematurely terminates a quartic ease.
        let immediate=dt>=1.||(target-self.start).abs()*self.width<1.;
        let moving=!immediate&&self.elapsed<0.26;
        self.amount=if moving{target+(self.start-target)*(1.-self.elapsed/0.26).powi(4)}else{target};
        self.opacity=if immediate||self.elapsed>=0.18{target}
            else{self.start_opacity+(target-self.start_opacity)*(self.elapsed/0.18)};
        if !open&&!moving{self.last.clear();self.assign(Value::Null);self.y=0.;}
        moving||self.new_content&&self.elapsed<0.14
    }
}
// Keep the idle debounce, but do not let a stream of edits defer recovery forever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Autosave {
    first: Instant,
    last: Instant,
}
impl Autosave {
    const LIMIT: Duration = Duration::from_secs(20);

    fn new(now: Instant) -> Self {
        Self { first: now, last: now }
    }

    fn due(self, now: Instant, retry: bool) -> bool {
        now.duration_since(self.first) >= Self::LIMIT
            || (!retry && now.duration_since(self.last) >= Duration::from_secs(2))
    }
}
#[derive(Default)]
struct Studio{
    project_name:String,autosave_failed:bool,
    sr:Option<super_resolution::Monitor>,
    recording_arrival:Option<editor::Arrival>,
    suggest_hint:bool,
    opening_preview:Option<Instant>,
    entrance:Option<crate::view::Entrance>,shell_entered:Option<Instant>,style_feedback:Option<(Instant,String,bool)>,
    music_properties:bool,
    motion_page:usize,last_panel:String,active_panel:String,cursors:panel::CursorPlan,input_heading:f32,
    doc:Value,
    peak_db:Option<f32>,last_gain:f32,last_meter:Option<Instant>,
    clock:f64,playing:bool,status:crate::preview::Snapshot,quality:Value,volume:f32,audition_origin:Option<f64>,
    scene:R,stage:Value,stage_pending:bool,last_stage:Option<Instant>,tool:String,
    marks_open:bool,
    marks_motion:editor::MarksMotion,
    rail_dots:[editor::RailDot;2],
    canvas_commit:Option<jobs::CanvasCommit>,
    timeline:LaneState,divider:f32,left:Dock,right:Dock,
    autosave:Option<Autosave>,speech:Value,review:Value,review_page:usize,input_page:usize,generation:u64,progress:Value,
    spans:timeline::SpanIndex,
    speech_result:Value,pause_edit:Value,caption_list:crate::captions::CaptionList,
    exporting:Value,token:u64,crop:Option<Picture>,crop_box:[f64;4],
    draw_pending:Option<(Hit,f32,f32)>,drag_value:Option<(String,f64)>,shown_value:Option<(String,f64)>,
    pending_value:Option<(String,f64)>,
}
impl Studio {
    fn schedule_autosave(&mut self, now: Instant) {
        self.autosave.get_or_insert(Autosave::new(now)).last = now;
    }
    fn displayed_edit(&self)->Option<&(String,f64)>{
        self.drag_value.as_ref().or(self.pending_value.as_ref())
    }
}
#[derive(Default)]
struct Lobby{
    countdown_shown: Option<Instant>,
    countdown_end: Option<Instant>,
    window_badge:home::WindowBadge,
    area_guide:crate::shell::AreaGuide,
    wheel:scroll::Wheel,
    cover_plan:home::CoverPlan,library_entered:Option<Instant>,history_filter:u8,history_changed:Option<Instant>,
    history_dot:editor::RailDot,
    switches:[home::DeviceSwitch;3],wanted:[Option<bool>;3],
    view_transition:Option<home::ProjectTransition>,
    toolbar:bool,expanded:bool,bar_y:f32,remembered:Value,previous_meters:[[f32;5];2],
    shelf:Value,entries:Vec<Value>,search:String,selected:Option<usize>,offset:f32,max:f32,
    sources:Vec<Value>,source:usize,source_epoch:u64,devices:Value,chosen:Value,levels:Value,
    standby:Value,prepare:Option<home::Prepare>,
    covers:HashMap<String,Picture>,camera:Option<floating::Floating>,
    hud:bool,capture:Value,started:bool,requested:bool,meters:[[f32;5];2],last_meter:Option<Instant>,
}
#[derive(Default)]
struct Popup{
    drag_offset:[f32;2],
    modal_fade:Tween,modal_visible:bool,modal_cover:bool,
    language_open:bool, language_slide:Tween, language_tick:Option<Instant>, language_bounds:R,
    feedback:Option<popup::Feedback>,
    preview_dirty:bool,preview_visible:bool,
    wheel_lines:f32,menu_motion:popup::CardMotion,menu_focus:bool,
    entry_id:u64,entry_point:Option<[f32;2]>,
    hsv:[f32;3],color_plane:Option<(f32,Picture)>,pointer_image:Option<Picture>,
    menu:Vec<(String,String,Value)>,anchor:R,rect:R,entered:Option<Instant>,selected:usize,
    checked:Option<usize>,source_id:String,under_menu:Vec<Hit>,prefix:String,prefix_time:Option<Instant>,
    exit_menu:Vec<(String,String,Value)>,
    offset:usize,locked:bool,dialog:String,form:Value,action:String,field:String,
    input:String,text_rect:R,return_action:String,toast:String,until:Option<Instant>,page:usize,
}
#[derive(Default)]
struct Pointer{
    grip_held:bool,
    mouse_shift:bool,mouse_ctrl:bool,mouse_alt:Option<bool>,
    repeat:Option<Instant>,
    x:f32,y:f32,origin:[f32;2],down:Option<Hit>,moved:bool,drag:f64,
    gesture:Option<timeline::gestures::Gesture>,
    hover:String,entered:Option<Instant>,tip_shown:Option<Instant>,focus:String,focus_visible:bool,st:Value,
}
thread_local!{pub(crate) static HOME_TOOLS:std::cell::Cell<f32>=const{std::cell::Cell::new(382.)};}
pub struct Ui{
    pub host:Shared,
    pub w:f32,pub h:f32,pub dpi:f32,pub dirty:bool,pub pin_dirty:bool,
    pub exit:bool,pub hits:Vec<Hit>,pub busy:bool,pub frame_count:u64,pub pin_count:u64,
    prefs:Value,prefs_saved:Value,screen:Studio,lobby:Lobby,pop:Popup,pt:Pointer,
    motion:HashMap<String,Motion>,jobs:jobs::Queue,images:HashMap<String,Picture>,
    effects:bool,last:Instant,start:Instant,poll:Instant,animation:bool,
    pub force_reset:bool,pub resets:usize,pub injected_create:bool,pub status_error:String,
}
impl Ui{
    pub fn new(host:Shared)->Result<Self,String>{
        let now=Instant::now();
        let prefs=if host.smoke{Value::Null}else{crate::store::ui_settings(&host.profile())};
        let prefs=if prefs.is_object(){prefs}else{json!({})};
        let mut images=HashMap::new();
        if let Some(v)=images::logo(){images.insert("logo".to_owned(),v);}
        popup::load_flags(&mut images);
        let mut state=Self{w:912.,h:520.,dpi:1.,dirty:true,pin_dirty:false,exit:false,hits:vec![],busy:false,frame_count:0,pin_count:0,
            prefs_saved:prefs.clone(),prefs,screen:Studio::default(),lobby:Lobby::default(),pop:Popup::default(),pt:Pointer::default(),motion:HashMap::default(),
            jobs:jobs::Queue::new(&host)?,images,effects:effects_enabled(),last:now,start:now,poll:now,animation:true,
            host,force_reset:false,resets:0,injected_create:false,status_error:String::new()};
        state.screen.quality=commands::invoke(&state.host,"preview_options",Value::Null)?;
        if state.host.smoke&&std::env::var_os("MIO_DESKTOP_ENDURANCE").is_some(){
            state.screen.quality["divisor"]=json!(1);state.screen.quality["fps"]=json!(60);
        }
        state.screen.volume=1.;
        state.home_list();
        if let Some(path)=crate::documents::startup_file(&state.host){
            state.enqueue("open_given",json!({"path":path}));
        }
        Ok(state)
    }
    pub(crate) fn entrance(&self)->Option<crate::view::Entrance>{self.screen.entrance}
    pub(crate) fn editor_released(&self)->bool{
        let s=&self.screen;
        !self.editing()&&!self.playing()&&s.autosave.is_none()&&s.timeline.atlas.is_empty()
            &&s.timeline.waves.is_empty()&&s.draw_pending.is_none()&&s.crop.is_none()
            &&s.right.presets.is_none()&&s.review.is_null()&&s.drag_value.is_none()
            &&self.lobby.camera.is_none()&&self.pop.field.is_empty()&&self.pop.dialog.is_empty()
            &&!self.images.keys().any(|k|k.starts_with("asset/"))
    }
    pub fn editing(&self)->bool{!self.screen.doc.is_null()}
    pub fn hud(&self)->bool{self.lobby.hud}
    pub fn rev(&self)->u64{self.screen.doc["revision"].as_u64().unwrap_or(0)}
    pub fn time(&self)->f64{self.screen.clock}
    pub fn duration(&self)->f64{num(&self.screen.doc["duration"])}
    // Render the HUD without creating a capture session or touching devices.
    pub(crate) fn proof_hud(&mut self,stage:&str){
        if self.host.smoke&&!self.editing(){
            self.lobby.hud=!stage.is_empty();
            self.lobby.capture=json!({"stage":stage,"countdown":if stage=="countdown"{3}else{0},"elapsed":3.25,
                "saving":stage=="finalizing","displayKeys":self.lobby.shelf["keys"],"hotkeys":if stage=="paused"{3}else{7}});
            self.dirty=true;
        }
    }
    pub(crate) fn proof(&self)->Value{
        let p=&self.screen;let right=&p.right.values;let form=&self.pop.form;
        let mut state=json!({
            "focus":self.pt.focus,"motionPage":p.motion_page,"rightScroll":p.right.y,
            "markKind":right["Kind"],"tool":p.tool,"textLines":strv(&right["Text"]).lines().count(),
            "markWidth":num(&right["Width"])*num(&p.doc["aspect"]),"markHeight":right["Height"],
            "markTools":self.pop.menu.iter().filter_map(|(_,op,_)|op.strip_prefix("tool:")).collect::<Vec<_>>(),
            "fieldPreview":self.pop.preview_visible,
            "frame":(self.time()*num(&p.doc["fps"])).round()as u64,"keyPage":self.pop.page,
            "right":p.right.page,"background":right["Background"],"padding":right["Padding"],"radius":right["Radius"],
            "roles":self.images.keys().filter(|n|n.starts_with("asset/role/")).count(),"curve":array(&right["curve"]).len(),"presets":array(&right["rows"]).len(),
            "curveActive":self.pt.hover=="response_curve"&&p.right.response.is_some(),
            "presetName":array(&right["rows"]).iter().position(|r|r["name"]=="Rust UI 测试"&&r["key"].is_string()),
            "renamed":array(&right["rows"]).iter().position(|r|r["name"]=="Mio 临时预设"&&r["key"].is_string()),
            "confirmPreset":right["pending"]["op"],"saved":array(&right["rows"]).iter().any(|r|r["name"]=="Rust UI 测试"),
            "caption":array(&p.doc["layers"]).iter().any(|l|l["kind"]=="caption"&&strv(&l["label"]).contains("轻松剪辑")&&strv(&l["label"]).contains("Recorduo")),
            "pause":p.speech["minimum"]
        });
        let timeline=json!({
            "clips":array(&p.doc["clips"]).len(),
            "rangeEnds":p.timeline.range.iter().flatten().count(),"layerCount":array(&p.doc["layers"]).len(),
            "selectedCount":p.timeline.selection.len(),"selectedIndex":p.timeline.selection.first().map(|v|v.1),
            "cut":p.doc["clips"][0]["end"],"rate":p.doc["fps"],
            "selectedLane":p.timeline.selection.first().map(|v|v.0),"expanded":p.timeline.expanded,"videoHeight":p.timeline.row_height(&self.prefs,0,0),
            "scroll":p.timeline.scroll,"vertical":p.timeline.vertical,"gain":p.volume,"left":p.left.page,
            "zoom":p.timeline.zoom,"noSnap":p.timeline.no_snap,"mini":p.timeline.mini,
            "format":form["format"],"fps":form["fps"],"shortEdge":form["shortEdge"],
            "corner":right["corner"],"firstSpeed":p.doc["clips"][0]["speed"],"playKey":self.prefs["keys"]["play"],"countdown":self.lobby.shelf["countdown"],"keys":self.lobby.shelf["keys"],"searched":self.lobby.search=="演示"
        });
        if let (Value::Object(output),Value::Object(extra))=(&mut state,timeline){output.extend(extra)}
        state
    }
    pub(crate) fn proof_menu(&self,op:&str)->Option<String>{
        self.pop.menu.iter().position(|(_,key,_)|key==op).map(|index|format!("menu:{index}"))
    }
    pub fn status(&self)->Value{json!(&self.screen.status)}
    pub fn playing(&self)->bool{self.screen.playing}
    pub(crate) fn title_blocked(&self)->bool{!self.pop.dialog.is_empty()||!self.pop.menu.is_empty()||self.screen.right.page=="presets"}
    pub(crate) fn document_file(&self)->&str{strv(&self.screen.doc["fileName"])}
    pub fn popup(&self)->&str{&self.pop.dialog}
    pub fn scale(&self)->f32{self.prefs["scale"].as_f64().unwrap_or(1.).clamp(0.8,1.35) as f32}
    pub fn hwnd(&self)->HWND{self.host.window.load(std::sync::atomic::Ordering::Acquire) as _}
    pub fn shortcut(&self,id:&str)->&str{
        self.prefs["keys"][id].as_str().unwrap_or_else(||actions::KEYS.iter().find(|q|q.0==id).map_or("",|q|q.1))
    }
    #[cfg(test)]
    pub fn en(&self)->bool{self.language()=="en"}
    pub fn light(&self)->bool{self.prefs["theme"]=="light"||self.prefs["theme"]=="system"&&crate::shell::light()}
    fn text<'a>(&self,s:&'a str)->&'a str{self.locale().text(s)}
    pub fn hit(&self,x:f32,y:f32)->Option<Hit>{
        if !self.pop.menu.is_empty(){return Some(self.menu_hit(x,y))}
        let top=self.hits.iter().rev().find(|a|a.id!="feedback_status"&&a.r.contains(x,y));
        self.track_hit(top,x,y)
    }
    pub fn drag(&self)->&str{self.pt.down.as_ref().map_or("",|h|h.id.as_str())}
    fn toast(&mut self,msg:&str){
        self.pop.toast=self.text(msg).into();self.pop.until=Some(Instant::now()+Duration::from_secs(4));self.dirty=true;
    }
    fn error(&mut self,e:&str){
        self.status_error=e.to_string();self.toast(e)
    }
    fn remember(&mut self){
        if !self.host.smoke&&let Err(e)=crate::store::merge_ui(&self.host.profile(),&mut self.prefs_saved,&self.prefs){self.error(&e)}
    }
    fn item(&self)->(usize,usize){
        self.screen.timeline.selection.last().copied().unwrap_or((0,0))
    }
    fn view(&self)->Value{
        let r=self.screen.scene;
        let (lane,index)=self.item();
        let active=matches!((lane,self.screen.right.page.as_str()),(1,"zoom")|(3,"mark"));
        json!({"revision":self.rev(),"time":self.time(),"longEdge":self.edge(),"screen":[r.2,r.3],"lane":if active{lane}else{0},"index":index,"dark":!self.light(),"safe":self.prefs["safe_guides"]==true&&matches!(self.screen.right.page.as_str(),"motion"|"zoom")})
    }
    fn edge(&self)->u32{
        let q=&self.screen.quality;
        let d=num(&q["divisor"]);
        let edge=if d>0.{num(&self.screen.doc["width"]).max(num(&self.screen.doc["height"]))/d}else{num(&q["width"])};
        (edge.round() as u32).clamp(160,4096)
    }
    fn transport(&mut self,op:&str,scrub:bool){
        if !self.editing(){return}
        if op=="pause"&&self.screen.stop_audition(){self.follow_clock()}
        let q=&self.screen.quality;
        let fps=num(&q["fps"]) as u32;
        if op=="play"&&self.time()>=self.duration()-0.005{self.screen.clock=0.;}
        let result=crate::preview::preview_control(&self.host,self.rev(),op.into(),self.time(),self.edge(),fps,self.screen.volume,flag(&q["stillBlur"]),None,None,Some(scrub));
        if let Err(e)=result{self.error(&e);return}
        if op!="configure"{self.screen.audition_origin=None}
        self.screen.playing=op=="play"||op=="configure"&&self.playing();
        if !self.playing(){self.screen.peak_db=None;self.screen.last_meter=None;}
        self.screen.stage_pending=!scrub&&!self.playing();
        if scrub{self.pin_dirty=true;}else{self.dirty=true;}
    }
    fn pause(&mut self){if self.playing(){self.transport("pause",false)}}
    fn seek(&mut self,time:f64,scrub:bool){
        let rate=num(&self.screen.doc["fps"]).clamp(1.,240.);
        self.screen.clock=((time*rate).round_ties_even()/rate).clamp(0.,self.duration());
        self.screen.stage=Value::Null;
        self.transport("seek",scrub)
    }
    pub fn resize(&mut self,w:u32,h:u32,dpi:f32){
        if (self.w,self.h,self.dpi)!=(w as f32/dpi,h as f32/dpi,dpi){
            if !self.compact_home() && !self.pop.menu.is_empty(){self.dismiss_menu();self.pop.exit_menu.clear();}
            self.retire_presets(true)
        }
        self.w=w as f32/dpi;self.h=h as f32/dpi;self.dpi=dpi;
        if self.editing()&&self.pt.down.is_none(){self.restore_sizes()}
        self.dirty=true;
    }
    pub fn draw(&mut self,ink:&Ink,has_video:bool)->R{
        if self.lobby.view_transition.is_some() && !self.library_visible() {
            self.finish_project_transition();
        }
        let now=Instant::now();
        // Time spent idle is not part of a newly triggered animation.
        let dt=if self.effects {
            (now-self.last).as_secs_f32().min(if self.animation{0.05}else{1./90.})
        }else{1.};
        self.last=now;
        self.frame_count+=1;
        let mut motion=std::mem::take(&mut self.motion);
        for m in motion.values_mut(){m.used=false;}
        let mut b=Board{k:ink,pointer:[self.pt.x,self.pt.y],t:Theme::new(self.light()),dt,lang:self.locale(),focus:&self.pt.focus.clone(),hot:&self.pt.hover.clone(),pressed:&self.drag().to_owned(),hits:vec![],motion:&mut motion,more:false,clip:None,opacity:1.};
        let compact=self.compact_home();
        if self.pt.grip_held && (self.hud() || compact) { b.pressed="bar_grip"; }
        if !self.hud()&&!compact{b.k.rect(R(0.,0.,self.w,self.h),b.t.base,1.,0.)}
        let mut picture=R::default();
        self.screen.entrance=None;
        if self.editing(){
            for d in [&mut self.screen.left,&mut self.screen.right]{
                b.more|=d.wheel.advance(&mut d.y,d.max,dt);
            }
        }else if !compact&&!self.hud(){
            let l=&mut self.lobby;
            b.more|=l.wheel.advance(&mut l.offset,l.max,dt);
        }
        let counting = self.hud() && self.hud_centered() == Some(true);
        if !counting {
            self.lobby.countdown_shown = None;
            self.lobby.countdown_end = None;
        }
        if counting {
            // The countdown has its own opacity, independent of the bar.
            self.hud_view(&mut b)
        } else if self.hud() || compact {
            // Composite the entire bar once. Keep flyouts and hints outside
            // this layer, and leave the transparent menu reserve untouched.
            let bounds=if self.hud(){R(0.,0.,self.w,self.h)}else{R(0.,self.lobby.bar_y,self.w,Self::TOOLBAR_HEIGHT)};
            let _bar=ink.opacity_layer(bounds,RECORDING_BAR_OPACITY);
            if self.hud(){self.hud_view(&mut b)}else{self.record_toolbar(&mut b)}
        }else{
            if self.editing(){picture=self.editor(&mut b,has_video)}else{
                self.home(&mut b);
                if self.library_visible(){
                    self.screen.entrance=editor::fade_workspace(&mut b,&mut self.lobby.library_entered,now,
                        self.effects&&self.pop.dialog.is_empty()&&self.pop.menu.is_empty());
                }
            }
            self.window_buttons(&mut b);
        }
        if !b.hits.iter().any(|h|h.id=="panel:presets"){self.retire_presets(false)}
        // Draw the real layout and window controls before the recording reveal.
        // Dialogs and recovery messages must stay sharp and interactive.
        let arriving = self.editing() && self.screen.recording_arrival.is_some()
            && self.paint_recording_arrival(&mut b, picture, has_video, now);
        if !arriving { self.overlays(&mut b); }
        self.hits=b.hits;
        access::publish(self);
        if self.editing(){self.fill_media();}
        self.animation=b.more;self.dirty=false;
        motion.retain(|_,m|m.used);self.motion=motion;
        picture
    }
    fn window_buttons(&self,b:&mut Board){
        let zoomed=unsafe{windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed(self.hwnd())}!=0;
        for (i,(id,glyph,tip)) in [
            ("min","\u{e921}","最小化|Minimize"),
            ("max",if zoomed{"\u{e923}"}else{"\u{e922}"},"切换最大化|Maximize / Restore"),
            ("close","\u{e8bb}","关闭|Close")
        ].into_iter().enumerate(){
            b.button(R(self.w-101.+31.*i as f32,4.5,31.,31.),id,glyph,0,tip,Value::Null);
        }
        if self.screen.autosave_failed{
            b.txt(R(180.,0.,self.w-360.,40.),"自动保存失败，请手动保存|Auto-save failed. Save manually.",12.,false,1,b.t.red);
        }
    }
    #[cfg(test)]
    pub fn tick(&mut self){self.tick_scheduled(true)}
    pub(crate) fn tick_scheduled(&mut self,advance_motion:bool){
        self.repeat_stepper();
        self.auto_pan();
        self.scroll_dragged_row();
        while let Ok(result)=self.jobs.rx.try_recv(){self.finish(result)}
        self.dirty|=self.animation&&advance_motion;
        if let Some(end)=self.pop.until{
            let remaining=end.saturating_duration_since(Instant::now());
            if remaining.is_zero(){self.pop.until=None;self.dirty=true;}
            else if self.effects&&remaining<=popup::NOTICE_EXIT{self.dirty|=advance_motion}
        }
        if self.screen.style_feedback.as_ref().is_some_and(|(at,_,failed)|!*failed&&at.elapsed()>=Duration::from_secs(2)){
            self.screen.style_feedback=None;self.dirty=true;
        }
        if popup::tooltip_due(self.pt.entered,Instant::now()){
            self.pt.entered=None;self.pt.tip_shown=Some(Instant::now());self.dirty=true;
        }
        if self.hud(){
            if !self.host.smoke&&self.poll.elapsed().as_millis()>=150{
                self.poll=Instant::now();self.refresh_hud();
            }
        }else if !self.editing(){
            self.monitor_devices()
        }else{
            if let Some(s)=self.host.preview.snapshot(self.rev()){
                if self.playing()&&self.drag()!="scrub"&&s.ready{
                    self.pin_dirty|=self.screen.clock!=s.time;
                    self.screen.clock=s.time;
                    if !s.playing{self.screen.playing=false;self.screen.stage_pending=true;self.dirty=true;}
                    self.follow_clock();
                }
                if self.screen.status.ready!=s.ready&&self.drag()!="scrub"{self.dirty=true}
                if s.error!=self.screen.status.error&&let Some(message)=&s.error{
                    self.screen.playing=false;self.error(message);
                }
                if s.audio_error!=self.screen.status.audio_error{
                    self.dirty=true;
                    if let Some(message)=&s.audio_error{self.toast(message)}
                }
                if !self.playing() || self.screen.last_meter.is_none_or(|i|i.elapsed()>Duration::from_millis(65)){
                    let reading=editor::monitor_db(self.playing(),self.screen.volume,s.peak);
                    if reading!=self.screen.peak_db{self.screen.peak_db=reading;self.dirty=true;}
                    self.screen.last_meter=Some(Instant::now());
                }
                self.screen.status=s;
                // Rebind the authored timeline after a temporary speech edit finishes.
                if !self.playing()&&self.screen.audition_origin.is_some(){self.transport("pause",false)}
            }
            if self.screen.stage_pending&&!self.playing()&&self.screen.status.ready&&self.drag().is_empty()&&!self.busy{
                self.refresh_stage();
                self.pop.preview_dirty|=self.pop.preview_visible;
            }
            if self.pop.preview_dirty&&!self.busy&&!self.playing()&&self.screen.last_stage.is_none_or(|t|t.elapsed().as_millis()>=16){
                self.preview_inline();
            }
            if self.screen.drag_value.is_some()&&self.screen.last_stage.is_none_or(|i|i.elapsed().as_millis()>=15){self.preview_scalar()}
            if self.screen.last_stage.is_none_or(|i|i.elapsed().as_millis()>=8)
                && let Some((hit,x,y))=self.screen.draw_pending.take(){
                self.screen.last_stage=Some(Instant::now());
                self.stage_update(&hit,x,y,false)
            }
            if self.screen.autosave.is_some_and(|v|v.due(Instant::now(),self.screen.autosave_failed))&&!self.busy&&self.drag().is_empty(){
                self.screen.autosave=None;self.submit("auto_save",json!({"revision":self.rev()}),false);
            }
            if self.poll.elapsed().as_millis()>90{
                self.poll=Instant::now();
                if self.screen.sr.is_some(){self.poll_sr()}
                if self.pop.dialog=="progress"{
                    self.update_export(crate::movie::export_status(&self.host));
                }
                if self.screen.progress.is_object(){
                    self.dirty|=self.screen.update_progress(crate::speech::speech_progress(&self.host));
                }
            }
        }
    }
}

impl Ui {
    #[cfg(test)]
    pub fn animating(&self)->bool{self.animation||self.gesture_pending()}
    pub(crate) fn motion_pending(&self)->bool{self.animation}
    pub(crate) fn gesture_pending(&self)->bool{
        self.pop.preview_dirty||self.pt.repeat.is_some()
            ||self.dragging_row()
            ||self.screen.timeline.pan_at.is_some()||self.screen.draw_pending.is_some()
            ||self.screen.drag_value.is_some()
    }
}
