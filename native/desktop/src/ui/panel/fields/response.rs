//! Use the same 2049-sample response as the camera, once per inspector update.
//! The graph retains the original 257 points. Hover does not lock the editor.
use super::*;
use mio_core::motion::{Motion, Response, Spring, Tuning};
use std::sync::Arc;
type Draft=(String,f64,Arc<Response>);
pub(in crate::ui) struct Curve{
    base:Arc<Response>,
    draft:std::cell::RefCell<Option<Draft>>,
}
fn build(s:&Value,edit:Option<(&str,f64)>)->Arc<Response>{
    let value=|key:&str| edit.filter(|(k,_)|*k==key).map_or_else(|| num(&s[key]),|(_,v)|v);
    let spring=flag(&s["spring"])||edit.is_some_and(|(k,_)|k!="bias");
    let t=Tuning{enabled:true,bias:value("bias") as f32,
        spring:spring.then(||Spring{mass:value("mass"),stiffness:value("stiffness"),damping:value("damping")}),
        ..Default::default()};
    Response::for_camera(Motion::from(num(&s["motion"]) as i64),t)
}
pub(in crate::ui) fn response(s:&Value)->Option<Curve>{
    s["curve"].is_array().then(||Curve{base:build(s,None),draft:Default::default()})
}
impl Curve{
    // Retain one draft per dock. Hover and redraw reuse the last curve, while
    // cancellation immediately reveals the immutable project response.
    fn active(&self,s:&Value,drag:Option<&(String,f64)>)->Arc<Response>{
        let Some((name,v))=drag else{return self.base.clone()};
        let Some(key)=name.strip_prefix("motion:").filter(|k|matches!(*k,"mass"|"stiffness"|"damping"|"bias"))else{return self.base.clone()};
        let mut slot=self.draft.borrow_mut();
        if let Some((old,previous,response))=slot.as_ref()&&old==key&&previous==v{return response.clone()}
        let response=build(s,Some((key,*v)));
        *slot=Some((key.into(),*v,response.clone()));
        response
    }
}
fn limit(points:&[f32])->f32{
    ((points.iter().copied().fold(1.,f32::max) as f64*10.).ceil()/10.) as f32
}
impl Fields<'_,'_>{
    pub(in crate::ui) fn curve(&mut self){
        let r=self.line(90.);
        let b=&mut self.b;
        let t=b.t;
        b.k.rect(r,t.stage,1.,9.);
        b.k.edge(r.pad(0.5),t.edge,1.,8.5,1.);
        b.k.clip(r);
        let plot=R(r.0+12.,r.1+32.,(r.2-24.).max(1.),47.);
        let Some(cache)=self.ui.screen.right.response.as_ref()else{b.k.pop();return};
        let response=cache.active(self.s,self.ui.screen.displayed_edit());
        let current:[f32;257]=std::array::from_fn(|i|response.at(i as f64/256.));
        let reference:[f32;257]=std::array::from_fn(|i|num(&self.s["reference"][i])as f32);
        let differs=current!=reference;
        let scale=limit(&current);
        let ink=if self.ui.light(){t.selected}else{t.blue};
        let y=|v:f32|plot.bottom()-plot.3*v/scale;
        let x=|v:f32|plot.0+plot.2*v;
        for i in 0..=4 {
            let f=i as f32*0.25;
            b.k.line(x(f),plot.1,x(f),plot.bottom(),1.,t.edge,1.);
            b.k.line(plot.0,y(f*scale),plot.right(),y(f*scale),1.,t.edge,1.);
        }
        if scale>1.{
            let mut p=plot.0;
            while p<plot.right(){
                b.k.line(p,y(1.),(p+3.).min(plot.right()),y(1.),1.,t.muted,1.);
                p+=5.;
            }
        }
        for (data,c,w) in [(&reference,t.dim,1.5),(&current,ink,2.)]{
            if c==t.dim&&!differs{continue}
            for (i,p) in data.windows(2).enumerate(){
                let step=1./(data.len()-1) as f32;
                b.k.line(x(i as f32*step),y(p[0]),x((i+1)as f32*step),y(p[1]),w,c,1.);
            }
        }
        let title=if b.lang.wide(){92.}else{59.};
        b.txt(R(r.0+10.,r.1+5.,title,18.),"变焦进度|Zoom progress",12.,true,0,t.text);
        let readout=R(r.0+title+11.,r.1+5.,r.2-title-19.,18.);
        b.hit(R(plot.0-12.,plot.1-5.,plot.2+24.,plot.3+16.),"response_curve","",Value::Null);
        if b.hot=="response_curve"&&let Some(hit)=self.ui.hits.iter().find(|h|h.id=="response_curve"){
            let f=(((self.ui.pt.x-hit.r.0)/hit.r.2*r.2-12.)/plot.2).clamp(0.,1.);
            let v=response.at(f as f64);
            let tag=format!("{} {:.0}% · {} {:.0}%",b.lang.text("时间|Time"),100.*f,b.lang.text("进度|Zoom progress"),100.*v);
            b.txt(readout,&tag,11.,false,2,t.muted);
            b.k.line(x(f),plot.bottom(),x(f),y(v),1.,ink,1.);
            b.k.circle(x(f),y(v),4.,ink,1.);
            b.k.circle(x(f),y(v),2.,t.stage,1.);
        }else if differs{b.txt(readout,"灰线为预设|Preset in gray",11.,false,2,t.muted)}
        b.k.pop()
    }
}
#[test]
fn curve_overshoot_and_hover_match_renderer_between_plot_points(){
    assert_eq!(limit(&[]),1.);
    assert_eq!(limit(&[1.102]),1.2);
    assert!(response(&Value::Null).is_none());
    let s=json!({"motion":3,"spring":true,"curve":[],"bias":0.12,"mass":1.0,"stiffness":125.0,"damping":9.0});
    let cached=response(&s).unwrap();
    let direct=Response::for_camera(Motion::Fast,Tuning{enabled:true,bias:0.12,
        spring:Some(Spring{mass:1.,stiffness:125.,damping:9.}),..Default::default()});
    for f in [0.,0.0262,0.141248,0.6851,1.]{assert_eq!(cached.base.at(f),direct.at(f))}
}
