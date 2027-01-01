use super::*;

fn chip_color(ink:u32)->u32{
    let [_,r,g,b]=ink.to_be_bytes().map(u32::from);
    if 299*r+587*g+114*b>145000{0x343434}else{0xe5e5e5}
}
fn slot_tip(i:usize,s:&Value,lang:Locale)->String{
    let label=tr("标注样式|Annotation style",lang);
    if s.is_null(){return format!("{label} {i} · {}",tr("空位，点击保存|Empty · Click to save",lang))}
    let size=if s["FontSize"].is_number(){format!("{} {}",tr("字号|Font",lang),num(&s["FontSize"]))}
        else{format!("{} {}",tr("线宽|Stroke",lang),num(&s["Stroke"]))};
    format!("{label} {i} · {size}\n{} {:.0}% · {} {:.0}%",tr("发光|Glow",lang),100.*num(&s["Glow"]),tr("阴影|Shadow",lang),100.*num(&s["Shadow"]))
}
fn sound_tip(s:&Value,lang:Locale)->String{
    if !s.is_object(){return tr("沿用工程音效|Keep project sounds",lang).into()}
    let mouse=if flag(&s["Mouse"]){
        let kind=if s["Preset"]=="mechanical"{"点击 机械|Mechanical clicks"}else{"点击 经典|Classic clicks"};
        format!("{} {:.0}%",tr(kind,lang),num(&s["MouseVolume"])*100.)
    }else{tr("点击关闭|Clicks off",lang).into()};
    let keyboard=if flag(&s["Keyboard"]){format!("{} {:.0}%",tr("键盘|Typing",lang),num(&s["KeyboardVolume"])*100.)}
        else{tr("键盘关闭|Typing off",lang).into()};
    format!("{mouse} · {keyboard}")
}
fn summary(row:&Value,lang:Locale)->String{
    let scene=&row["scene"];
    let bg=match strv(&scene["background"]){
        "wallpaper"=>mio_scene::native::WALLPAPERS.iter().find(|(k,_,_)|*k==strv(&scene["wallpaper"]))
            .map_or(tr("壁纸|Wallpaper",lang),|(_,zh,eng)|if lang.wide(){*eng}else{*zh}),
        "solid"=>tr("纯色|Solid",lang),"gradient"=>tr("渐变|Blend",lang),"blur"=>tr("虚化|Blur",lang),
        _=>tr("保留背景|Keep background",lang)
    };
    if row["camera"]["showSize"]==true{return format!("{bg} · {} {:.0}%",tr("小窗|Cam",lang),num(&row["camera"]["size"])*100.)}
    if scene.is_null()||!flag(&row["framing"]){return bg.into()}
    let aspect=num(&scene["aspect"]);
    let name=mio_core::preferences::RATIOS.iter().find(|(_,v)|(aspect-v).abs()<0.001)
        .map_or_else(||tr(if aspect==0.{"原始画幅|Original"}else{"自定义|Custom"},lang),|(name,_)|*name);
    format!("{bg} · {name}")
}
const STYLE_HELP:&str="双击应用 · 右键管理|Double-click to apply · Right-click to edit";
fn style_hint(feedback:Option<&(Instant,String,bool)>,now:Instant,effects:bool)->(&str,bool,f32){
    if let Some((at,msg,failed))=feedback{
        let elapsed=now.saturating_duration_since(*at);
        if *failed||elapsed<Duration::from_secs(2){
            let alpha=if effects{colors::fade(elapsed.as_secs_f32())}else{1.};
            return (msg,*failed,alpha)
        }
    }
    (STYLE_HELP,false,1.)
}
impl Fields<'_,'_>{
    pub(super) fn style_slots(&mut self){
        let title=self.line(19.);
        self.b.txt(title,"样式预设|Styles",12.,true,0,self.b.t.text);
        let help=R(title.0+64.,title.1,title.2-64.,title.3);
        let (msg,failed,opacity)=style_hint(self.ui.screen.style_feedback.as_ref(),Instant::now(),self.ui.effects);
        self.b.more|=opacity<1.;
        let tone=if failed{self.b.t.red}else{self.b.t.muted};
        let _=self.b.k.text(tr(msg,self.b.lang),help,11.,false,2,tone,self.b.opacity*opacity);
        let r=self.line(36.);
        for (i,s) in array(&self.s["Slots"]).iter().take(4).enumerate(){
            let w=(r.2+4.)/4.;
            let a=R(r.0+w*i as f32,r.1,w-4.,36.);
            let slot=i+1;
            let id=format!("slot:{slot}");
            self.b.button(a,&id,"",1,&slot_tip(slot,s,self.b.lang),Value::Null);
            self.b.txt(R(a.x()-24.,a.1,14.,a.3),&slot.to_string(),12.,true,1,if s.is_null(){self.b.t.muted}else{self.b.t.text});
            let chip=R(a.x()-7.,a.y()-10.5,29.,21.);
            if s.is_null(){
                let scale=self.b.icon_scale(&id);
                self.b.k.icon_scaled("addLayer",chip,13.,scale,self.b.t.muted,self.b.opacity);
                continue
            }
            let ink=colors::hex(strv(&s["Color"])).unwrap_or(self.b.t.text);
            self.b.k.rect(chip,chip_color(ink),1.,6.);
            if s["FontSize"].is_number(){self.b.txt(chip,"Aa",12.,true,1,ink)}
            else{self.b.k.rect(chip.center(19.,(num(&s["Stroke"])as f32*0.65).clamp(2.,9.)),ink,1.,3.)}
        }
        self.y+=4.;
    }
    pub(in crate::ui) fn preset_header(&mut self){
        let save=self.line(34.);
        let pending=self.s["pending"].is_object();
        let name=strv(self.s.get("draft").unwrap_or(&self.s["name"]));
        let field=R(save.0,save.1,(save.2-78.).max(1.),save.3);
        self.b.button(field,if pending{""}else{"preset_save"},"",1,"预设名称|Preset name",Value::Null);
        let _=self.b.k.text(name,R(field.0+9.,field.1,(field.2-18.).max(1.),field.3),13.,false,0,self.b.t.text,self.b.opacity*if pending{0.34}else{1.});
        let action=R(save.right()-70.,save.1,70.,save.3);
        self.b.button(action,if pending{""}else{"preset:add:0"},"保存|Save",2,&sound_tip(&self.s["sounds"],self.b.lang),self.s["key"].clone());
    }
    pub(in crate::ui) fn presets(&mut self){
        let skip=self.b.clip.map_or(0,|clip|((clip.1-self.y)/56.).floor().max(0.)as usize);
        self.y+=56.*skip as f32;
        for (i,row) in array(&self.s["rows"]).iter().enumerate().skip(skip){
            let r=R(self.x,self.y,self.w,54.);
            self.y+=56.;
            if let Some(clip)=self.b.clip{
                if r.1>=clip.bottom(){break}
                if r.bottom()<=clip.1{continue}
            }
            let key=&row["key"];
            let name=strv(&row["name"]);
            if self.s["pending"]["index"]==i&&self.s["pending"]["key"]==*key{
                let del=self.s["pending"]["op"]=="delete";
                self.b.txt(R(r.0+3.,r.1,r.2-145.,r.3),name,13.,true,0,self.b.t.text);
                // A second click at the delete icon must never accept the prompt.
                self.b.button(R(r.right()-139.,r.1+12.,76.,30.),&format!("preset:confirm:{i}"),if del{"确认删除|Delete"}else{"确认更新|Update"},if del{3}else{2},name,key.clone());
                self.b.button(R(r.right()-59.,r.1+12.,59.,30.),&format!("preset:cancel:{i}"),"取消|Cancel",1,"",key.clone());
                continue
            }
            let tip=format!("{}\n{}",name.replace('|',"｜"),sound_tip(&row["sounds"],self.b.lang));
            let default=row["default"]==true;
            let default_tip=if default{"取消默认|Clear default"}else{"设为默认|Set as default"};
            let actions=[
                ("default","presets",default_tip),
                ("update","save","更新为当前设置|Update from project"),
                ("rename","pen","重命名|Rename"),
                ("delete","delete","删除|Delete")
            ];
            let tools=27.*actions.len()as f32;
            self.b.button(R(r.0,r.1,r.2-tools,r.3),&format!("preset:apply:{i}"),"",1,&tip,key.clone());
            let title=R(r.0+72.,r.1+5.,r.2-tools-76.,23.);
            let _=self.b.k.text(name,title,13.,true,0,self.b.t.text,self.b.opacity);
            self.b.txt(R(title.0,title.1+21.,title.2,20.),&summary(row,self.b.lang),11.,false,0,self.b.t.muted);
            if self.b.opacity>0.12{self.preset_preview(R(r.0+6.,r.1+8.,60.,38.),row)}
            for (n,(op,glyph,tip)) in actions.into_iter().enumerate(){
                let a=R(r.right()-tools+27.*n as f32,r.1+12.,27.,30.);
                let id=format!("preset:{op}:{i}");
                let selected=op=="default"&&default;
                self.b.button(a,&id,"",if selected{2}else{0},tip,key.clone());
                let ink=blend_rgb(self.b.t.text,self.b.t.on_accent,self.b.phase(&id).2);
                let scale=self.b.icon_scale(&id);
                self.b.k.icon_scaled(glyph,a,15.,scale,ink,self.b.opacity);
            }
        }
    }
    fn preset_preview(&self,tile:R,row:&Value){
        let s=&row["scene"];
        let rgb=|k:&str,default|colors::hex(strv(&s[k])).unwrap_or(default);
        let k=self.b.k;
        let alpha=self.b.opacity;
        let paper=strv(&s["wallpaper"]);
        let from=rgb("color",0x2e2b34);
        match strv(&s["background"]){
            "solid"=>k.rect(tile,from,alpha,6.),
            "gradient"=>if k.sample_blend(tile,from,rgb("color2",0xf79c90),alpha).is_err(){
                k.rect(tile,from,alpha,6.);
            },
            "wallpaper" if mio_scene::native::WALLPAPERS.iter().any(|w|w.0==paper)
                &&self.ui.images.get(paper).is_some_and(|w|k.sample_image(tile,||w.draw_alpha(k,&k.rt,tile,alpha))==Some(true))=>{},
            _=>k.rect(tile,self.b.t.track,alpha,6.)
        }
        k.edge(tile.pad(0.5),self.b.t.menu_line,alpha,5.5,1.);
        let inner=tile.center(42.,26.);
        let round=if num(&s["radius"])>0.{3.}else{0.};
        k.rect(inner,0x141a26,0.4*alpha,round);
        if s["border"]==true{k.edge(inner,rgb("borderColor",0x67676b),num(&s["borderOpacity"])as f32*alpha,round,1.)}
        else{k.edge(inner,0xffffff,112./255.*alpha,round,1.)}
        let c=&row["camera"];
        if c.is_object(){
            let d=(num(&c["size"])as f32*36.).clamp(8.,36.);
            let edge=(num(&c["margin"])as f32/30.).max(2.);
            let cam=R(tile.0+1.+edge+(58.-d-2.*edge)*num(&c["x"])as f32,tile.1+1.+edge+(36.-d-2.*edge)*num(&c["y"])as f32,d,d);
            let radius=d*0.5*num(&c["roundness"])as f32;
            k.rect(cam,0xf4faff,236./255.*alpha,radius);k.edge(cam,0,128./255.*alpha,radius,1.);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn style_slot_feedback_fades_restarts_and_only_success_expires(){
        let now=Instant::now();
        let success=(now,"已清空预设 1|Cleared style 1".to_owned(),false);
        let later=|ms|now+Duration::from_millis(ms);
        for (ms,alpha) in [(0,0.45),(70,0.725),(140,1.),(1999,1.)]{
            let (s,failed,opacity)=style_hint(Some(&success),later(ms),true);
            assert!(!failed&&(opacity-alpha).abs()<0.0001);
            assert_eq!(tr(s,true),"Cleared style 1");
            assert_eq!(tr(s,false),"已清空预设 1");
        }
        assert_eq!(style_hint(Some(&success),later(2000),true),(STYLE_HELP,false,1.));
        let failure=(later(80),"未能写入，请重试|Save failed. Try again.".to_owned(),true);
        assert_eq!(style_hint(Some(&failure),later(80),true),(failure.1.as_str(),true,0.45));
        assert_eq!(style_hint(Some(&failure),later(2080),true),(failure.1.as_str(),true,1.));
        assert_eq!(style_hint(Some(&failure),later(80),false).2,1.);
        assert_eq!(style_hint(Some(&success),now,false).2,1.);
        assert_eq!(style_hint(None,now,true),(STYLE_HELP,false,1.));
    }
    #[test]
    fn chip_contrast_and_sound_camera_summary(){
        assert_eq!(chip_color(0x919191),0xe5e5e5);
        assert_eq!(chip_color(0x929292),0x343434);
        let mut row=json!({"framing":true,"scene":{"background":"gradient","aspect":1.0}});
        assert_eq!(summary(&row,true.into()),"Blend · 1:1");
        row["camera"]=json!({"showSize":true,"size":0.35});
        assert_eq!(summary(&row,false.into()),"渐变 · 小窗 35%");
        assert_eq!(sound_tip(&json!({"Mouse":true,"Preset":"mechanical","MouseVolume":0.42,"Keyboard":false}),true.into()),"Mechanical clicks 42% · Typing off");
        assert_eq!(sound_tip(&Value::Null,false.into()),"沿用工程音效");
    }
}
