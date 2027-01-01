use super::*;
mod canvas;
mod controls;
mod crop;
#[cfg(test)]mod menu_tests;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
fn held(v:i32)->bool{unsafe{GetKeyState(v)<0}}
fn opens_menu(key:&str)->bool{
    matches!(key,"history_sort"|"toolbar_more"|"toolbar_options"|"input_position"|"speech_model"|"caption_files"|"aspect"|"crop_ratio"|"mini"|"add"|"quality"|"fps"|"theme"|"settings"|"volume"|"capture_fps"|"countdown"|"scale"|"language"|"source"|"camera"|"speakers"|"microphone"|"tools")
}
pub(super) fn menu_item(id:&str)->bool{id.starts_with("menu:")||id.starts_with("menu_delete:")}
fn prefix_expired(age:Duration)->bool{age.as_millis()>900}
fn coords(r:R,x:f32,y:f32)->[f32;2]{r.uv(x,y).map(|v|v.clamp(0.,1.))}
impl Ui{
    // Input messages are drained in batches. Their own modifier bits remain
    // accurate even if the physical Shift key has been released meanwhile.
    pub(crate) fn mouse_modifiers(&mut self,flags:usize){
        self.pt.mouse_shift=flags&4!=0;self.pt.mouse_ctrl=flags&8!=0;
        self.pt.mouse_alt=(flags&crate::shell::MOUSE_ALT_PRESENT!=0).then_some(flags&crate::shell::MOUSE_ALT_DOWN!=0);
        if self.drag()=="stage"&&self.pt.st["shift"].as_bool().is_some_and(|v|v!=self.pt.mouse_shift){
            self.shift_drawing(self.pt.mouse_shift)
        }
    }
    pub(crate) fn proof_mark_center(&self)->Option<[f32;2]>{
        let stage=&self.screen.stage;
        let mark=array(&stage["marks"]).iter().find(|m|m["index"]==stage["selected"])?;
        let rect=&mark["rect"];
        let r=self.screen.scene;
        Some([(num(&rect[0])+num(&rect[2]))as f32/(2.*r.2),(num(&rect[1])+num(&rect[3]))as f32/(2.*r.3)])
    }
    pub(crate) fn proof_crop(&self)->[f64;4]{self.screen.crop_box}
    pub fn hover(&mut self,x:f32,y:f32){
        let (last_x,last_y)=(self.pt.x,self.pt.y);
        self.pt.x=x;self.pt.y=y;
        if !self.pop.menu.is_empty()&&self.drag()!="scroll:menu"{
            // Resizing a flyout may emit WM_MOUSEMOVE for a stationary cursor.
            if x!=last_x||y!=last_y{self.menu_hover(x,y)}
            return
        }
        if let Some(mut h)=self.pt.down.clone(){
            let dx=(x-self.pt.origin[0]).abs();
            if self.window_pressed(){
                self.pt.moved|=!h.r.contains(x,y)&&dx.hypot(y-self.pt.origin[1])>3.;
                return
            }
            if !self.pt.moved && (h.id.starts_with("clip:")||h.id=="scrub") {
                self.vertical_row_drag(&mut h,x,y);
                if h.id.starts_with("row:"){self.pt.down=Some(h.clone());}
            }
            let moved=if h.id.starts_with("number:"){range::dragged(dx)}else if h.id.starts_with("slide:")||h.id.starts_with("dial:")||h.id.starts_with("scroll:")||matches!(h.id.as_str(),"sat"|"hue"){true}else if self.pt.gesture.is_some()&&h.id!="stage"{dx.hypot(y-self.pt.origin[1])>3.}else{dx.max((y-self.pt.origin[1]).abs())>3.};
            self.pt.moved|=moved;
            if self.pt.moved||matches!(h.id.as_str(),"scrub"|"crop_box"|"t_scroll"|"v_scroll"){self.motion(&h,x,y)}
        }else{
            let hit=self.hit(x,y);
            if let Some(ref h)=hit&&h.id.starts_with("clip:")&&h.id==self.pt.hover{
                let edge=|x|timeline::grip(x,num(&h.meta["left"])as f32,num(&h.meta["right"])as f32);
                if edge(last_x)!=edge(x){self.dirty=true}
            }
            let hover=hit.map_or(String::new(),|h|h.id);
            if hover=="scrub_area" && self.mark_gap_at(last_x,last_y)!=self.mark_gap_at(x,y){self.dirty=true;}
            if hover=="response_curve"||hover.starts_with("slide:"){self.dirty=true;}
            else if hover.starts_with("clip:")||matches!(hover.as_str(),"scrub"|"scrub_area"|"zoom_gap"){self.pin_dirty=true;}
            if self.pt.hover!=hover{
                self.pt.hover=hover;
                self.pt.entered=Some(Instant::now());
                self.dirty=true;
            }
        }
    }
    pub(crate) fn clip_edge(&self,hit:Option<&Hit>,x:f32)->bool{
        if self.drag().starts_with("clip:"){return self.pt.st["grip"]!="body"}
        hit.is_some_and(|h|super::timeline::grip(x,num(&h.meta["left"])as f32,num(&h.meta["right"])as f32)!="body")
    }
    pub(crate) fn clip_cursor(&self,hit:Option<&Hit>,x:f32)->u8{
        if self.clip_edge(hit,x){return 1}
        if self.drag().starts_with("clip:"){return if self.pt.moved{5}else{3}}
        if hit.is_none(){0}else if self.on_timeline_head(x){1}else{3}
    }
    fn on_timeline_head(&self,x:f32)->bool{
        let t=&self.screen.timeline;
        (x-t.tracks.0-((self.time()-t.scroll)*t.pps)as f32).abs()<=3.
    }
    pub(crate) fn timeline_cursor(&self,id:&str,x:f32)->u8{
        if id=="scrub"{return 3}
        if id=="scrub_area" && self.mark_gap_at(x,self.pt.y).is_some_and(|(_,plus)|plus){return 3}
        let at=self.range_time(x);
        if id=="zoom_gap"&&timeline::gap(&self.screen.doc,at,self.duration(),num(&self.screen.doc["fps"])).is_some(){3}
        else if self.on_timeline_head(x){1}else{0}
    }
    pub fn down(&mut self,x:f32,y:f32,double:bool,right:bool){
        self.stop_scrolling();
        // A menu restores its trigger as the next Tab stop even after a
        // mouse dismissal. Only explicit focus navigation should mark it.
        if self.pt.focus_visible { self.pt.focus_visible=false; self.dirty=true; }
        if matches!(self.drag(),"stage"|"crop_box"){return}
        self.pt.x=x;self.pt.y=y;
        if self.pop.dialog=="appearance" && self.pop.language_open && !self.pop.language_bounds.contains(x,y){
            self.set_language_drawer(false);
            return
        }
        let Some(mut hit)=self.hit(x,y)else{self.blur_inline();return};
        if hit.id=="menu_gap"||right&&(!self.pop.dialog.is_empty()&&!self.annotation_input()||menu_item(&hit.id)){return}
        if hit.id=="dialog_title"{
            self.pt.origin=[x,y];self.pt.down=Some(hit);self.pt.moved=false;return
        }
        if self.leave_inline(&hit.id){return}
        if !right&&hit.id=="edit_text"{
            self.edit_annotation(Some([x,y]));
            return
        }
        if self.preset_outside(&hit,x,y)||right&&hit.id.starts_with("preset"){return}
        if hit.id=="dismiss"&&!self.pop.menu.is_empty(){
            let old=self.pop.source_id.clone();
            self.dismiss_menu();
            let Some(next)=self.hit(x,y)else{return};
            if next.id==old||next.id=="dismiss"{return}
            hit=next;
        }
        if self.busy&&!self.hud()&&!matches!(hit.id.as_str(),"min"|"max"|"cancel_speech")
            &&(right||!hit.id.starts_with("toggle_device:")||!self.manual_device_pending()){return}
        if !self.current_library_hit(&hit){return}
        self.pt.origin=[x,y];self.pt.moved=false;self.pt.st=Value::Null;self.pt.drag=0.;
        self.pt.focus.clear();self.pt.hover=hit.id.clone();self.dirty=true;
        if !right{self.focus_rail(&hit.id);self.press_feedback(&hit.id);}
        self.pt.gesture=None;
        if !self.pop.menu.is_empty(){self.pop.menu_focus=false}
        if menu_item(&hit.id){
            self.pop.selected=hit.meta.as_u64().unwrap_or(0)as usize;
            self.pt.down=Some(hit);return
        }
        if hit.id.starts_with("scroll:"){
            if !right{self.scroll_widget(&hit,y,true);self.pt.down=Some(hit)}
            return
        }
        if !right&&matches!(hit.id.as_str(),"prev"|"next"){self.start_stepper(hit);return}
        if hit.id.starts_with("slot:"){self.slot_press(&hit.id,double,right);return}
        if hit.id.starts_with("preset:"){
            self.pt.focus=hit.id.clone();
            if double{return}
        }
        if matches!(hit.id.as_str(),"t_scroll"|"v_scroll"){self.pause()}
        if !hit.id.starts_with("preset")&&self.editing()&&self.pop.dialog.is_empty()&&self.pop.menu.is_empty()&&y>=self.screen.timeline.rail.1&&!right{self.remember_selection()}
        if right{
            if self.compact_home()&&let Some(key)=hit.id.strip_prefix("toggle_device:"){
                self.request_devices(key,false)
            }else if self.compact_home()&&hit.id=="source"{
                self.enqueue("capture_targets",json!({"toolbar":"display"}))
            }else if hit.id=="fit"&&self.editing(){self.track_view_menu("fit")}
            else if let Some(i)=super::navigation::project_index(&hit.id){self.recent_menu(i)}
            else if hit.id=="stage"{self.run_action("stage_menu",Value::Null)}
            else if self.editing()&&y>=self.screen.timeline.rail.1{
                if hit.id.starts_with("clip:"){
                    let(l,i)=(num(&hit.meta["lane"])as usize,num(&hit.meta["index"])as usize);
                    if !self.screen.timeline.selection.contains(&(l,i)){self.choose(l,i,false,false)}
                }
                self.timeline_menu_at(x,hit.id.starts_with("clip:"));
            }
            return
        }
        let shift=self.pt.mouse_shift;let ctrl=self.pt.mouse_ctrl;
        if double&&matches!(hit.id.as_str(),"left_div"|"right_div"|"timeline_div"){
            if let Some(obj)=self.prefs.as_object_mut(){
                obj.remove(&hit.id);
                if hit.id=="timeline_div"{obj.remove("timeline_height");}
            }
            self.restore_sizes();self.remember();return
        }
        if hit.id.starts_with("reset:"){
            if double{self.click(hit)}
            return
        }
        if hit.id.starts_with("recent:")&&double{
            if let Some(i)=super::navigation::project_index(&hit.id)
                &&let Some(v)=self.lobby.entries.get(i).cloned(){
                self.run_action(if flag(&v["missing"]){"shelf:relink"}else{"shelf:open"},v)
            }
            return
        }
        if !right&&hit.id=="expand_audio"{self.pt.gesture=None;self.click(hit);return}
        if let Some(key)=hit.id.strip_prefix("row_size:")&&double{
            self.save_row(Some(key));self.pt.gesture=None;return
        }
        if hit.id.starts_with("row:")&&ctrl{
            let old=self.screen.timeline.selection.clone();
            self.click(hit);
            let t=&mut self.screen.timeline;
            let all=t.selection.iter().all(|v|old.contains(v));
            let current=std::mem::take(&mut t.selection);
            let mut ids=old;
            if all{ids.retain(|v|!current.contains(v));}
            else if let Some(first)=current.first(){
                ids.retain(|v|(v.0==0)==(first.0==0));
                for v in current{if !ids.contains(&v){ids.push(v)}}
            }
            t.selection=ids;
            self.pt.gesture=None;
            return
        }
        let t=&self.screen.timeline;
        let head=t.tracks.0+((self.time()-t.scroll)*t.pps)as f32;
        let on_head=!ctrl&&!shift&&(x-head).abs()<=3.&&y>=t.rail.1&&y<=t.tracks.bottom();
        if hit.id=="zoom_gap"&&self.pt.mouse_alt.unwrap_or_else(||held(18)){self.pt.gesture=None;return}
        if hit.id.starts_with("clip:"){
            let(l,i)=(num(&hit.meta["lane"])as usize,num(&hit.meta["index"])as usize);
            self.pause();
            let grip=super::timeline::grip(x,num(&hit.meta["left"])as f32,num(&hit.meta["right"])as f32);
            if let Some(g)=self.pt.gesture.as_mut(){g.item=Some((l,i))}
            if on_head&&grip=="body"{hit.id="scrub".into()}else{
                self.screen.timeline.begin_item_selection();
                if !self.screen.timeline.selection.contains(&(l,i))||ctrl||shift{self.choose(l,i,ctrl,shift)}
                if ctrl&&!self.screen.timeline.selection.contains(&(l,i)){self.pt.gesture=None;return}
                self.pt.st=json!({"grip":grip});
                if double&&l==2{self.run_action(&format!("caption:{i}"),Value::Null);return}
                if l==0&&array(&self.screen.doc["clips"]).len()==1&&grip=="body"{hit.id="scrub".into()}
            }
        }else if matches!(hit.id.as_str(),"scrub_area"|"zoom_gap"){
            // The first click moves the playhead here. Arm insertion before
            // routing the second press to scrub, then let a drag cancel it.
            if hit.id=="zoom_gap"&&double&&!ctrl&&!shift&&let Some(g)=self.pt.gesture.as_mut(){
                g.insert_zoom=true;
            }
            if on_head{
                if hit.id=="scrub_area"{self.pt.st=json!({"markGap":true});}
                hit.id="scrub".into()
            }else{
                self.screen.timeline.begin_item_selection()
            }
        }
        let t=&self.screen.timeline;
        match hit.id.as_str(){
            "dismiss"=>{self.cancel();return}
            "scrub" if double&&t.rail.contains(x,y)=>{self.zoom(0.,x);self.pt.gesture=None;return}
            "scrub"=>{
                let closest=if !shift&&t.edit_range().is_some()&&t.rail.contains(x,y){
                    t.range.iter().position(|a|a.is_some_and(|v|(x-t.tracks.0-((v-t.scroll)*t.pps)as f32).abs()<5.))
                }else{None};
                if let Some(n)=closest{hit.id="range".into();self.pt.st=json!({"end":n});}
                else if shift{hit.id="range".into();let t=self.range_time(x);self.screen.timeline.range=[Some(t),Some(t)];self.pt.st=json!({"end":1});}
                else{self.seek(self.range_time(x),true)}
            }
            "scrub_area"|"zoom_gap"=>{self.pause()}
            "t_scroll"|"v_scroll"=>self.scroll_grab(&hit,x,y,true),
            "stage"=>{
                self.begin_stage(x,y);
                if self.pt.st.is_null(){return}
                if self.pt.st["lens"]==true{self.screen.draw_pending=Some((hit.clone(),x,y))}
            }
            "crop_box"=>{
                let Some(grip)=self.crop_handle(x,y)else{return};
                self.pt.st=json!({"handle":grip})
            }
            _=>{}
        }
        if hit.id.starts_with("slide:")||hit.id.starts_with("dial:")||matches!(hit.id.as_str(),"hue"|"sat"|"hotspot_pick"){
            self.pt.focus=hit.id.clone();
            if matches!(hit.id.as_str(),"hue"|"sat"){self.pt.st=json!(self.pop.hsv)}
            self.motion(&hit,x,y)
        }
        if hit.id=="pick_window"{
            self.pt.down=Some(hit);
            self.pt.entered=None;
            self.pop.until=None;
            return
        }
        if opens_menu(&hit.id){
            self.click(hit);return
        }
        self.pt.down=Some(hit);
    }
    pub fn up(&mut self,x:f32,y:f32){
        self.pt.x=x;self.pt.y=y;
        // A click arms the picker for the next release. A drag is committed
        // directly by the shell, using the actual desktop position at drop.
        if self.window_pressed()&&!self.pt.moved{
            self.pt.moved=true;
            self.dirty=true;
            return
        }
        let Some(mut hit)=self.pt.down.take()else{
            if !self.pop.menu.is_empty()&&!self.pop.locked{
                self.pop.locked=true;
                let h=self.menu_hit(x,y);
                if menu_item(&h.id){self.click(h)}
                else{
                    // ReleaseAt includes the entire inflated border. Other
                    // controls still use half-open rectangles for shared edges.
                    let a=self.pop.anchor.pad(-5.);
                    if !(x>=a.0&&x<=a.right()&&y>=a.1&&y<=a.bottom()){self.dismiss_menu()}
                }
            }
            return
        };
        self.vertical_row_drag(&mut hit,x,y);
        let id=hit.id.as_str();
        self.dirty=true;
        if id=="dialog_title"{
            if self.pt.moved||x!=self.pt.origin[0]||y!=self.pt.origin[1]{self.motion(&hit,x,y)}
            self.pt.moved=false;return
        }
        if self.pt.gesture.is_some()&&id!="stage"{
            let [ox,oy]=self.pt.origin;
            self.pt.moved|=(x-ox).hypot(y-oy)>3.;
            // Pointer-up can be the only delivered motion (coalesced messages).
            if id=="range"||self.pt.moved&&(id.starts_with("clip:")||matches!(id,"scrub_area"|"zoom_gap")){
                self.motion(&hit,x,y)
            }
            self.screen.timeline.pan_at=None;
        }
        if menu_item(id){
            let release=self.menu_hit(x,y);
            // A drag starting on a trash button must never fall through to apply.
            if menu_item(&release.id)&&(!id.starts_with("menu_delete:")||release.id==id){self.click(release)}
            else{self.dismiss_menu()}
            return
        }
        if matches!(id,"prev"|"next"){self.pt.repeat=None;return}
        if id.starts_with("scroll:"){self.scroll_widget(&hit,y,false);return}
        if id.starts_with("slide:")||id.starts_with("dial:")||id.starts_with("number:")&&(self.pt.moved||range::dragged(x-self.pt.origin[0]))||matches!(id,"sat"|"hue"){
            self.motion(&hit,x,y)
        }
        if matches!(id,"timeline_div"|"left_div"|"right_div"){
            let delta=if id=="timeline_div"{y-self.pt.origin[1]}else{x-self.pt.origin[0]};
            if self.pt.moved||delta.abs()>3.{
                self.motion(&hit,x,y);
                self.prefs[id]=json!(match id{"left_div"=>self.screen.left.width,"right_div"=>self.screen.right.width,_=>self.screen.divider});
                if id=="timeline_div"{self.prefs["timeline_height"]=json!(self.screen.divider*self.timeline_space())}
                self.remember();
            }
        }else if id.starts_with("row:")&&self.pt.moved{
            self.drop_row(id,y)
        }else if id.starts_with("row_size:"){
            if self.pt.moved{self.motion(&hit,x,y);self.save_row(None)}
        }else if matches!(id,"pan"|"t_scroll"|"v_scroll"){
            if self.pt.moved{self.motion(&hit,x,y)}
        }else if id=="scrub"{
            let at=self.range_time(x);
            self.seek(at,false);
            if !self.pt.moved{
                if let Some((l,i))=self.pt.gesture.as_ref().and_then(|g|g.item){
                    self.choose(l,i,false,false);
                    self.selected_panel(l);
                    if l==3{self.edit_annotation(None)}
                }
                else if self.pt.st["markGap"]==true&&!self.pt.mouse_alt.unwrap_or_else(||held(18)){self.insert_hovered_mark(x,y)}
            }
        }else if id=="scrub_area"||id=="zoom_gap"{
            if !self.pt.moved{
                let modifiers=self.pt.gesture.as_ref().is_some_and(|g|g.additive||g.extending);
                if !modifiers{
                    self.screen.timeline.selection.clear();
                    self.seek(self.range_time(x),false);
                    if id=="scrub_area"&&!self.pt.mouse_alt.unwrap_or_else(||held(18)){self.insert_hovered_mark(x,y)}
                }
            }
            self.screen.stage_pending=true;
        }else if id=="range"{
            if let [Some(a),Some(z)]=self.screen.timeline.range{self.screen.timeline.range=[Some(a.min(z)),Some(a.max(z))];}
            self.seek(self.range_time(x),false);
        }else if id.starts_with("clip:")&&!self.pt.moved{
            if let Some(g)=self.pt.gesture.as_ref()&&let Some((lane,i))=g.item{
                let (add,extend)=(g.additive,g.extending);
                if !add&&!extend{self.choose(lane,i,false,false)}
                if !add{self.seek(self.range_time(x),false)}
                self.selected_panel(lane);
                if lane==3&&!add&&!extend&&self.pt.st["grip"]=="body"{self.edit_annotation(None)}
            }
        }
        else if id=="stage"{
            self.screen.draw_pending=None;
            if self.pt.st["index"].is_number(){self.show_panel("mark",false)}
            let distance=(x-self.pt.origin[0]).abs().max((y-self.pt.origin[1]).abs());
            if self.pt.moved||distance>3.||self.pt.st["tool"].is_string()||self.pt.st["lens"]==true
                ||self.pt.st["camera"].is_object()&&distance>0.{
                self.stage_update(&hit,x,y,true)
            }else if self.pt.st["handle"]=="move"&&self.pt.st["index"].is_number(){
                self.edit_annotation(None)
            }
            self.screen.stage_pending=true;
        }else if id=="crop_box"{
            self.drag_crop(&hit,x,y)
        }else if id.starts_with("clip:")&&self.pt.moved{
            self.commit_timeline_drag(x)
        }else if let Some((key,value))=self.screen.drag_value.take(){
            // A frame can be painted before the edit reply reaches the inspector.
            // Keep the released value for display only when a job was accepted.
            let idle=!self.busy;
            self.numeric(&key,value);
            if idle&&self.busy{self.screen.pending_value=Some((key,value))}
        }
        else if hit.r.contains(x,y)&&!self.pt.moved{
            self.click(hit);
            // Menus created on button-up already finished their opening gesture.
            if !self.pop.menu.is_empty(){self.pop.locked=true}
        }
        if !self.pt.moved&&self.pt.gesture.as_ref().is_some_and(|g|g.insert_zoom)
            &&!self.pt.mouse_ctrl&&!self.pt.mouse_shift&&!self.pt.mouse_alt.unwrap_or_else(||held(18)){
            self.insert_hovered_zoom()
        }
        self.pt.gesture=None;self.pt.st=Value::Null;self.pt.drag=0.;self.pt.moved=false;
    }
    pub fn abort(&mut self){
        if !self.pop.menu.is_empty()&&(!self.pop.locked||menu_item(self.drag())||self.drag()=="scroll:menu"){self.dismiss_menu()}
        if let Some(h)=self.pt.down.take(){
            if h.id=="dialog_title"{self.pt.moved=false;self.dirty=true;return}
            if matches!(h.id.as_str(),"hue"|"sat"){
                self.pop.hsv=std::array::from_fn(|i|num(&self.pt.st[i])as f32);
                self.pt.st=Value::Null;self.pt.moved=false;
                self.refresh_color();return
            }
            if matches!(h.id.as_str(),"prev"|"next")||h.id.starts_with("scroll:"){
                self.pt.repeat=None;self.dirty=true;return
            }
            if h.id=="crop_box"{
                self.screen.crop_box=std::array::from_fn(|i|num(&h.meta[i]));
                self.pt.st=Value::Null;self.pt.moved=false;self.dirty=true;
                return
            }
            if h.id=="stage"{self.screen.tool.clear()}
            if matches!(h.id.as_str(),"timeline_div"|"left_div"|"right_div"){self.restore_sizes()}
            self.screen.timeline.row_drag=None;
            self.restore_selection();self.screen.drag_value=None;self.screen.shown_value=None;self.screen.draw_pending=None;
            self.pt.st=Value::Null;self.dirty=true;
            if h.id=="stage"{
                self.screen.stage=Value::Null;
                self.transport("seek",false);
             }else if self.editing()&&!h.id.starts_with("row:")&&!h.id.starts_with("row_size:")&&!matches!(h.id.as_str(),"pan"|"t_scroll"|"v_scroll"|"timeline_div"|"left_div"|"right_div"){self.seek(self.time(),false)}
        }
    }
    fn motion(&mut self,h:&Hit,x:f32,y:f32){
        let dx=x-self.pt.origin[0];let dy=y-self.pt.origin[1];
        match h.id.as_str(){
            "dialog_title"=>{
                let cx=(self.w-h.r.2).max(0.)*0.5;
                let cy=(self.h-num(&h.meta)as f32).max(0.)*0.5;
                self.pop.drag_offset=[(h.r.0+dx-cx).clamp(-cx,cx),(h.r.1+dy-cy).clamp(-cy,cy)];
                self.dirty=true;
            }
            _ if h.id.starts_with("scroll:")=>self.scroll_widget(h,y,false),
            "scrub"=>{self.seek(self.range_time(x),true);return}
            "range"=>{
                let at=self.range_time(x);
                self.screen.timeline.range[(num(&self.pt.st["end"])as usize).min(1)]=Some(at);
                if (self.time()-at).abs()>1e-7{self.seek(at,true)}
            }
            "scrub_area"|"zoom_gap"=>self.marquee(x,y),
            "t_scroll"|"v_scroll"=>self.scroll_grab(h,x,y,false),
            "pan"=>self.pan(dx,dy),
            _ if h.id.starts_with("row:")=>{},
            _ if h.id.starts_with("row_size:")=>self.screen.timeline.adjust_height(&h.id[9..],num(&h.meta)as f32+dy),
            "left_div"=>self.screen.left.width=(num(&h.meta)as f32+dx).clamp(268.,editor::dock_limit(self.w)),
            "right_div"=>self.screen.right.width=(num(&h.meta)as f32-dx).clamp(268.,editor::dock_limit(self.w)),
            "timeline_div"=>self.resize_timeline(num(&h.meta)as f32-dy),
            "stage"=>{self.screen.draw_pending=Some((h.clone(),x,y));return}
            "crop_box"=>self.drag_crop(h,x,y),
            _ if h.id.starts_with("dial:")=>{
                let a=x-h.r.x();let z=y-h.r.y();
                if a.hypot(z)>=5.*(h.r.2.min(h.r.3)/80.).min(1.){
                    let step=if self.pt.mouse_shift{15.}else{1.};
                    let degrees=((a.atan2(-z).to_degrees()/step).round_ties_even()*step).rem_euclid(360.);
                    self.screen.drag_value=Some((h.id[5..].to_string(),degrees as f64));
                }
            }
            "hue"|"sat"=>self.pick(&h.id,colors::point(h,x,y)),
            "hotspot_pick"=>{
                let [u,v]=coords(h.r,x,y);
                for(key,dim,frac)in [("x","Width",u),("y","Height",v)]{
                    let d=num(&self.pop.form["image"][dim])as u32;
                    self.pop.form[key]=json!(((d as f32*frac).floor()as u32).min(d.saturating_sub(1)));
                }
            }
            _ if h.id.starts_with("clip:")=>self.drag_items(dx,x,self.pt.mouse_alt.unwrap_or_else(||held(18))),
            _ if h.id.starts_with("slide:")||h.id.starts_with("number:")=>{
                let key=h.id.split_once(':').unwrap().1;let a=&h.meta;
                let (lo,hi,step,val)=(num(&a[0]),num(&a[1]),num(&a[2]),num(&a[3]));
                let value=if h.id.starts_with("number:"){
                    let raw=range::numeric_drag(val,dx,num(&a[5])as f32,lo,hi,self.pt.mouse_shift);
                    range::snap(raw,lo,hi,step)
                }else{range::slider_value(h.r,[lo,hi,step,val],self.pt.origin[0],x)};
                let Some(value)=value else{return};
                if value==val&&self.screen.drag_value.is_none()&&!matches!(key,"monitor"|"zoom_time")&&!key.starts_with("pause:")&&!key.starts_with("speech:"){return}
                if key=="zoom_time"{self.zoom_level(value)}
                else if key=="monitor"{self.run_action("gain",json!(value*100.))}
                else if key.starts_with("pause:")||key.starts_with("speech:"){self.numeric(key,value)}
                else{self.screen.drag_value=Some((key.into(),value))}
            }
            _=>return
        }
        self.dirty=true
    }
    fn begin_stage(&mut self,x:f32,y:f32){
        self.pause();
        let r=self.screen.scene;
        let pt=coords(r,x,y);
        let shift=self.pt.mouse_shift;
        if !self.screen.tool.is_empty(){
            self.pt.st=json!({"tool":self.screen.tool,"from":pt,"shift":shift});return
        }
        let clip_inset=self.screen.right.page=="video"&&self.screen.right.values["clipMode"]=="Overlay"
            && self.screen.timeline.selection.last().is_some_and(|&(l,i)|l==0&&self.span(l,i).is_some_and(|c|
                self.time()>=num(&c["start"])&&self.time()<num(&c["end"])));
        if (self.screen.right.page=="inset"||clip_inset)&&let Ok(Some(grip))=crate::inspector::inset::webcam_grip(&self.host,self.rev(),pt,self.time()){
            self.pt.st=json!({"camera":grip,"from":pt});return
        }
        if self.screen.stage_pending||self.screen.stage.is_null(){self.refresh_stage()}
        if self.screen.stage["lens"]==true{
            self.pt.st=json!({"from":pt,"handle":"move","lens":true});return
        }
        if let Some((i,grip))=canvas::pick(&self.screen.stage,x-r.0,y-r.1,shift){
            // Defer any inspector reveal until release. Otherwise the first
            // press also translates and resizes the stage beneath the pointer.
            self.remember_selection();
            self.screen.timeline.begin_item_selection();
            self.choose(3,i,false,false);
            self.pt.st=json!({"from":pt,"handle":grip,"index":i,"shift":shift});
        }else if self.screen.stage["selected"].is_number(){
            self.screen.timeline.selection.clear();
            self.screen.stage_pending=true;
            self.load_panel();
        }
    }
    pub(super) fn stage_update(&mut self,_hit:&Hit,x:f32,y:f32,commit:bool){
        // The press is anchored in canvas fractions. A resize or DPI change
        // after that press affects the current cursor conversion only.
        let r=self.screen.scene;
        let p=coords(r,x,y);let state=&self.pt.st;let rev=self.rev();let time=self.time();
        let shift=state["shift"]==true;
        let (op,args)=if let Some(tool)=state["tool"].as_str(){
            let mark=json!({"kind":tool,"screen":[r.2,r.3],"longEdge":self.edge(),"from":state["from"],"to":p,"shift":shift,"text":"","dark":!self.light()});
            if commit{self.screen.tool.clear()}
            (if commit{"create_mark"}else{"preview_mark"},json!({"revision":rev,"time":time,"mark":mark}))
        }else if let Some(camera)=state["camera"].as_object(){
            let point:[f64;2]=std::array::from_fn(|i|{
                let travel=num(&camera["travel"][i]);
                let delta=if travel>0.00001{(p[i]as f64-num(&state["from"][i]))/travel}else{0.};
                (num(&camera["origin"][i])+delta).clamp(0.,1.)
            });
            if commit{
                if (0..2).map(|i|(point[i]-num(&camera["origin"][i])).abs()).sum::<f64>()<=0.00001{
                    self.transport("seek",false)
                }else{self.change("inset","Move",json!(point))}
                return
            }
            ("preview_webcam",json!({"revision":rev,"time":time,"point":point}))
        }else{
            let mut view=self.view();
            if state["index"].is_number(){view["lane"]=json!(3);view["index"]=state["index"].clone()}
            ("stage_move",json!({"view":view,"drag":{"from":state["from"],"to":p,"shift":shift,"handle":state["handle"]},"commit":commit}))
        };
        if commit{self.enqueue(op,args)}
        else if let Err(e)=commands::invoke(&self.host,op,args){self.error(&e)}
    }
    pub fn wheel(&mut self,amount:f32,x:f32,y:f32,modifiers:usize){
        self.dirty=true;
        if self.annotation_input()&&self.pop.action=="edit_mark"&&!self.pop.text_rect.contains(x,y){
            self.blur_inline();
            if self.busy{return}
        }
        if !self.pop.menu.is_empty(){
            self.menu_wheel(amount,x,y);
        }else if self.pop.dialog=="cursor_library"{
            self.cursor_library_wheel(amount,x,y);
        }else if self.pop.dialog=="keys"{
            if self.hits.iter().any(|h|h.id=="scroll:keys"&&y>=h.r.1&&y<=h.r.bottom()&&x<=h.r.right()&&x>=h.r.right()-430.){
                self.scroll_shortcuts(self.pop.offset as f32-amount*64.);
            }
        }else if !self.pop.dialog.is_empty(){}else if !self.editing(){
            let glide=self.effects&&self.pt.down.is_none();
            let l=&mut self.lobby;
            l.wheel.turn(&mut l.offset,l.max,amount,52.,glide);
            self.pt.hover.clear();
        }else if self.preset_wheel(amount,x,y){return
        }else if y>=self.screen.timeline.rail.1{
            if self.pt.down.is_some(){return}
            // The modifier snapshot belongs to this wheel event, even after key-up.
            const MK_CONTROL:usize=8;
            const MK_SHIFT:usize=4;
            if modifiers&MK_CONTROL!=0{self.zoom(1.33f64.powf(amount as f64),x)}
            else if modifiers&MK_SHIFT!=0||self.screen.timeline.limit<=0.{
                let n=self.duration();let t=&mut self.screen.timeline;
                t.scroll=(t.scroll-amount as f64*0.105*n/t.zoom).clamp(0.,n*(1.-1./t.zoom))
            }else{self.screen.timeline.wheel_rows(amount)}
        }else{
            for d in [&mut self.screen.left,&mut self.screen.right]{
                if d.area.contains(x,y){
                    d.wheel.turn(&mut d.y,d.max,amount,64.,self.effects&&self.pt.down.is_none());
                    self.pt.hover.clear();
                }
            }
        }
    }
    pub fn key(&mut self,key:u32){
        self.stop_scrolling();
        if key==27 && matches!(self.lobby.prepare,Some(home::Prepare::Record(_))){
            self.lobby.prepare=None;
            self.dirty=true;
            return;
        }
        if key==16&&self.drag()=="stage"{self.shift_drawing(true);return}
        // Native Tab and Ctrl+Tab share the panel's local focus scope.
        if key==9&&self.preset_tab(held(16)){return}
        if self.preset_key(key){return}
        let ctrl=held(17);let shift=held(16);
        if key==27{
            if self.hud() && self.hud_centered()==Some(true) {
                self.run_action("stop_capture",Value::Null);
                return
            }
            if self.pop.dialog=="keys"&&!self.pop.action.is_empty(){self.pop.action.clear();self.pop.input.clear();self.dirty=true}
            else if !self.pop.menu.is_empty(){self.cancel()}
            else if self.pt.down.is_some(){self.abort()}
            else if !self.pop.dialog.is_empty(){self.cancel()}
            else if self.screen.left.page=="caption"&&self.screen.progress["op"]=="verify"{self.cancel_speech()}
            else if self.busy&&self.screen.blocking_speech(){self.cancel_speech()}
            else if self.editing()&&(self.screen.audition_origin.is_some()||!self.screen.tool.is_empty()
                ||self.shortcut("clear")=="Esc"&&!ctrl&&!shift&&!held(18)){self.run_action("clear",Value::Null)}
            return
        }
        if !self.pop.menu.is_empty(){
            let n=self.pop.menu.len();
            match key{
                9=>{self.dismiss_menu();return}
                48..=57|65..=90 if !ctrl&&!held(18)=>{
                    let lang=self.locale();
                    let p=&mut self.pop;
                    if p.prefix_time.is_none_or(|t|prefix_expired(t.elapsed())){p.prefix.clear()}
                    let c=char::from_u32(key).unwrap().to_ascii_lowercase();
                    let cycle=p.prefix.len()==1&&p.prefix.starts_with(c);
                    if !cycle&&p.prefix.len()<64{p.prefix.push(c)}
                    p.prefix_time=Some(Instant::now());
                    let start=p.selected+usize::from(cycle||p.prefix.len()==1);
                    if let Some(i)=(0..n).map(|i|(start+i)%n).find(|&i|{
                        tr(&p.menu[i].0,lang).trim_start_matches(|c:char|!c.is_alphanumeric()).to_lowercase().starts_with(&p.prefix)
                    }){p.selected=i}else{return}
                }
                36=>self.pop.selected=0,35=>self.pop.selected=n-1,
                38=>self.pop.selected=(self.pop.selected+n-1)%n,
                40=>self.pop.selected=(self.pop.selected+1)%n,
                46 if !ctrl&&!shift&&!held(18)=>{self.delete_option(self.pop.selected);return}
                13|32=>{let (_,action,v)=self.pop.menu[self.pop.selected].clone();self.dismiss_menu();self.run_action(&action,v);return}
                _=>return,
            }
            self.focus_option();
            return
        }
        if !self.drag().is_empty()||held(91)||held(92){return}
        let chord=super::navigation::editor_chord(key,ctrl,held(18),shift);
        if self.listening_for_shortcut(){self.capture_shortcut(&chord);return}
        if self.pop.dialog=="cursor_library" && !ctrl&&!shift&&!held(18)&&matches!(key,33..=36){
            self.cursor_library_page(key);return
        }
        if !ctrl&&!shift&&!held(18)&&self.appearance_key(key){return}
        if self.library_key(key,ctrl,held(18),shift){return}
        if !ctrl&&!shift&&!held(18)&&self.navigate_rail(key){return}
        if key==9&&!self.hits.is_empty(){
            let n=self.hits.len();
            let k=self.hits.iter().position(|h|h.id==self.pt.focus).map_or(if shift{0}else{n-1},|k|k);
            // Duplicate targets (e.g. the ruler's second Fit command) share
            // one focus stop, including when traversing backwards.
            let Some(h)=(1..=n).map(|d|if shift{(k+n-d)%n}else{(k+d)%n})
                .find(|&i|access::focusable(&self.hits[i])&&!self.hits[..i].iter().any(|h|h.id==self.hits[i].id))
                .map(|i|&self.hits[i])else{return};
            let id=h.id.clone();
            if self.library_visible() && super::navigation::project_index(&id).is_some(){
                if self.current_library_hit(h){self.focus_library_item(&id);}
                return
            }
            self.pt.focus=id;
            self.pt.focus_visible=true;
            if h.id.starts_with("recent:"){self.lobby.selected=h.meta.as_u64().map(|i|i as usize)}
            self.dirty=true;return
        }
        if matches!(key,13|32|38|40)&&!ctrl&&!shift&&!held(18)&&opens_menu(&self.pt.focus)&&let Some(h)=self.hits.iter().find(|h|h.id==self.pt.focus).cloned(){
            self.click(h);
            self.pop.locked=true;
            if key==38&&self.pop.checked.is_none(){self.pop.selected=self.pop.menu.len().saturating_sub(1);self.reveal_option()}
            return
        }
        if !ctrl&&!held(18)&&self.adjust_focused(key,shift){return}
        if key==93||key==121&&shift{
            let focus=self.pt.focus.clone();
            if focus.starts_with("clip:"){
                let Some(r)=self.focused_clip_rect() else{return};
                self.down(r.x(),r.y(),false,true)
            }else if let Some(r)=self.hits.iter().find(|h|h.id==self.pt.focus).map(|h|h.r){self.down(r.x(),r.y(),false,true)}
            else{self.down(self.pt.x,self.pt.y,false,true)}
            self.pop.locked=true;self.pt.focus=focus;
            return
        }
        if matches!(key,13|32)&&self.pt.focus.starts_with("slot:")&&self.hits.iter().any(|h|h.id==self.pt.focus){
            self.slot_press(&self.pt.focus.clone(),true,false);return
        }
        if matches!(key,13|46)&&!self.editing()&&self.pt.focus.starts_with("recent:"){
            if !ctrl&&!shift&&!held(18)&&self.pop.dialog.is_empty()&&!self.busy
                &&let Some(i)=self.lobby.selected
                &&self.pt.focus==format!("recent:{i}")
                &&let Some(v)=self.lobby.entries.get(i).cloned(){
                let id=if key==13{
                    if v["missing"]==true{"shelf:relink"}else{"shelf:open"}
                }else if v["recyclable"]==true{"shelf:recycle"}else{"ask_remove"};
                self.run_action(id,v)
            }
            return
        }
        if matches!(key,13|32)&&let Some(h)=self.hits.iter().find(|h|h.id==self.pt.focus).cloned(){self.click(h);return}
        if !self.pop.dialog.is_empty(){
            if key==13&&!matches!(self.pop.dialog.as_str(),"confirm"|"unsaved"){self.run_action("ok",Value::Null)}
            return
        }
        if let Some(id)=super::navigation::command(&self.prefs["keys"],&chord,self.editing()){
            if id=="split"&&self.split_hovered_layer(){return}
            self.run_action(id,Value::Null)
        }else if !self.editing()&&ctrl&&key==70{
            self.run_action("search_field",Value::Null)
        }
    }
}

