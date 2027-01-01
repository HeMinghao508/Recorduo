//! Native keyboard routing. Binding and dispatch share the same normalization.
use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;

// Keep the stable action names independent of the localized section title.
pub(super) const SHORTCUT_PAGES:[(&str,usize,usize);6]=[
    ("播放与定位|Playback",0,7),("时间轴  1/2|Timeline  1/2",7,15),("时间轴  2/2|Timeline  2/2",15,23),
    ("添加图层  1/2|Add layers  1/2",23,31),("添加图层  2/2|Add layers  2/2",31,34),("文件|Files",34,38)
];
const LEFT:[&str;11]=["panel:caption","panel:speech","rail_marks","rail_tool:arrow","rail_tool:line",
    "rail_tool:rect","rail_tool:ellipse","rail_tool:text","rail_tool:blur","rail_tool:spotlight","rail_tool:loupe"];
pub(super) const RIGHT:[&str;7]=["panel:scene","panel:cursor","panel:input","panel:mark",
    "panel:inset","panel:mix","panel:motion"];

pub(super) fn chord(key:u32, ctrl:bool, alt:bool, shift:bool)->String {
    if matches!((key,ctrl,alt,shift),(115|32,false,true,false)|(121,false,false,true)){return String::new()}
    let name=match key{
        13=>"Enter",32=>"Space",37=>"Left",38=>"Up",39=>"Right",40=>"Down",36=>"Home",35=>"End",46=>"Delete",
        107|187=>"=",109|189=>"-",186=>";",188=>",",190=>".",191=>"/",192=>"\x60",219=>"[",220=>"\\",
        221=>"]",222=>"'",8=>"Backspace",45=>"Insert",33=>"PageUp",34=>"PageDown",
        48..=57|65..=90=>&char::from_u32(key).unwrap().to_string(),
        96..=105=>&format!("NumPad{}",key-96),106=>"Multiply",110=>"Decimal",111=>"Divide",
        112..=135=>&format!("F{}",key-111),
        _=>return String::new()
    };
    format!("{}{}{}{name}",if ctrl{"Ctrl+"}else{""},if alt{"Alt+"}else{""},if shift{"Shift+"}else{""})
}

// VK_TO_CHAR reports a dead key in its high bit without consuming
// the pending composition. Ctrl / Alt still represent editor chords.
pub(super) fn editor_chord(key:u32,ctrl:bool,alt:bool,shift:bool)->String{
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW,MAPVK_VK_TO_CHAR};
    if !ctrl&&!alt&&unsafe{MapVirtualKeyW(key,MAPVK_VK_TO_CHAR)}&0x8000_0000!=0{return String::new()}
    chord(key,ctrl,alt,shift)
}
// Resolve custom bindings before the two default-only aliases. Use the
// same resolution for dispatch and Windows key-repeat filtering.
pub(in crate::ui) fn command(keys:&Value,chord:&str,editing:bool)->Option<&'static str>{
    if chord.is_empty(){return None}
    let binding=|id:&str,default:&'static str|keys[id].as_str().unwrap_or(default);
    if !editing{return (binding("open","Ctrl+O")==chord).then_some("open")}
    super::actions::KEYS.iter().find(|(id,d,_)|binding(id,d)==chord).map(|item|item.0)
        .or_else(||match chord{
            "Ctrl+Shift+Z" if binding("redo","Ctrl+Y")=="Ctrl+Y"=>Some("redo"),
            "Shift+=" if binding("in","=")=="="=>Some("in"),
            _=>None
        })
}
fn repeatable(keys:&Value,chord:&str)->bool{
    matches!(command(keys,chord,true),Some("prev"|"next"|"in"|"out"))
}
fn destination(id:&str,key:u32,columns:usize,marks_open:bool)->Option<&'static str>{
    let left=LEFT.contains(&id);
    let ids:&[&'static str]=if !left{&RIGHT}else if marks_open{&LEFT}else{&LEFT[..3]};
    let i=ids.iter().position(|s|*s==id)?;
    let first=if left{3}else{0};
    let step=if i<first{1}else{columns};
    let col=i.saturating_sub(first)%step;
    let last=ids.len()-1;
    let k=match key{
        36=>0,35=>last,38 if left&&i>=first&&i<first+step=>first-1,38=>i.checked_sub(step).unwrap_or(i),
        40 if i-col+step<=last=>(i+step).min(last),
        37 if col>0=>i-1,39 if i<last&&col+1<step=>i+1,
        37..=40=>i,_=>return None
    };
    Some(ids[k])
}

pub(super) fn project_index(id:&str)->Option<usize>{
    id.strip_prefix("recent:").or_else(||id.strip_prefix("more:"))?.parse().ok()
}

// Use the card's full path to identify both the card and its menu button.
// A refresh can give the same index and title to a different file.
pub(super) fn project_path<'a>(hits:&'a [Hit], hit:&'a Hit)->Option<&'a str>{
    let index=project_index(&hit.id)?;
    let row=if hit.id.starts_with("recent:"){hit}else{
        hits.iter().find(|h|h.id.starts_with("recent:")&&h.meta.as_u64()==Some(index as u64))?
    };
    Some(&row.tip)
}

// Keyboard positions are visual positions. Both the item id and selection
// always refer to the original entry, including after sorting and filtering.
fn project_destination(at:usize,len:usize,cols:usize,page:usize,key:u32)->usize{
    let last=len-1;
    let column=at%cols;
    let row=at/cols;
    match key{
        36=>0,35=>last,
        37 if column>0=>at-1,
        39 if column+1<cols=>(at+1).min(last),
        33|38=>row.saturating_sub(if key==33{page}else{1})*cols+column,
        34|40 if row<last/cols=>{
            let next=(row+if key==34{page}else{1}).min(last/cols);
            (next*cols+column).min(last)
        }
        _=>at
    }
}

impl Ui{
    pub(super) fn current_library_hit(&self,h:&Hit)->bool{
        if !self.library_visible(){return true}
        let Some(i)=project_index(&h.id)else{return true};
        h.meta.as_u64()==Some(i as u64)
            && self.lobby.entries.get(i).and_then(|v|v["path"].as_str())
                .is_some_and(|p|!p.is_empty()&&Some(p)==project_path(&self.hits,h))
            && self.library_layout().0.contains(&i)
    }
    fn focus_project(&mut self,id:String,index:usize,row:usize,step:f32,view:f32){
        let top=row as f32*step;
        let lower=(top+step-view).clamp(0.,top);
        let l=&mut self.lobby;
        l.wheel.stop();
        l.offset=l.offset.clamp(lower,top).min(l.max);
        l.selected=Some(index);
        self.pt.focus=id;
        self.pt.focus_visible=true;
        self.dirty=true;
    }
    pub(super) fn focus_library_item(&mut self,id:&str)->bool{
        if !self.library_visible()||!self.pop.dialog.is_empty(){return false}
        let Some(i)=project_index(id)else{return false};
        let (order,cols,step,view)=self.library_layout();
        let Some(pos)=order.iter().position(|&n|n==i)else{return false};
        self.focus_project(id.to_owned(),i,pos/cols,step,view);
        true
    }
    // shelf_list has just restored selection by exact path. A pending press
    // or context menu from an older set must not target the new occupant.
    pub(super) fn refresh_library_focus(&mut self){
        if !self.library_visible(){return}
        if project_index(self.drag()).is_some(){self.pt.down=None}
        let selected=self.lobby.selected;
        if let Some((_,op,row))=self.pop.menu.first()
            &&op.starts_with("shelf:") && selected.and_then(|i|self.lobby.entries.get(i))!=Some(row){
            self.dismiss_menu()
        }
        if project_index(&self.pt.focus).is_none(){return}
        let prefix=if self.pt.focus.starts_with("more:"){"more"}else{"recent"};
        if let Some(i)=selected && self.library_layout().0.contains(&i){
            self.pt.focus=format!("{prefix}:{i}");
        }else{
            self.pt.focus.clear();
            self.lobby.selected=None;
        }
    }
    pub(super) fn library_key(&mut self,key:u32,ctrl:bool,alt:bool,shift:bool)->bool{
        if !self.library_visible()||!self.pop.dialog.is_empty(){return false}
        let context=key==93 || key==121 && shift;
        let focus=&self.pt.focus;
        let item=project_index(focus);
        if context && item.is_none(){return true}
        if self.busy||ctrl||alt||shift&&!context{
            return context||item.is_some()&&matches!(key,13|32|46)
        }
        if let Some(i)=item && (context||matches!(key,13|32|46)){
            let more=focus.starts_with("more:");
            if self.lobby.selected!=Some(i)||!self.library_layout().0.contains(&i){return true}
            let Some(v)=self.lobby.entries.get(i)else{return true};
            if context||more&&key!=46{
                // A queued key can precede the paint that reveals a new row.
                // Never use a stale pointer coordinate to choose an item.
                let r=self.hits.iter().find(|h|h.id==*focus).map_or(R(0.,0.,self.w,self.h),|h|h.r);
                self.pt.x=r.x();self.pt.y=r.y();
                self.recent_menu(i);
                self.pop.locked=true;
            }else if !more&&key!=32{
                let action=if key==13{
                    if v["missing"]==true{"shelf:relink"}else{"shelf:open"}
                }else if v["project"]==true&&v["recyclable"]==true&&v["missing"]!=true{
                    "shelf:recycle"
                }else{"ask_remove"};
                self.run_action(action,v.clone())
            }
            return true
        }
        if !matches!(key,33..=40){return false}
        let filter=focus.starts_with("history_filter:");
        if filter && matches!(key,35|36|38|40){
            // Use the rendered sidebar order, not the persisted filter ids.
            let filters:Vec<_>=self.hits.iter().filter(|h|h.id.starts_with("history_filter:")).collect();
            if let Some(at)=filters.iter().position(|h|h.id==*focus){
                let to=project_destination(at,filters.len(),1,1,key);
                if to!=at{
                    let hit=(*filters[to]).clone();
                    self.pt.focus=hit.id.clone();
                    self.pt.focus_visible=true;
                    self.click(hit)
                }
            }
            return true
        }
        if matches!(focus.as_str(),"history_grid"|"history_list") && matches!(key,37|39){
            let id=if key==37{"history_grid"}else{"history_list"};
            if let Some(hit)=self.hits.iter().find(|h|h.id==id).cloned(){
                self.pt.focus=id.into();
                self.pt.focus_visible=true;
                self.click(hit)
            }
            return true
        }
        let enter=filter&&key==39||key==40&&matches!(focus.as_str(),"search"|"search_field"|"search_clear"|"history_grid"|"history_list");
        if item.is_none()&&!enter&&!focus.is_empty(){return false}
        let (order,cols,step,view)=self.library_layout();
        if order.is_empty(){return true}
        let at=item.or(self.lobby.selected).and_then(|i|order.iter().position(|&n|n==i));
        if key==37 && at.is_some_and(|i|i%cols==0){
            self.pt.focus=format!("history_filter:{}",self.lobby.history_filter);
            self.pt.focus_visible=true;
            self.dirty=true;
            return true
        }
        let page=(view/step).floor().max(1.) as usize;
        let to=match at{
            Some(i) if !enter=>project_destination(i,order.len(),cols,page,key),
            _ if key==35=>order.len()-1,
            _=>at.unwrap_or(0),
        };
        let i=order[to];
        self.focus_project(format!("recent:{i}"),i,to/cols,step,view);
        true
    }
    pub(super) fn capture_shortcut(&mut self,chord:&str){
        if chord.is_empty(){return}
        let Some(&(_,default,_))=super::actions::KEYS.iter().find(|(id,_,_)|*id==self.pop.action)else{return};
        self.dirty=true;
        if let Some(other)=command(&self.pop.form,chord,true)
            &&other!=self.pop.action
            &&let Some((_,_,label))=super::actions::KEYS.iter().find(|(id,_,_)|*id==other){
            let name=self.text(label);
            self.pop.input=self.text("{chord} 已用于「{name}」，请先清除或改用其他按键。|{chord} is assigned to {name}. Clear it or choose another key.")
                .replace("{chord}",chord).replace("{name}",name);
            return
        }
        self.pop.input.clear();
        let name=std::mem::take(&mut self.pop.action);
        if chord==default{
            if let Some(keys)=self.pop.form.as_object_mut(){keys.remove(&name);}
        }else{self.pop.form[&name]=json!(chord)}
    }
    pub(crate) fn listening_for_shortcut(&self)->bool{
        self.pop.dialog=="keys"&&!self.pop.action.is_empty()
    }
    pub(crate) fn command_repeats(&self,key:u32)->bool{
        if self.busy||self.pt.down.is_some()||!self.pop.menu.is_empty(){return false}
        if !self.editing(){
            return self.library_visible()&&self.pop.dialog.is_empty()&&project_index(&self.pt.focus).is_some()
                && matches!(key,33|34|37..=40)
        }
        let down=|k|unsafe{GetKeyState(k)<0};
        if self.focused_numeric_repeat(key)&&!down(17)&&!down(18)&&!down(91)&&!down(92){return true}
        if !self.pop.dialog.is_empty(){return false}
        repeatable(&self.prefs["keys"],&editor_chord(key,down(17),down(18),down(16)))
    }
    pub(super) fn focus_rail(&mut self,id:&str){
        if LEFT.contains(&id)||RIGHT.contains(&id){self.pt.focus=id.to_string();}
    }
    pub(super) fn navigate_rail(&mut self,key:u32)->bool{
        if !self.editing()||self.busy||!self.pop.dialog.is_empty()||self.screen.right.page=="presets"{return false}
        let columns=editor::rail_columns(LEFT.contains(&self.pt.focus.as_str()),self.screen.right.area.3);
        if self.pt.focus=="rail_marks"&&matches!((key,self.screen.marks_open),(39,false)|(37,true)){
            self.run_action("rail_marks",Value::Null);
            return true
        }
        let Some(id)=destination(&self.pt.focus,key,columns,self.screen.marks_open)else{return false};
        if id.starts_with("rail_tool:")&&!self.hits.iter().any(|h|h.id==id){return true}
        self.pt.focus=id.to_string();self.dirty=true;true
    }
    pub(super) fn shortcut_tip(&self,label:&str,action:&str)->String{
        let key=self.shortcut(action);
        if key.is_empty(){self.text(label).into()}else{format!("{}   {key}",self.text(label))}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn every_shortcut_has_one_section_and_a_unique_default(){
        let keys=super::super::actions::KEYS;
        let mut index=0;
        let mut unique=std::collections::HashSet::new();
        let mut defaults=std::collections::HashSet::new();
        for (_,a,z) in SHORTCUT_PAGES{
            assert_eq!(a,index);assert!(z>a&&z-a<=8);
            for &(id,key,_) in &keys[a..z]{
                assert!(unique.insert(id));assert!(key.is_empty()||defaults.insert(key));
            }
            index=z;
        }
        assert_eq!(index,keys.len());
        assert_eq!([keys[0].0,keys[7].0,keys[23].0,keys[34].0],["play","undo","add_zoom","open"]);
    }
    #[test]fn short_rail_navigation_never_crosses_rows_or_sides(){
        assert_eq!(destination("panel:speech",35,1,false),Some("rail_marks"));
        assert_eq!(destination("rail_marks",40,2,false),Some("rail_marks"));
        assert_eq!(destination("rail_tool:arrow",38,1,false),None);
        let destination=|id:&str,key,columns|destination(id,key,columns,true);
        for columns in [1,2]{
            for (i,&id) in RIGHT.iter().enumerate(){
                assert_eq!(destination(id,36,columns),Some(RIGHT[0]));
                assert_eq!(destination(id,35,columns),Some("panel:motion"));
                for key in 37..=40{
                    let to=destination(id,key,columns).unwrap();
                    let j=RIGHT.iter().position(|p|*p==to).unwrap();
                    if key%2==1{assert_eq!(i/columns,j/columns)}
                    else if to!="panel:motion"{assert_eq!(i%columns,j%columns)}
                }
            }
            assert_eq!(destination(LEFT[1],38,columns),Some(LEFT[0]));
            assert_eq!(destination(LEFT[1],40,columns),Some("rail_marks"));
            assert_eq!(destination(LEFT[2],38,columns),Some("panel:speech"));
            assert_eq!(destination(LEFT[2],40,columns),Some("rail_tool:arrow"));
            assert_eq!(destination(LEFT[3],40,columns),Some(LEFT[3+columns]));
        }
        assert_eq!(destination("rail_tool:line",38,2),Some("rail_marks"));
        assert_eq!(destination("slide:monitor",39,2),None);
        assert_eq!(destination("panel:mix",40,2),Some("panel:motion"));
        assert_eq!(destination("panel:motion",39,2),Some("panel:motion"));
    }
    #[test]fn reserved_chords_and_ime_keys_cannot_replace_a_binding(){
        for key in [9,16,17,18,20,91,92,93,229,231]{
            assert!(chord(key,false,false,false).is_empty())
        }
        for key in [115,32]{assert!(chord(key,false,true,false).is_empty())}
        assert!(chord(121,false,false,true).is_empty());
        assert_eq!(chord(121,true,false,true),"Ctrl+Shift+F10");
        assert_eq!(chord(13,true,true,true),"Ctrl+Alt+Shift+Enter");
        assert_eq!(chord(103,false,false,false),"NumPad7");
        for (key,name) in [(186,";"),(187,"="),(188,","),(189,"-"),(190,"."),(191,"/"),(192,"`"),(219,"["),(220,"\\"),(221,"]"),(222,"'")]{
            assert_eq!(chord(key,false,false,false),name);
        }
    }
    #[test]fn repeat_follows_rebinding_and_empty_overrides(){
        let custom=json!({"in":"Ctrl+K","out":"","play":"=","next":"F7","prev":""});
        for key in ["=", "Shift+=","Left","Right","-","Space",""]{assert!(!repeatable(&custom,key))}
        assert!(repeatable(&custom,"F7")&&repeatable(&custom,"Ctrl+K"));
        assert!(repeatable(&Value::Null,"Shift+="));
        assert_eq!(chord(187,true,false,true),"Ctrl+Shift+=");
        for key in [9,16,17,18,20,91,92,93,229]{assert!(chord(key,false,true,false).is_empty())}
    }
}
