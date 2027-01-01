use super::*;
use super::editor::PAGES;
mod fields;
mod cursors;
pub(super) use cursors::CursorPlan;
mod preset_popup;
pub(super) use preset_popup::{PresetPopup,preset_list};
use fields::Fields;
pub(super) use fields::{response,Curve};

const CLIP_SPEEDS: [[f64; 4]; 2] = [[1., 1.25, 1.5, 2.], [3., 5., 10., 20.]];
pub(super) const CLIP_CAMERA_MODES:[(&str,&str);3]=[
    ("Fullscreen","摄像头全屏|Full camera"),
    ("Overlay","画中画|Overlay"),
    ("Screen","仅屏幕|Screen only"),
];
pub(super) const INPUT_POSITIONS:[(&str,&str);5]=[
    ("auto","自动|Auto"),("left","左下|Bottom left"),("center","底部居中|Bottom center"),
    ("right","右下|Bottom right"),("top","顶部居中|Top center")
];
pub(super) const TOOLS:[(&str,&str);9]=[
 ("text","文字|Text"),("arrow","箭头|Arrow"),("line","直线|Line"),("rect","矩形|Rectangle"),("ellipse","椭圆|Ellipse"),("dashed","虚线框|Dashed"),("blur","模糊|Blur"),("spotlight","聚光灯|Spotlight"),("loupe","玻璃放大|Glass loupe")
];
impl Ui{
    pub(super) fn show_panel(&mut self,page:&str,toggle:bool){
        if page=="presets"{
            if self.screen.right.page=="presets"{
                if toggle{self.close_presets()}
            }else{self.open_presets()}
            return
        }
        if self.screen.right.page=="presets"{self.close_presets()}
        let left=matches!(page,"caption"|"speech");
        let entering_captions=page=="caption"&&self.screen.left.page!="caption";
        let mut toggle=toggle;
        if page=="mix"{
            let from_clip=toggle&&self.screen.right.page=="mix"&&self.screen.music_properties;
            self.screen.music_properties=!toggle&&self.item().0==4;
            if from_clip{toggle=false}
            if from_clip||self.screen.music_properties{self.screen.right.y=0.}
        }
        if left&&(toggle||self.screen.left.page!=page){
            if self.screen.left.page=="speech"&&!self.persist_pauses(){return}
            if page=="speech"{self.pause()}
            if self.screen.review.is_object(){self.close_review()}
            self.screen.speech_result=Value::Null;
        }
        if !left&&matches!(page,"scene"|"cursor"|"input"|"mark"|"inset"|"mix"|"motion")&&!(page=="mix"&&self.screen.music_properties){
            self.screen.last_panel=page.into();
        }
        let panel=if left{&mut self.screen.left}else{&mut self.screen.right};
        if toggle&&panel.page==page{panel.set("")}else{panel.set(page)}
        let other=if left{&self.screen.right.page}else{&self.screen.left.page};
        let selected=if left{&self.screen.left.page}else{&self.screen.right.page};
        if !selected.is_empty(){self.screen.active_panel=selected.clone()}
        else if !other.is_empty(){self.screen.active_panel=other.clone()}
        self.load_panels(entering_captions);self.dirty=true;self.screen.stage_pending=true;
    }
    pub(super) fn toggle_inspector(&mut self){
        let page=&self.screen.active_panel;
        let left=&self.screen.left.page;
        let right=&self.screen.right.page;
        let current=if !left.is_empty()&&(right.is_empty()||page==left){left}
            else if !right.is_empty(){right}
            else if !page.is_empty(){page}
            else if !self.screen.last_panel.is_empty(){&self.screen.last_panel}
            else{"scene"};
        let current=current.to_owned();
        if current=="mix"&&self.screen.music_properties&&right=="mix"{
            self.show_panel("",false);
        }else{
            self.show_panel(&current,true);
        }
        if self.screen.right.page!="mark"{self.screen.tool.clear()}
    }
    fn section(&self,page:&str)->String{
        match page{"video"=>"volumes","presets" if self.locale().wide()=>"presets_en",other=>other}.into()
    }
    pub(super) fn inspect(&self,page:&str,op:&str,val:Value)->(&'static str,Value){
        let(l,i)=self.item();
        let index=match page{"video" if l==0=>i as i32,"zoom" if l==1=>i as i32,"mark" if l==3=>i as i32,"mix" if l==4=>i as i32,"input"=>self.screen.input_page as i32,_=>-1};
        let args=json!({"revision":self.rev(),"section":self.section(page),"index":index,"time":self.time(),"op":op,"value":val});
        (if matches!(page,"zoom"|"motion"){"inspect_camera"}else{"inspect_look"},args)
    }
    fn property_lane(&self)->Option<usize>{
        match self.screen.right.page.as_str(){
            "video"=>Some(0),"zoom"=>Some(1),
            "mix" if self.screen.music_properties=>Some(4),
            _=>None,
        }
    }
    fn reconcile_property_page(&mut self){
        let Some(expected)=self.property_lane()else{return};
        // item() defaults to video zero for transport commands. An inspector
        // instead requires a real target in the current document.
        if self.screen.timeline.selection.last().is_some_and(|&(lane,index)|
            lane==expected&&self.span(lane,index).is_some()){return}
        let s=&mut self.screen;
        let next=match s.last_panel.as_str(){""|"video"|"zoom"=>"scene",id=>id};
        if s.active_panel==s.right.page{s.active_panel=next.into()}
        s.music_properties=false;
        s.right.set(next);
        s.stage_pending=true;
    }
    pub(super) fn load_panel(&mut self){
        self.load_panels(false)
    }
    fn load_panels(&mut self,entering_captions:bool){
        self.reconcile_property_page();
        if matches!(self.screen.left.page.as_str(),"speech"|"caption")||self.screen.right.page=="mix"{
            let mut args=json!({"op":"read"});
            if entering_captions&&!self.screen.progress.is_object(){
                args["checkModel"]=self.screen.generation.into();
            }
            self.submit("speech_options",args,false);
        }
        for left in [true,false]{
            let page=if left{&self.screen.left.page}else{&self.screen.right.page}.clone();
            let (lane,_)=self.item();
            if !left&&(page!="mark"||lane!=3||self.screen.timeline.selection.len()!=1){
                self.screen.style_feedback=None;
            }
            if !left&&page!="cursor"{self.load_cursor_plan(&page)}
            if page.is_empty()||page=="speech"{continue}
            if page=="mark"&&lane!=3||page=="zoom"&&lane!=1{self.screen.right.values=Value::Null;continue}
            let(op,args)=self.inspect(&page,"read",json!(0));
            if let Ok(v)=commands::invoke(&self.host,op,args){
                if left{self.screen.left.values=v["settings"].clone()}else{self.screen.right.assign(v["settings"].clone())}
            }
            if page=="cursor"{self.load_cursor_plan(&page)}
            if page=="input"&&self.screen.input_page>0&&array(&self.screen.right.values["rows"]).is_empty(){
                self.screen.input_page=0;
                let(op,args)=self.inspect("input","read",Value::Null);
                if let Ok(v)=commands::invoke(&self.host,op,args){self.screen.right.assign(v["settings"].clone())}
            }
            if page=="scene"&&self.screen.right.values["Background"]=="gradient"{
                fields::load_gradients(&mut self.images);
            }
            if !left{self.queue_wallpapers()}
        }
        self.scene_target();
    }
    pub(super) fn preview_scalar(&mut self){
        let Some((key,value))=self.screen.drag_value.as_ref()else{return};
        if self.playing()||self.busy||self.screen.shown_value.as_ref()==self.screen.drag_value.as_ref(){return}
        let Some((page,field))=key.split_once(':')else{return};
        if matches!(page,"mix"|"pause"|"speech")||page=="video"&&!field.starts_with("Clip"){return}
        let index=self.item().1 as i32;
        if self.host.preview_scalar(self.rev(),page,index,field,*value,self.time()).is_ok(){
            self.screen.shown_value=self.screen.drag_value.clone();
            self.screen.last_stage=Some(Instant::now())
        }
    }
    pub(super) fn change(&mut self,page:&str,key:&str,mut value:Value){
        if page=="inset"&&matches!(key,"Image"|"Video"){self.pause()}
        if page=="video"&&key.starts_with("Clip"){
            self.pause();
            let Some(&(0,i))=self.screen.timeline.selection.last() else {return};
            let clip=&self.screen.doc["clips"][i];
            let (a,b)=(num(&clip["start"]),num(&clip["end"]));
            // If the preview still shows a different clip, show the chosen
            // layout fully settled rather than the old pose on a cut.
            let time=self.time();
            if time<a||time>=b||key=="ClipMode"&&(time-a<0.4||b-time<0.2){
                self.seek(a+(b-a)*0.55,false);
            }
        }
        if page=="motion"&&value.is_null(){value=json!(0)}
        if matches!(page,"zoom"|"motion")&&value.is_boolean(){value=json!(if flag(&value){1}else{0})}
        if key=="PressDurationMs"{value=json!(num(&value).round()as i64)}
        if key=="LightAngle"&&matches!(page,"scene"|"inset")&&let Some(angle)=value.as_f64(){
            value=json!(angle.round().rem_euclid(360.));
        }
        if page=="scene"&&key=="Background"&&value=="wallpaper"&&self.screen.right.values["Background"]=="image"{return}

        if page=="input"&&key=="ShowAllKeys"{self.screen.input_page=0;}
        if key=="Follow"{value=json!({"checked":flag(&value),"longEdge":self.edge()})}
        let(op,args)=self.inspect(page,key,value);
        self.enqueue(op,args);
    }
    pub(super) fn panel(&mut self,b:&mut Board,left:bool){
        // Marquee and empty-track clicks may finish without an edit request.
        // Leave the dock in place during capture, and check only the active
        // lane here so ordinary draws never scan the layer list.
        if !left&&self.pt.down.is_none()&&self.property_lane().is_some_and(|expected|
            self.screen.timeline.selection.last().is_none_or(|&(lane,_)|lane!=expected)){
            self.load_panel();
        }
        let d=if left{&self.screen.left}else{&self.screen.right};
        let r=d.area;
        if r.2<3.{return}
        let closing=d.page.is_empty();
        if closing&&d.last.is_empty(){return}
        let count=b.hits.len();
        // Fade the complete inspector, including its surface. Changing just
        // the page within an open dock has a separate content-only fade.
        let shell=b.k.opacity_layer(r,d.opacity);
        let chrome=if shell.is_some(){1.}else{d.opacity};
        b.k.surface(r,if left{14.}else{20.},Some(b.t.panel),None,chrome);
        b.opacity=chrome;
        let page=if closing{d.last.as_str()}else{d.page.as_str()};
        // Keep text layout stable across the narrow portion of the reveal.
        b.k.clip(r);
        let width=if d.amount<0.999{(r.2/d.amount.max(0.01)).min(d.width).max(r.2)}else{r.2};
        let box_left=if left{r.0}else{r.right()-width};
        let scale=(width/268.).min(1.);
        // Scale the panel as one visual. Map every hit box back to window DIPs,
        // intersecting it with the portion actually visible during a reveal.
        let visible=r;
        if scale<1.{
            unsafe{b.k.rt.SetTransform(&windows_numerics::Matrix3x2{
                M11:scale,M22:scale,M31:box_left*(1.-scale),M32:r.1*(1.-scale),..Default::default()
            })}
        }
        let r=R(box_left,r.1,width/scale,r.3/scale);
        let music=page=="mix"&&self.screen.music_properties&&self.item().0==4&&d.values["music"].get(self.item().1).is_some();
        let title=match page{
            "scene"=>"画布与背景|Canvas","input"=>"快捷键显示|Shortcut display",
            "mark"=>"标注|Annotations","speech"=>"智能口播剪辑|Smart speech cut",
            "inset"=>"摄像头|Webcam","motion"=>"设置|Settings","video"=>"视频片段|Video clip",
            "mix" if music=>"配乐片段|Music clip",
            _=>PAGES.iter().find(|item|item.0==page).map_or("",|it|it.2)
        };
        b.txt(R(r.0+17.,r.1,r.2-60.,44.),title,15.,true,0,b.t.text);
        let close=if music{"music_close".into()}else{format!("panel_close:{page}")};
        b.button(R(r.right()-37.,r.1+7.,30.,30.),&close,if left{"\u{e8bb}"}else{"\u{e89f}"},0,"收起面板|Collapse panel",Value::Null);
        b.divider(r.0+15.,r.1+43.,(r.2-30.).max(0.));
        let clip=R(r.0+3.,r.1+44.,r.2-6.,(r.3-50.).max(2.));
        b.clip=Some(clip);b.k.clip(clip);
        let alpha=chrome*if !d.new_content||!self.effects{1.}else{colors::fade(d.elapsed)};
        let body=b.k.opacity_layer(clip,alpha);
        b.opacity=if body.is_some(){1.}else{alpha};
        let s=&d.values;
        let mut input_heading=None;
        let mut f=Fields{b,ui:self,page,x:r.0+15.,w:r.2-30.,y:clip.1+10.-d.y,s};
        let(lane,i)=self.item();
        match page{
            "scene"=>{
                f.scene_background();
                f.heading("构图|Framing");
                f.number("留白|Padding","Padding",s,0.,0.28,0.005);
                f.number("圆角|Radius","Radius",s,0.,108.,1.);
                f.border();f.shadow(false);
            }
            "video"=>{
                let v=&self.screen.doc["clips"][i];
                f.source_details(strv(&self.screen.doc["fileName"]),strv(&s["source"]),
                    num(&v["inPoint"]),num(&v["outPoint"]));
                f.clip_layout();
                f.action("panel:speech","口播剪辑|Edit speech",1);
                f.number("播放速度|Speed","Speed",v,0.25,20.,0.05);
                for (row,speeds) in CLIP_SPEEDS.iter().enumerate(){
                    let w=(f.w+4.)/speeds.len() as f32;
                    for (col,&speed) in speeds.iter().enumerate(){
                        let tile=R(f.x+col as f32*w,f.y,w-4.,27.);
                        f.b.button(tile,&format!("rate:{row}:{col}"),&format!("{speed}×"),if (num(&v["speed"])-speed).abs()<0.0001{2}else{1},"",json!(speed))
                    }
                    f.y+=31.;
                }
                f.audio();
                f.action("split","在播放头处分割|Split at playhead",1);
                f.note("拖动两端裁剪，删除后自动衔接。|Drag edges to trim. Deleting closes the gap.");
            }
            "motion"=>f.motion(),
            "zoom"=>{
                if lane==1&&s["start"].is_number(){f.lens(i)}
                f.action("add_zoom","＋ 添加镜头|＋ Add zoom",2);
                f.action("suggest","自动运镜|Auto camera",1);f.action("panel:motion","运动设置|Motion settings",1)
            }
            "mark"=>f.annotation_panel(lane==3&&s["Kind"].is_string()),
            "cursor"=>f.cursor(clip),
            "input"=>input_heading=Some(f.input(clip,d.y)),
            "inset"=>f.inset(),
            "mix"=>f.mix(music,lane,i,clip),
            "caption"|"speech"=>f.speech(page=="caption"),
            _=>{}
        }
        let total=f.y-clip.1+d.y+12.;
        drop(body);
        b.opacity=chrome;
        b.k.pop();b.clip=None;b.scroll_bar(clip,total,d.y,if left{"scroll:left"}else{"scroll:right"});b.k.pop();b.opacity=1.;
        if scale<1.{unsafe{b.k.rt.SetTransform(&windows_numerics::Matrix3x2::identity())}}
        if closing{b.hits.truncate(count);}
        else {
            for h in &mut b.hits[count..]{
                let a=h.r;
                h.r=R(r.0+(a.0-r.0)*scale,r.1+(a.1-r.1)*scale,a.2*scale,a.3*scale).intersect(visible);
            }
            let mut n=0;
            b.hits.retain(|h|{n+=1;n<=count||h.r.2>0.&&h.r.3>0.});
        }
        if let Some(top)=input_heading{self.screen.input_heading=top}
        let panel=if left{&mut self.screen.left}else{&mut self.screen.right};
        panel.max=(total-clip.3).max(0.);panel.y=panel.y.min(panel.max);
    }
}

