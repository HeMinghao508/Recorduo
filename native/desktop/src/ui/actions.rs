use super::*;
use super::popup::choice;
mod apply;
mod speech;
mod presets;
pub(super) use apply::speech_meter;
fn recent_action_available(row:&Value, op:&str)->bool{
    match op{
        // The shelf's eligibility check also excludes aliases to the demo,
        // recovery files, directories and reparse points. Keep all of them
        // out of the rename path as well as the Windows recycle operation.
        "rename"|"recycle"=>row["project"]==true&&row["recyclable"]==true&&row["missing"]!=true,
        "relink"=>row["missing"]==true,
        "open"|"reveal"=>row["missing"]!=true,
        "pin"=>row["pinned"]!=true,
        "unpin"=>row["pinned"]==true,
        "remove"=>true,
        _=>false
    }
}
#[test]
fn protected_and_missing_shelf_rows_never_offer_a_file_mutation(){
    for row in [json!({"project":true,"recyclable":false}),json!({"project":false}),json!({"project":true,"missing":true})]{
        assert!(!recent_action_available(&row,"rename"));
        assert!(!recent_action_available(&row,"recycle"));
        assert!(recent_action_available(&row,"remove"));
        assert_eq!(recent_action_available(&row,"relink"),row["missing"]==true);
    }
    let project=json!({"project":true,"recyclable":true,"pinned":true});
    assert!(recent_action_available(&project,"rename")&&recent_action_available(&project,"recycle"));
    assert!(recent_action_available(&project,"unpin")&&!recent_action_available(&project,"pin"));
}
pub(super) const KEYS:&[(&str,&str,&str)]=&[
("play","Space","播放 / 暂停|Play / pause"),
("prev","Left","上一帧|Previous frame"),
("next","Right","下一帧|Next frame"),
("previous_cut","Up","上一个剪辑点|Previous cut"),
("next_cut","Down","下一个剪辑点|Next cut"),
("first","Home","跳到开头|Go to start"),
("last","End","跳到结尾|Go to end"),
("undo","Ctrl+Z","撤销|Undo"),
("redo","Ctrl+Y","重做|Redo"),
("split","Ctrl+B","分割|Split"),
("delete","Delete","删除 / 波纹删除|Delete / ripple delete"),
("duplicate","Ctrl+D","创建副本|Duplicate"),
("copy","Ctrl+C","复制|Copy"),
("paste","Ctrl+V","粘贴|Paste"),
("select_all","Ctrl+A","全选同轨|Select all in track"),
("trimLeft","Q","裁掉左侧|Trim start"),
("trimRight","W","裁掉右侧|Trim end"),
("mark_in","I","设置入点|Mark in"),
("mark_out","O","设置出点|Mark out"),
("clear","Esc","清除选区|Clear range"),
("fit","F","适应时间轴|Fit timeline"),
("in","=","放大时间轴|Zoom timeline in"),
("out","-","缩小时间轴|Zoom timeline out"),
("add_zoom","Z","添加镜头|Add zoom"),
("add_caption","","添加字幕|Add caption"),
("tool:text","","文字|Text"),
("tool:arrow","A","箭头|Arrow"),
("tool:line","","线条|Line"),
("tool:rect","","矩形|Rectangle"),
("tool:ellipse","","椭圆|Ellipse"),
("tool:dashed","","虚线框|Dashed box"),
("tool:blur","","区域模糊|Blur region"),
("tool:spotlight","","聚光灯|Spotlight"),
("tool:loupe","","玻璃放大|Glass Loupe"),
("open","Ctrl+O","打开|Open"),
("save","Ctrl+S","保存|Save"),
("save_as","Ctrl+Shift+S","另存为|Save as"),
("export","Ctrl+E","导出|Export"),
];
pub(super) const COLORS:[u32;18]=[0x39393c,0x86868b,0xffffff,0xff655f,0xffce53,0x4fd6a5,0x649dff,0xad82fa,0x19191b,0xff3b30,0xff9500,0x34c759,0x5ac8fa,0x007aff,0x5856d6,0xaf52de,0xff2d55,0x000000];
impl Ui{
    pub(super) fn selection_op(&mut self,op:&str,at:f64,delta:f64){
        self.pause();
        self.enqueue("edit_selection",json!({"revision":self.rev(),"op":op,"items":self.selected(),"time":at,"value":delta}))
    }
    fn simple(&mut self,op:&str,index:usize,value:f64){
        self.pause();self.enqueue("edit",json!({"op":op,"index":index,"value":value,"time":self.time()}))
    }
    pub fn file(&mut self,path:String){
        if self.hud()||self.busy||!self.pop.dialog.is_empty(){return}
        self.pause();
        if self.screen.doc["dirty"]==true{self.dialog("unsaved",json!({"path":path}));self.pop.action="drop".into()}
        else{self.enqueue("open_given",json!({"path":path}))}
    }
    pub fn close_request(&mut self){
        if self.hud(){let _=crate::recording::hud::capture_stop(&self.host.recorder);return}
        // The native EDIT can still own an IME composition or text that has
        // never reached document history. Keep it alive until an explicit choice.
        if self.multiline(){
            self.toast("请先按 Ctrl+Enter 确认文字，或按 Esc 取消编辑|Press Ctrl+Enter to apply the text or Esc to cancel editing");
            return
        }
        if self.busy{
            if self.screen.blocking_speech()&&self.screen.progress["generation"]==self.screen.generation{
                self.run_action("cancel_speech",Value::Null)
            }else{self.toast("正在处理，请稍候|Please wait for the current operation")}
            return
        }
        if self.pop.dialog=="progress"{self.stop_export();return}
        if matches!(self.pop.dialog.as_str(),"export"|"pause_options"){self.cancel();return}
        if crate::movie::export_status(&self.host)["state"]=="running"{
            self.dialog("progress",Value::Null);self.stop_export();return
        }
        self.run_action("close",Value::Null)
    }
    pub(super) fn click(&mut self,h:Hit){
        let id=&h.id;
        if let Some(key)=id.strip_prefix("reset:"){
            if self.busy{return}
            if h.meta.is_string()&&let Some((page,op))=key.split_once(':'){self.change(page,op,h.meta)}
            else{self.numeric(key,num(&h.meta))}
        }else if id.starts_with("menu_delete:"){
            if let Some(index)=h.meta.as_u64(){self.delete_option(index as usize)}
        }else if id.starts_with("menu:"){
            if let Some((_,key,v))=self.pop.menu.get(h.meta.as_u64().unwrap_or(0)as usize).cloned(){
                self.dismiss_menu();self.run_action(&key,v)
            }
        }else{self.run_action(id,h.meta)}
    }
    pub(super) fn recent_menu(&mut self,i:usize){
        let Some(row)=self.lobby.entries.get(i)else{return};
        self.lobby.selected=Some(i);self.pt.focus=format!("recent:{i}");
        let mut a=vec![];
        for (label,op)in [
            ("打开|Open","open"),("在文件夹中显示|Show in folder","reveal"),("重新链接|Relink","relink"),("重命名|Rename","rename"),("置顶|Pin","pin"),("取消置顶|Unpin","unpin"),("从列表移除|Remove from list","remove"),("移至回收站|Move to Recycle Bin","recycle")]{
            if !recent_action_available(row,op){continue}
            let caption=if op=="recycle"{format!("{}\tDel",self.text(label))}else{label.to_owned()};
            a.push((caption,format!("shelf:{op}"),row.clone()))
        }
        self.menu("",a)
    }
    fn options(&mut self,key:&str,op:&str,items:&[(&str,&str)]){
        self.menu(key,items.iter().map(|(s,v)|(s.to_string(),op.to_string(),json!(v))).collect());
    }
    fn nums(&mut self,key:&str,op:&str,items:&[u32],suffix:&str){
        self.menu(key,items.iter().map(|i|(format!("{i}{suffix}"),op.into(),json!(i))).collect());
    }
    fn layers_menu(&mut self,id:&str){
        let item=|label:&str,action:&str|{
            let chord=self.shortcut(action);
            let label=self.text(label);
            let title=if chord.is_empty(){label.to_owned()}else{format!("{label}\t{chord}")};
            (title,action.to_owned(),Value::Null)
        };
        let mut v=vec![];
        if id=="add"{
            v.push(item("镜头|Camera","add_zoom"));
            v.push(item("字幕|Caption","add_caption"));
            for key in ["loupe","text","arrow","rect","line","spotlight","blur"]{
                if let Some((_,label))=super::panel::TOOLS.iter().find(|(name,_)|*name==key){
                    v.push(item(label,&format!("tool:{key}")))
                }
            }
            v.push(choice("音频|Audio","music"));
        }else{
            v.extend(super::panel::TOOLS.iter().map(|(key,s)|item(s,&format!("tool:{key}"))));
            self.pause();
        }
        self.menu(id,v)
    }
    pub(super) fn run_action(&mut self,id:&str,v:Value){
        self.dirty=true;
        let mut parts=id.split(':');let action=parts.next().unwrap_or("");let key=parts.next().unwrap_or("");
        let sub=parts.next().unwrap_or("");
        let i=key.parse::<usize>().unwrap_or(0);
        let rev=self.rev();let time=self.time();
        if self.busy && matches!(action,"undo"|"redo")
            && let Some(pending)=&mut self.screen.canvas_commit {
            // Redo immediately after the queued undo cancels it.
            pending.undo=action=="undo";
            return
        }
        if self.screen.progress.is_object()&&(matches!(action,"speech"|"speech_model")||action=="speech_set"&&key!="pauses"){return}
        if self.busy&&self.screen.blocking_speech()&&matches!(action,"play"|"prev"|"next"){return}
        if action=="toggle_device"{self.request_devices(key,true);return}
        if self.busy&&!matches!(action,"min"|"max"|"cancel"|"close"|"cancel_speech"|"pause_capture"|"stop_capture"|"restart_capture"|"restart_now"|"discard_capture"|"discard_now"|"ok"|"dismiss"|"play"|"prev"|"next"){return}
        if matches!(action,"close"|"home"|"open")&&self.screen.doc["dirty"]==true&&v!="force"{
            self.pause();self.dialog("unsaved",Value::Null);self.pop.action=id.into();return
        }
        match action{
            "library"|"collapse_toolbar"|"toolbar_options"|"toolbar_more"|"pick_window"=>self.toolbar_action(action),
            "new_window" if !self.host.smoke=>{
                if let Err(err)=crate::launch::new_window(){self.error(&err.to_string())}
            }
            "dismiss"|"cancel"|"dialog_close"=>self.cancel(),
            "ok" if matches!(self.pop.dialog.as_str(),"feedback"|"cursor_library")=>self.cancel(),
            "ok"=>self.accept(),
            "close"=>self.exit=true,
            "min"=>unsafe{ShowWindowAsync(self.hwnd(),SW_MINIMIZE);},
            "max"=>unsafe{ShowWindowAsync(self.hwnd(),if IsZoomed(self.hwnd())!=0{SW_RESTORE}else{SW_MAXIMIZE});},
            "home"=>self.enqueue("return_home",Value::Null),
            "open"=>{self.pause();self.enqueue("open_file",Value::Null)}
            "drop"=>self.enqueue("open_given",json!({"path":self.pop.form["path"]})),
            "recover"=>self.enqueue("open_recent",Value::Null),
            "save"|"save_as"|"project_name"=>{self.pause();self.enqueue("save_document",json!({"revision":rev,"copy":action!="save"}))}
            "discard"=>{
                let next=self.pop.action.clone();self.pop.dialog.clear();
                if next=="close"{match crate::shelf::return_home(&self.host){Ok(())=>self.exit=true,Err(e)=>self.error(&e)}}
                else{self.run_action(&next,json!("force"))}
            }
            "settings" if self.editing()=>self.show_panel("motion",false),
            "settings"=>self.open_appearance(),
            "language_drawer"|"drawer_back"=>self.set_language_drawer(action=="language_drawer"),
            "appearance"=>self.choose_appearance(key,sub),
            "history_filter"|"history_sort"|"history_order"|"history_reverse"|"history_pins"|"history_grid"|"history_list"=>self.project_action(action,key,&v),
            "feedback"=>self.open_feedback(),
            "link" if self.pop.dialog=="feedback"=>{
                self.pop.form=json!({"request":self.frame_count});
                self.submit("feedback_link",json!({"which":key,"en":self.locale().wide(),"request":self.frame_count}),false)
            }
            "copy_contact" if self.pop.dialog=="feedback"=>{
                self.pop.form=if let Some(address)=crate::feedback::copy_contact(key,&self.host){
                    json!({"status":format!("{} {address}",self.text("已复制|Copied"))})
                }else{
                    json!({"status":"复制失败，请稍后重试。|Copy failed. Please try again.","error":true})
                };
            }
            "keys_dialog"=>{
                if self.editing(){self.pause()}
                self.pop.action.clear();self.pop.input.clear();self.pop.offset=0;
                self.dialog("keys",self.prefs["keys"].clone())
            }
            "bind"=>{
                self.pop.input.clear();
                if self.pop.action==id[5..]{self.pop.action.clear()}else{self.pop.action=id[5..].into()}
            }
            "unbind"=>{self.pop.input.clear();self.pop.action.clear();self.pop.form[&id[7..]]=json!("")}
            "page_prev"|"page_next"=>self.jump_shortcuts(action=="page_next"),
            "key_reset"=>{self.pop.form=json!({});self.pop.input.clear();self.pop.action.clear();}
            "theme"=>self.options(id,"pref:theme",&[("深色|Dark","dark"),("浅色|Light","light"),("跟随系统|System","system")]),
            "language"=>self.menu(id,locale::LANGUAGES.iter().map(|&(code,name)|(name.into(),"pref:language".into(),json!(code))).collect()),
            "scale"=>self.nums(id,"pref:scale",&[80,90,100,110,120,135],"%"),
            "pref"=>{
                if key=="language" && v.as_str().and_then(Locale::from_code).is_none(){return}
                if self.screen.audition_origin.is_some(){self.pause()}
                self.prefs[key]=if key=="scale"{json!(num(&v)/100.)}else{v};
                self.remember();
                unsafe{PostMessageW(self.hwnd(),0x8005,0,0);}
            }
            "path_next"|"path_back"=>{
                self.pop.page=if action=="path_next"{self.pop.page+1}else{self.pop.page.saturating_sub(1)};
                if self.pop.dialog=="confirm"{self.pt.focus="cancel".into()}
            }
            "search" if !self.lobby.search.is_empty()=>self.run_action("search_clear",Value::Null),
            "search"|"search_field"=>{
                if self.compact_home(){self.toolbar_action("library")}
                self.prompt("搜索工程|Find projects","search_text",&self.lobby.search.clone(),Value::Null)
            }
            "search_clear"=>{self.lobby.search.clear();self.lobby.offset=0.;self.lobby.selected=None;self.pt.focus="search".into();},
            "recent"=>{self.lobby.selected=Some(i);self.pt.focus=id.into()},
            "ask_remove" if v["path"].is_string()=>{
                self.confirm("仅从最近工程列表移除？|Remove from recent projects?","shelf:remove",v);
                self.pt.focus="cancel".into();
            }
            "more"=>self.recent_menu(i),
            "shelf"=>{
                if !recent_action_available(&v,key){return}
                let mut a=json!({"path":v["path"],"action":key});
                match key{
                    "open"=>self.enqueue("open_recent",a),
                    "rename"=>self.prompt("重命名|Rename","rename",strv(&v["name"]),a),
                    "recycle"=>{
                        let path=std::path::Path::new(strv(&v["path"]));
                        let Some(identity)=crate::shelf::recycle_confirmation(&self.host,path)else{
                            self.toast("无法核实工程文件，请重新选择|Cannot verify the project. Select it again.");
                            self.home_list();
                            return
                        };
                        a["confirmation"]=json!(identity);
                        self.confirm("只将此工程文件移至回收站？素材将保留。|Recycle only this project file? Media will be kept.","recycle",a);
                        self.pt.focus="cancel".into()
                    },
                    _=>self.enqueue("shelf_action",a)
                }
            }
            "recycle"=>self.enqueue("shelf_action",v),
            "source" if self.compact_home()=>self.toolbar_action(action),
            "pick_area" if self.compact_home()=>self.pick_recording_area(),
            "source"=>self.submit("capture_targets",json!({"show":true}),false),
            "speakers"|"microphone"|"camera"=>self.request_devices(action,false),
            "device"=>{
                if key=="source"{
                    if let Some(index)=v.as_u64().map(|i|i as usize).filter(|i|*i<self.lobby.sources.len()){
                        self.select_source(index);
                    }
                }
                else{self.switch_device(key,v)}
            }
            "capture_fps"=>self.nums(id,"capture_pref:fps",&[30,60]," fps"),
            "countdown"=>self.menu(id,[0,3,5,10].into_iter().map(|seconds|
                (self.countdown_label(seconds),"capture_pref:countdown".into(),json!(seconds))
            ).collect()),
            "keys"|"capture_pref"=>{
                let mut args=self.lobby.shelf.clone();args[if action=="keys"{"keys"}else{key}]=v;
                match commands::invoke(&self.host,"set_capture_pref",args.clone()){Ok(_)=>self.lobby.shelf=args,Err(e)=>self.error(&e)}
            }
            "record"=>self.record(),
            "pause_capture"=>self.pause_recording(),
            "stop_capture"=>{let _=crate::recording::hud::capture_stop(&self.host.recorder);}
            "restart_capture"|"discard_capture" if self.hud()=>{
                let (text,op)=if action=="restart_capture"{
                    ("放弃本段并重录？|Discard and restart?","restart_now")
                }else{
                    ("删除本次录制？|Delete this take?","discard_now")
                };
                self.confirm(text,op,Value::Null);
                self.pt.focus="cancel".into();
            }
            "restart_now" if self.hud()=>{
                if let Err(e)=crate::recording::restart_take(&self.host.recorder){self.error(&e)}
                self.refresh_hud();
            }
            "discard_now" if self.hud()=>crate::recording::discard_take(&self.host.recorder),
            "play"=>self.transport(if self.playing(){"pause"}else{"play"},false),
            "retry"=>self.transport("retry",false),
            "prev"|"next"=>self.seek_event(time+(if action=="next"{1.}else{-1.})/num(&self.screen.doc["fps"]).max(1.)),
            "first"=>self.seek_event(0.),"last"=>self.seek_event(self.duration()),
            "previous_cut"|"next_cut"=>{
                self.jump_cut(action=="next_cut");
            }
            "in"|"out"|"fit"=>self.zoom(match action{"in"=>1.5,"out"=>2./3.,_=>0.},self.zoom_position()),
            "fold"=>{self.prefs["cursor_sections"][key]=v;self.remember();}
            "mini"=>self.track_view_menu("mini"),
            "track_mode"=>self.screen.timeline.mini=flag(&v),
            "expand_audio"=>self.screen.timeline.expanded^=true,
            "snap"=>self.screen.timeline.no_snap^=true,
            "mark_in"|"mark_out"=>self.mark_range(usize::from(action=="mark_out")),
            "clear"=>{
                if self.screen.audition_origin.is_some(){self.pause()}
                else if !self.screen.tool.is_empty(){self.screen.tool.clear();self.seek(time,false)}
                else if self.screen.timeline.range!=[None,None]{self.screen.timeline.range=[None,None]}
                else{self.screen.timeline.selection.clear();self.load_panel();self.seek(time,false);}
            }
            "row"|"select_all"=>{
                let n=if action=="row"{i}else{self.item().0};
                self.screen.timeline.selection=if n==0{(0..array(&self.screen.doc["clips"]).len()).map(|i|(0,i)).collect()}else{array(&self.screen.doc["layers"]).iter().filter(|c|super::timeline::lane(c)==n&&(action!="row"||num(&c["row"])as usize==sub.parse().unwrap_or(0))).map(|c|(n,num(&c["index"])as usize)).collect()};
            }
            "clip"=>if let Ok(index)=sub.parse::<usize>()&&let Some(clip)=self.span(i,index){
                // The keyboard and UIA have no mouse coordinate. Select the
                // requested item and land on its first visible frame.
                let at=num(&clip["start"]).max(self.screen.timeline.scroll);
                self.pause();
                self.screen.timeline.begin_item_selection();
                self.choose(i,index,false,false);
                self.seek(at,false);
                self.selected_panel(i);
                if i==3{self.edit_annotation(None)}
            },
            "undo"|"redo"=>self.simple(action,0,0.),
            "suggest"=>{
                self.screen.suggest_hint=false;
                self.pause();
                let(op,args)=self.inspect("motion","count",json!(0));
                self.enqueue(op,args)
            }
            "motion_page" if i<=2=>{
                self.screen.motion_page=i;
                self.screen.right.y=0.;
            }
            "regenerate"=>self.change("motion","regenerate",v),
            "split"|"delete"|"duplicate"|"copy"|"paste"|"add_zoom"|"insert_zoom"|"trimLeft"|"trimRight"=>{
                if action=="delete"&&let Some((a,z))=self.screen.timeline.edit_range(){
                    self.selection_op("remove_range",a,z);return
                }
                if action.starts_with("trim"){
                    self.trim_at_head(action=="trimLeft")
                }else if action=="split"&&self.item().0==0{
                    let ci=array(&self.screen.doc["clips"]).iter().position(|v|num(&v["end"])>time).unwrap_or(0);
                    self.simple(action,ci,0.)
                }else{self.selection_op(action,time,0.)}
            }
            "add"=>self.layers_menu(id),
            "tools" if self.drag().is_empty()&&self.pop.dialog.is_empty()&&self.editing()=>self.layers_menu(id),
            "stage_menu"=>if self.drag().is_empty()&&self.pop.dialog.is_empty()&&self.editing(){self.layers_menu("")},
            "rail_marks" if self.editing()=>{
                self.screen.marks_open=!self.screen.marks_open;
                self.pt.focus="rail_marks".into();
                if !self.screen.marks_open{
                    self.hits.retain(|h|!h.id.starts_with("rail_tool:"));
                }
            }
            "tool"|"rail_tool"=>{
                if !super::panel::TOOLS.iter().any(|(id,_)|*id==key)||!self.drag().is_empty(){return}
                self.pause();
                self.screen.timeline.selection.clear();
                self.show_panel("mark",false);
                self.screen.right.y=0.;
                self.screen.tool.clear();
                if matches!(key,"text"|"spotlight"|"loupe"){
                    let r=self.screen.scene;
                    let mark=json!({"kind":key,"screen":[r.2,r.3],"longEdge":self.edge(),"from":[0.5,0.5],
                        "to":[0.5,0.5],"shift":false,"text":"","dark":!self.light()});
                    let draft=json!({"revision":rev,"time":time,"mark":mark});
                    if key=="text"{
                        self.prompt("添加文字|Add text","mark_text",self.text("添加文字|Your text"),draft);
                        self.pop.preview_dirty=true;
                    }else{
                        self.enqueue("create_mark",draft);
                    }
                }else{
                    self.screen.tool=key.to_owned();
                    self.toast("在画面上单击或拖绘|Click or drag on the preview")
                }
            }
            "toggle_inspector" if self.editing()=>self.toggle_inspector(),
            "panel" if key=="library"=>self.open_cursor_library(),
            // Re-selecting a tool must not toggle the dock or restart text editing.
            "panel" if key==self.screen.right.page&&navigation::RIGHT.contains(&id)=>return,
            "panel"|"panel_close"=>{
                self.show_panel(key,true);
                if key=="mark"&&self.screen.timeline.selection.len()==1{self.edit_annotation(None)}
                if key=="presets"&&self.screen.right.page=="presets"{self.pt.focus="preset_save".into()}
                if self.screen.right.page!="mark"{self.screen.tool.clear()}
            },
            "aspect"|"crop_ratio"=>{
                let mut ratios=vec![("原始|Source".into(),format!("ratio:{action}"),json!(0.))];
                if action=="crop_ratio"{ratios.insert(0,("自由比例|Free".into(),"ratio:crop_ratio".into(),Value::Null))}
                ratios.extend(mio_core::preferences::RATIOS.into_iter().map(|(s,a)|(s.into(),format!("ratio:{action}"),json!(a))));
                self.menu(id,ratios)
            }
            "ratio"=>if key=="aspect"{self.change("scene","Aspect",v)}else{self.crop_ratio(v)},
            "crop"=>self.open_crop(),
            "crop_reset"=>{self.screen.crop_box=[0.,0.,1.,1.];self.pop.form["aspect"]=Value::Null}
            "wallpaper"=>self.change("scene","Wallpaper",v),
            "wallpaper_site"=>self.submit("wallpaper_site",Value::Null,false),
            "option"|"prop"=>self.change(key,sub,if v.is_null(){json!(0)}else{v}),
            "color" if self.pop.dialog=="color"=>self.run_action("ok",Value::Null),
            "color"=>self.open_palette(key,sub,&v),
            "swatch"=>self.set_color(strv(&v)),
            "hex"|"hexfield"=>self.edit_hex(key,sub,&v),
            "number"=>self.prompt("输入数值|Enter a value",id,&range::formatted(&v),v),
            "frame_entry"=>{
                let fps=num(&self.screen.doc["fps"]).max(1.);
                let last=(self.duration()*fps-1.).ceil().max(0.);
                let value=(self.time()*fps).round().min(last);
                self.pause();
                self.prompt("按帧定位|Go to frame",id,&format!("{value:.0}"),json!([0.,last,1.,value,false]))
            }
            "slot"=>self.slot_press(id,true,false),
            "slot_action"=>self.slot_action(key,v),
            "edit_text"=>self.edit_annotation(None),
            "asset"=>self.cursor_asset(key,sub.parse().unwrap_or(0)),
            "input_position"=>self.menu(id,super::panel::INPUT_POSITIONS.into_iter()
                .map(|(value,label)|(label.into(),"option:input:Position".into(),json!(value))).collect()),
            "event_page"=>{
                self.screen.input_page=if key=="prev"{self.screen.input_page.saturating_sub(1)}else{self.screen.input_page+1};
                self.screen.right.y=self.screen.input_heading;self.load_panel()
            }
            "key_time" if self.screen.right.page=="input"=>{
                // Key timings are sub-frame. The preview resolves its own video
                // frame; keep the authored event + 220 ms on the editor clock.
                if let Some(at)=self.screen.right.values["rows"][i]["at"].as_f64(){
                    self.seek_event(at+0.22);
                }
            }
            "preset_save"=>self.preset_save(),
            "preset"=>self.preset_action(key,sub,v),
            "fps"=>self.nums(id,"quality_set:fps",&[15,24,30,60]," fps"),
            "quality"=>{
                let fixed=format!("{} px",num(&self.screen.quality["width"]).clamp(160.,4096.).round() as u32);
                self.menu(id,[(0,fixed.as_str()),(1,"全分辨率|Full"),(2,"1/2"),(4,"1/4"),(8,"1/8")].into_iter().map(|(n,s)|(s.into(),"quality_set:divisor".into(),json!(n))).collect())
            }
            "volume"=>{
                let mut a=vec![choice(if self.screen.volume<=0.001{"恢复监听|Restore"}else{"静音|Mute"},"mute_monitor")];
                a.extend((0..=10).map(|i|(format!("{}%",10*i),"gain".to_owned(),json!(10*i))));
                self.menu(id,a);
            }
            "mute_monitor"=>{
                let gain=if self.screen.volume>0.001{0.}else if self.screen.last_gain>0.001{self.screen.last_gain}else{1.};
                self.run_action("gain",json!(gain*100.));
            }
            "gain"=>{if self.screen.volume>0.001{self.screen.last_gain=self.screen.volume}
                let next=(num(&v)as f32/100.).clamp(0.,1.);
                if next<=0.001{self.screen.peak_db=None}
                if (next-self.screen.volume).abs()>0.00001{
                    self.screen.volume=next;
                    // Paused gain is read on the next play or audition. Reconfiguring
                    // now would replace the edit pose and redraw an unchanged frame.
                    if self.playing(){self.transport("configure",false)}
                    self.dirty=true;
                }
            }
            "sr_retry" if self.editing() && crate::sr::status()=="failed"=>self.sync_sr(true),
            "safe_guides" if self.editing() && v.is_boolean()=>{
                self.prefs["safe_guides"]=v;
                self.screen.stage_pending=true;
                self.remember()
            }
            "quality_set"|"still_blur"=>{
                let q=&self.screen.quality;
                let setting=if action=="still_blur"{"stillBlur"}else{key};
                if q[setting]==v{return}
                let mut options=json!({"fps":q["fps"],"divisor":q["divisor"],"stillBlur":q["stillBlur"]});
                options[setting]=v;
                if self.screen.audition_origin.is_some(){self.pause()}
                self.enqueue("preview_options",json!({"options":options}))
            }
            "rate"=>self.simple("speed",self.item().1,num(&v)),
            "music"=>{self.pause();self.enqueue("import_music",json!({"revision":rev,"time":time}))}
            "music_select"=>self.select_music(i),
            "music_all"=>{self.screen.music_properties=false;self.screen.right.y=0.;self.load_panel()}
            "music_close"=>self.show_panel("",false),
            "caption_files"=>self.menu(id,vec![
                choice("导入 SRT / VTT|Import SRT / VTT","import_subtitles"),
                choice("导出 SRT|Save SRT","srt"),
                choice("导出 VTT|Save VTT","vtt"),
            ]),
            "import_subtitles"=>{self.pause();self.enqueue(id,Value::Null)}
            "srt"|"vtt"=>self.enqueue("export_subtitles",json!({"vtt":id=="vtt"})),
            "reveal_caption"=>self.reveal_caption(i),
            "caption"|"add_caption"=>{
                self.pause();
                let start=time.min((self.duration()-0.3).max(0.));
                let mut args=json!({"index":-1,"start":start,"end":(start+2.5).min(self.duration())});let mut text=String::new();
                if action=="caption"&&let Some(c)=self.span(2,i){
                    args=json!({"index":i,"start":c["start"],"end":c["end"]});text=strv(&c["label"]).to_string();
                    self.choose(2,i,false,false);self.seek(num(&args["start"]),false)
                }
                self.prompt("字幕|Caption","set_caption",&text,args)
            }
            "cue" if self.item().0==2=>{
                self.pause();
                if key=="remove"{self.enqueue("remove_caption",json!({"index":self.item().1}))}
                else{self.enqueue("transform_caption",json!({"revision":rev,"index":self.item().1,"op":key,"time":time}))}
            }
            "pause_options" if flag(&self.screen.speech["voice"])=>{
                let a=self.screen.pause_settings();
                self.dialog("pause_options",json!({"minimum":a["minimum"],"keep":a["keep"]}))
            }
            "speech_again"=>{self.screen.speech_result=Value::Null;self.screen.left.y=0.}
            "speech_model"=>self.speech_model_menu(),
            "speech_set"=>self.enqueue("speech_options",json!({"op":key,"value":v})),
            "speech"=>{
                if matches!(key,"review"|"cut"|"duck")&&(!flag(&self.screen.speech["voice"])||key=="duck"&&!flag(&self.screen.speech["music"])){return}
                if matches!(key,"review"|"cut")&&!self.persist_pauses(){return}
                let approved=v["vadDownload"]==key&&v["revision"]==rev;
                if v["vadDownload"].is_string()&&!approved{return}
                if matches!(key,"review"|"cut"|"duck")&&self.screen.speech["vad"]!=true&&!approved{
                    self.confirm_vad(key,false);return
                }
                if key=="recognize"&&(self.screen.speech["valid"]!=true||self.screen.speech["cached"]!=true){self.toast("请先校验所选模型|Verify the model first");return}
                self.start_speech_request(key,approved)
            }
            "cancel_speech"=>self.cancel_speech(),
            "duck_toggle"=>self.duck_toggle(flag(&v)),
            "review_page"=>{
                let cuts=array(&self.screen.review["cuts"]);
                let page=if key=="prev"{self.screen.review_page.saturating_sub(1)}else{self.screen.review_page+1};
                if let Some(row)=cuts.get(page*5){
                    let pos=num(&row[0]);self.screen.review_page=page;
                    self.screen.review["selected"]=json!(page*5);self.seek(pos,false);self.follow_clock()
                }
            }
            "review_seek" if self.screen.review["cuts"].get(i).is_some()=>{
                let pos=num(&self.screen.review["cuts"][i][0]);self.screen.review["selected"]=json!(i);
                self.seek(pos,false);self.follow_clock()
            }
            "stop_listen"=>self.pause(),
            "review_close"=>self.close_review(),
            "review_apply"|"listen"=>{
                self.pause();let time=self.time();
                if action=="listen"&&key!="toggle"{
                    let q=&self.screen.quality;
                    match crate::preview::preview_control(&self.host,rev,"audition".into(),time,self.edge(),num(&q["fps"])as u32,self.screen.volume,false,v.as_u64().map(|v|v as usize),Some(key=="after"),None){
                        Ok(())=>{
                            self.screen.review["listening"]=json!(if v.is_null(){"all"}else{key});
                            self.screen.audition_origin=Some(time);
                            self.screen.playing=true;
                            self.screen.stage_pending=false;
                            self.screen.status=Default::default();
                        }
                        Err(e)=>self.error(&e)
                    }
                }else{self.enqueue("speech_review",json!({"revision":rev,"index":v,"head":time,"op":if action=="listen"{"toggle"}else{"apply"}}))}
            }
            "export"=>self.export_options(key,v),
            "out_set"=>{if key=="format"{self.export_defaults(strv(&v))}else{self.pop.form[key]=v}}
            _=>{}
        }
    }
}

