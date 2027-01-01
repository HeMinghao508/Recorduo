//! Editing commands use the last active layer, independently of the group anchor.
use super::*;

fn cut_edge(rows:&[Value],layer:usize,now:f64,duration:f64,forward:bool)->f64{
    let mut target=if forward{duration}else{0.};
    for v in rows{
        if layer!=0&&lane(v)!=layer{continue}
        for t in [num(&v["start"]),num(&v["end"])]{
            if forward&&t>now+1e-6&&t<target||!forward&&t<now-1e-6&&t>target{target=t}
        }
    }
    target
}
fn interior(span:&Value,at:f64)->bool{num(&span["start"])<at&&at<num(&span["end"])}
impl Ui{
    // Keyboard split can follow the grey guide over a single free layer.
    // Keep explicit group, menu and toolbar edits on their existing clock.
    pub(in crate::ui) fn split_hovered_layer(&mut self)->bool{
        if self.playing()||self.busy||!self.pt.hover.starts_with("clip:"){return false}
        let Some(hit)=self.hit(self.pt.x,self.pt.y).filter(|h|h.id==self.pt.hover) else{return false};
        let lane=num(&hit.meta["lane"])as usize;
        let i=num(&hit.meta["index"])as usize;
        let selection=&self.screen.timeline.selection;
        if lane==0||(!selection.is_empty()&&selection.as_slice()!=[(lane,i)])||self.clip_edge(Some(&hit),self.pt.x){return false}
        let at=self.range_time(self.pt.x);
        if !self.span(lane,i).is_some_and(|s|interior(s,at)){return false}
        self.screen.timeline.begin_item_selection();
        self.choose(lane,i,false,false);
        self.selection_op("split",at,0.);
        true
    }
    pub(in crate::ui) fn insert_hovered_zoom(&mut self){
        let at=self.range_time(self.pt.origin[0]);
        if gap(&self.screen.doc,at,self.duration(),num(&self.screen.doc["fps"])).is_some(){self.selection_op("insert_zoom",at,0.)}
    }
    fn active(&self)->(usize,usize){self.screen.timeline.selection.last().copied().unwrap_or((0,0))}
    pub(in crate::ui) fn cut_point(&self,forward:bool)->f64{
        let layer=self.active().0;
        let rows=array(&self.screen.doc[if layer==0{"clips"}else{"layers"}]);
        cut_edge(rows,layer,self.time(),self.duration(),forward)
    }
    pub(in crate::ui) fn jump_cut(&mut self,forward:bool){
        let time=self.cut_point(forward);
        let timeline=&mut self.screen.timeline;
        if timeline.pps>0.{
            let w=timeline.tracks.2 as f64/timeline.pps;
            if time<timeline.scroll||time>timeline.scroll+w{timeline.scroll=(time-w*0.4).clamp(0.,(num(&self.screen.doc["duration"])-w).max(0.));}
        }
        // Authored cue boundaries need not land on the video frame grid.
        // Set the 40% reveal first so general head following preserves it.
        self.seek_event(time);
    }
    pub(in crate::ui) fn trim_at_head(&mut self,left:bool){
        let (l,i)=self.active();
        let t=gestures::at_frame(self.time(),self.duration(),num(&self.screen.doc["fps"]));
        if l==0{
            if let Some(i)=array(&self.screen.doc["clips"]).iter().position(|v|interior(v,t)){
                self.pause();
                self.enqueue("edit",json!({"op":if left{"trimLeft"}else{"trimRight"},"index":i,"time":t,"value":0.}));
            }
        }else if let Some(span)=self.span(l,i).filter(|v|interior(v,t)){
            let delta=t-num(&span[if left{"start"}else{"end"}]);
            self.pause();
            self.enqueue("edit_selection",json!({"revision":self.rev(),"op":if left{"left"}else{"right"},
                "items":[{"lane":l,"index":i}],"time":t,"value":delta}))
        }
    }
    fn recorded_audio_option(&self)->Option<&'static str>{
        let t=&self.screen.timeline;
        if array(&t.index["recorded"]).is_empty(){return None}
        Some(if t.expanded{"收起录音波形|Collapse recorded audio"}else{"展开录音波形|Expand recorded audio"})
    }
    pub(in crate::ui) fn track_view_menu(&mut self,anchor:&str){
        let snap=if self.screen.timeline.no_snap{"开启吸附|Enable snapping"}else{"关闭吸附|Disable snapping"};
        let mut options=vec![
            ("缩略图|Filmstrip".into(),"track_mode".into(),json!(false)),
            ("紧凑轨道|Compact".into(),"track_mode".into(),json!(true)),
            (snap.into(),"snap".into(),Value::Null),
        ];
        if let Some(label)=self.recorded_audio_option(){
            options.push((label.into(),"expand_audio".into(),Value::Null));
        }
        self.menu(anchor,options);
        // On narrow toolbars Fit doubles as the track-view trigger.
        if anchor=="fit"{
            self.pop.selected=usize::from(self.screen.timeline.mini);
            self.pop.checked=Some(self.pop.selected);
            self.reveal_option();
        }
    }
    pub(in crate::ui) fn timeline_menu_at(&mut self,x:f32,clip:bool){
        let at=self.range_time(x);
        if x>=self.screen.timeline.tracks.0{self.seek(at,false)}
        let (l,i)=self.active();
        let selected=clip&&!self.screen.timeline.selection.is_empty();
        let inside=if l==0{array(&self.screen.doc["clips"]).iter().any(|s|interior(s,at))}
            else{self.span(l,i).is_some_and(|span|interior(span,at))};
        let mut menu=vec![];
        let mut push=|label:&str,id:&str|{
            let key=self.shortcut(id);
            let mut text=self.text(label).to_owned();
            if !key.is_empty(){text.push('\t');text.push_str(key)}
            menu.push((text,id.to_owned(),Value::Null))
        };
        if clip{
            push("在此分割|Split here","split");
            push("裁剪左侧|Trim start","trimLeft");
            push("裁剪右侧|Trim end","trimRight");
        }
        if selected{
            push("复制|Copy","copy");
            push("创建副本|Duplicate","duplicate");
        }
        if self.host.clipboard.lock().is_ok_and(|v|v.is_some()){push("粘贴|Paste","paste")}
        if self.screen.timeline.edit_range().is_some(){push("删除区间并衔接|Ripple delete","delete")}
        else if clip{push("删除片段|Delete clip","delete")}
        if clip&&l==2{
            if inside{push("拆分字幕|Split caption","cue:split")}
            push("合并字幕|Merge caption","cue:merge");
        }
        if self.screen.timeline.range!=[None,None]{push("清除区间|Clear range","clear")}
        if let Some(label)=self.recorded_audio_option(){push(label,"expand_audio")}
        if !menu.is_empty(){self.menu("",menu)}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn boundaries_stay_on_active_type_and_trim_only_inside(){
        let rows=json!([{"kind":"mark","start":2.001,"end":4.999},
                        {"kind":"zoom","start":2.0000001,"end":5.},
                        {"kind":"zoom","start":1.,"end":2.}]);
        assert_eq!(cut_edge(array(&rows),1,2.,7.,true),5.);
        assert_eq!(cut_edge(array(&rows),1,2.,7.,false),1.);
        assert_eq!(cut_edge(array(&rows),3,2.,7.,true),2.001);
        assert_eq!(cut_edge(array(&rows),1,5.,7.,true),7.);
        for (time,valid) in [(0.,false),(1.,false),(1.99,true),(2.,false)]{
            assert_eq!(interior(&rows[2],time),valid)
        }
    }
}
