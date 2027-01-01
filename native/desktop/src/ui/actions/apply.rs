use super::*;
use mio_core::preferences::Preferences;

impl Studio{
    pub(in crate::ui) fn stop_audition(&mut self)->bool{
        let Some(origin)=self.audition_origin.take() else{return false};
        self.clock=origin.clamp(0.,num(&self.doc["duration"]));
        self.playing=false;
        self.stage=Value::Null;
        self.status=Default::default();
        true
    }
}

impl Studio{
    pub(in crate::ui) fn pause_settings(&self)->&Value{
        if self.pause_edit.is_object(){&self.pause_edit}else{&self.speech}
    }
}
fn set_pause(form:&mut Value,key:&str,value:f64){
    if !value.is_finite() || !matches!(key,"minimum"|"keep"){return}
    form[key]=json!((value*100.).round()/100.);
    let minimum=num(&form["minimum"]).clamp(0.30,3.);
    form["minimum"]=json!(minimum);
    form["keep"]=json!(num(&form["keep"]).clamp(0.12,Preferences::gap_limit(minimum)));
}

fn export_form(revision:u64,source_fps:f64)->Value{
    json!({"revision":revision,"format":"mp4","shortEdge":1080,"fps":if source_fps>45.{60}else{30},
        "quality":"standard","hardware":true,"captions":true,"nvenc":false})
}
fn switch_format(form:&mut Value,format:&str){
    let gif=format=="gif";
    form["format"]=json!(format);
    form["shortEdge"]=json!(if gif{480}else{1080});
    form["fps"]=json!(if gif{15}else{30});
}
fn export_request(mut form:Value)->Value{
    if form["format"]=="gif"{
        form["nvenc"]=json!(false);
        form["hardware"]=json!(false);
    }
    form
}
pub(in crate::ui) fn speech_meter(progress:&Value,generation:u64)->Option<(&'static str,u32)>{
    if generation==0||progress["generation"]!=generation{return None}
    let pct=(progress["progress"].as_u64()?.min(999)/10)as u32;
    let title=match strv(&progress["op"]){
        "verify"=>"校验模型|Checking model",
        "download"=>"下载模型|Downloading model",
        "recognize" if pct<15=>"准备混音|Mixing audio",
        "recognize"=>"本地识别|Transcribing",
        "cut"|"review"|"duck" if progress["progress"]==0=>"准备 Silero VAD|Preparing Silero VAD",
        "cut"|"review"|"duck" if pct<10=>"下载 Silero VAD|Downloading Silero VAD",
        "duck"=>"分析人声|Analyzing narration",
        "cut"|"review"=>"分析停顿|Finding pauses",
        _=>return None,
    };
    Some((title,pct))
}
fn music_time(entry:&Value)->f64{
    let start=num(&entry["start"]);
    start+((num(&entry["end"])-start)*0.5).clamp(0.,0.55)
}
impl Ui{
    // Keep the draft through panel refreshes. Commit once on leaving or
    // running the analysis so no disk access occurs while dragging.
    pub(in crate::ui) fn persist_pauses(&mut self)->bool{
        let draft=&self.screen.pause_edit;
        if !draft.is_object(){return true}
        if let Err(e)=self.host.set_speech("pauses",draft){self.error(&e);return false}
        for key in ["minimum","keep"]{self.screen.speech[key]=draft[key].clone()}
        self.screen.pause_edit=Value::Null;
        true
    }
    pub(in crate::ui) fn numeric(&mut self,key:&str,value:f64){
        let Some((page,name))=key.split_once(':')else{return};
        if page=="pause"{set_pause(&mut self.pop.form,name,value)}
        else if page=="speech"&&matches!(name,"minimum"|"keep")&&self.screen.speech["voice"]==true{
            let s=&self.screen.speech;
            let draft=&mut self.screen.pause_edit;
            if !draft.is_object(){*draft=json!({"minimum":s["minimum"],"keep":s["keep"]})}
            set_pause(draft,name,value);
            if s["minimum"]==draft["minimum"]&&s["keep"]==draft["keep"]{*draft=Value::Null}
            self.screen.speech_result=Value::Null;
        }
        else if key=="mix:amount"{self.enqueue("speech_review",json!({"revision":self.rev(),"op":"level","index":value.round()as u32,"head":self.time()}))}
        else if page=="video"&&name=="Speed"{self.simple("speed",self.item().1,value)}
        else{self.change(page,name,json!(value))}
    }
    pub(super) fn cursor_asset(&mut self,op:&str,id:usize){
        if op=="restore"{self.change("library","restore",json!({"id":id}));return}
        self.enqueue("cursor_tool",json!({"id":id,"revision":self.rev(),"pick":op=="replace"}));
    }
    pub(super) fn open_crop(&mut self){
        self.pause();
        let(op,a)=self.inspect("scene","read",Value::Null);
        let Ok(v)=commands::invoke(&self.host,op,a)else{return};
        let s=&v["settings"];
        self.screen.crop_box=[num(&s["CropLeft"]),num(&s["CropTop"]),1.-num(&s["CropRight"]),1.-num(&s["CropBottom"])];
        self.screen.token=self.host.crop.reserve();self.screen.crop=None;
        self.dialog("crop",json!({"aspect":s["CropAspect"]}));
        self.submit("crop_frame",json!({"time":self.time(),"revision":self.rev(),"token":self.screen.token}),false)
    }
    pub(super) fn select_music(&mut self,i:usize){
        let Some(entry)=self.screen.right.values["music"].get(i)else{return};
        let time=music_time(entry);
        self.choose(4,i,false,false);
        self.screen.music_properties=true;
        self.seek(time,false);
        self.follow_clock();
        self.screen.right.y=0.;
    }
    pub(super) fn export_defaults(&mut self,f:&str){
        switch_format(&mut self.pop.form,f);
    }
    pub(in crate::ui) fn update_export(&mut self,current:Value){
        if self.pop.form["cancelling"]==true&&matches!(strv(&current["state"]),"cancelled"|"done"|"error"){
            self.pop.form["cancelling"]=false.into();
            if current["state"]=="cancelled"{
                self.pop.dialog.clear();self.toast("已取消导出|Export cancelled");
            }
        }
        self.screen.exporting=current;self.dirty=true;
    }
    pub(in crate::ui) fn stop_export(&mut self){
        let current=crate::movie::export_status(&self.host);
        if current["state"]=="running"{
            if self.pop.form["cancelling"]==true{return}
            self.host.movie.cancel(false);
            self.pop.form=json!({"cancelling":true});
        }else if self.screen.exporting["state"]!="running"{
            self.pop.dialog.clear();
        }
        self.update_export(current);
    }
    pub(super) fn export_options(&mut self,key:&str,value:Value){
        match key{
            ""=>{self.pause();self.dialog("export",export_form(self.rev(),num(&self.screen.doc["fps"])))}
            "hardware"|"captions"|"nvenc"=>{self.pop.form[key]=value;if key=="hardware"&&self.pop.form[key]!=true{self.pop.form["nvenc"]=json!(false)}}
            _=>{}
        }
    }
    fn apply_text(&mut self,action:&str,mut a:Value,text:&str){
        match action{
            "search_text"=>self.apply_query(text),
            "set_caption"=>{a["text"]=json!(text);self.enqueue("caption",a)}
            "mark_text" if !text.trim().is_empty()=>{a["mark"]["text"]=json!(text);self.enqueue("create_mark",a)}
            "edit_mark" if a["revision"]==self.rev()&&self.item().0==3&&a["index"]==self.item().1=>{
                if !crate::captions::same_multiline_text(strv(&self.screen.right.values["Text"]),text){
                    self.change("mark","Text",json!(text))
                }
            }
            "rename"=>{a["name"]=json!(text);self.enqueue("shelf_action",a)}
            "preset_name"=>self.preset_named(a,text),
            "set_hex"=>self.finish_hex(a,text,false),

            _ if action.starts_with("number:")||action=="frame_entry"=>{
                if let Some(x)=range::parse(&a,text){
                    if action=="frame_entry"{self.seek(x/num(&self.screen.doc["fps"]).max(1.),false);self.follow_clock()}
                    else if (x-num(&a[3])).abs()>1e-9{self.numeric(&action[7..],x)}
                }else{self.toast("请输入有效数字|Enter a valid number")}
            }
            _=>{}
        }
    }
    pub(super) fn accept(&mut self){
        let op=self.pop.action.clone();
        let data=self.pop.form.clone();
        let id=self.pop.dialog.clone();
        if id=="export"{
            // The picker may be cancelled. Only a started job replaces this form.
            self.enqueue("export_start",export_request(data));
            return
        }
        if id=="progress"{
            if self.screen.exporting["state"]=="done"{
                self.pop.dialog.clear();
                self.enqueue("reveal_export",Value::Null)
            }else{self.stop_export()}
            return
        }
        if id=="crop"&&self.screen.crop.is_none(){return}
        self.pop.dialog.clear();self.pop.field.clear();
        match id.as_str(){
            "unsaved"=>{self.pop.return_action=op;self.run_action("save",Value::Null)}
            "confirm"=>self.run_action(&op,data["value"].clone()),
            "input"=>{self.restore_field_focus();self.apply_text(&op,data["value"].clone(),&self.pop.input.clone())}
            "keys"=>{
                let mut saved=json!({});
                for &(name,default,_)in super::KEYS{if data[name].as_str().is_some_and(|v|v!=default){saved[name]=data[name].clone();}}
                self.prefs["keys"]=saved;self.pop.action.clear();self.remember()
            }
            "hotspot"=>{self.return_to_cursor_library();self.change("library",strv(&data["op"]),data.clone());}
            "color"=>{
                self.pop.color_plane=None;
                self.pt.focus=format!("color:{}:{}",strv(&data["section"]),strv(&data["op"]));
                if colors::hex(strv(&data["original"]))!=colors::hex(strv(&data["value"])){
                    self.change(strv(&data["section"]),strv(&data["op"]),data["value"].clone())
                }
            }
            "crop"=>{
                let [a,b,x,y]=self.screen.crop_box;
                self.screen.crop=None;
                self.change("scene","Crop",json!({"left":a,"top":b,"right":1.-x,"bottom":1.-y,"aspect":data["aspect"]}))
            }
            "pause_options"=>{
                self.screen.pause_edit=Value::Null;
                if self.screen.speech["minimum"]!=data["minimum"]||self.screen.speech["keep"]!=data["keep"]{
                    self.run_action("speech_set:pauses",data)
                }
            }
            _=>{}
        }
        if self.pop.dialog.is_empty(){self.end_inline_preview()}
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn export_defaults_format_roundtrip_and_gif_snapshot(){
        for (rate,expected) in [(45.,30),(45.01,60),(48.,60),(60.,60)]{
            let mut form=export_form(7,rate);
            assert_eq!(form["fps"],expected);
            assert_eq!(form["shortEdge"],1080);
            assert_eq!(form["quality"],"standard");
            assert_eq!(form["hardware"],true);
            assert_eq!(form["captions"],true);
            form["captions"]=false.into();
            form["quality"]="high".into();
            form["nvenc"]=true.into();
            switch_format(&mut form,"gif");
            let gif=export_request(form.clone());
            assert_eq!(gif["hardware"],false);
            assert_eq!(gif["nvenc"],false);
            assert_eq!(gif["shortEdge"],480);
            assert_eq!(gif["fps"],15);
            assert_eq!(gif["captions"],false);
            switch_format(&mut form,"mp4");
            assert_eq!(form["shortEdge"],1080);
            assert_eq!(form["fps"],30);
            assert_eq!(form["quality"],"high");
            assert_eq!(form["nvenc"],true);
            assert_eq!(form["captions"],false);
            assert_eq!(form["revision"],7);
        }
    }

    #[test]
    fn progress_uses_per_mille_and_ignores_stale_jobs(){
        for (op,n,pct,phase) in [
            ("duck",0,0,"准备"),("review",99,9,"下载"),("cut",100,10,"分析"),
            ("recognize",149,14,"准备混音"),("recognize",150,15,"本地识别"),
            ("download",999,99,"下载"),("verify",1000,99,"校验")
        ]{
            let v=json!({"op":op,"generation":17,"progress":n});
            let (title,value)=speech_meter(&v,17).unwrap();
            assert_eq!(value,pct);
            assert!(title.starts_with(phase));
            assert_eq!(speech_meter(&v,18),None);
        }
        assert_eq!(speech_meter(&Value::Null,17),None);
        assert_eq!(speech_meter(&json!({"op":"duck","generation":17,"progress":-1}),17),None);
    }

    #[test]
    fn pause_controls_bound_the_gap_before_saving(){
        let mut form=json!({"minimum":1.0,"keep":0.6});
        set_pause(&mut form,"minimum",0.25);
        assert_eq!(form,json!({"minimum":0.3,"keep":0.25}));
        set_pause(&mut form,"keep",0.05);
        assert_eq!(form["keep"],0.12);
        set_pause(&mut form,"minimum",3.5);
        set_pause(&mut form,"keep",1.);
        set_pause(&mut form,"minimum",f64::NAN);
        assert_eq!(form,json!({"minimum":3.0,"keep":0.6}));
    }

    #[test]
    fn audition_restores_origin_once_even_before_first_frame(){
        let mut state=Studio{
            doc:json!({"duration":10.}),clock:7.,playing:true,audition_origin:Some(3.125),
            ..Studio::default()
        };
        assert!(state.stop_audition());
        assert!(!state.playing);
        assert_eq!(state.clock,3.125);
        state.clock=0.25;
        assert!(!state.stop_audition());
        assert_eq!(state.clock,0.25);
        state.audition_origin=Some(8.);
        state.doc["duration"]=json!(5.);
        state.status.ready=true;state.status.audition=true;
        state.stage=json!({"guides":true});
        assert!(state.stop_audition());
        assert_eq!(state.clock,5.);
        assert!(!state.status.ready&&!state.status.audition&&state.stage.is_null());
    }

    #[test]
    fn reveal_music_uses_midpoint_or_first_550ms(){
        assert_eq!(music_time(&json!({"start":1.,"end":1.5})),1.25);
        assert_eq!(music_time(&json!({"start":1.,"end":11.})),1.55);
    }
}


