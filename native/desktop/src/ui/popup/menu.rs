//! Menu positions and pointer routing share one layout. Window messages may
//! deliver a press, wheel and release before the renderer presents another frame.
use super::*;
type Item=(String,String,Value);

pub(in crate::ui) fn layout(a:R,w:f32,h:f32,items:&[Item],lang:Locale)->R{
    let natural=items.iter().map(|item|{
        let size=tr(&item.0,lang).chars().map(|c|if c.is_ascii(){7.5}else{14.}).sum::<f32>();
        size+if item.1=="pref:language"{80.}else if delete_action(&item.1).is_some(){70.}else{50.}
    }).fold(128f32,f32::max);
    macstyle_ui_native::popup::layout(a,w,h,natural,items.len())
}
pub(super) use macstyle_ui_native::popup::{rows,row,trash,reveal,scroll};
pub(super) fn icon(id:&str)->&'static str{
    match id{
        "shelf:open"=>"doc","shelf:reveal"|"shelf:relink"=>"folder","shelf:rename"=>"pen",
        "shelf:remove"|"shelf:recycle"|"slot_action:clearStyle"|"delete"=>"delete",
        "slot_action:saveStyle"=>"save","slot_action:applyStyle"=>"presets",
        "split"|"cue:split"=>"split","fit"=>"fit","copy"|"duplicate"=>"duplicate",
        "trimLeft"=>"trimLeft","trimRight"=>"trimRight","music"=>"sound",
        "add_zoom"=>"suggest","add_caption"=>"caption","paste"=>"doc",
        "tool:loupe"=>"loupe","tool:text"=>"text","tool:arrow"=>"arrow","tool:rect"=>"rect",
        "tool:line"=>"line","tool:dashed"=>"dashed","tool:ellipse"=>"ellipse",
        "tool:spotlight"=>"spotlight","tool:blur"=>"blur",_=>""
    }
}
pub(super) fn separator(id:&str)->bool{
    matches!(id,"mark_in"|"copy"|"delete"|"shelf:remove"|"slot_action:clearStyle"|"music"|"tool:blur")
}
// Keep the picker and the saved area together. A divider has no menu
// index and disappears when either adjacent row scrolls out of view.
pub(super) fn source_divider(items:&[Item],sources:&[Value],offset:usize,count:usize)->Option<usize>{
    if items.first()?.1!="pick_area"{return None}
    let i=items.iter().position(|(_,action,value)|{
        action=="device:source" && value.as_u64().and_then(|n|sources.get(n as usize))
            .is_some_and(|v|v["source"]["kind"]!="region")
    })?;
    (offset<i && i<offset+count).then_some(i)
}
// Inset both neighbors within the fixed 28-pixel menu pitch so pointer
// routing before the first paint agrees with the visible hit targets.
pub(super) fn item_rect(mut r:R,i:usize,divider:Option<usize>)->R{
    if divider==Some(i){r.1+=3.;r.3-=3.}
    if divider==Some(i+1){r.3-=3.}
    r
}
fn delete_action(id:&str)->Option<&'static str>{
    match id{"slot_action:applyStyle"=>Some("slot_action:clearStyle"),"shelf:open"=>Some("shelf:recycle"),_=>None}
}
// Only offer a second hit target if this exact row already has the matching
// operation in this menu. The file action revalidates eligibility on dispatch.
pub(super) fn deletion(items:&[Item],i:usize)->Option<&'static str>{
    let (_,id,v)=items.get(i)?;
    let op=delete_action(id)?;
    items.iter().any(|(_,key,target)|key==op&&target==v).then_some(op)
}
impl Ui{
    pub(in crate::ui) fn focus_option(&mut self){
        self.pop.menu_focus=true;
        self.pt.hover.clear();
        self.reveal_option();
        self.dirty=true;
    }
    pub(in crate::ui) fn reveal_option(&mut self){
        let p=&mut self.pop;
        p.offset=reveal(p.offset,p.selected,rows(p.rect),p.menu.len());
    }
    pub(in crate::ui) fn delete_option(&mut self,i:usize){
        let Some(op)=deletion(&self.pop.menu,i)else{return};
        let value=self.pop.menu[i].2.clone();
        self.dismiss_menu();
        if op=="slot_action:clearStyle"{
            self.confirm("清空此样式预设？|Clear this style preset?",op,value)
        }else{self.run_action(op,value)}
        if self.pop.dialog=="confirm"{self.pt.focus="cancel".into()}
    }
    pub(in crate::ui) fn menu_hit(&self,x:f32,y:f32)->Hit{
        let p=&self.pop;
        let count=rows(p.rect);
        let overflow=count<p.menu.len();
        let i=((y-p.rect.1-5.)/28.).floor()as usize;
        if overflow&&let Some(h)=self.hits.iter().find(|h|h.id=="scroll:menu"&&h.r.contains(x,y)){
            return h.clone()
        }
        if i<count&&i+p.offset<p.menu.len(){
            let r=row(p.rect,overflow,i);
            let i=i+p.offset;
            let r=item_rect(r,i,source_divider(&p.menu,&self.lobby.sources,p.offset,count));
            if r.contains(x,y){
                let del=deletion(&p.menu,i).is_some()&&trash(r).contains(x,y);
                return Hit{id:if del{format!("menu_delete:{i}")}else{format!("menu:{i}")},
                    r:if del{trash(r)}else{r},meta:json!(i),..Default::default()}
            }
        }
        Hit{id:if p.rect.contains(x,y){"menu_gap"}else{"dismiss"}.into(),..Default::default()}
    }
    pub(in crate::ui) fn menu_hover(&mut self,x:f32,y:f32){
        let h=self.menu_hit(x,y);
        if let Some(i)=h.meta.as_u64(){self.pop.selected=i as usize}
        if self.pop.menu_focus||self.pt.hover!=h.id{
            self.pop.menu_focus=false;
            self.pt.hover=h.id;
            self.dirty=true
        }
    }
    pub(in crate::ui) fn menu_wheel(&mut self,amount:f32,x:f32,y:f32){
        let mut lines=3u32;
        unsafe{SystemParametersInfoW(SPI_GETWHEELSCROLLLINES,0,(&mut lines as *mut u32).cast(),0);}
        self.scroll_menu_lines(lines,amount,x,y);
    }
    pub(in crate::ui) fn scroll_menu_lines(&mut self,lines:u32,amount:f32,x:f32,y:f32){
        let p=&mut self.pop;
        p.offset=scroll(lines,amount,&mut p.wheel_lines,rows(p.rect),p.offset,p.menu.len());
        self.menu_hover(x,y);
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn long_menu_at_135_percent_reaches_last_row_in_all_corners(){
        let items=vec![choice("这是一个用于检查窗口边界和菜单滚动位置的超长项目名称","action");100];
        let d=1.35;
        let (w,h)=(1280./d,720./d);
        for x in [0.,w-80.]{
            for y in [0.,h-28.]{
                let a=R(x,y,80.,28.);
                let r=layout(a,w,h,&items,false.into());
                assert_eq!(r.2,380.);
                assert!(r.0>=8.&&r.right()<=w-7.99&&r.1>=8.&&r.bottom()<=h-7.99);
                assert!(if y==0.{r.1>=a.bottom()+4.99}else{r.bottom()<=a.1-4.99});
                let count=rows(r);
                let offset=reveal(0,99,count,items.len());
                let last=row(r,true,count-1);
                assert!((last.bottom()-r.bottom()+5.).abs()<0.001);
                assert!((last.right()-r.right()+10.).abs()<0.001);
                let px=(last.x()*d).round()/d;
                let py=(last.y()*d).round()/d;
                assert!(last.contains(px,py));
                assert_eq!(offset+((py-r.1-5.)/28.).floor()as usize,99);
                assert_eq!(reveal(offset,0,count,items.len()),0);
            }
        }
    }
    #[test]fn menu_flips_and_keeps_whole_rows_visible(){
        let items=vec![choice("item","action");40];
        for dpi in [1.,1.35,2.]{
            let (w,h)=(1280./dpi,720./dpi);
            for y in [8.,h*0.45,h-36.]{
                let a=R(w-95.,y,87.,28.);
                let r=layout(a,w,h,&items,false.into());
                assert!(r.right()<=w-7.99&&r.0>=8.);
                assert!(r.1>=8.&&r.bottom()<=h-7.99);
                assert!(r.1>=a.bottom()+4.99||r.bottom()<=a.1-4.99);
                assert!(rows(r)>0&&r.3<=384.);
                assert_eq!(reveal(0,39,rows(r),40),40-rows(r));
            }
        }
    }
    #[test]fn menu_wheel_accumulates_and_handles_page_or_zero_lines(){
        let mut part=0.;
        assert_eq!(scroll(3,-0.25,&mut part,8,2,20),2);
        assert_eq!(scroll(3,-0.25,&mut part,8,2,20),3);
        assert_eq!(scroll(u32::MAX,-1.,&mut part,8,3,20),11);
        assert_eq!(scroll(0,-1.,&mut part,8,11,20),11);
        assert_eq!(scroll(3,-1.,&mut part,8,11,20),12);
        assert_eq!(scroll(3,10.,&mut part,8,1,20),0);
    }
    #[test]fn menu_delete_never_infers_permissions_from_another_row(){
        let mut menu=vec![
            ("Open".into(),"shelf:open".into(),json!(1)),
            ("Trash".into(),"shelf:recycle".into(),json!(2)),
            ("Delete".into(),"delete".into(),Value::Null)
        ];
        for i in 0..4{assert_eq!(deletion(&menu,i),None)}
        menu[1].2=json!(1);
        assert_eq!(deletion(&menu,0),Some("shelf:recycle"));
        menu[0].1="slot_action:applyStyle".into();
        assert_eq!(deletion(&menu,0),None);
        menu[1].1="slot_action:clearStyle".into();
        assert_eq!(deletion(&menu,0),Some("slot_action:clearStyle"));
    }
}
