use super::*;
mod arrival;
mod marks;
mod rail_dot;
pub(super) use rail_dot::RailDot;
pub(super) use marks::MarksMotion;
pub(super) use arrival::Arrival;
pub(super) const PAGES:[(&str,&str,&str);12]=[
    ("caption","railCaptions","字幕|Captions"),("speech","railMic","口播|Speech"),
    ("scene","railCanvas","画布|Canvas"),("cursor","railPointer","光标|Cursor"),
    ("input","railKeys","按键|Keys"),("mark","railMarkup","标注|Markup"),
    ("inset","railCamera","摄像头|Camera"),("mix","railAudio","音频|Audio"),
    ("motion","railGear","设置|Settings"),("zoom","","镜头|Zoom"),
    ("video","","视频|Video"),("presets","","预设|Presets")
];
pub(super) fn dock_width(w:f32)->f32{
    if w<=940.{268.}else if w<=1200.{288.}else{(w*0.23).clamp(306.,418.)}
}
pub(super) fn dock_limit(w:f32)->f32{
    (w-524.).clamp(268.,600.)
}
// Reserve 258 DIP for the stage even with two open inspectors.
pub(super) fn dock_sizes(w:f32,dl:&Dock,dr:&Dock)->(f32,f32){
    // The workspace leaves 12 DIP at each edge. Each open dock has a
    // 60 DIP rail, a 10 DIP gap and a 12 DIP separator next to the stage.
    let available=w-188.;
    let room=(available-(available-536.).clamp(258.,350.)).max(2.);
    let limit=dock_limit(w);
    let mut left=dl.width.min(limit).min(room)*dl.amount;
    let mut right=dr.width.min(limit).min(room)*dr.amount;
    if left+right>room {
        left=left.min((room-right).max(room*0.5));
        right=room-left;
    }
    (left,right)
}
#[derive(Clone,Copy)]
struct RailLayout{columns:usize,inset:f32,gap:f32,step:f32,height:f32}
const MARK_TOOLS:[usize;8]=[1,2,3,4,0,6,7,8];
fn rail_pages(left:bool)->&'static [(&'static str,&'static str,&'static str)]{
    if left{&PAGES[..2]}else{&PAGES[2..9]}
}
pub(super) fn rail_columns(left:bool,h:f32)->usize{
    if h < (if left{370.}else{256.}){2}else{1}
}
fn rail_layout(left:bool,h:f32)->RailLayout{
    let columns=rail_columns(left,h);
    let pages=rail_pages(left).len();
    // Use the expanded layout in both states, keeping the toggle under the pointer.
    let rows=if left{pages+1+MARK_TOOLS.len()/columns}else{pages.div_ceil(columns)} as f32;
    let inset=if columns==2{2.}else{5.};
    let gap=if left||columns==1{8.}else{0.};
    let step=((h-inset*2.-gap).max(0.)/rows).min(if columns==2{34.}else{42.});
    RailLayout{columns,inset,gap,step,height:step*rows+2.*inset+gap}
}
pub(super) fn monitor_db(playing:bool,volume:f32,peak:f32)->Option<f32>{
    (playing&&volume>0.001&&peak.is_finite()&&peak>0.).then(||(20.*peak.log10()).clamp(-25.,0.))
}
pub(super) const PRESET_RIGHT:f32=121.;
fn header(w:f32)->(bool,bool){
    let host=w-24.;
    (host>=1010.,host>=980.)
}
fn centered_title(width:f32,left:f32,right:f32)->Option<R>{
    let side=left.max(width-right)+12.5;
    let room=width-2.*side;
    (room>=132.).then_some(R(side,54.,room,28.))
}
// The compositor covers all workspace visuals, including independent overlays.
pub(super) fn fade_workspace(b:&mut Board,start:&mut Option<Instant>,now:Instant,effects:bool)->Option<crate::view::Entrance>{
    let duration=Duration::from_millis(140);
    let at=start.get_or_insert(now);
    if !effects{
        // Enabling animations later must not replay this document's entrance.
        *at=now.checked_sub(duration).unwrap_or(now);
        return None
    }
    let elapsed=now.saturating_duration_since(*at);
    if elapsed<duration{
        b.more=true;
        Some(crate::view::Entrance{background:b.t.base,opacity:1.-colors::fade(elapsed.as_secs_f32())})
    }else{None}
}
#[cfg(test)]
mod layout_tests {
    use super::*;
    #[test]fn monitor_db_treats_zero_and_nonfinite_levels_as_silence(){
        for p in [0.,-1.,f32::INFINITY,f32::NAN]{assert_eq!(monitor_db(true,1.,p),None)}
        assert_eq!(monitor_db(false,1.,1.),None);
        assert_eq!(monitor_db(true,0.,1.),None);
        assert_eq!(monitor_db(true,1.,0.01),Some(-25.));
        for db in [-12.,-6.,0.]{
            let peak=10.0_f32.powf(db/20.);
            assert!((monitor_db(true,1.,peak).unwrap()-db).abs()<1e-4)
        }
    }
    #[test]fn header_uses_host_width_and_true_center(){
        assert_eq!(header(1003.),(false,false));
        assert_eq!(header(1004.),(false,true));
        assert_eq!(header(1033.),(false,true));
        assert_eq!(header(1034.),(true,true));
        assert!(centered_title(957.,400.1,600.).is_none());
        let title=centered_title(957.,354.,557.).unwrap();
        assert_eq!((title.x(),title.2),(478.5,132.));
    }
    #[test]fn short_rail_has_two_columns_and_no_hidden_rows(){
        for h in [189.,205.,255.9,256.,369.9,370.,400.,900.]{
            let r=rail_layout(false,h);
            assert_eq!(r.columns,if h<256.{2}else{1});
            assert!(r.height<=h+1e-4&&(29.0..=42.0).contains(&r.step));
            assert_eq!(r.gap==0.,h<256.);
            let rows=if r.columns==2{4.}else{7.};
            assert_eq!(r.height,rows*r.step+2.*r.inset+r.gap);
            let l=rail_layout(true,h);
            assert_eq!(l.columns,if h<370.{2}else{1});
            assert!(l.height<=h+1e-4&&(25.0..=42.0).contains(&l.step));
            assert_eq!(l.height,(3+MARK_TOOLS.len()/l.columns) as f32*l.step+2.*l.inset+l.gap);
        }
    }
    #[test]fn same_page_refresh_and_close_reversal_retain_scroll(){
        let mut dock=Dock{width:288.,..Default::default()};
        dock.set("cursor");dock.advance(1.);dock.y=89.;
        dock.set("cursor");assert_eq!((dock.y,dock.opacity),(89.,1.));
        dock.set("");dock.advance(0.04);let partial=dock.amount;
        dock.set("cursor");assert_eq!((dock.y,dock.amount),(89.,partial));
        let opacity=dock.opacity;
        dock.set("motion");assert_eq!((dock.y,dock.opacity),(0.,opacity));
        dock.advance(0.09);assert!((dock.opacity-(opacity+1.)*0.5).abs()<0.0001);
    }
}
impl Ui{
    pub(super) fn timeline_space(&self)->f32{(self.h-53.).max(1.)}
    fn fit_timeline_height(&self,height:f32)->f32{
        let minimum=self.screen.timeline.minimum_height(&self.prefs);
        height.clamp(minimum,(self.timeline_space()-265.).max(minimum))
    }
    pub(super) fn resize_timeline(&mut self,height:f32){
        self.screen.divider=self.fit_timeline_height(height)/self.timeline_space();
    }
    pub(super) fn restore_sizes(&mut self){
        let width=dock_width(self.w-24.);
        for (d,key) in [(&mut self.screen.left,"left_div"),(&mut self.screen.right,"right_div")]{
            d.width=self.prefs[key].as_f64().map_or(width,|n|(n as f32).clamp(268.,600.));
        }
        // The original splitter saves the chosen height in DIPs. Older
        // native profiles only stored a ratio, used until the next drag.
        self.screen.divider=match self.prefs["timeline_height"].as_f64(){
            Some(h) if (1.0..=65536.).contains(&h)=>h as f32/self.timeline_space(),
            _=>self.prefs["timeline_div"].as_f64().map_or(0.257,|n|(n as f32).clamp(0.13,0.65)),
        };
    }
    pub(super) fn editor(&mut self,b:&mut Board,has_video:bool)->R{
        if has_video||self.screen.status.error.is_some()||self.playing()||self.screen.recording_arrival.is_some(){
            self.screen.opening_preview=None;
        }
        // Render the existing inspectors in their normal slots. The floating
        // preset list must not resize the stage or discard a scrolled panel.
        let open=self.screen.right.page=="presets";
        let mut floating=self.screen.right.presets.take();
        if open&&let Some(p)=&mut floating{std::mem::swap(&mut self.screen.right,&mut p.dock)}
        let stage=self.editor_content(b,has_video,open);
        if let Some(mut p)=floating{
            let keep=self.draw_presets(b,&mut p.dock,open);
            if open{std::mem::swap(&mut self.screen.right,&mut p.dock)}
            if keep{self.screen.right.presets=Some(p)}
        }
        stage
    }
    fn editor_content(&mut self,b:&mut Board,has_video:bool,presets:bool)->R{
        let w=self.w;let h=self.h;
        let doc=&self.screen.doc;
        self.brand(b,R(8.,8.,24.,24.));
        self.toolbar(b,presets);
        let top=106.;
        let th=self.fit_timeline_height(self.timeline_space()*self.screen.divider);
        let bottom=h-th-23.;let height=bottom-top;
        for d in [&mut self.screen.left,&mut self.screen.right]{
            // A page can also be changed while another control is animating.
            // Do not charge time from before the click to the new transition.
            let dt=if d.elapsed==0.&&b.dt<1.{b.dt.min(1./90.)}else{b.dt};
            b.more|=d.advance(dt)
        }
        let dl=&self.screen.left;let dr=&self.screen.right;
        let (left,right)=dock_sizes(w,dl,dr);
        let a=R(82.,top,left,height);
        let z=R(w-12.-right,top,right,height);
        let rail_x=z.0-60.-10.*dr.amount;
        let left_edge=84.+left+10.*dl.amount;
        let preview=R(left_edge,top,(rail_x-12.-left_edge).max(90.),height);
        let stage=R(preview.0+11.,preview.1+10.,preview.2-22.,(preview.3-20.).max(10.)).fit_device((num(&doc["aspect"])as f32).clamp(0.05,20.),self.dpi);
        if self.screen.scene!=stage{
            self.screen.scene=stage;
            if !self.playing(){self.screen.stage_pending=true}
        }
        if has_video{
            b.k.preview_cutout(stage,b.t.base);
        }else{
            b.k.rect(stage,b.t.panel,1.,8.);
            if let Some(start)=self.screen.opening_preview.filter(|_|stage.2>=112.&&stage.3>=104.){
                let elapsed=start.elapsed().as_secs_f32();
                let alpha=b.opacity;
                if self.effects{b.opacity*=curve(((elapsed-0.12)/0.14).clamp(0.,1.))}
                if b.opacity>0.{
                    loader::tile(b,R(stage.x()-23.,stage.y()-39.,46.,46.),elapsed,self.effects);
                    b.txt(R(stage.0,stage.y()+17.,stage.2,22.),"正在准备画面…|Preparing preview…",13.,false,1,b.t.muted);
                }
                b.more|=self.effects;
                b.opacity=alpha;
            }else if self.screen.status.error.is_none()&&self.screen.recording_arrival.is_none(){
                b.txt(stage,"正在准备画面…|Preparing preview…",13.,false,1,b.t.muted)
            }
        }
        b.hit(stage,"stage","",Value::Null);
        b.name("stage","预览区域|Preview area",access::Kind::Surface);
        if self.screen.status.error.is_some(){b.btn(stage.center(117.,30.),"retry","重试预览|Retry preview",2)}
        self.screen.left.area=a;self.screen.right.area=z;
        if left>3.{self.panel(b,true)}
        if right>3.{self.panel(b,false)}
        // Anchor each drag to the actual extent at mouse-down. Stored
        // preferences can be far outside the available workspace.
        for (id,x,width,enabled)in [
            ("left_div",preview.0-12.,left,!self.screen.left.page.is_empty()),
            ("right_div",preview.right(),right,!self.screen.right.page.is_empty())
        ]{
            if width>=268.&&enabled{
                let split=R(x,top,12.,height);
                if id=="left_div"{
                    let (over,press,_)=b.anim(id,None);
                    let amount=over.max(press);
                    b.k.rect(split.center(3.+amount,34.+7.*amount),blend_rgb(b.t.track,b.t.blue,amount),1.,2.);
                }
                b.hit(split,id,"",json!(width));
            }
        }
        self.rail(b,true,top,height,12.);self.rail(b,false,top,height,rail_x);
        let gutter=R(12.,bottom,w-24.,12.);
        let (over,press,_)=b.anim("timeline_div",None);
        let amount=over.max(press);
        // Keep one hairline across the workspace, with a break for the resize grip.
        for x in [0.,gutter.x()+28.] {
            b.k.rect(R(x,gutter.y()-0.5,gutter.x()-28.,1.),b.t.edge,0.6,0.);
        }
        b.k.rect(gutter.center(34.+7.*amount,3.+amount),blend_rgb(b.t.track,b.t.blue,amount),1.,2.);
        b.hit(gutter,"timeline_div","",json!(th));
        self.timeline(b,R(12.,bottom+12.,w-24.,th));
        self.screen.entrance=fade_workspace(b,&mut self.screen.shell_entered,Instant::now(),self.effects&&self.screen.recording_arrival.is_none());
        stage
    }
    pub(super) fn toolbar(&self,b:&mut Board,presets:bool){
        let w=self.w;
        let doc=&self.screen.doc;
        b.k.rect(R(0.,93.,w,1.),b.t.edge,0.6,0.);
        let (labels,save_as)=header(w);
        let (ink,color,opacity)=(b.k,b.t.edge,b.opacity);
        let separator=|x:f32|ink.rect(R(x+7.,58.,1.,20.),color,opacity,0.);
        let mut x=21.;
        let back=if labels{if b.lang.wide(){138.}else{118.}}else{31.};
        b.button(R(x,52.5,back,31.),"home",if labels{"\u{e72b}返回重新录制|Back to capture"}else{"\u{e72b}"},0,"返回录制|Back",Value::Null);
        x+=back;
        b.button(R(x,52.5,31.,31.),"open","\u{e8b7}",0,&self.shortcut_tip("打开|Open","open"),Value::Null);
        x+=31.;separator(x);x+=15.;
        for (id,label,tip,enabled) in [
            ("undo","\u{e7a7}","撤销|Undo",flag(&doc["canUndo"])),
            ("redo","\u{e7a6}","重做|Redo",flag(&doc["canRedo"]))
        ]{
            b.button(R(x,52.5,31.,31.),if enabled{id}else{""},label,0,&self.shortcut_tip(tip,id),Value::Null);x+=31.;
        }
        separator(x);x+=15.;
        let ratio=num(&doc["sceneAspect"]);
        let name=if ratio==0.{self.text("原始|Original")}else{
            mio_core::preferences::RATIOS.iter().find(|(_,v)|(*v-ratio).abs()<1e-6).map_or(self.text("画幅|Aspect"),|x|x.0)
        };
        let aspect_width=if b.lang.wide(){105.}else{85.};
        b.button(R(x,54.,aspect_width,28.),"aspect",&format!("\u{e91b}{name} \u{e70d}"),0,"画幅|Aspect",Value::Null);
        x+=aspect_width;separator(x);x+=15.;
        let crop=if labels{if b.lang.wide(){122.}else{96.}}else{31.};
        b.button(R(x,52.5,crop,31.),"crop",if labels{"\u{e7a8}裁剪画面|Crop source"}else{"\u{e7a8}"},0,"裁剪画面|Crop source",Value::Null);
        x+=crop;
        let export=w-22.-92.;
        let preset_width=if b.lang.wide(){104.}else{88.};
        let preset=w-PRESET_RIGHT-preset_width;
        let save=preset-21.-if save_as{62.}else{31.};
        let save_tip=self.shortcut_tip("另存为|Save as","save_as");
        if let Some(room)=centered_title(w,x,save){
            let name=format!("{}{}",self.screen.project_name,if doc["dirty"]==true{"  •"}else{""});
            let width=(b.k.text_width(&name,13.,true)+102.).min(room.2);
            b.button(room.center(width,28.),"project_name",&name,0,&save_tip,Value::Null);
        }
        b.button(R(save,52.5,31.,31.),"save","\u{e74e}",0,&self.shortcut_tip("保存|Save","save"),Value::Null);
        if save_as{b.button(R(save+31.,52.5,31.,31.),"save_as","\u{e792}",0,&save_tip,Value::Null)}
        separator(preset-21.);
        b.button(R(preset,54.,preset_width,28.),"panel:presets","\u{e735}预设|Presets",0,"预设|Presets",Value::Null);
        let glow=b.anim("preset_indicator",Some(presets)).2;
        if glow>0.{b.k.circle(preset+1.,68.,2.1,b.t.blue,b.opacity*glow)}
        b.button(R(export,52.,92.,32.),"export","\u{e898}导出|Export",2,&self.shortcut_tip("导出|Export","export"),Value::Null);
    }
    fn rail_button(b:&mut Board,r:R,id:&str,active:bool,tip:&str)->(f32,u32){
        b.hit(r,id,tip,Value::Null);
        b.name(id,tip,access::Kind::Button);
        let (over,press,on)=b.anim(id,Some(active));
        let hover=if b.focus==id{over.max(0.85)}else{over};
        if hover>0.||press>0.{
            let alpha=(b.t.hover>>24) as f32 / 255.;
            b.k.button_fill(r,b.t.hover&0xffffff,b.opacity*(alpha*hover+0.055*press));
        }
        let fg=blend_rgb(blend_rgb(b.t.text,b.t.muted,0.2*(1.-over)),b.t.blue,on);
        (b.icon_scale(id),fg)
    }
    fn rail(&mut self,b:&mut Board,left:bool,top:f32,h:f32,x:f32){
        let pages=rail_pages(left);
        let RailLayout{columns,step:lh,height,inset,gap}=rail_layout(left,h);
        let area=R(x,top,60.,height);
        let split=if left{pages.len()}else{pages.len()-1};
        let divider=top+inset+split as f32*lh;
        if gap>0.{b.divider(area.x()-13.,divider+gap*0.5,26.)}
        let page_columns=if left{1}else{columns};
        let width=(area.2-2.*inset)/page_columns as f32;
        let mut selected=None;
        for (i,&(key,icon,title)) in pages.iter().enumerate(){
            let offset=if i>=split{gap}else{0.};
            let x=if page_columns==2&&i+1==pages.len(){area.x()-width*0.5}else{area.0+inset+(i%page_columns) as f32*width};
            let cell=R(x,area.1+inset+(i/page_columns) as f32*lh+offset,width,lh);
            let r=cell.center((width-2.).min(lh-4.),lh-4.);
            let active=self.screen.left.page==key||self.screen.right.page==key;
            if active{selected=Some(rail_dot::anchor(area,r,page_columns))}
            let id=format!("panel:{key}");
            let (scale,fg)=Self::rail_button(b,r,&id,active,title);
            b.k.icon_scaled(icon,r,if page_columns==2{20.}else{22.},scale,fg,b.opacity);
        }
        if !left{
            self.screen.rail_dots[1].paint(b,area,selected);
            return
        }
        let open=self.screen.marks_open;
        let tip=if open{"收起标注工具|Hide annotation tools"}else{"展开标注工具|Show annotation tools"};
        let toggle=R(area.x()-23.,divider+gap+2.,46.,lh-4.);
        let (scale,fg)=Self::rail_button(b,toggle,"rail_marks",open,tip);
        b.k.icon_scaled("railMarks",toggle,21.,scale,fg,b.opacity);
        let reveal=b.phase("rail_marks").2;
        let (sin,cos)=(reveal*std::f32::consts::FRAC_PI_2).sin_cos();
        let (cx,cy)=(toggle.x()+16.,toggle.y());
        for side in [-1.,1.]{
            b.k.line(cx-1.25*cos+side*2.5*sin,cy-1.25*sin-side*2.5*cos,
                cx+1.25*cos,cy+1.25*sin,1.3,b.t.muted,b.opacity);
        }
        b.more|=self.screen.marks_motion.advance(open,b.dt);
        let opacity=b.opacity;
        let tools_top=divider+gap+lh;
        let width=(area.2-2.*inset)/columns as f32;
        for (i,index) in MARK_TOOLS.into_iter().enumerate(){
            let Some(pose)=self.screen.marks_motion.pose(i)else{break};
            let hits=b.hits.len();
            b.opacity=opacity*pose.alpha;
            let (icon,label)=panel::TOOLS[index];
            let id=format!("rail_tool:{icon}");
            let hint=self.shortcut_tip(label,&format!("tool:{icon}"));
            let cell=R(x+inset+(i%columns) as f32*width,tools_top+(i/columns) as f32*lh,width,lh);
            let r=cell.center((width-2.).min(lh-4.),lh-4.);
            let active=self.screen.tool==icon;
            if open&&active&&pose.alpha>=0.15{
                selected=Some(rail_dot::anchor(area,R(r.0,r.1+pose.dy,r.2,r.3),columns));
            }
            let (scale,fg)=Self::rail_button(b,r,&id,active,&hint);
            // Translate after pixel snapping, without moving the button's hit area.
            let _shift=(pose.dy!=0.).then(||{
                let transform=macstyle_ui_native::popup::transform([0.,0.],1.,0.,pose.dy);
                b.k.popup_layer(r,transform,1.)
            });
            b.k.icon_scaled(icon,r,if columns==2{18.}else{20.},scale*pose.scale,fg,b.opacity);
            b.name(&id,label,access::Kind::Button);
            if !open||pose.alpha<0.15{b.hits.truncate(hits)}
        }
        b.opacity=opacity;
        self.screen.rail_dots[0].paint(b,area,selected);
    }
    // Authored events and generated cuts can begin between source frames.
    // Snapping backward leaves the selected lens outside its half-open span.
    pub(super) fn seek_event(&mut self,time:f64){
        self.screen.clock=time.clamp(0.,self.duration());
        self.screen.stage=Value::Null;
        self.transport("seek",false);
        self.follow_clock();
    }
    pub(super) fn refresh_stage(&mut self){
        self.screen.stage_pending=false;
        let(lane,_)=self.item();
        let at=self.time().min((self.duration()-0.0001).max(0.));
        let active=array(&self.screen.doc["layers"]).iter().any(|l|l["kind"]=="mark"&&num(&l["start"])<=at&&num(&l["end"])>at);
        if !matches!(lane,1|3)&&!active&&!matches!(self.screen.right.page.as_str(),"motion"|"zoom"){
            if !self.screen.stage.is_null(){
                let _=commands::invoke(&self.host,"stage_view",json!({"view":self.view(),"clear":true}));
            }
            self.screen.stage=Value::Null;return
        }
        let mut view=self.view();
        if !matches!(lane,1|3){view["lane"]=json!(0)}
        if let Ok(v)=commands::invoke(&self.host,"stage_view",json!({"view":view,"clear":false})){self.screen.stage=v;}
    }
}

