use super::*;
mod inline;
mod output;
mod shortcuts;
mod contact;
mod appearance;
mod flags;
pub(super) use flags::load_flags;
pub(super) use contact::Feedback;
pub(super) mod menu;
#[cfg(test)]
mod progress_tests;
#[cfg(test)]
mod motion_tests;
#[cfg(test)]
mod tooltip_tests;

pub(super) const NOTICE_EXIT: Duration = Duration::from_millis(150);
impl Ui {
    // Wake once at the start of a fade, not every frame during a long notice.
    pub(crate) fn hint_wait(&self, ms:u32)->u32{
        let now=Instant::now();
        let mut delay=ms;
        let mut wake=|at:Instant|{
            if let Some(left)=at.checked_duration_since(now){
                delay=delay.min(left.as_micros().div_ceil(1000).max(1) as u32);
            }
        };
        if let Some(at)=self.pt.entered {wake(at+Duration::from_millis(400))}
        if let Some(end)=self.pop.until {
            wake(end);
            if self.effects {wake(end-NOTICE_EXIT)}
        }
        delay
    }

    pub(in crate::ui) fn hint_alpha(&self,b:&mut Board,notice:bool)->f32{
        if !self.effects{return 1.}
        let now=Instant::now();
        let alpha=if notice&&let Some(end)=self.pop.until {
            let left=end.saturating_duration_since(now).as_secs_f32();
            let enter=((4.-left)/0.16).clamp(0.,1.);
            let leave=(left/NOTICE_EXIT.as_secs_f32()).min(1.);
            curve(enter)*leave*leave*(3.-2.*leave)
        }else if let Some(at)=self.pt.tip_shown{
            curve((now.saturating_duration_since(at).as_secs_f32()/0.1).min(1.))
        }else{1.};
        b.more|=alpha<1.;
        alpha
    }
}

pub(super) use macstyle_ui_native::popup::{CardMotion,transform,tooltip_due};
#[cfg(test)] pub(super) use macstyle_ui_native::popup::{opening,closing};
#[cfg(test)] use macstyle_ui_native::extras::pending_offset;
use macstyle_ui_native::popup::MenuRow;

fn export_progress(b:&mut Board,r:R,v:&Value,stopping:bool,effects:bool,seconds:f32)->bool{
    let state=strv(&v["state"]);
    let running=matches!(state,"running"|"starting");
    let p=if state=="done"{1.}else{num(&v["progress"]).clamp(0.,1.) as f32};
    let pending=running&&(state=="starting"||p<=0.||stopping);
    let track=R(r.0,r.1-1.,r.2,8.);
    b.progress(track,(!pending).then_some(p),effects,seconds);
    if pending{loader::inline(b,r.0+10.,r.1+33.,19.,seconds,effects);}
    pending
}
fn path_lines(value:&str,width:f32)->Vec<String>{
    let mut out=vec![];
    let mut line=String::new();
    let mut used=0.;
    for c in value.chars(){
        let w=if c.is_ascii(){12.}else{15.};
        if used+w>width{out.push(std::mem::take(&mut line));used=0.}
        line.push(c);used+=w;
    }
    out.push(line);
    out
}
pub(super) fn choice(label:&str,key:&str)->(String,String,Value){(label.into(),key.into(),Value::Null)}
impl Ui{
    pub(crate) fn deactivate_controls(&mut self){
        self.abort();
        if self.pop.dialog=="feedback"{self.cancel()}
        self.pop.feedback=None;
        if !self.pop.menu.is_empty(){self.dismiss_menu()}
        self.pop.exit_menu.clear();
        if self.pop.dialog=="input"&&self.pop.action=="preset_name"{self.cancel()}
        if self.screen.right.page=="presets"&&self.pop.dialog.is_empty(){self.close_presets()}
        self.pt.hover.clear();
        self.dirty=true;
    }
    pub fn sync_motion(&mut self){
        self.effects=effects_enabled();
        if !self.effects{
            self.pop.entered=None;
            self.pop.menu_motion=CardMotion::default();
            self.pop.exit_menu.clear();
            self.finish_feedback_motion();
            if self.screen.right.page=="presets"{self.screen.right.card_motion=CardMotion::default()}
            else{self.screen.right.presets=None}
        }
        self.dirty=true
    }
    pub(super) fn dismiss_menu(&mut self){
        if self.drag().starts_with("menu")||self.drag()=="scroll:menu"{self.pt.down=None}
        if self.effects&&!self.pop.menu.is_empty(){
            self.pop.menu_motion=self.pop.menu_motion.hide(Instant::now());
            self.pop.exit_menu=std::mem::take(&mut self.pop.menu);
            self.pop.menu_focus|=pointer::menu_item(&self.pt.hover);
        }else{self.pop.menu.clear();self.pop.exit_menu.clear();}
        if !self.pop.under_menu.is_empty(){self.hits=std::mem::take(&mut self.pop.under_menu);}
        if !self.pop.source_id.is_empty()&&self.hits.iter().any(|h|h.id==self.pop.source_id){self.pt.focus=self.pop.source_id.clone()}
        self.pt.hover.clear();
        self.dirty=true;
    }
    pub(super) fn menu(&mut self,anchor:&str,options:Vec<(String,String,Value)>){
        if options.is_empty(){return}
        if !self.pop.menu.is_empty(){self.dismiss_menu()}
        self.pop.feedback=None;
        self.pop.prefix.clear();self.pop.prefix_time=None;
        let control = if self.compact_home() {
            match anchor {
                "settings"|"toolbar_options"|"capture_fps"|"countdown"=>"toolbar_more",
                "microphone"=>"toggle_device:microphone",
                "speakers"=>"toggle_device:speakers",
                "camera"=>"toggle_device:camera",
                _=>anchor,
            }
        } else { anchor };
        let position=self.hits.iter().find(|h|h.id==control).map_or(R(self.pt.x,self.pt.y,1.,1.),|h|h.r);
        // Different submenus can share a trigger on the compact toolbar.
        let resume=(self.pop.source_id==control && self.pop.anchor==position
            && self.pop.exit_menu==options).then_some(self.pop.menu_motion);
        self.pop.anchor=position;
        let current=match anchor{
            "mini"=>json!(self.screen.timeline.mini),
            "theme"|"settings"=>json!(self.prefs["theme"].as_str().unwrap_or("dark")),
            "language"=>json!(self.language()),
            "fps"=>self.screen.quality["fps"].clone(),
            "quality"=>self.screen.quality["divisor"].clone(),
            "capture_fps"=>self.lobby.shelf["fps"].clone(),
            "countdown"=>self.lobby.shelf["countdown"].clone(),
            "scale"=>json!((self.scale()*100.).round()as u32),
            "aspect"=>self.screen.doc["sceneAspect"].clone(),
            "crop_ratio"=>self.pop.form["aspect"].clone(),
            "input_position"=>self.screen.right.values["style"]["Position"].clone(),
            "speech_model"=>self.screen.speech["model"].clone(),
            id if id.starts_with("export:")=>self.pop.form[&id[7..]].clone(),
            "volume"=>json!((self.screen.volume*100.).round() as u32),
            _=>Value::Null,
        };
        self.pop.checked=options.iter().position(|(_,_,v)|(!current.is_null()||anchor=="crop_ratio")
            &&(*v==current||current.is_number()&&v.is_number()&&(num(v)-num(&current)).abs()<1e-6));
        self.pop.source_id=control.into();
        self.pop.menu_motion=CardMotion::show(resume,Instant::now(),self.effects);
        self.pop.exit_menu.clear();self.pop.menu=options;
        // Keep the Enter target and checkmark independent from the active row.
        self.pop.selected=self.pop.checked.unwrap_or(0);
        self.pop.menu_focus=false;
        if pointer::menu_item(&self.pt.hover){self.pt.hover.clear()}
        // A down/up pair can arrive before the next draw. Use the same
        // toolbar anchor and opening direction here as in position_toolbar.
        self.pop.rect=if self.compact_home(){
            let a=self.pop.anchor;
            let h=if self.h<=Self::TOOLBAR_HEIGHT+1.{Self::TOOLBAR_HEIGHT+Self::TOOLBAR_SPACE}else{self.h};
            menu::layout(R(a.0,self.lobby.bar_y,a.2,Self::TOOLBAR_HEIGHT),self.w,h,&self.pop.menu,self.locale())
        }else{menu::layout(self.pop.anchor,self.w,self.h,&self.pop.menu,self.locale())};
        self.pop.offset=0;self.pop.wheel_lines=0.;
        self.reveal_option();
        self.pop.locked=false;self.dirty=true;
    }
    pub(super) fn dialog(&mut self,id:&str,form:Value){
        self.pop.drag_offset=[0.;2];
        self.pop.language_open=false;
        self.pop.language_slide=Tween::at(false);
        self.pop.language_tick=None;
        self.pop.language_bounds=R::default();
        self.pop.feedback=None;
        if !self.pop.menu.is_empty(){self.dismiss_menu()}
        // Replacing a visible modal (e.g. export settings with progress)
        // must not reveal the workspace by restarting its dimming layer.
        let replacing=self.hits.iter().any(|h|h.id=="dialog_title");
        self.pop.exit_menu.clear();self.pop.menu.clear();self.pop.dialog=id.to_owned();self.pop.form=form;
        self.pop.entered=(self.effects&&!replacing).then(Instant::now);
        self.pop.field.clear();self.pop.text_rect=R::default();self.pop.page=0;self.pt.focus.clear();self.dirty=true;
    }
    // Keep the root cause intact. File/decoder messages can contain '|',
    // which is a locale separator only for strings authored by our UI.
    pub(super) fn document_error(&mut self,reason:&str){
        self.status_error=reason.into();
        let message=match reason{
            "请选择本地工程或视频"=>self.text("请选择本地工程或视频|Choose a local Recorduo project or video."),
            "请选择个人工程目录"=>self.text("请选择个人工程目录|Save your project in a personal folder."),
            "工程已更改"|"保存期间工程已更改"=>self.text("工程已更改|The project changed. Please save again."),
            "仅支持本地素材"=>self.text("仅支持本地素材|Only local media files are supported."),
            "找不到工程引用的本地素材"=>self.text("找不到工程引用的本地素材|The project refers to a missing media file."),
            "路径无效"|"无效的素材路径"|"素材路径无效"=>self.text("路径无效|The file path is invalid."),
            "源视频未找到"=>self.text("源视频未找到|The source video could not be found."),
            _=>reason,
        };
        self.pop.until=None;
        self.dialog("document_error",json!({"title":self.text("操作未完成|Could not finish"),"value":message}));
        self.pt.focus="ok".into();
    }
    pub(super) fn confirm(&mut self,title:&str,action:&str,obj:Value){
        self.dialog("confirm",json!({"title":self.text(title),"value":obj}));self.pop.action=action.into();
    }
    pub(super) fn prompt(&mut self,title:&str,action:&str,text:&str,obj:Value){
        self.pop.entry_id=self.pop.entry_id.wrapping_add(1);
        self.pop.entry_point=None;
        self.dialog("input",json!({"title":self.text(title),"value":obj}));
        self.pop.action=action.into();self.pop.input=text.to_owned();self.pop.field="text".into();
    }
    pub fn multiline(&self)->bool{self.pop.dialog=="input"&&matches!(self.pop.action.as_str(),"set_caption"|"edit_mark"|"mark_text")}
    pub fn input_limit(&self)->usize{
        match self.pop.action.as_str(){"search_text"=>100,"rename"=>200,"preset_name"=>28,"set_hex"=>7,"frame_entry"=>12,s if s.starts_with("number:")=>40,_=>262144}
    }
    pub fn field(&self)->Option<(&str,R)>{
        if self.pop.field.is_empty()||self.pop.text_rect.2<2.{None}else{Some((&self.pop.input,self.pop.text_rect))}
    }
    pub(super) fn cancel(&mut self){
        if !self.pop.menu.is_empty(){self.dismiss_menu();}
        else if self.pop.dialog=="appearance"&&self.pop.language_open{self.set_language_drawer(false)}
        else if self.pop.dialog=="progress"{self.stop_export()}
        else if self.pop.dialog=="feedback"{self.close_feedback()}
        else if self.pop.dialog=="cursor_library"{self.close_cursor_library()}
        else if self.pop.dialog=="hotspot"{self.return_to_cursor_library()}

        else if self.pop.dialog=="export"&&self.busy{return}
        else{
            if self.pop.dialog=="input"{self.restore_field_focus()}
            if self.pop.dialog=="input"&&self.pop.action=="set_hex"&&self.pop.form["value"]["picker"]==true{
                self.finish_hex(self.pop.form["value"].clone(),"",true);return
            }
            if self.pop.dialog=="color"{
                self.pt.focus=format!("color:{}:{}",strv(&self.pop.form["section"]),strv(&self.pop.form["op"]));
            }
            if self.pop.dialog=="input"&&self.pop.action=="search_text"{
                self.lobby.search.clear();self.lobby.offset=0.;self.lobby.selected=None;self.pt.focus="search".into();
            }
            if self.pop.dialog=="input"&&self.pop.action=="mark_text"{
                self.pop.preview_visible=true;self.screen.tool.clear();self.pt.focus="tool:text".into();
            }
            self.end_inline_preview();
            if self.pop.dialog=="input"&&self.pop.action=="preset_name"{self.restore_preset_focus()}
            if self.pop.dialog=="crop"{
                self.host.crop.cancel(Some(self.screen.token));self.screen.token=0;self.screen.crop=None;
            }
            self.pop.pointer_image=None;self.pop.color_plane=None;
            self.pop.dialog.clear();self.pop.field.clear();self.pop.return_action.clear();
        }
        self.dirty=true;
    }
    fn menu_view(&mut self,b:&mut Board){
        let compact=self.compact_home();
        if !self.pop.menu.is_empty()&&!self.pop.source_id.is_empty()&&!b.hits.iter().any(|h|h.id==self.pop.source_id){
            self.dismiss_menu();self.pop.exit_menu.clear();b.more|=compact;return
        }
        let p=&mut self.pop;
        let exiting=p.menu.is_empty();
        let ([alpha,scale,shift],moving)=p.menu_motion.sample(Instant::now(),!exiting,self.effects);
        if exiting&&!moving{
            p.exit_menu.clear();
            b.more|=compact; // Shrink the topmost input region on the next turn.
            return
        }
        let menu=if exiting{&p.exit_menu}else{&p.menu};
        let a=p.anchor;
        let r=p.rect;
        let count=menu::rows(r);
        b.more|=moving;
        let surface=macstyle_ui_native::popup::card(b.k,b.t,r,a,[alpha,scale,shift],compact);
        let alpha=surface.alpha;
        b.opacity=alpha;
        if !exiting{p.under_menu=std::mem::take(&mut b.hits);b.hit(R(0.,0.,self.w,self.h),"dismiss","",Value::Null);}
        b.k.clip(r);
        p.offset=p.offset.min(menu.len().saturating_sub(count));
        let overflow=count<menu.len();
        let has_icons=menu.iter().any(|q|!menu::icon(&q.1).is_empty());
        let highlight=p.menu_focus||!exiting&&pointer::menu_item(&self.pt.hover);
        let divider=menu::source_divider(menu,&self.lobby.sources,p.offset,count);
        for (i,(s,action,_))in menu.iter().enumerate().skip(p.offset).take(count){
            let row=menu::row(p.rect,overflow,i-p.offset);
            if divider==Some(i){b.divider(row.0+7.,row.1,row.2-14.)}
            let rect=menu::item_rect(row,i,divider);
            let id=format!("menu:{i}");
            let selected=highlight&&i==p.selected;
            let gutter=p.checked.is_some()||has_icons;
            let flag=action=="pref:language";
            let delete=menu::deletion(menu,i).is_some();
            b.menu_item(rect,if exiting{""}else{&id},MenuRow{
                title:s,icon:menu::icon(action),gutter,checked:p.checked==Some(i),selected,
                separator:i>p.offset&&menu::separator(action),delete,leading:if flag{30.}else{0.},
            },json!(i));
            if flag{
                let inset=if gutter{27.}else{9.};
                flags::draw(&self.images,b,R(rect.0+inset,rect.y()-8.,24.,16.),strv(&menu[i].2),alpha);
            }
            if !exiting{
                if delete{
                    let id=format!("menu_delete:{i}");
                    b.hit(menu::trash(rect),&id,"删除|Delete",json!(i));
                    b.name(&id,"删除|Delete",access::Kind::MenuItem)
                }
            }
        }
        if overflow&&!exiting{b.scroll_bar(R(p.rect.0,p.rect.1+5.,p.rect.2,count as f32*28.),menu.len()as f32*28.,p.offset as f32,"scroll:menu")}
        b.opacity=1.;b.k.pop()
    }
    pub(super) fn overlays(&mut self,b:&mut Board){
        let dialog=!self.hud()&&self.pop.feedback.is_none()&&!self.pop.dialog.is_empty();
        let inline=dialog&&self.inline_dialog(b);
        let open=dialog&&!inline;
        let retract=self.wants_toolbar()&&!self.compact_home();
        // Animate only the backdrop after dismissal. No stale controls, hit
        // targets or native EDIT are kept alive to render the last frames.
        let dt=if !self.effects||b.dt>=1.||self.hud()||self.compact_home()||inline{1.}
            else if open!=self.pop.modal_visible{0.}else{b.dt};
        self.pop.modal_visible=open;
        let (amount,moving)=self.pop.modal_fade.update(open,dt,macstyle_ui_native::modal::BACKDROP_DURATION,3);
        self.pop.modal_cover=amount>0.;
        b.more|=moving;
        if self.hud(){return}
        if open{self.modal(b,amount)}
        else if amount>0.{b.k.modal_backdrop(R(0.,0.,self.w,self.h),amount)}
        if retract{
            // The temporary full-sized owner has no active controls. Give
            // the shell one last frame to restore the transparent toolbar.
            b.hits.clear();
            b.more=true;
            return
        }
        if self.pop.feedback.is_some(){self.feedback_view(b)}
        if !self.pop.menu.is_empty()||!self.pop.exit_menu.is_empty(){self.menu_view(b)}
        else if self.compact_home() { self.toolbar_hint_view(b); }
        else if self.pt.entered.is_none()&&self.drag().is_empty()
            // Project rows keep the path for identity checks, never as hover text.
            && !self.pt.hover.starts_with("recent:")
            &&let Some(i)=b.hits.iter().rposition(|v|v.id==self.pt.hover&&v.r.contains(self.pt.x,self.pt.y))
            &&!b.hits[i].tip.is_empty(){
            let alpha=self.hint_alpha(b,false);
            let _=b.k.tooltip(&b.hits[i].tip,[self.pt.x,self.pt.y],[self.w,self.h],[b.t.control,b.t.edge,b.t.text],alpha);
        }
        if self.pop.until.is_some()&&!self.compact_home(){
            let w=(self.pop.toast.chars().count()as f32*13.5+26.).clamp(155.,(self.w-20.).max(156.));
            let alpha=self.hint_alpha(b,true);
            let r=R((self.w-w)/2.,(self.h-73.).max(0.)+5.*(1.-alpha),w,36.);
            let _fade=b.k.opacity_layer(r.pad(-1.),alpha);
            b.k.rect(r,b.t.menu,1.,10.);b.k.edge(r,b.t.edge,1.,10.,1.);b.txt(r.pad(5.),&self.pop.toast,13.,false,1,b.t.text)
        }
    }
    fn inline_dialog(&mut self,b:&mut Board)->bool{
        if b.hits.iter().any(|h|h.id=="hue")&&
            (self.pop.dialog=="color"||self.pop.dialog=="input"&&self.pop.action=="set_hex"){
            let data=if self.pop.dialog=="color"{&self.pop.form}else{&self.pop.form["value"]};
            let key=format!("{}:{}",strv(&data["section"]),strv(&data["op"]));
            let chip=format!("color:{key}");
            let field=format!("hexfield:{key}");
            let mut controls=std::mem::take(&mut b.hits);
            b.hit(R(0.,0.,self.w,self.h),"dismiss","",Value::Null);
            controls.retain(|h|matches!(h.id.as_str(),"ok"|"cancel"|"sat"|"hue")||h.id==field||h.id==chip);
            b.hits.extend(controls);
            self.inline_view(b);
            return true
        }
        if self.inline_view(b){return true}
        let kind=self.pop.dialog.as_str();
        if kind=="input"&&self.pop.action=="preset_name"{
            let create=self.creating_preset();
            let anchor=if create{"preset_save".to_owned()}else{format!("preset:apply:{}",self.pop.form["value"]["index"])};
            let d=&self.screen.right;
            if let Some(hit)=b.hits.iter().find(|h|h.id==anchor)&&hit.r.3>=32.&&d.area.2>=215.{
                let r=R(d.area.0+8.,hit.r.1,d.area.2-16.,hit.r.3);
                b.hits.clear();
                b.hit(R(0.,0.,self.w,self.h),"dismiss","",Value::Null);
                b.k.rect(r.pad(-2.),b.t.panel,1.,5.);
                let outer=R(r.0+2.,r.y()-17.,r.2-123.,34.);
                self.pop.text_rect=metrics::edit_content(outer,"preset_name").center(outer.2-18.,22.);
                b.k.surface(outer.center(outer.2,24.),6.,Some(b.t.field),Some(if matches!(self.pt.focus.as_str(),"cancel"|"ok"){b.t.edge}else{b.t.selected}),1.);
                b.btn(R(r.right()-114.,r.y()-15.,56.,30.),"cancel","取消|Cancel",1);
                b.btn(R(r.right()-54.,r.y()-15.,54.,30.),"ok",if create{"保存|Save"}else{"确定|OK"},2);
                return true
            }
        }
        false
    }
    fn modal(&mut self,b:&mut Board,amount:f32){
        let kind=self.pop.dialog.as_str();
        let (title,w,h)=match kind{
            "keys"=>("编辑快捷键|Editor shortcuts",470.,self.shortcut_height()),
            "appearance"=>("外观设置|Appearance",448.,360.),
            "unsaved"=>("保存工程更改？|Save changes?",440.,166.),
            "confirm" if self.pop.form["value"]["path"].is_string()=>(strv(&self.pop.form["title"]),620.,270.),
            "capture_notice"=>(strv(&self.pop.form["title"]),550.,310.),
            "document_error"=>(strv(&self.pop.form["title"]),440.,212.),
            "export"=>("导出视频|Export video",440.,self.export_height()),
            "progress"=>self.progress_dialog(),
            "crop"=>{
                let [sw,sh]=self.crop_source();
                let original=(sw/sh)as f32;
                let max_h=(self.h-178.).clamp(280.,640.);
                let width=((max_h-32.)*original+72.).clamp(600.,(self.w-64.).clamp(600.,960.));
                ("裁剪画面|Crop video",width,((width-72.)/original+32.).clamp(260.,max_h)+117.)
            }

            "pause_options"=>("停顿设置|Pause settings",440.,212.),
            "color"=>("颜色|Color",348.,382.),
            "cursor_library"=>("光标库|Cursor library",520.,332.+array(&self.pop.form["rows"]).len().min(3)as f32*104.),
            "hotspot"=>("点击图像设置热点|Click to set hotspot",310.,344.),
            "input"=>(strv(&self.pop.form["title"]),440.,if self.multiline(){251.}else{183.}),
            _=>(strv(&self.pop.form["title"]),440.,168.)
        };
        let w=w.min(self.w-12.);let h=h.min(self.h-10.);
        let progress=if self.effects{
            self.pop.entered.map_or(1.,|i|i.elapsed().as_secs_f32()/macstyle_ui_native::modal::DURATION)
        }else{1.};
        let pose=macstyle_ui_native::modal::Modal::new(progress).with_backdrop(amount);
        let [dx,dy]=self.pop.drag_offset;
        // Child EDIT and IME placement must be final on their first frame.
        // Drag offsets already include the title's position at mouse-down.
        let rise=if kind=="input" || [dx,dy]!=[0.,0.]{0.}else{pose.rise};
        let r=R(((self.w-w)*0.5+dx).clamp(0.,self.w-w),
            ((self.h-h)*0.5+dy+rise).clamp(0.,self.h-h),w,h);
        let f=&self.pop.form;
        let _dialog=pose.show(b,R(0.,0.,self.w,self.h),r);
        b.hit(R(r.0,r.1,r.2,51.),"dialog_title","",json!(r.3));
        let x=r.0+20.;let y=r.1+51.;
        let title_width=if kind=="progress"{w-146.}else{w-78.};
        b.txt(R(x,r.1+20.,title_width,31.),title,18.,true,0,b.t.text);
        if kind!="progress"{
            b.button(R(r.right()-51.,r.1+20.,31.,31.),"dialog_close","\u{e8bb}",0,"关闭|Close",Value::Null);
        }
        let mut ok="确定|OK";let mut cancel="取消|Cancel";
        match kind{
            "input"=>{
                if self.pop.action=="set_caption"{
                    let a=&f["value"];
                    b.sub(R(x,y-4.,w-40.,25.),&format!("{}   –   {}      ·    Ctrl + Enter",clock(num(&a["start"])),clock(num(&a["end"]))));
                }
                let outer=R(x,y+if self.pop.action=="set_caption"{24.}else{4.},w-40.,if self.multiline(){114.}else{36.});
                self.pop.text_rect=metrics::edit_content(outer,&self.pop.action);
                let face=if self.multiline(){outer}else{outer.center(outer.2,26.)};
                b.k.surface(face,6.,Some(b.t.field),Some(b.t.selected),1.);
            }
            "keys"=>{self.shortcut_list(b,r);b.opacity=1.;return}
            "appearance"=>{self.appearance(b,r);b.opacity=1.;return}
            "cursor_library"=>{self.cursor_library_modal(b,r);b.opacity=1.;return}
            "unsaved"=>{
                b.sub(R(x,y+8.,w-40.,24.),"原始素材不会被修改。|The original media will be preserved.");
                b.btn(R(x,r.bottom()-50.,90.,30.),"discard","不保存|Discard",1);
                ok="保存|Save";
            }
            "capture_notice"|"document_error"=>{
                if kind=="document_error"{ok="知道了|OK"}
                let lines=strv(&f["value"]).lines().flat_map(|v|path_lines(v,w-48.)).collect::<Vec<_>>();
                let count=(((h-111.)/20.).floor()as usize).max(1);
                let pages=lines.len().div_ceil(count).max(1);
                let page=self.pop.page.min(pages-1);
                for (i,line) in lines.iter().skip(page*count).take(count).enumerate(){
                    let _=b.k.text(line,R(x,y+20.*i as f32,w-40.,20.),12.,false,0,b.t.muted,b.opacity);
                }
                if pages>1{
                    b.btn(R(x,r.bottom()-50.,32.,30.),if page>0{"path_back"}else{""},"‹",1);
                    b.sub(R(x+42.,r.bottom()-50.,75.,30.),&format!("{} / {pages}",page+1));
                    b.btn(R(x+117.,r.bottom()-50.,32.,30.),if page+1<pages{"path_next"}else{""},"›",1)
                }
                cancel="";
            }
            "crop"=>{
                let [sw,sh]=self.crop_source();
                let ratio=match f["aspect"].as_f64(){
                    None=>self.text("自由比例|Free"),
                    Some(0.)=>self.text("原始比例|Original"),
                    Some(a)=>mio_core::preferences::RATIOS.iter().find(|(_,v)|(a-v).abs()<1e-6).map_or(self.text("画幅|Ratio"),|v|v.0),
                };
                let enabled=self.screen.crop.is_some();
                let footer=r.bottom()-50.;
                b.btn(R(x,footer,110.,30.),if enabled{"crop_ratio"}else{""},&format!("{ratio}   ⌄"),1);
                b.btn(R(x+118.,footer,76.,30.),if enabled{"crop_reset"}else{""},"重置|Reset",1);
                let dest=R(x,y,w-40.,h-117.);
                b.k.rect(dest,b.t.stage,1.,12.);
                if let Some(pic)=&self.screen.crop{
                    let full=dest.pad(16.).fit_device((sw/sh)as f32,self.dpi);
                    pic.show(b.k,full);
                    let crop=full.project(self.screen.crop_box.map(|a|a as f32));
                    for shade in [R(full.0,full.1,full.2,crop.1-full.1),R(full.0,crop.bottom(),full.2,full.bottom()-crop.bottom()),R(full.0,crop.1,crop.0-full.0,crop.3),R(crop.right(),crop.1,full.right()-crop.right(),crop.3)]{
                        if shade.2>0.&&shade.3>0.{b.k.rect(shade,0,168./255.,0.)}
                    }
                    b.hit(full.pad(-9.),"crop_box","",json!(self.screen.crop_box));
                    if crop.2.min(crop.3)>=48.{
                        for i in 1..3{
                            let p=i as f32/3.;
                            b.k.line(crop.0+crop.2*p,crop.1,crop.0+crop.2*p,crop.bottom(),1.,0xffffff,101./255.);
                            b.k.line(crop.0,crop.1+crop.3*p,crop.right(),crop.1+crop.3*p,1.,0xffffff,101./255.)
                        }
                    }
                    b.k.edge(crop,0,144./255.,0.,2.5);
                    b.k.edge(crop,0xffffff,1.,0.,1.);
                    let arm=16f32.min(crop.2.min(crop.3)*0.25);
                    for (width,color,opacity) in [(5.,0,112./255.),(3.5,0xffffff,1.)]{
                        let line=|x,y,z,t|b.k.line(x,y,z,t,width,color,opacity);
                        for (x,dx) in [(crop.0,arm),(crop.right(),-arm)]{
                            for (y,dy) in [(crop.1,arm),(crop.bottom(),-arm)]{
                                line(x,y,x+dx,y);
                                line(x,y,x,y+dy);
                            }
                            if crop.3>=70.{line(x,crop.y()-10.,x,crop.y()+10.)}
                        }
                        if crop.2>=70.{for y in [crop.1,crop.bottom()]{line(crop.x()-10.,y,crop.x()+10.,y)}}
                    }
                    b.txt(R(x+200.,footer,w-400.-40.,30.),&self.crop_pixel_label([sw,sh]),13.,false,1,b.t.muted);
                }else{
                    let failed=f["failed"]==true;
                    if !failed{loader::inline(b,dest.x(),dest.y()-32.,24.,self.start.elapsed().as_secs_f32(),self.effects)}
                    b.txt(dest,if failed{"无法读取画面|Frame unavailable"}else{"正在读取画面…|Reading frame…"},14.,false,1,if failed{b.t.red}else{b.t.muted})
                }
                ok="应用|Apply"
            }
            "export"=>{self.export_settings(b,r);b.opacity=1.;return}
            "progress"=>{self.export_activity(b,r);b.opacity=1.;return}
            "pause_options"=>{
                for(i,(label,key))in [("最短停顿|Minimum","minimum"),("保留间隔|Keep","keep")].iter().enumerate(){
                    b.label(R(x,y+i as f32*41.,130.,32.),label);
                    let (lo,hi)=if i==0{(0.30,3.)}else{(0.12,mio_core::preferences::Preferences::gap_limit(num(&f["minimum"])))};
                    b.slider(R(x+134.,y+i as f32*41.,w-242.,32.),&format!("slide:pause:{key}"),num(&f[*key]),lo,hi,0.01);
                    b.rolling_text(&format!("reading:pause:{key}"),R(r.right()-76.,y+i as f32*41.,63.,32.),&format!("{:.2} s",num(&f[*key])),num(&f[*key]),12.,false,0,b.t.muted);
                }
            }

            "color"=>self.palette(b,x,y,w-40.),
            "hotspot"=>{
                if let Some(pic)=&self.pop.pointer_image{
                    let target=R(r.x()-98.,y,196.,196.).fit(pic.aspect());
                    b.k.rect(target,0x48484e,1.,0.);
                    pic.show(b.k,target);
                    let xx=target.0+target.2*((num(&f["x"])+0.5)/num(&f["image"]["Width"]).max(1.))as f32;
                    let yy=target.1+target.3*((num(&f["y"])+0.5)/num(&f["image"]["Height"]).max(1.))as f32;
                    b.k.line(xx-9.5,yy,xx+9.5,yy,1.5,0xffca58,1.);
                    b.k.line(xx,yy-9.5,xx,yy+9.5,1.5,0xffca58,1.);
                    b.k.edge(R(xx-6.,yy-6.,12.,12.),0xffca58,1.,6.,1.5);
                    ok="使用此光标|Apply cursor";
                    b.hit(target,"hotspot_pick","点击设置热点|Set hotspot",Value::Null);
                    b.txt(R(x,y+201.,w-40.,24.),&format!("x   {}       y   {}",f["x"],f["y"]),13.,true,1,b.t.text);
                }
            }
            _=>{
                if let Some(v)=self.pop.form["value"]["path"].as_str(){
                    let lines=path_lines(v,w-46.);
                    let count=(((h-110.)/20.).floor()as usize).max(1);
                    let pages=lines.len().div_ceil(count).max(1);
                    let page=self.pop.page.min(pages-1);
                    for(i,line)in lines.iter().skip(page*count).take(count).enumerate(){b.label(R(x,y+i as f32*20.,w-40.,20.),line)}
                    if pages>1{
                        b.btn(R(x,r.bottom()-50.,32.,30.),if page>0{"path_back"}else{""},"‹",1);
                        b.sub(R(x+42.,r.bottom()-50.,75.,30.),&format!("{} / {pages}",page+1));
                        b.btn(R(x+117.,r.bottom()-50.,32.,30.),if page+1<pages{"path_next"}else{""},"›",1);
                    }
                }
            }
        }
        if !cancel.is_empty(){b.btn(R(r.right()-196.,r.bottom()-50.,80.,30.),"cancel",cancel,1)}
        b.btn(R(r.right()-108.,r.bottom()-50.,88.,30.),if kind=="crop"&&self.screen.crop.is_none(){""}else{"ok"},ok,2);
        b.opacity=1.;
    }
}

