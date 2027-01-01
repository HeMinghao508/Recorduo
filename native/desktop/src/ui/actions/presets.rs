//! The preferences worker owns all writes. A row number is only a visual
//! position, so retain the key from the rendered button through confirmation.
use super::*;

#[derive(Debug,PartialEq)]
enum SlotPress { Focus, Menu, Apply }
fn slot_press(occupied:bool,activate:bool,context:bool)->SlotPress{
    if context||!occupied{SlotPress::Menu}else if activate{SlotPress::Apply}else{SlotPress::Focus}
}
fn slot_actions(slot:usize,occupied:bool)->Vec<(String,String,Value)>{
    let entries:&[(&str,&str)]=if occupied{&[
        ("应用样式|Apply style","applyStyle"),
        ("覆盖为当前样式|Overwrite with current style","saveStyle"),
        ("清空预设|Clear style","clearStyle")
    ]}else{&[("保存当前样式|Save current style","saveStyle")]};
    entries.iter().map(|(label,op)|(label.to_string(),format!("slot_action:{op}"),json!(slot))).collect()
}

fn row_target(key:u32,index:Option<usize>,len:usize)->Option<usize>{
    if len==0{return None}
    let current=index.filter(|&i|i<len);
    match key{
        36=>Some(0),35=>Some(len-1),
        38=>Some(current.map_or(len-1,|i|if i==0{len-1}else{i-1})),
        40=>Some(current.map_or(0,|i|(i+1)%len)),
        _=>None
    }
}

fn valid_row(s:&Value,i:usize,op:&str,key:&Value)->bool{
    let Some(row)=array(&s["rows"]).get(i)else{return false};
    if !key.is_string()||row.get("key")!=Some(key){return false}
    match op{
        "apply"|"update"|"delete"|"rename"=>true,
        "default"=>row["default"]!=true,
        "clear_default"=>row["default"]==true,
        "confirm"=>s["pending"]["key"]==*key
            &&s["pending"]["index"]==i&&matches!(strv(&s["pending"]["op"]),"update"|"delete"),
        _=>false
    }
}

impl Ui{
    fn slot_occupied(&self,i:usize)->Option<bool>{
        if self.screen.right.page!="mark"||self.screen.timeline.selection.len()!=1||self.item().0!=3||!(1..=4).contains(&i){return None}
        array(&self.screen.right.values["Slots"]).get(i-1).map(Value::is_object)
    }
    pub(in crate::ui) fn slot_press(&mut self,id:&str,activate:bool,context:bool){
        let Some(i)=id.strip_prefix("slot:").and_then(|v|v.parse().ok())else{return};
        let Some(occupied)=self.slot_occupied(i)else{return};
        self.pt.focus=id.into();
        match slot_press(occupied,activate,context){
            SlotPress::Focus=>{},
            SlotPress::Menu=>self.menu(id,slot_actions(i,occupied)),
            SlotPress::Apply=>self.change("mark","applyStyle",json!(i))
        }
    }
    pub(super) fn slot_action(&mut self,op:&str,v:Value){
        let Some(i)=v.as_u64().map(|v|v as usize)else{return};
        if let Some(occupied)=self.slot_occupied(i)
            &&(op=="saveStyle"||occupied&&matches!(op,"applyStyle"|"clearStyle")){
            self.pt.focus=format!("slot:{i}");
            self.change("mark",op,v)
        }
    }
    pub(in crate::ui) fn slot_result(&mut self,args:&Value,changed:bool){
        let i=&args["value"];
        let msg=match strv(&args["op"]){
            "saveStyle"=>self.text("已保存预设 {i}|Saved style {i}").replace("{i}",&i.to_string()),
            "clearStyle"=>self.text("已清空预设 {i}|Cleared style {i}").replace("{i}",&i.to_string()),
            "applyStyle" if changed=>self.text("已应用预设 {i}|Applied style {i}").replace("{i}",&i.to_string()),
            "applyStyle"=>self.text("已是预设 {i}|Style {i} already active").replace("{i}",&i.to_string()),
            _=>return
        };
        self.screen.style_feedback=Some((Instant::now(),msg,false));
        self.dirty=true;
    }
    fn focus_preset(&mut self,i:usize,action:&str){
        let d=&mut self.screen.right;
        if i>=array(&d.values["rows"]).len(){return}
        let top=56.*i as f32;
        let visible=panel::preset_list(d.area).3.max(54.);
        d.y=d.y.clamp((top+54.-visible).max(0.),top).min(d.max);
        self.pt.focus=format!("preset:{action}:{i}");
        self.dirty=true;
    }
    fn cancel_preset_edit(&mut self){
        if let Some(i)=self.screen.right.values["pending"]["index"].as_u64(){
            self.screen.right.values["pending"]=Value::Null;
            self.focus_preset(i as usize,"apply")
        }
    }
    pub(super) fn preset_save(&mut self){
        let d=&self.screen.right;
        if d.page!="presets"||d.values["pending"].is_object()||!d.values["key"].is_string(){return}
        let args=json!({"key":d.values["key"],"op":"save","name":d.values.get("draft").unwrap_or(&d.values["name"])});
        self.preset_prompt(&args)
    }
    pub(crate) fn creating_preset(&self)->bool{
        self.pop.dialog=="input"&&self.pop.action=="preset_name"&&self.pop.form["value"]["op"]=="save"
    }
    pub(crate) fn enter_preset_list(&mut self){
        if !self.creating_preset()||self.screen.right.page!="presets"||array(&self.screen.right.values["rows"]).is_empty(){return}
        self.screen.right.values["draft"]=json!(self.pop.input);
        self.cancel();
        self.focus_preset(0,"apply");
    }
    fn preset_prompt(&mut self,a:&Value){
        let title=if a["op"]=="rename"{"重命名|Rename"}else{"新建预设|New preset"};
        self.prompt(title,"preset_name",strv(&a["name"]),a.clone());
    }
    pub(in crate::ui) fn restore_preset_focus(&mut self){
        if self.screen.right.page!="presets"{return}
        if let Some(i)=self.pop.form["value"]["index"].as_u64(){self.focus_preset(i as usize,"apply")}
        else{self.pt.focus="preset_save".into()}
    }
    pub(super) fn preset_named(&mut self,mut a:Value,name:&str){
        let d=&self.screen.right;
        if d.page!="presets"||d.values["pending"].is_object(){return}
        match strv(&a["op"]){
            "save" if a["key"].is_string()&&a["key"]==d.values["key"]=>{},
            "rename" if a["index"].as_u64().is_some_and(|i|valid_row(&d.values,i as usize,"rename",&a["key"]))=>{},
            _=>return
        }
        a["name"]=json!(name.trim());
        self.restore_preset_focus();
        self.change("presets",strv(&a["op"]),a.clone());
    }
    pub(super) fn preset_action(&mut self,op:&str,index:&str,key:Value){
        let Ok(i)=index.parse::<usize>()else{return};
        let d=&mut self.screen.right;
        if d.page!="presets"{return}
        if d.values["pending"].is_object()&&op!="confirm"{
            self.cancel_preset_edit();
            return
        }
        if op=="add"{
            if key.is_string()&&d.values["key"]==key{
                let name=d.values.get("draft").unwrap_or(&d.values["name"]).clone();
                self.change("presets","save",json!({"key":key,"name":name,"op":"save"}));
            }
            return
        }
        let op=if op=="default"&&d.values["rows"][i]["default"]==true{"clear_default"}else{op};
        if !valid_row(&d.values,i,op,&key){return}
        let mut a=json!({"key":key,"op":op,"index":i});
        match op{
            "rename"=>{
                a["name"]=d.values["rows"][i]["name"].clone();
                self.focus_preset(i,"apply");
                self.preset_prompt(&a)
            }
            "delete"|"update"=>{
                d.values["pending"]=a;
                self.focus_preset(i,"confirm")
            }
            "confirm"=>{
                let p=d.values["pending"].clone();
                self.change("presets",strv(&p["op"]),p.clone())
            }
            "apply"|"default"|"clear_default"=>self.change("presets",op,a),
            _=>{}
        }
    }
    pub(in crate::ui) fn preset_key(&mut self,key:u32)->bool{
        if self.screen.right.page!="presets"||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty()||self.pt.down.is_some(){return false}
        let focus=&self.pt.focus;
        let s=&self.screen.right.values;
        let rows=array(&s["rows"]);
        let pending=s["pending"].is_object();
        if self.busy{return true}
        if key==27{
            if pending{self.cancel_preset_edit()}
            else{self.show_panel("presets",true);self.pt.focus="panel:presets".into()}
            return true
        }
        if pending{
            if matches!(key,9|37|39){
                let i=num(&s["pending"]["index"])as usize;
                self.focus_preset(i,if focus.starts_with("preset:confirm:"){"cancel"}else{"confirm"});
            }else if matches!(key,13|32){
                if focus.starts_with("preset:confirm:"){
                    let p=&s["pending"];
                    self.preset_action("confirm",&p["index"].to_string(),p["key"].clone())
                }else{self.cancel_preset_edit()}
            }
            return true
        }
        if key==9{
            let targets=self.hits.iter().filter(|h|h.id=="preset_save"||h.id.starts_with("preset:")).collect::<Vec<_>>();
            let n=targets.len();
            if n>0{
                let back=unsafe{windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(16)}<0;
                let current=targets.iter().position(|h|h.id==*focus).unwrap_or(if back{0}else{n-1});
                self.pt.focus=targets[if back{(current+n-1)%n}else{(current+1)%n}].id.clone();
                self.dirty=true;
            }
            return true
        }
        let i=focus.strip_prefix("preset:").and_then(|s|s.split_once(':')).filter(|(op,_)|*op!="add").and_then(|(_,n)|n.parse::<usize>().ok());
        if let Some(j)=row_target(key,i,rows.len()){self.focus_preset(j,"apply");return true}
        if matches!(key,46|113){
            if let Some(i)=i&&let Some(row)=rows.get(i){
                self.preset_action(if key==46{"delete"}else{"rename"},&i.to_string(),row["key"].clone())
            }
            return true
        }
        if matches!(key,13|32){
            if let Some(h)=self.hits.iter().find(|h|h.id==*focus&&(h.id=="preset_save"||h.id.starts_with("preset:"))).cloned(){
                self.click(h)
            }else if let Some(i)=i{self.focus_preset(i,"apply")}
        }
        true
    }
    pub(in crate::ui) fn preset_result(&mut self,args:&Value,mut settings:Value){
        if args["op"]=="default" && settings.is_object() && self.prefs["overrideMotion"]==true {
            self.prefs["overrideMotion"]=json!(false);
            self.remember();
        }
        if self.screen.right.page!="presets"{return}
        if args["op"]=="save"&&settings.is_object(){
            self.close_presets();
            return
        }
        if args["op"]=="apply"{
            self.show_panel("presets",true);
            self.load_panel();
            self.screen.stage_pending=true;
            self.pt.focus="panel:presets".into();
            return
        }
        if !settings.is_object(){return}
        let d=&mut self.screen.right;
        let star=matches!(strv(&args["op"]),"default"|"clear_default");
        if star&&d.values["draft"].is_string(){
            settings["draft"]=d.values["draft"].take();
        }
        d.values=settings;
        if args["op"]=="update"{d.y=0.}
        let rows=array(&d.values["rows"]);
        let i=rows.iter().position(|row|row["key"]==args["value"]["key"])
            .unwrap_or_else(||(num(&args["value"]["index"])as usize).min(rows.len().saturating_sub(1)));
        if rows.is_empty(){self.pt.focus="preset_save".into()}
        else{self.focus_preset(i,if star{"default"}else{"apply"})}
    }
    pub(in crate::ui) fn preset_error(&mut self,args:&Value,e:&str){
        if self.screen.right.page=="presets"&&self.pop.dialog.is_empty()&&matches!(strv(&args["op"]),"rename"|"save"){
            self.preset_prompt(&args["value"])
        }
        self.error(match e{
            "名称无效或已存在"=>"名称无效或已存在|Invalid or duplicate name",
            "无法写入设置，原预设已保留。"=>"无法写入设置，原预设已保留。|Save failed. Presets unchanged.",
            "预设已更新，请重新打开。"=>"预设已更新，请重新打开。|Presets have changed. Reopen the panel.",
            other=>other
        })
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn empty_slots_only_save_and_double_click_is_explicit(){
        assert_eq!(slot_press(false,false,false),SlotPress::Menu);
        assert_eq!(slot_press(true,false,false),SlotPress::Focus);
        assert_eq!(slot_press(true,true,false),SlotPress::Apply);
        assert_eq!(slot_press(true,true,true),SlotPress::Menu);
        assert_eq!(slot_actions(3,false),vec![("保存当前样式|Save current style".into(),"slot_action:saveStyle".into(),json!(3))]);
        assert_eq!(slot_actions(1,true).len(),3);
    }

    #[test]
    fn null_keys_stale_rows_and_unconfirmed_writes_are_guarded(){
        let mut s=json!({"rows":[{"key":null},{"key":"All1"},{"key":"All3"}]});
        for op in ["apply","default","clear_default","rename","delete","update","confirm"]{assert!(!valid_row(&s,0,op,&Value::Null))}
        assert!(valid_row(&s,1,"apply",&json!("All1")));
        assert!(valid_row(&s,1,"default",&json!("All1")));
        assert!(!valid_row(&s,1,"clear_default",&json!("All1")));
        assert!(!valid_row(&s,2,"default",&json!("All1")));
        s["rows"][1]["default"]=true.into();
        assert!(!valid_row(&s,1,"default",&json!("All1")));
        assert!(valid_row(&s,1,"clear_default",&json!("All1")));
        assert!(!valid_row(&s,7,"apply",&Value::Null));
        assert!(!valid_row(&s,2,"apply",&json!("All1")));
        assert!(!valid_row(&s,1,"confirm",&json!("All1")));
        s["pending"]=json!({"index":1,"key":"All1","op":"delete"});
        assert!(valid_row(&s,1,"confirm",&json!("All1")));
        assert!(!valid_row(&s,2,"confirm",&json!("All3")));
        s["rows"].as_array_mut().unwrap().swap(1,2);
        assert!(!valid_row(&s,1,"confirm",&json!("All1")));
    }

    #[test]
    fn preset_navigation_wraps_and_handles_empty_lists(){
        assert_eq!(row_target(40,None,3),Some(0));
        assert_eq!(row_target(40,Some(2),3),Some(0));
        assert_eq!(row_target(38,Some(0),3),Some(2));
        assert_eq!(row_target(35,Some(0),3),Some(2));
        assert_eq!(row_target(36,Some(2),3),Some(0));
        assert_eq!(row_target(35,None,0),None);
    }
}
