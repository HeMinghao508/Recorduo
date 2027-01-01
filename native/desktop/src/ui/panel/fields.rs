use super::*;
mod presets;
mod annotations;
mod pointer;
mod wallpapers;
#[cfg(test)] mod verification;
mod response;
mod motion;
mod lens;
mod speech;
mod caption;
mod inset;
mod mix;
pub(in crate::ui) use response::{response,Curve};
// Same order as Inspector.ScenePanel and Kit.Selection.Palette.
const GRADIENTS:[(u32,u32);12]=[
    (0x6047DF,0xFD9887),(0x1B3266,0x5ABFFF),(0x112D2A,0x91D7B4),(0x224599,0xF593D1),
    (0xF27166,0xFFCF75),(0x432172,0x908CFF),(0x181818,0x606065),(0xC2CEE2,0xF4E7E1),
    (0x226E77,0xB8E1EC),(0x782341,0xFA9587),(0xF8C4CD,0xAEACFF),(0x483E37,0xB59975)
];
const TILE:(u32,u32)=(124,74);
fn gradient(a:u32,b:u32)->Vec<u8>{
    let (w,h)=TILE;
    let (sin,cos)=50f32.to_radians().sin_cos();
    let mut data=Vec::with_capacity((w*h*4)as usize);
    let a=a.to_le_bytes();let b=b.to_le_bytes();
    for y in 0..h{
        for x in 0..w{
            let x=x as f32+0.5;let y=y as f32+0.5;
            let t=(cos*x/w as f32+sin*y/h as f32).clamp(0.,1.);
            let dx=(16.-x.min(w as f32-x)).max(0.);
            let dy=(16.-y.min(h as f32-y)).max(0.);
            let alpha=(16.5-dx.hypot(dy)).clamp(0.,1.);
            for i in 0..3{data.push(((a[i]as f32*(1.-t)+b[i]as f32*t)*alpha).round()as u8)}
            data.push((255.*alpha).round()as u8)
        }
    }
    data
}
pub(super) fn load_gradients(images:&mut HashMap<String,Picture>){
    for (index,(a,b)) in GRADIENTS.into_iter().enumerate(){
        images.entry(format!("asset/gradient/{index}")).or_insert_with(||Picture::new((TILE.0,TILE.1,gradient(a,b))));
    }
}
fn light_direction(degree:f32)->(f32,f32){
    let (s,c)=degree.to_radians().sin_cos();(s,-c)
}
fn color_default(page:&str,key:&str)->Option<&'static str>{
    match (page,key){
        ("mark","Color")=>Some("#FFCE53"),
        ("scene"|"inset","BorderColor")=>Some("#67676B"),
        _=>None
    }
}
#[cfg(test)]
mod appearance_tests{
    use super::*;
    #[test]
    fn gradient_swatches_are_rounded_premultiplied_and_follow_50_degrees(){
        let mut images=HashMap::new();
        load_gradients(&mut images);load_gradients(&mut images);
        assert_eq!(images.len(),12);
        assert_eq!(GRADIENTS[0],(0x6047df,0xfd9887));
        assert_eq!(GRADIENTS[11],(0x483e37,0xb59975));
        let data=gradient(0,0xffffff);
        let at=|x:usize,y:usize|data[(y*TILE.0 as usize+x)*4];
        assert_eq!(data[3],0);
        assert!(data.chunks_exact(4).all(|p|p[..3].iter().all(|&v|v<=p[3])));
        assert!(at(18,16)<at(49,16)&&at(18,16)<at(18,34));
        let tangent=(at(18,34)-at(18,16))as f32*31.*74./((at(49,16)-at(18,16))as f32*18.*124.);
        assert!((tangent-50f32.to_radians().tan()).abs()<0.05);
        assert_eq!(at(110,65),255);
    }
    #[test]
    fn light_dial_clockwise_and_original_color_resets(){
        for (degrees,expected)in [(0.,(0.,-1.)),(90.,(1.,0.)),(180.,(0.,1.)),(270.,(-1.,0.)),(360.,(0.,-1.))]{
            let d=light_direction(degrees);
            assert!((d.0-expected.0).abs()<0.00001&&(d.1-expected.1).abs()<0.00001)
        }
        assert_eq!(colors::SHADES,[0xffffff,0x19191b,0xff655f,0xffce53,0x4fd6a5,0x649dff,0xad82fa,0xff93c2]);
        assert_eq!(color_default("scene","BorderColor"),Some("#67676B"));
        assert_eq!(color_default("inset","BorderColor"),Some("#67676B"));
        assert_eq!(color_default("mark","Color"),Some("#FFCE53"));
        assert_eq!(color_default("scene","Color"),None);
        assert_eq!(prop(&json!({"Spot":{"Shape":"ellipse"}}),"Shape"),"ellipse");
        assert!(flag(prop(&json!({"physical":true}),"PhysicalShadow")));
        assert_eq!(num(prop(&json!({"light":325.}),"LightAngle")),325.);
    }
}
pub(super) struct Fields<'a,'b>{
    pub b:&'a mut Board<'b>,pub ui:&'a Ui,pub page:&'a str,pub x:f32,pub y:f32,pub w:f32,pub s:&'a Value,
}
fn prop<'a>(s:&'a Value,key:&str)->&'a Value{
    if let Some(v)=s.get(key){return v}
    let k=match key{
        "ShowKeys"=>"show","ShowAllKeys"=>"showAll","AvoidCursor"=>"avoid","PhysicalShadow"=>"physical","LightAngle"=>"light","safeArea"=>"area","TrackVolume"=>"volume",
        "Shape"=>return &s["Spot"]["Shape"],
        "Preset" if s["sounds"].is_object()=>return &s["sounds"]["Preset"],
        "Size" if s["Kind"]=="text"=>"FontSize","Size" if s["Stroke"].is_number()=>"Stroke",
        _=>{let mut name=key.to_string();name[..1].make_ascii_lowercase();return &s[name]}
    };
    &s[k]
}
impl Fields<'_,'_>{
    fn line(&mut self,h:f32)->R{let r=R(self.x,self.y,self.w,h);self.y+=h+4.;r}
    // Shared track under the animated selection. Adjacent hit regions meet
    // at their edges and keep the full row height for pointer and keyboard.
    fn segments(&mut self,height:f32,count:usize)->impl Fn(usize)->R + use<>{
        let row=self.line(height);
        self.b.k.surface(row.center(row.2,24.),6.,Some(self.b.t.control),None,self.b.opacity);
        let width=row.2/count as f32;
        move |i| R(row.0+i as f32*width,row.1,width,row.3)
    }
    fn separator(&mut self){
        self.b.divider(self.x,self.y+11.,self.w);
        self.y+=23.;
    }
    pub fn heading(&mut self,s:&str){
        self.y+=5.;self.b.divider(self.x,self.y,self.w);
        let r=self.line(30.);self.b.txt(r,s,13.,true,0,self.b.t.text)
    }
    pub fn row(&mut self,label:&str,op:&str,action:&str){
        let r=self.line(28.);self.b.txt(r,label,13.,true,0,self.b.t.text);
        self.b.button(R(r.right()-56.,r.1,56.,26.),&format!("prop:{}:{op}",self.page),action,1,"",json!(0))
    }
    pub fn note(&mut self,s:&str){
        let r=R(self.x,self.y+1.,self.w,480.);
        match self.b.k.note(tr(s,self.b.lang),r,self.b.t.muted,self.b.opacity){
            Ok(height)=>{self.line(height.max(20.)+2.);}
            Err(_)=>{let r=self.line(22.);self.b.sub(r,s)}
        }
    }
    pub fn action(&mut self,id:&str,s:&str,style:u8){let r=self.line(28.);self.b.btn(r,id,s,style)}
    pub fn toggle(&mut self,label:&str,key:&str,s:&Value){
        let r=R(self.x,self.y,self.w,28.);
        self.y+=28.;
        self.b.toggle(r,&format!("prop:{}:{key}",self.page),label,flag(prop(s,key)))
    }
    pub fn number(&mut self,label:&str,key:&str,s:&Value,lo:f64,hi:f64,step:f64){
        let id=format!("{}:{key}",self.page);
        let actual=num(prop(s,key)).clamp(lo,hi);
        let val=self.ui.screen.displayed_edit().filter(|(k,_)|k==&id).map_or(actual,|(_,v)|*v);
        let r=R(self.x,self.y+3.,self.w,24.);
        self.y+=60.;
        let default=match(self.page,key){
            ("scene","LightAngle")=>Some(333.),("inset","LightAngle")=>Some(325.),
            ("scene",_)=>json!(mio_core::preferences::Scene::default())[key].as_f64(),
            ("cursor"|"input",_)=>self.s["defaults"][key].as_f64(),
            ("inset","Size")=>Some(0.36),("inset","Roundness")=>Some(0.34),("inset","Margin")=>Some(60.),
            ("inset","Shrink")=>Some(0.2),("inset","Blur"|"Softness")=>Some(1.),("inset","Shadow")=>Some(0.5),
            ("mix","MouseVolume")=>Some(1.),("mix","KeyboardVolume")=>Some(0.8),("mix","amount")=>Some(12.),
            ("speech","minimum")=>Some(0.60),("speech","keep")=>Some(0.22),
            ("caption",_)=>crate::captions::style::default_value(key),
            ("mark","Glow")=>Some(0.2),("mark","Shadow") if self.s["Kind"]=="loupe"=>Some(0.48),
            ("mark","Shadow")=>Some(0.5),("mark","CornerRadius")=>Some(0.),("mark","BlurStrength")=>Some(9.),
            ("mark","Darkness")=>Some(0.70),("mark","Feather")=>Some(0.22),("mark","Speed")=>Some(1.),
            ("mark","Zoom")=>Some(2.),("mark","Refraction")=>Some(0.72),
            ("mark","Size")=>Some(if self.s["Kind"]=="text"{56.}else{2.}),
            (_,"Volume"|"MicVolume"|"TrackVolume"|"BorderOpacity"|"tracking"|"enterScale"|"exitScale"|"mass")=>Some(1.),
            ("video","ClipSize")=>Some(0.4),
            ("video","ClipRadius")=>Some(0.34),("video","ClipMargin")=>Some(30.),
            ("video","Speed")=>Some(1.),(_,"Strength")=>Some(0.7),(_,"BorderWidth")=>Some(1.5),
            (_,"LightAngle")=>Some(333.),(_,"stiffness")=>Some(100.),(_,"damping")=>Some(21.),(_,"connectionGap")=>Some(1.35),
            (_,"safeArea")=>self.s["initialArea"].as_f64(),(_,"bias")=>Some(0.),_=>None
        };
        let duration=self.page=="motion"&&matches!(key,"enterScale"|"exitScale");
        let readout=if duration{112.}else if r.2<130.{56.}else{65.};
        let title=R(r.0,r.1,(r.2-readout-2.).max(1.),r.3);
        self.b.txt(title,label,if title.2>=120.{13.}else{12.},false,0,self.b.t.text);
        if let Some(v)=default{self.b.reset_label(title,&format!("reset:{id}"),label,"双击还原此项|Double click to reset",json!(v.clamp(lo,hi)));}

        let percent=matches!(key,"Sway"|"OpticalStrength"|"OpticalRange"|"ClipSize"|"ClipRadius"|"Softness"|"Width"|"Height"|"bias")||lo==0.&&hi<=1.||matches!(key,"Volume"|"MicVolume"|"TrackVolume"|"MouseVolume"|"KeyboardVolume"|"Roundness"|"Shrink"|"Strength"|"enterScale"|"exitScale"|"tracking"|"Y"|"safeArea")||matches!(self.page,"inset"|"input")&&key=="Size";
        let value=if duration{
                let base=if key=="enterScale"{"baseEnter"}else{"baseExit"};
                format!("{:.0}% · {:.2} s",val*100.,val*num(&s[base]))
            }else if matches!((self.page,key),("motion","connectionGap")|("zoom","enter"|"exit")){format!("{val:.2} s")}
            else if self.page=="zoom"&&key=="scale"{format!("{val:.2}×")}
            else if key=="PressDurationMs"{format!("{val:.0} ms")}
            else if self.page=="input"&&key=="IslandTopMargin"{format!("{val:.0} px")}
            else if self.page=="input"&&key=="Hold"||self.page=="speech"{format!("{val:.2} s")}
            else if self.page=="mix"&&key=="amount"{format!("{val:.0} dB")}
            else if key=="BorderWidth"{format!("{val:.1} px")}
            else if matches!(key,"Radius"|"CornerRadius"|"ShadowLength"|"Margin"){format!("{val:.0} px")}
            else if self.page=="cursor"&&matches!(key,"Size"|"Blur"){format!("{val:.2}×")}
            else if matches!((self.page,key),("inset","Blur")|("motion","blur")|("mark","Zoom"|"Speed")){format!("{val:.2}×")}
            else if step>=1.{format!("{val:.0}")}
            else if percent{format!("{:.0}%",val*100.)}
            else{format!("{val:.2}")};
        let area=R(r.right()-readout,r.1,readout,24.);
        let field=format!("number:{id}");
        self.b.button(area,&field,"",1,"横拖调整，按住 Shift 微调，单击编辑|Drag, Shift for fine control, click to edit",json!([lo,hi,step,val,percent,r.2]));
        self.b.name(&field,&value,access::Kind::Button);
        self.b.rolling_text(&format!("roll:{id}"),area,&value,val,12.,false,1,self.b.t.text);
        let r=R(r.0,r.1+22.,r.2,32.);let id=format!("slide:{id}");
        self.b.slider(r,&id,val,lo,hi,step);self.b.name(&id,label,access::Kind::Slider)
    }
    pub fn color(&mut self,label:&str,key:&str,s:&Value){
        let mut r=self.line(28.);
        if key=="BorderColor"{r.2-=40.;}
        let field=self.ui.color_field(self.page,key);
        let value=field.map_or_else(||strv(prop(s,key)),|v|strv(&v["value"]));
        self.b.label(R(r.0,r.1,r.2-124.,28.),label);
        let tile=R(r.right()-90.,r.1,86.,28.);
        self.b.button(tile,&format!("hexfield:{}:{key}",self.page),value,1,"十六进制颜色|Hex color",json!(value));
        let chip=R(tile.0-34.,tile.1,31.,28.);
        self.b.button(chip,&format!("color:{}:{key}",self.page),"",0,label,json!(value));
        let dot=R(chip.0+4.,chip.1+4.5,23.,19.);
        self.b.k.rect(dot,colors::hex(value).unwrap_or(0),1.,5.);
        self.b.k.edge(dot,self.b.t.edge,1.,5.,1.);
        if let Some(code)=color_default(self.page,key){
            self.b.reset_label(R(r.0,r.1,r.2-124.,r.3),&format!("reset:{}:{key}",self.page),label,"双击还原此项|Double click to reset",json!(code))
        }
        if field.is_some_and(|v|v["inline"]==true){self.y+=self.ui.inline_palette(self.b,self.x,self.y,self.w)}
        if key=="Color"&&(self.page=="mark"||self.page=="scene"&&s["Background"]=="solid"){
            let row=R(self.x,self.y+3.,self.w,28.);
            self.y+=35.;
            colors::shade_row(self.b,row,self.page,key,value);
        }
    }
    pub fn choices(&mut self,key:&str,items:&[(&str,&str)]){
        let segment=self.segments(27.,items.len());
        for(i,(text,raw))in items.iter().enumerate(){
            let v=raw.parse::<i64>().map(|n|json!(n)).or_else(|_|raw.parse::<f64>().map(|n|json!(n))).unwrap_or_else(|_|json!(raw));
            let current=prop(if self.s["style"].is_object(){&self.s["style"]}else{self.s},key);
            let active=current==&v||current.is_number()&&v.is_number()&&(num(current)-num(&v)).abs()<0.001
                ||key=="Background"&&current=="image"&&v=="wallpaper";
            self.b.button(segment(i),&format!("option:{}:{key}:{raw}",self.page),text,if active{2}else{0},"",v);
        }
    }
    pub fn source_details(&mut self,name:&str,path:&str,start:f64,end:f64){
        self.y+=5.;self.b.divider(self.x,self.y,self.w);
        let name=std::path::Path::new(path).file_name().and_then(|p|p.to_str()).unwrap_or(name);
        let times=format!("{}  —  {}",clock(start),clock(end));
        for (id,text,title) in [("name",name,true),("interval",times.as_str(),false)]{
            let r=self.line(if title{30.}else{22.});
            let tint=if title{self.b.t.text}else{self.b.t.muted};
            let _=self.b.k.text(text,r,if title{14.}else{12.},title,0,tint,self.b.opacity);
            let id=format!("source_info:{id}");
            self.b.hit(r,&id,if title{path}else{text},Value::Null);
            self.b.name(&id,text,access::Kind::Text);
        }
    }
    pub fn scene_background(&mut self){
        let s=self.s;
        self.row("背景|Background","Reset","重置|Reset");
        self.choices("Background",&[("图片|Image","wallpaper"),("渐变|Blend","gradient"),("纯色|Solid","solid"),("虚化|Blur","blur")]);
        match strv(&s["Background"]){
            "solid"=>self.color("颜色|Color","Color",s),
            "gradient"=>{
                let width=self.w/4.;
                for(i,(a,b))in GRADIENTS.into_iter().enumerate(){
                    let r=R(self.x+(i%4)as f32*width,self.y+(i/4)as f32*43.,width,43.);
                    let pair=[format!("#{a:06X}"),format!("#{b:06X}")];
                    self.b.button(r,&format!("option:scene:Gradient:{i}"),"",0,&pair.join(" → "),json!(pair));
                    let p=r.pad(3.);
                    if let Some(pic)=self.ui.images.get(&format!("asset/gradient/{i}")){
                        pic.show(self.b.k,p);
                        self.b.k.mask_outside(p,6.,self.b.t.panel);
                    }
                    if colors::hex(strv(&s["Color"]))==Some(a){
                        if let Some(hit)=self.b.hits.last_mut().filter(|h|h.id.starts_with("option:scene:Gradient:")){hit.checked=true}
                        self.b.k.surface(p,6.,None,Some(self.b.t.selected),1.)
                    }
                }
                self.y+=3.*43.+4.;
                self.color("起点|Start","Color",s);self.color("终点|End","Color2",s)
            }
            "blur"=>{},
            _=>self.wallpapers(),
        }
    }
    pub fn border(&mut self){
        let s=self.s;
        if flag(&s["Border"]){
            let switch=R(self.x+self.w-40.,self.y,40.,28.);
            let id=format!("prop:{}:Border",self.page);
            self.b.toggle(switch,&id,"",true);
            self.b.name(&id,"描边|Outline",access::Kind::Switch);
            self.color("描边|Outline","BorderColor",s);
            let (x,y,w)=(self.x,self.y,self.w);
            self.w=(w-14.)*0.5;
            self.number("描边粗细|Width","BorderWidth",s,0.5,12.,0.1);
            self.x+=self.w+14.;self.y=y;
            self.number("描边不透明度|Opacity","BorderOpacity",s,0.,1.,0.01);
            self.x=x;self.w=w;
        }else{self.toggle("描边|Outline","Border",s)}
    }
    pub fn shadow(&mut self,camera:bool){
        let physical=flag(prop(self.s,"PhysicalShadow"));
        self.y+=5.;self.b.divider(self.x,self.y,self.w);self.y+=9.;
        let segment=self.segments(28.,2);
        for (i,label)in ["普通阴影|Shadow","物理阴影|Physical shadow"].into_iter().enumerate(){
            self.b.button(segment(i),&format!("option:{}:PhysicalShadow:{i}",self.page),label,if physical==(i==1){2}else{0},"",json!(i==1));
        }
        let (x,y,w)=(self.x,self.y,self.w);
        if physical{self.x+=94.;self.w-=94.}
        self.number("强度|Intensity","Shadow",self.s,0.,1.,0.01);
        if physical&&!camera{self.number("长度|Length","ShadowLength",self.s,0.,240.,1.)}
        if camera||physical{self.number("柔度|Softness","Softness",self.s,0.1,2.,0.01)}
        self.x=x;self.w=w;
        if physical{
            let id=format!("{}:LightAngle",self.page);
            let degree=self.ui.screen.displayed_edit().filter(|(name,_)|name==&id).map_or(num(prop(self.s,"LightAngle")),|v|v.1)as f32;
            let title=R(x,(y+self.y)*0.5-52.,80.,22.);
            self.b.txt(title,"光源角度|Light angle",12.,false,1,self.b.t.muted);
            self.b.reset_label(title,&format!("reset:{id}"),"光源角度|Light angle","双击还原此项|Double click to reset",json!(if camera{325}else{333}));
            let dial=R(x,title.bottom()+2.,80.,80.);
            let key=format!("dial:{id}");
            let (hot,press,_)=self.b.anim(&key,None);
            let rim=blend_rgb(self.b.t.track,self.b.t.dim,hot);
            let edge=if self.b.focus==key{self.b.t.blue}else{blend_rgb(rim,self.b.t.blue,press)};
            self.b.k.circle(dial.x(),dial.y(),34.,edge,1.);
            self.b.k.circle(dial.x(),dial.y(),32.,self.b.t.control,1.);
            for i in 0..24{
                let (dx,dy)=light_direction(i as f32*15.);
                let axis=i%6==0;
                let radius=if axis{25.}else{28.};
                self.b.k.line(dial.x()+radius*dx,dial.y()+radius*dy,dial.x()+30.*dx,dial.y()+30.*dy,
                    if axis{1.5}else{1.},if axis{self.b.t.muted}else{self.b.t.dim},1.)
            }
            let (dx,dy)=light_direction(degree);
            let (x,y)=(dial.x()+33.*dx,dial.y()+33.*dy);
            self.b.k.circle(x,y,6.5+0.6*hot+press,self.b.t.blue,1.);
            self.b.k.circle(x,y,3.5,0xffffff,1.);
            self.b.hit(dial,&key,"拖动光源，按住 Shift 每次 15°|Drag the light, hold Shift for 15° steps",json!(degree));
            self.b.name(&key,"光源角度|Light angle",access::Kind::Slider);
            let area=dial.center(44.,21.);
            let field=format!("number:{id}");
            let value=format!("{degree:.0}°");
            self.b.button(area,&field,"",0,"",json!([0,360,1,degree,false]));
            self.b.name(&field,&value,access::Kind::Button);
            self.b.rolling_text(&format!("roll:{id}"),area.center(40.,19.),&value,degree as f64,11.5,false,1,self.b.t.text);
        }
    }
    pub fn mark(&mut self){
        let s=self.s;let kind=strv(&s["Kind"]);
        if s["Slots"].is_array()&&self.ui.screen.timeline.selection.len()==1&&self.ui.item().0==3{self.style_slots()}
        if matches!(kind,"line"|"arrow"){self.note("拖动端点调整方向和长度。|Drag either end to change direction and length.")}
        else if !matches!(kind,"loupe"|"spotlight"){self.note("拖动边角调整大小，按 Shift 保持比例。|Resize at an edge. Shift preserves proportions.")}
        if s["Slots"].is_array(){
            if kind=="text"{self.mark_text(strv(&s["Text"]))}
            self.color("标注颜色|Annotation color","Color",s);
            let (lo,hi)=if kind=="text"{(18.,160.)}else{(1.,26.)};
            self.number(if kind=="text"{"字号|Font size"}else{"线宽|Stroke"},"Size",s,lo,hi,1.);
        }
        if matches!(kind,"rect"|"dashed"|"blur"){
            self.number("圆角|Radius","CornerRadius",s,0.,100.,1.);
        }
        if s["Slots"].is_array(){
            self.number("发光|Glow","Glow",s,0.,1.,0.01);self.number("阴影|Shadow","Shadow",s,0.,1.,0.01);
        }else if kind=="blur"{
            self.number("模糊程度|Blur strength","BlurStrength",s,1.,40.,1.);
        }else{
            let loupe=kind=="loupe";
            let spot=kind=="spotlight";
            let circle=loupe||spot&&s["Spot"]["Shape"]=="circle";
            if kind=="magnify"{self.color("标注颜色|Annotation color","Color",s)}
            if loupe{
                self.note("拖动镜片固定位置，拖动控制点调整直径|Drag to pin, drag a handle to resize.");
                self.note("相接的动画镜片会平滑移到下一处|Adjacent animated lenses glide together.");
                self.number("放大倍率|Magnification","Zoom",&s["Loupe"],1.,6.,0.05);
            }
            if spot{
                self.note("拖动光圈或控制点固定位置|Drag the light or a handle to pin it.");
                self.choices("Shape",&[("圆形|Circle","circle"),("椭圆|Oval","ellipse"),("圆角矩形|Box","rect")]);
                let sub=&s["Spot"];
                if flag(&s["CanFollow"]){
                    self.toggle("跟随光标|Follow cursor","Follow",sub);
                    if flag(&sub["Follow"]){self.number("跟随速度|Response","Speed",sub,0.35,2.,0.05)}
                }
                self.number("暗部强度|Dimming","Darkness",sub,0.,1.,0.01);
                self.number("羽化|Feather","Feather",sub,0.,0.85,0.01);
            }
            self.number(if circle{"直径|Diameter"}else{"宽度|Width"},"Width",s,0.01,1.,0.01);
            if !circle{self.number("高度|Height","Height",s,0.01,1.,0.01)}
            if loupe{
                let sub=&s["Loupe"];
                if flag(&s["CanFollow"]){self.toggle("跟随光标|Follow cursor","Follow",sub)}
                self.number("边缘折射|Edge refraction","Refraction",sub,0.,1.,0.01);
                self.number("阴影|Shadow","Shadow",sub,0.,1.,0.01);
            }
        }
    }

    pub fn speech(&mut self,captions:bool){
        let state=&self.ui.screen;
        if captions{
            self.recognition();
            if state.blocking_speech(){return}
            self.y+=4.;
            let r=self.line(28.);
            let w=(r.2-6.)*0.5;
            self.b.button(R(r.0,r.1,w,r.3),"add_caption","添加字幕|Add caption",1,
                "在播放头添加字幕|Add at playhead",Value::Null);
            let files=format!("{}   ⌄",tr("导入与导出|Import & export",self.b.lang));
            self.b.button(R(r.right()-w,r.1,w,r.3),"caption_files",&files,1,"SRT / VTT",Value::Null);
            let cues=&state.caption_list;
            let (lane,index)=self.ui.item();
            if lane==2&&let Some(cue)=self.ui.span(2,index){
                let r=self.line(28.);
                let width=(r.2+4.)/3.;
                let start=num(&cue["start"]);
                let split=start<self.ui.time()&&self.ui.time()<num(&cue["end"]);
                let merge=cues.latest>start;
                for (i,(id,label,enabled)) in [("cue:split","拆分|Split",split),("cue:merge","合并|Merge",merge),("cue:remove","删除|Delete",true)].iter().enumerate(){
                    self.b.btn(R(r.0+i as f32*width,r.1,width-4.,r.3),if *enabled{id}else{""},label,1);
                }
            }
            self.heading("全局字幕样式|Caption style");
            self.caption_cards();
            self.number("字号|Font size","Size",self.s,20.,100.,1.);
            self.number("垂直位置|Position","Y",self.s,0.05,0.95,0.01);
            self.number("背景不透明度|Background opacity","Background",self.s,0.,1.,0.01);
            self.caption_list();
        }else{
            self.speech_cuts();
        }
    }
}

