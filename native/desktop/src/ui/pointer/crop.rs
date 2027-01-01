//! Crop geometry is solved in source pixels. Rounded preview and monitor
//! dimensions are only used to convert the pointer displacement.
use super::*;
type Bounds = [f64;4];
type Size = [f64;2];

#[cfg(test)]
mod tests {
    use super::*;
    const SRC:Size=[1920.,1080.];
    const START:Bounds=[620.,280.,1260.,640.];
    fn near(actual:Bounds,expected:Bounds) {
        for (a,b) in actual.into_iter().zip(expected){assert!((a-b).abs()<1e-7,"{actual:?} != {expected:?}")}
    }
    #[test]
    fn fit_keeps_center_area_and_constrained_axes() {
        let square=fit(START,SRC,1.);
        near(square,[700.,220.,1180.,700.]);
        near(fit(square,SRC,0.),square);
        near(fit([0.,0.,640.,360.],SRC,1.),[80.,0.,560.,480.]);
        let portrait=fit([0.,0.,1920.,1080.],SRC,9./16.);
        near(portrait,[656.25,0.,1263.75,1080.]);
        let mut rect=portrait;
        for _ in 0..30 {for ratio in [1.,4./3.,16./9.,9./16.]{rect=fit(rect,SRC,ratio)}}
        near(rect,portrait);
    }
    #[test]
    fn locked_crop_all_eight_anchors_and_extremes() {
        for (h,d) in [("topLeft",[-32.,-18.]),("top",[90.,-18.]),("topRight",[32.,-18.]),
            ("right",[32.,90.]),("bottomRight",[32.,18.]),("bottom",[90.,18.]),
            ("bottomLeft",[-32.,18.]),("left",[-32.,90.])] {
            for factor in [1.,-1000.,1000.] {
                let r=resize(START,SRC,16./9.,h,d.map(|n|n*factor));
                let (w,t)=(r[2]-r[0],r[3]-r[1]);
                if factor==1.{assert!((w-672.).abs()<1e-7&&(t-378.).abs()<1e-7)}
                assert!(r[0]>=0.&&r[1]>=0.&&r[2]<=1920.+1e-7&&r[3]<=1080.+1e-7);
                assert!((w/t-16./9.).abs()<1e-7&&w>=38.4-1e-7&&t>=21.6-1e-7);
                for i in 0..2{
                    let a=(1.+direction(h)[i])*0.5;
                    let anchor=|b:Bounds|a*b[i]+(1.-a)*b[i+2];
                    assert!((anchor(START)-anchor(r)).abs()<1e-7);
                }
            }
        }
    }
    #[test]
    fn free_drag_and_tiny_sources_keep_feasible_minimum() {
        near(resize(START,SRC,0.,"move",[5000.,-5000.]),[1280.,0.,1920.,360.]);
        near(resize(START,SRC,0.,"topLeft",[50.,-20.]),[670.,260.,1260.,640.]);
        near(resize(START,SRC,0.,"right",[50.,-20.]),[620.,280.,1310.,640.]);
        near(resize(START,SRC,0.,"bottomRight",[-999.,-999.]),[620.,280.,658.4,301.6]);
        let tiny=[0.,0.,4.,3.];
        near(resize(tiny,[4.,3.],0.,"topRight",[-99.,99.]),tiny);
        let s=fit(tiny,[4.,3.],1.);
        near(resize(s,[4.,3.],1.,"bottom",[0.,-99.]),[0.5,0.,3.5,3.]);
    }
}

fn direction(h:&str)->Size {
    match h {
        "topLeft"=>[-1.,-1.],"top"=>[0.,-1.],"topRight"=>[1.,-1.],"right"=>[1.,0.],
        "bottomRight"=>[1.,1.],"bottom"=>[0.,1.],"bottomLeft"=>[-1.,1.],"left"=>[-1.,0.],
        _=>[0.,0.],
    }
}
fn place(position:Size,size:Size,source:Size)->Bounds {
    let [w,h]=[size[0].min(source[0]),size[1].min(source[1])];
    let x=position[0].clamp(0.,source[0]-w);
    let y=position[1].clamp(0.,source[1]-h);
    [x,y,(x+w).min(source[0]),(y+h).min(source[1])]
}
fn locked(height:f64,ratio:f64,min:Size,room:Size)->Size {
    let upper=room[1].min(room[0]/ratio);
    let lower=min[1].max(min[0]/ratio).min(upper);
    let h=height.clamp(lower,upper);
    [(h*ratio).min(room[0]),h]
}
fn minimum(source:Size)->Size{source.map(|s|(s*0.02).max(8.))}
fn fit(start:Bounds,source:Size,ratio:f64)->Bounds {
    if ratio<=0.||!ratio.is_finite(){return start}
    let [l,t,r,b]=start;
    let size=locked(((r-l)*(b-t)/ratio).sqrt(),ratio,minimum(source),source);
    place([(l+r-size[0])*0.5,(t+b-size[1])*0.5],size,source)
}
fn resize(start:Bounds,source:Size,ratio:f64,handle:&str,delta:Size)->Bounds {
    let mut size=[start[2]-start[0],start[3]-start[1]];
    if handle=="move"{return place([start[0]+delta[0],start[1]+delta[1]],size,source)}
    let dir=direction(handle);
    if dir==[0.,0.]{return start}
    let min=minimum(source);
    let mut anchor=[0.;2];
    let mut room=[0.;2];
    for i in 0..2 {
        anchor[i]=start[i]+(1.-dir[i])*0.5*size[i];
        room[i]=if dir[i]<0.{anchor[i]}else if dir[i]>0.{source[i]-anchor[i]}
            else{size[i].max(2.*anchor[i].min(source[i]-anchor[i]))};
        room[i]=room[i].clamp(0.,source[i]);
        size[i]+=dir[i]*delta[i];
        if ratio<=0. && dir[i]!=0.{size[i]=size[i].clamp(min[i].min(room[i]),room[i]);}
    }
    if ratio>0. {
        let height=if dir[0]==0.{size[1]}else if dir[1]==0.{size[0]/ratio}
            else{(size[0]*ratio+size[1])/(ratio*ratio+1.)};
        size=locked(height,ratio,min,room);
    }
    let point=std::array::from_fn(|i|anchor[i]-(1.-dir[i])*0.5*size[i]);
    place(point,size,source)
}
fn ratio(v:&Value,source:Size)->f64 {
    match v.as_f64(){Some(0.)=>source[0]/source[1],Some(a)=>a,None=>0.}
}
impl Ui {
    pub(in crate::ui) fn crop_pixel_label(&self, [sw, sh]: Size) -> String {
        let [l, t, r, b] = self.screen.crop_box;
        let pixels = |v: f64| v.round_ties_even().max(1.) as u32;
        format!("{} × {} px", pixels((r-l)*sw), pixels((b-t)*sh))
    }
    pub(in crate::ui) fn crop_source(&self)->Size{
        ["width","height"].map(|key|num(&self.screen.doc[key]).max(1.))
    }
    pub(in crate::ui) fn crop_ratio(&mut self,v:Value){
        if self.screen.crop.is_none(){return}
        let source=self.crop_source();
        let start=std::array::from_fn(|i|self.screen.crop_box[i]*source[i%2]);
        let rect=fit(start,source,ratio(&v,source));
        self.screen.crop_box=std::array::from_fn(|i|rect[i]/source[i%2]);
        self.pop.form["aspect"]=v;
    }
    pub(super) fn crop_handle(&self,x:f32,y:f32)->Option<&'static str>{
        let r=self.hits.iter().find(|h|h.id=="crop_box")?.r.pad(9.);
        canvas::box_handle(r.project(self.screen.crop_box.map(|n|n as f32)).abs(),x,y)
    }
    pub(super) fn drag_crop(&mut self,h:&Hit,x:f32,y:f32){
        let source=self.crop_source();
        let start=std::array::from_fn(|i|num(&h.meta[i])*source[i%2]);
        let r=h.r.pad(9.);
        let delta=[(x-self.pt.origin[0])as f64*source[0]/r.2.max(1.)as f64,
                   (y-self.pt.origin[1])as f64*source[1]/r.3.max(1.)as f64];
        let rect=resize(start,source,ratio(&self.pop.form["aspect"],source),strv(&self.pt.st["handle"]),delta);
        self.screen.crop_box=std::array::from_fn(|i|rect[i]/source[i%2]);
    }
}
