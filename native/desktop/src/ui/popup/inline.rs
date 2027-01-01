use super::*;

fn search_query(text:&str)->String{
    let mut remaining=100;
    text.chars().take_while(|c|{
        if c.len_utf16()>remaining{return false}
        remaining-=c.len_utf16();true
    }).collect::<String>().trim().to_owned()
}
impl Ui{
    pub(crate) fn input_id(&self)->u64{self.pop.entry_id}
    pub(crate) fn input_kind(&self)->&str{&self.pop.action}
    pub(crate) fn annotation_input(&self)->bool{
        self.pop.dialog=="input"&&matches!(self.pop.action.as_str(),"mark_text"|"edit_mark")
    }
    pub(crate) fn entry_point(&self)->Option<[f32;2]>{self.pop.entry_point}
    pub(in crate::ui) fn edit_annotation(&mut self,point:Option<[f32;2]>){
        if self.busy||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty()
            ||self.screen.right.page!="mark"||self.screen.right.values["Kind"]!="text"
            ||self.item().0!=3{return}
        self.pause();
        if point.is_none(){self.screen.right.y=0.}
        let value=strv(&self.screen.right.values["Text"]).to_owned();
        self.prompt("编辑文字|Edit text","edit_mark",&value,json!({"revision":self.rev(),"index":self.item().1}));
        self.pop.entry_point=point;
    }
    pub(in crate::ui) fn search_editing(&self)->bool{
        self.pop.dialog=="input"&&self.pop.action=="search_text"
    }
    pub(in crate::ui) fn apply_query(&mut self,text:&str){
        self.lobby.search=search_query(text);
        self.lobby.selected=None;
        self.lobby.offset=0.;
        self.dirty=true;
    }
    pub(crate) fn input(&mut self,text:String){
        if self.pop.dialog!="input"||self.pop.input==text{return}
        if self.search_editing(){self.apply_query(&text)}
        if matches!(self.pop.action.as_str(),"mark_text"|"edit_mark"){
            self.pop.preview_dirty=true;self.dirty=true;
        }
        if self.pop.action=="set_hex"&&let Some(c)=colors::hex(&text){
            if self.pop.form["value"]["picker"]==true{self.set_color(&text)}
            else{self.pop.form["value"]["value"]=json!(format!("#{c:06X}"))}
            self.pop.preview_dirty=true;self.dirty=true;
        }
        self.pop.input=text;
    }
    pub(in crate::ui) fn restore_field_focus(&mut self){
        let id=&self.pop.action;
        self.pt.focus=if id=="search_text"{"search".to_owned()}
            else if id=="frame_entry"{id.clone()}
            else if matches!(id.as_str(),"edit_mark"|"mark_text"){"edit_text".to_owned()}
            else if let Some(key)=id.strip_prefix("number:"){
                let slider=format!("slide:{key}");
                if self.hits.iter().any(|h|h.id==slider){slider}else{format!("dial:{key}")}
            }else if id=="set_hex"{
                let data=&self.pop.form["value"];
                format!("hexfield:{}:{}",strv(&data["section"]),strv(&data["op"]))
            }else{return};
    }
    fn immediate_field(&self)->bool{
        self.pop.dialog=="input"&&(self.pop.action.starts_with("number:")||
            matches!(self.pop.action.as_str(),"frame_entry"|"search_text"|"set_hex"|"edit_mark"|"mark_text"))
    }
    pub(crate) fn blur_inline(&mut self){
        if self.immediate_field(){self.run_action("ok",Value::Null)}
    }
    pub(crate) fn tab_from_entry(&mut self)->bool{
        if self.creating_preset(){self.enter_preset_list();return true}
        if !self.immediate_field(){return false}
        self.blur_inline();
        if self.pop.dialog.is_empty()&&!self.busy{self.key(9)}
        true
    }
    pub(in crate::ui) fn leave_inline(&mut self,id:&str)->bool{
        if !self.immediate_field()||matches!(id,"ok"|"cancel"){return false}
        if id=="edit_text"&&self.annotation_input(){return true}
        if self.search_editing()&&matches!(id,"search"|"search_clear"){
            self.cancel();return true
        }
        self.blur_inline();
        // An async value write may invalidate the inspector under this press.
        self.busy||!self.pop.dialog.is_empty()
    }
    pub(super) fn inline_view(&mut self,b:&mut Board)->bool{
        if !self.immediate_field(){return false}
        let search=self.search_editing();
        let annotation=matches!(self.pop.action.as_str(),"mark_text"|"edit_mark");
        let id=if search{"search_field"}else if annotation{"edit_text"}else{&self.pop.action};
        let field;
        let id=if id=="set_hex"{
            let data=&self.pop.form["value"];
            if data["picker"]==true&&!b.hits.iter().any(|h|h.id=="hue"){return false}
            field=format!("hexfield:{}:{}",strv(&data["section"]),strv(&data["op"]));
            &field
        }else{id};
        let Some(r)=b.hits.iter().find(|h|h.id==id).map(|h|h.r)else{
            // The opening inspector can clip the field for a frame. Avoid flashing a modal.
            return annotation&&self.screen.right.page=="mark"&&self.screen.right.amount<1.
        };
        if annotation{
            if r.3<40.{return false}
            self.pop.text_rect=metrics::edit_content(r,&self.pop.action);
            return true
        }
        // Use the final transformed hit box, including the home scale and
        // inspector reveal, so the child EDIT receives exactly one DPI scale.
        let r=if search||self.pop.action=="set_hex"{r}else if id.ends_with(":LightAngle"){r.center(50.,24.)}
            else{R((r.right()-r.2.max(76.)).max(1.),r.y()-12.,r.2.max(76.),24.)};
        self.pop.text_rect=metrics::edit_content(r,&self.pop.action);
        b.k.surface(r.center(r.2,r.3.min(24.)),6.,Some(b.t.field),Some(b.t.selected),1.);
        true
    }
    // Coalesce typing and HSV drag messages. Never update history, autosave or
    // drawing-tool memory until the user accepts the value.
    pub(in crate::ui) fn preview_inline(&mut self){
        self.pop.preview_dirty=false;
        let data=&self.pop.form["value"];
        let result=match (self.pop.dialog.as_str(),self.pop.action.as_str()){
            ("input","mark_text")=>{
                let mut draft=data.clone();
                draft["mark"]["text"]=json!(self.pop.input);
                commands::invoke(&self.host,"preview_mark",draft).map(|_|())
            }
            ("input","edit_mark") if data["revision"]==self.rev()&&data["index"]==self.item().1=>{
                self.host.preview_field(self.rev(),"mark",self.item().1 as i32,"Text",&self.pop.input,self.time())
            }
            ("input","set_hex")|("color",_)=>{
                let source=if self.pop.dialog=="color"{&self.pop.form}else{data};
                self.host.preview_field(self.rev(),strv(&source["section"]),self.item().1 as i32,
                    strv(&source["op"]),strv(&source["value"]),self.time())
            }
            _=>return
        };
        self.screen.last_stage=Some(Instant::now());
        self.pop.preview_visible|=result.is_ok();
    }
    pub(in crate::ui) fn end_inline_preview(&mut self){
        self.pop.preview_dirty=false;
        if std::mem::take(&mut self.pop.preview_visible)&&!self.busy&&self.editing()&&!self.playing(){
            self.seek(self.time(),false);
        }
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn live_search_limits_native_units_and_trims_without_splitting_pairs(){
        assert_eq!(search_query("  演示工程   "),"演示工程");
        assert_eq!(search_query(&format!("{}😄","a".repeat(99))),"a".repeat(99));
        assert_eq!(search_query(&"😄".repeat(52)).encode_utf16().count(),100);
    }
}
