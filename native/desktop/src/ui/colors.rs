use super::*;
use macstyle_ui_native::palette::{self, Picker, hsv, picker_scroll, rgb};
pub(super) use macstyle_ui_native::palette::{SHADES, fade, hex, point};

pub(super) fn shade_row(b:&mut Board,row:R,page:&str,key:&str,value:&str){
    let island=page=="input"&&key=="IslandColor";
    let codes=if island{&super::actions::COLORS[..8]}else{&SHADES[..]};
    palette::shade_row(b,row,codes,value,|i,code|{
        if island{format!("option:input:IslandColor:{i}")}else{format!("option:{page}:{key}:#{code:06X}")}
    });
}
impl Ui {
    pub(super) fn open_palette(&mut self,page:&str,key:&str,value:&Value){
        self.pause();
        let id=format!("color:{page}:{key}");
        let dock=&mut self.screen.right;
        let scroll=self.hits.iter().find(|h|h.id==id)
            .filter(|_|dock.page==page&&dock.amount>0.99)
            .and_then(|h|picker_scroll(dock.area,h.r,dock.y));
        if let Some(y)=scroll{dock.y=y}
        self.dialog("color",json!({"section":page,"op":key,"value":value,"original":value,"inline":scroll.is_some()}));
        self.set_color(strv(value));
    }
    pub(super) fn color_field(&self,page:&str,key:&str)->Option<&Value>{
        let data=match self.pop.dialog.as_str(){
            "color"=>&self.pop.form,
            "input" if self.pop.action=="set_hex"=>&self.pop.form["value"],
            _=>return None
        };
        (data["section"]==page&&data["op"]==key).then_some(data)
    }
    pub(super) fn edit_hex(&mut self,page:&str,key:&str,value:&Value){
        self.pause();
        let mut data=if self.pop.dialog=="color"{
            let mut d=self.pop.form.clone();
            d["picker"]=json!(true);d
        }else{json!({"section":page,"op":key,"value":value})};
        let current=strv(&data["value"]).to_owned();
        data["before"]=json!(current);
        self.prompt("十六进制颜色|Hex color","set_hex",&current,data)
    }
    pub(super) fn finish_hex(&mut self,mut data:Value,text:&str,cancel:bool){
        let before=hex(strv(&data["before"]));
        let current=if cancel{before}else{hex(text).or_else(||hex(strv(&data["value"])))};
        if data["picker"]==true{
            if let Some(code)=current{data["value"]=json!(format!("#{code:06X}"))}
            let value=data["value"].clone();
            self.dialog("color",data);
            self.set_color(strv(&value));
            self.pt.focus="hex".into();
        }else if let Some(code)=current&&Some(code)!=before{
            self.change(strv(&data["section"]),strv(&data["op"]),json!(format!("#{code:06X}")))
        }
    }
    pub(super) fn set_color(&mut self,value:&str){
        if let Some(code)=hex(value){self.pop.hsv=hsv(code,self.pop.hsv[0]);self.refresh_color()}
    }
    pub(super) fn refresh_color(&mut self){
        let h=self.pop.hsv[0];
        if self.pop.color_plane.as_ref().is_none_or(|(prev,_)|h!=*prev){
            self.pop.color_plane=Some((h,palette::saturation_plane(h)));
        }
        self.images.entry("hue".into()).or_insert_with(palette::hue_strip);
        let value=json!(format!("#{:06X}",rgb(self.pop.hsv)));
        if self.pop.dialog=="input"{self.pop.form["value"]["value"]=value}
        else{self.pop.form["value"]=value}
        self.pop.preview_dirty=true;self.dirty=true;
    }
    pub(super) fn pick(&mut self,id:&str,[x,y]:[f32;2]){
        palette::pick(&mut self.pop.hsv,id,[x,y]);
        self.refresh_color()
    }

    fn color_picker(&self)->Picker<'_>{
        Picker{hsv:self.pop.hsv,plane:self.pop.color_plane.as_ref().map(|(_,p)|p),hue:self.images.get("hue")}
    }
    pub(super) fn inline_palette(&self,b:&mut Board,x:f32,y:f32,w:f32)->f32{
        self.color_picker().inline(b,x,y,w)
    }
    pub(super) fn palette(&self,b:&mut Board,x:f32,y:f32,w:f32){
        self.color_picker().popup(b,x,y,w,&super::actions::COLORS,strv(&self.pop.form["value"]))
    }
}
#[cfg(test)]mod palette_tests;
