use super::*;

pub(super) fn divider(x:f32,gutter:f32,edge:f32)->R {R(x,edge-5.,gutter,10.0001)}

pub(super) fn ruler(pps:f64,hz:f64)->(f64,usize) {
    if pps>164. {
        let count=[1,2,5,10,15,20,30,60,120,240].into_iter()
            .find(|&n|n as f64*pps/hz>=82.).unwrap_or(240);
        let step=count as f64/hz;
        let mut parts=count.min(10);
        while parts>1 && (count%parts!=0 || step*pps/(parts as f64)<6.) {parts-=1;}
        (step,parts)
    } else {
        let step=[1.,2.,5.,10.,15.,30.,60.,120.,300.,600.,900.,1800.,3600.,7200.,14400.,28800.,86400.]
            .into_iter().find(|s|s*pps>=72.).unwrap_or_else(||(80./pps).ceil().max(1.));
        (step,if step*pps>=145.{10}else{5})
    }
}
fn limits(video:bool,h:f32)->f32 {
    if video {h.round_ties_even().clamp(34.,116.)} else {h.round_ties_even().clamp(24.,144.)}
}
pub(super) fn key(k:usize,i:usize,mini:bool)->String {
    if k==0 && mini {"compact".into()} else {format!("{k}:{i}")}
}
impl LaneState {
    pub(super) fn update_body(&mut self) {
        self.scroll_area.3=(self.tracks.bottom()-self.scroll_area.1).max(0.);
        self.limit=(self.edges.last().copied().unwrap_or(0.)-self.scroll_area.3).max(0.);
        self.vertical=self.vertical.clamp(0.,self.limit);
    }
    pub(super) fn vertical_bar(&self)->Option<(Bar,R)> {
        let body=self.scroll_area;
        if body.3<=0.||self.limit<=0.{return None}
        let bar=Bar::new(body.3,body.3,*self.edges.last()?,self.vertical,(body.3*0.5).min(18.));
        Some((bar,R(self.tracks.right(),body.1,12.,body.3)))
    }
    pub(super) fn horizontal_bar(&self,duration:f64)->(Bar,R) {
        let r=self.tracks;
        let bar=Bar::new(r.2,(duration/self.zoom)as f32,duration as f32,self.scroll as f32,25.);
        (bar,R(r.0,r.bottom(),r.2,12.))
    }
    pub(in crate::ui) fn row_height(&self,prefs:&Value,k:usize,i:usize)->f32 {
        let name=key(k,i,self.mini);
        let default=match k {0 if self.mini=>34.,0=>65.,1=>42.,_=>30.};
        if let Some((id,h))=&self.row_drag && *id==name {return *h}
        prefs["rows"][&name].as_f64().map_or(default,|h|limits(k==0,h as f32))
    }
    pub(super) fn audio_height(&self)->f32{
        if self.expanded {array(&self.index["recorded"]).len().min(2) as f32*26.} else {0.}
    }
    pub(in crate::ui) fn minimum_height(&self,prefs:&Value)->f32 {
        42.+30.+self.row_height(prefs,0,0)+self.audio_height()+30.+12.+8.
    }
    pub(in crate::ui) fn adjust_height(&mut self,id:&str,amount:f32) {
        self.row_drag=Some((id.into(),limits(id=="compact"||id.starts_with("0:"),amount)));
    }
    pub(in crate::ui) fn wheel_rows(&mut self,delta:f32) {
        if delta==0. || !delta.is_finite() {return}
        let steps=(delta.abs().round_ties_even() as usize).clamp(1,self.edges.len()+1);
        let goal=if delta<0. {
            let next=self.edges.partition_point(|&edge|edge<=self.vertical+0.01);
            self.edges.get(next+steps-1).copied().unwrap_or(self.limit)
        }else {
            let end=self.edges.partition_point(|&edge|edge<self.vertical-0.01);
            end.checked_sub(steps).map_or(0.,|i|self.edges[i])
        };
        let page=(self.scroll_area.3-8.).max(1.)*steps as f32;
        self.vertical=goal.clamp(self.vertical-page,self.vertical+page).clamp(0.,self.limit);
    }
}
impl Ui {
    pub(in crate::ui) fn save_row(&mut self,reset:Option<&str>){
        if let Some(id)=reset{
            if let Some(rows)=self.prefs["rows"].as_object_mut(){rows.remove(id);}
        }else if let Some((id,h))=self.screen.timeline.row_drag.take(){
            if !self.prefs["rows"].is_object(){self.prefs["rows"]=json!({});}
            let default=if id=="compact"{34.}else if id.starts_with("0:"){65.}else if id.starts_with("1:"){42.}else{30.};
            if h==default{
                if let Some(rows)=self.prefs["rows"].as_object_mut(){rows.remove(&id);}
            }else{self.prefs["rows"][id]=json!(h);}
        }
        self.remember();self.dirty=true;
    }
}
#[derive(Clone,Copy)]
pub(super) struct Bar { pub start:f32,pub thumb:f32,pub travel:f32 }
impl Bar {
    pub(super) fn meta(self)->Value {json!([self.start,self.thumb,self.travel])}
    pub(super) fn new(len:f32,visible:f32,total:f32,pos:f32,min:f32)->Self{
        let thumb=(len*visible/total.max(1e-6)).max(min).min(len);
        let travel=(len-thumb).max(0.);
        Self{start:travel*(pos/(total-visible).max(1e-6)).clamp(0.,1.),thumb,travel}
    }
    pub(super) fn draw(self,b:&mut Board,rect:R,vert:bool){
        let r=if vert{R(rect.0+5.,rect.1+self.start,4.,self.thumb)}
            else {R(rect.0+self.start,rect.1+3.,self.thumb,5.)};
        let id=if vert{"v_scroll"}else{"t_scroll"};
        let over=paint::emphasis(b,id);
        let idle=if vert{0.40}else{0.52};
        b.k.rect(r,b.t.muted,idle+(0.86-idle)*over,2.5);
        b.hit(rect,id,"",self.meta());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rows_have_independent_heights_and_reserve_audio(){
        let mut t=LaneState::default();
        let p=json!({"rows":{"0:0":170,"1:1":99,"3:5":0}});
        assert_eq!(t.row_height(&p,0,0),116.);
        t.mini=true;
        assert_eq!(t.row_height(&p,0,0),34.);
        assert_eq!(t.row_height(&p,1,0),42.);
        assert_eq!(t.row_height(&p,1,1),99.);
        assert_eq!(t.row_height(&p,3,5),24.);
        assert_eq!(t.row_height(&p,3,0),30.);
        t.adjust_height("compact",58.6);
        assert_eq!(t.row_height(&p,0,0),59.);
        t.index=json!({"recorded":[{},{}]});
        t.expanded=true;
        assert_eq!(t.minimum_height(&p),233.);
    }
    #[test] fn fractional_ruler_and_scroll_at_both_ends(){
        for hz in [23.976,29.97,60.,240.]{
            for pps in [0.001,25.,164.,164.1,400.,1920.]{
                let (step,parts)=ruler(pps,hz);
                assert!(step*pps>=if pps>164.{82.}else{72.});
                if pps>164. {assert!((step*hz/parts as f64-(step*hz/parts as f64).round()).abs()<1e-8);}
            }
        }
        let bar=Bar::new(400.,1.,9000.,8999.,25.);
        assert_eq!((bar.start,bar.thumb,bar.travel),(375.,25.,375.));
        let mut t=LaneState{edges:vec![144.,174.],limit:150.,scroll_area:R(0.,0.,300.,50.),..Default::default()};
        for v in [42.,84.,126.,144.,150.] {t.wheel_rows(-1.);assert_eq!(t.vertical,v);}
        t.wheel_rows(1.);assert_eq!(t.vertical,144.);
    }
}
