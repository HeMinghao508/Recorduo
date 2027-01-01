use super::*;
mod focus;
#[cfg(test)]
mod focus_tests;

// One box owns the hidden inspector while open, or the exiting card while
// closed. Never retain a previous box when reversing the animation.
pub(in crate::ui) struct PresetPopup{
    pub(in crate::ui) dock:Dock,
}
const CARD_WIDTH:f32=419.;
fn bounds(w:f32,h:f32,rows:usize)->R{
    let width=(w-16.).clamp(1.,CARD_WIDTH);
    let side=(w-super::super::editor::PRESET_RIGHT-width).clamp(8.,(w-8.-width).max(8.));
    let height=(72.+56.*rows.max(1)as f32).min(446.).min((h-97.).max(1.));
    R(side,87.,width,height)
}
pub(in crate::ui) fn preset_list(r:R)->R{
    R(r.0+4.,r.1+63.,(r.2-8.).max(1.),(r.3-72.).max(1.))
}
fn park(right:&mut Dock,mut popup:Dock){
    if let Some(closing)=right.presets.take(){popup.opacity=closing.dock.opacity}
    let dock=std::mem::replace(right,popup);
    right.presets=Some(Box::new(PresetPopup{dock}));
}
fn restore(right:&mut Dock,animate:bool){
    let Some(mut p)=right.presets.take()else{return};
    std::mem::swap(right,&mut p.dock);
    if animate&&p.dock.opacity>0.{
        p.dock.card_motion=p.dock.card_motion.hide(Instant::now());
        right.presets=Some(p)
    }
}
impl Ui{
    pub(super) fn open_presets(&mut self){
        self.pause();
        let (op,args)=self.inspect("presets","read",Value::Null);
        let settings=match commands::invoke(&self.host,op,args){
            Ok(mut value)=>value["settings"].take(),
            Err(error)=>{self.error(&error);return}
        };
        let previous=self.screen.right.presets.as_ref().map(|p|p.dock.card_motion);
        let card_motion=popup::CardMotion::show(previous,Instant::now(),self.effects);
        let dock=Dock{page:"presets".into(),width:CARD_WIDTH,amount:1.,values:settings,card_motion,..Default::default()};
        park(&mut self.screen.right,dock);
        self.queue_wallpapers();
        self.pt.focus="preset_save".into();
        self.dirty=true;
    }
    pub(in crate::ui) fn close_presets(&mut self){
        if self.screen.right.page!="presets"{return}
        self.release_preset_interaction();
        restore(&mut self.screen.right,self.effects);
        self.pt.focus="panel:presets".into();
        self.dirty=true;
    }
    pub(in crate::ui) fn preset_outside(&mut self,hit:&Hit,x:f32,y:f32)->bool{
        if self.screen.right.page!="presets"||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty(){return false}
        if hit.id=="panel:presets"{return false}
        if self.screen.right.area.contains(x,y){return hit.id=="preset_body"}
        if self.busy{return !matches!(hit.id.as_str(),"min"|"max")}
        let pending=self.screen.right.values["pending"].is_object();
        self.close_presets();
        // Preserve one-click panel and theme switching. An outside press
        // elsewhere dismisses the card without a stage edit or timeline seek.
        pending||(!hit.id.starts_with("panel:")&&!matches!(hit.id.as_str(),"theme"|"settings"|"min"|"max"|"close"|"feedback"))
    }
    pub(in crate::ui) fn preset_wheel(&mut self,amount:f32,x:f32,y:f32)->bool{
        let d=&mut self.screen.right;
        if d.page!="presets"{return false}
        // Never let Enter confirm an update or deletion that scrolled away.
        if !d.values["pending"].is_object()&&preset_list(d.area).contains(x,y){d.y=(d.y-56.*amount).clamp(0.,d.max)}
        true
    }
    pub(in crate::ui) fn draw_presets(&self,b:&mut Board,d:&mut Dock,open:bool)->bool{
        let ([alpha,scale,shift],moving)=d.card_motion.sample(Instant::now(),open,self.effects);
        if !open&&!moving{return false}
        d.opacity=alpha;
        b.more|=moving;
        let rows=array(&d.values["rows"]).len();
        let r=bounds(self.w,self.h,rows);
        d.area=r;
        let clip=preset_list(r);
        let total=56.*rows as f32;
        d.max=(total-clip.3).max(0.);
        d.y=d.y.min(d.max);
        if let Some(i)=d.values["pending"]["index"].as_u64().filter(|&i|i<rows as u64){
            let top=56.*i as f32;
            d.y=d.y.clamp((top+54.-clip.3.max(54.)).max(0.),top).min(d.max)
        }
        if open{
            b.hits.insert(0,Hit{id:"preset_backdrop".into(),r:R(0.,0.,self.w,self.h),..Default::default()});
            b.hit(r,"preset_body","",Value::Null);
        }
        let keep=b.hits.len();
        let k=b.k;
        let pivot=b.hits.iter().find(|h|h.id=="panel:presets").map_or(r.right(),|h|h.r.x().clamp(r.0,r.right()));
        let surface=k.popup_layer(r,popup::transform([pivot,r.1],scale,0.,-shift),alpha);
        let alpha=surface.alpha;
        k.menu_backdrop(r,r,b.t.menu,b.t.menu_line,b.t.dark,alpha);
        b.opacity=alpha;
        b.k.clip(r);
        let mut fields=Fields{b,ui:self,page:"presets",x:r.0+12.,w:(r.2-24.).max(1.),y:r.1+12.,s:&d.values};
        fields.preset_header();
        b.divider(r.0+12.,r.1+57.,r.2-24.);
        b.clip=Some(clip);
        k.clip(clip);
        let mut fields=Fields{b,ui:self,page:"presets",x:r.0+10.,w:(r.2-21.).max(1.),y:clip.1-d.y,s:&d.values};
        fields.presets();
        if rows==0{b.sub(clip.pad(8.),"还没有保存的预设|No saved presets")}
        k.pop();b.clip=None;
        b.scroll_bar(clip,total,d.y,"scroll:presets");
        k.pop();b.opacity=1.;
        drop(surface);
        if !open{b.hits.truncate(keep)}
        open||d.opacity>0.
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn preset_card_is_anchored_clamped_and_keeps_header_out_of_scroll(){
        let r=bounds(1200.,760.,18);
        assert_eq!((r.right(),r.2,r.3),(1079.,419.,446.));
        assert_eq!(bounds(1200.,760.,1).3,128.);
        for w in [310.,520.,720.,1200.]{
            for h in [360.,470.,520.,768.]{
                let r=bounds(w,h,20);
                let l=preset_list(r);
                assert!(r.0>=8.&&r.right()<=w-8.&&r.1==87.&&r.bottom()<=h-8.);
                assert!(l.3>=54.&&l.bottom()<r.bottom()&&l.1>r.1+46.);
            }
        }
    }

    #[test]
    fn opening_and_reversing_preserves_dock_geometry_and_scroll(){
        let mut right=Dock{page:"motion".into(),values:json!({"curve":[1,2]}),width:376.,amount:1.,y:71.,..Default::default()};
        for _ in 0..12{
            park(&mut right,Dock{page:"presets".into(),opacity:0.6,..Default::default()});
            assert_eq!(right.page,"presets");
            assert!(right.presets.as_ref().unwrap().dock.presets.is_none());
            restore(&mut right,true);
            assert_eq!((right.page.as_str(),right.width,right.amount,right.y),("motion",376.,1.,71.));
            assert_eq!(right.values["curve"],json!([1,2]));
            assert!(right.presets.as_ref().unwrap().dock.presets.is_none())
        }
        park(&mut right,Dock{page:"presets".into(),..Default::default()});
        restore(&mut right,false);assert!(right.presets.is_none())
    }
}
