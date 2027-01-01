use super::*;

fn description(mode:i64)->&'static str {
    match mode {
        3=>"快速变焦，接近目标时平稳减速。|Zoom quickly and settle gently.",
        2=>"快速跟随光标，适合连续操作。|Follow fast pointer movements closely.",
        1=>"此工程保留旧版平滑曲线。|This project retains the earlier Smooth curve.",
        _=>"保持构图稳定，平缓推近和拉远。|Hold the frame steady between gentle zooms.",
    }
}
impl Fields<'_,'_>{
    fn current(&self,key:&str)->f64{
        self.ui.screen.displayed_edit().filter(|(id,_)|id.strip_prefix("motion:")==Some(key))
            .map_or_else(||num(prop(self.s,key)),|(_,v)|*v)
    }
    fn tip_for(&mut self,id:&str,tip:&str){
        if let Some(h)=self.b.hits.last_mut().filter(|h|h.id==id){h.tip=self.ui.text(tip).into()}
    }
    fn settings_title(&mut self,label:&str){
        let r=self.line(22.);
        self.b.txt(r,label,13.,true,0,self.b.t.text);
        self.y+=3.;
    }
    fn super_resolution(&mut self) {
        let s = self.s;
        let video = flag(&s["VideoSR"]);
        let cursor = flag(&s["CursorSR"]);
        let automatic = flag(&s["PreferRTX"]);
        let video_tip = "放大时增强暂停预览与导出。播放和拖动时使用原画面。|Enhance zooms when paused or exporting. Playback and scrubbing use the original frames.";
        let cursor_tip = "仅增强「真实光标」中的录制原图。|Enhance recorded icons only when Real cursor is enabled.";
        self.separator();
        self.settings_title("AI 超分辨率|AI super resolution");
        self.toggle("画面超分辨率|Video super resolution", "VideoSR", s);
        self.tip_for("prop:motion:VideoSR", video_tip);
        self.toggle("光标超分辨率|Cursor super resolution", "CursorSR", s);
        self.tip_for("prop:motion:CursorSR", cursor_tip);
        if !video && !cursor {
            self.note("首次启用时按需下载模型。|The model downloads on first use.");
            return;
        }
        if video {
            self.y += 4.;
            let segment = self.segments(28., 2);
            for (i, label, tip) in [
                (0, "自动|Auto", "优先使用 RTX，无法使用时切换到通用 AI。|Use RTX when available, otherwise use the general AI model."),
                (1, "通用 AI|General AI", "使用通用 AI 增强画面。|Use the general AI model for video."),
            ] {
                let rtx = i == 0;
                self.b.button(segment(i), &format!("option:motion:PreferRTX:{}", u8::from(rtx)),
                    label, if rtx == automatic { 2 } else { 0 }, tip, json!(rtx));
            }
            self.note(video_tip);
        }
        if cursor {
            self.note(cursor_tip);
        }
        let row = self.line(26.);
        match crate::sr::status() {
            "failed" => {
                self.b.txt(R(row.0, row.1, row.2 - 89., row.3), "模型不可用|Model unavailable", 12., false, 0, self.b.t.muted);
                self.b.btn(R(row.right() - 84., row.1, 84., row.3), "sr_retry", "重试|Retry", 1);
            }
            "ready" => {
                let status = match (video, automatic, crate::sr::engine()) {
                    (true, _, "unavailable") => "显存不足或设备不兼容，使用原画面|GPU or memory unavailable. Using original video.",
                    (true, true, "rtx") => "上次画面增强 · RTX|Last video enhancement · RTX",
                    (true, _, "generic") => "上次画面增强 · 通用 AI|Last video enhancement · General AI",
                    (true, true, "fallback") => "RTX 不可用，已切换到通用 AI|RTX unavailable. Using general AI.",
                    _ => "模型已就绪|Model ready",
                };
                self.b.sub(row, status);
            }
            _ => self.b.sub(row, "正在加载模型…|Loading model…"),
        }
    }
    fn setting_menu(&mut self,label:&str,id:&str,value:&str){
        let row=self.line(28.);
        self.b.label(R(row.0,row.1,row.2-117.,row.3),label);
        self.b.button(R(row.right()-114.,row.1,114.,row.3),id,&format!("{value}   ⌄"),1,label,Value::Null);
    }
    fn monitor_volume(&mut self){
        let title=self.line(22.);
        let row=self.line(32.);
        let track=R((title.right()-136.).round(),(title.y()-2.).round(),65.,4.);
        let readout=R(title.right()-65.,title.1,65.,title.3);
        let label=R(title.0,title.1,track.0-title.0-5.,title.3);
        let name="监听音量|Monitor volume";
        let width=self.b.k.text_width(self.ui.text(name),13.,false);
        self.b.txt(label,name,(13.*label.2/width.max(1.)).clamp(10.,13.),false,0,self.b.t.text);
        self.b.k.rect(track,self.b.t.track,self.b.opacity,2.);
        let screen=&self.ui.screen;
        if let Some(db)=screen.peak_db{self.b.k.monitor_fill(track,db)}
        let ink=if let Some(message)=screen.status.audio_error.as_deref().filter(|s|!s.is_empty()){
            self.b.hit(readout,"monitor_error",message,Value::Null);
            self.b.name("monitor_error",message,access::Kind::Status);
            self.b.t.red
        }else{self.b.t.muted};
        let db=format!("{:.1}",screen.peak_db.unwrap_or(-25.)).replace('-', "−");
        self.b.txt(readout,&format!("{} dBFS",db.trim_end_matches(".0")),11.,false,2,ink);

        let volume=screen.volume;
        let mute=R(row.0,row.y()-14.,28.,28.);
        // Use the existing monitor button glyph mapping for all three levels.
        let glyph=if volume<=0.001{"×"}else if volume<0.5{"◖)"}else{""};
        let tip=if volume<=0.001{"恢复监听|Restore"}else{"预览静音|Mute preview"};
        self.b.button(mute,"mute_monitor",glyph,0,tip,Value::Null);
        self.b.slider(R(row.0+32.,row.1,row.2-76.,row.3),"slide:monitor",volume as f64,0.,1.,0.01);
        self.tip_for("slide:monitor","预览音量，不影响导出|Monitor volume, does not affect export");
        self.b.rolling_text("roll:monitor",R(row.right()-42.,row.1,42.,row.3),&format!("{:.0}%",volume*100.),volume as f64,12.,false,2,self.b.t.muted);
    }
    fn workspace_preferences(&mut self){
        self.super_resolution();
        self.separator();
        self.settings_title("预览设置|Preview");
        let resolution=match self.ui.screen.quality["divisor"].as_u64().unwrap_or(1){
            0=>format!("{} px",self.ui.edge()),
            1=>self.ui.text("全分辨率|Full").to_owned(),
            n=>format!("1/{n}"),
        };
        self.setting_menu("预览分辨率|Preview resolution","quality",&resolution);
        self.setting_menu("预览帧率|Preview frame rate","fps",&format!("{} fps",self.ui.screen.quality["fps"]));
        self.monitor_volume();
        let blur=self.line(28.);
        self.b.toggle(blur,"still_blur","静帧模糊|Blur when paused",flag(&self.ui.screen.quality["stillBlur"]));
        let safe=self.line(28.);
        self.b.toggle(safe,"safe_guides","预览安全区|Show safe area",flag(&self.ui.prefs["safe_guides"]));
        self.tip_for("safe_guides","暂停时在设置与镜头面板显示辅助线|Guides appear while paused in Settings and Zoom.");
        self.separator();
        self.settings_title("通用设置|General");
        let theme=if self.ui.prefs["theme"]=="system"{"跟随系统|System"}else if self.ui.light(){"浅色|Light"}else{"深色|Dark"};
        let scale=format!("{:.0}%",self.ui.scale()*100.);
        self.setting_menu("主题|Theme","theme",self.ui.text(theme));
        self.setting_menu("界面缩放|Interface scale","scale",&scale);
        let row=self.line(28.);
        self.b.label(R(row.0,row.1,row.2-117.,row.3),"语言|Language");
        self.ui.language_selector(self.b,R(row.right()-114.,row.1,114.,row.3));
        self.y+=4.;
        self.action("keys_dialog","\u{e765}编辑快捷键|Editor shortcuts",1);
        let version=self.line(22.);
        self.ui.workspace_version(self.b,version);
    }
    pub(in crate::ui) fn motion(&mut self){
        let s=self.s;
        let preset=num(&s["motion"]) as i64;
        self.settings_title("全局运动预设|Motion preset");
        let group=self.line(48.);
        let cell=(group.2+4.)/3.;
        for (i,(value,label,icon))in [(3,"快速|Fast","fast"),(0,"平滑|Smooth","smooth"),(2,"灵敏|Responsive","responsive")].into_iter().enumerate(){
            let r=R(group.0+cell*i as f32,group.1,cell-4.,group.3);
            let selected=preset==value;
            let id=format!("option:motion:motion:{value}");
            self.b.button(r,&id,"",if selected{2}else{1},label,json!(value));
            let color=blend_rgb(self.b.t.text,self.b.t.on_accent,self.b.phase(&id).2);
            let scale=self.b.icon_scale(&id);
            self.b.k.icon_scaled(icon,R(r.0,r.1+6.,r.2,19.),16.,scale,color,self.b.opacity);
            self.b.txt(R(r.0,r.1+25.,r.2,19.),label,12.,selected,1,color);
        }
        self.note(description(preset));
        self.y-=4.;
        self.toggle("连接相邻镜头|Connect nearby zooms","connect",s);
        self.number("镜头运动模糊|Camera blur","blur",s,0.,5.,0.05);
        self.separator();
        let heading=self.line(28.);
        self.b.txt(heading,"开发者设置|Developer settings",13.,true,0,self.b.t.text);
        let reset=R(heading.right()-119.,heading.1,119.,28.);
        if flag(&s["applySaved"]){
            self.b.button(reset,"prop:motion:applySaved","应用旧参数|Use saved values",0,"应用旧工程中未启用的参数。|Apply inactive values from this older project.",Value::Null)
        }else if flag(&s["reset"]){
            self.b.button(reset,"prop:motion:reset","全部重置|Reset all",0,"恢复当前预设的三组参数。|Restore all three groups to their preset values.",Value::Null)
        }
        let page=self.ui.screen.motion_page;
        self.y+=1.;
        let segment=self.segments(27.,3);
        for (index,label) in ["弹簧|Spring","变焦|Zoom","跟随|Follow"].into_iter().enumerate(){
            self.b.btn(segment(index),&format!("motion_page:{index}"),label,if page==index{2}else{0});
        }
        self.y+=6.;
        match page{
            0=>{
                self.curve();
                self.number("质量|Mass","mass",s,0.25,4.,0.05);
                self.tip_for("slide:motion:mass","增大质量会让变焦起步更慢。|Increase mass for a slower start.");
                self.number("刚度|Stiffness","stiffness",s,25.,400.,1.);
                self.tip_for("slide:motion:stiffness","增大刚度会更快接近目标倍率。|Increase stiffness to reach the desired zoom sooner.");
                self.number("阻尼|Damping","damping",s,2.,80.,0.5);
                self.tip_for("slide:motion:damping","增大阻尼可减弱回弹。|Increase damping to reduce bounce.");
                let editing=self.ui.screen.displayed_edit().is_some_and(|(k,_)| matches!(k.as_str(),"motion:mass"|"motion:stiffness"|"motion:damping"));
                let spring=flag(&s["spring"])||editing;
                let fit=preset==3&&!spring;
                let ratio=self.current("damping")/(2.*(self.current("mass")*self.current("stiffness")).sqrt()).max(1.);
                let note=if fit{"拟合曲线|Fitted curve".to_owned()}else{self.b.lang.text("阻尼比 {ratio:.2}|Damping ratio {ratio:.2}").replace("{ratio:.2}",&format!("{ratio:.2}"))};
                let row=self.line(28.);
                self.b.sub(R(row.0,row.1,row.2-92.,row.3),&note);
                if fit||spring{
                    let (label,tip)=if fit{("应用弹簧|Use spring","拖动任一滑块也会改用弹簧。|Moving any slider also replaces the fitted curve with a spring.")}
                        else{("重置弹簧|Reset spring","恢复预设曲线，保留变焦时长与跟随参数。|Restore the preset response and keep timing and tracking.")};
                    self.b.button(R(row.right()-92.,row.1,92.,28.),"prop:motion:spring",label,1,tip,json!(i32::from(fit)));
                }
            }
            1=>{
                self.curve();
                for (label,key) in [("进入时长|Zoom in","enterScale"),("退出时长|Zoom out","exitScale")]{
                    self.number(label,key,s,0.25,2.5,0.01);
                    self.tip_for(&format!("slide:motion:{key}"),"单独调过时长的镜头保持原来的秒数。|Manually timed zooms keep their durations.");
                }
                self.number("变焦曲线|Zoom curve","bias",s,-0.9,0.9,0.01);
                self.tip_for("slide:motion:bias","向左减慢起步，向右加快起步。|Drag left for a slower start or right for a faster start.");
            }
            _=>{
                self.number("跟随速度|Tracking","tracking",s,0.25,2.5,0.01);
                self.number("安全区大小|Safe area","safeArea",s,0.1,0.92,0.01);
                self.tip_for("slide:motion:safeArea","扩大安全区可以减少镜头移动。|Increase the safe area to reduce camera movement.");
                if flag(&s["connect"]){
                    self.number("镜头连接间隔|Max gap between zooms","connectionGap",s,0.,3.,0.05);
                    self.tip_for("slide:motion:connectionGap","连接间隔不超过此时长的镜头。|Connect shots separated by at most this duration.");
                }else{self.note("开启连接相邻镜头后可调间隔。|Connect shots to change the gap.")}
            }
        }
        self.workspace_preferences();
    }
}
