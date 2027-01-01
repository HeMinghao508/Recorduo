use super::*;

const HOLD:Duration=Duration::from_millis(400);
const PERIOD:Duration=Duration::from_millis(65);
fn repeat_at(due:Instant,now:Instant)->Option<Instant>{
    (now>=due).then(||if now-due>=PERIOD{now+PERIOD}else{due+PERIOD})
}
fn scroll_grip(y:f32,ratio:f32,offset:f32)->f32{
    let top=(1.-ratio)*offset;
    if (top..=top+ratio).contains(&y){y-top}else{ratio*0.5}
}
fn scroll_target(y:f32,grip:f32,ratio:f32,max:f32)->f32{
    ((y-grip)/(1.-ratio).max(0.0001)).clamp(0.,1.)*max
}
fn step_value([lo,hi,step,val]:[f64;4],key:u32)->Option<f64>{
    if ![lo,hi,step,val].into_iter().all(f64::is_finite)||hi<=lo{return None}
    if key==36{return Some(lo)}
    if key==35{return Some(hi)}
    let count=match key{33=>10.,34=>-10.,37|40=>-1.,38|39=>1.,_=>return None};
    let step=if step>0.{step}else{(hi-lo)/100.};
    // Authored values can fall between ticks. Move to the first tick in
    // the requested direction instead of skipping it on a rounding tie.
    let at=(val-lo)/step;
    let tick=if count>0.{(at+1e-8).floor()}else{(at-1e-8).ceil()};
    let value=lo+(tick+count)*step;
    value.is_finite().then(||value.clamp(lo,hi))
}
impl Ui{
    fn numeric_hit(&self,key:u32)->Option<usize>{
        if !matches!(key,33..=40)||!self.pop.menu.is_empty()||self.pt.down.is_some(){return None}
        self.hits.iter().position(|h|h.id==self.pt.focus&&h.r.2>0.&&h.r.3>0.&&
            (self.pop.dialog.is_empty()||self.pop.dialog=="pause_options"&&h.id.starts_with("slide:pause:"))&&
            (h.id.starts_with("slide:")||h.id.starts_with("dial:")&&matches!(key,37..=40)
             ||self.editing()&&matches!(h.id.as_str(),"prev"|"next"|"frame_entry")))
    }
    pub(in crate::ui) fn focused_numeric_repeat(&self,key:u32)->bool{
        !self.busy&&matches!(key,33|34|37..=40)&&self.numeric_hit(key).is_some()
    }
    pub(in crate::ui) fn set_slider(&mut self,name:&str,value:f64){
        if name=="zoom_time"{self.zoom_level(value)}
        else if name=="monitor"{self.run_action("gain",json!(value*100.))}
        else{self.numeric(name,value)}
    }
    pub(super) fn adjust_focused(&mut self,key:u32,shift:bool)->bool{
        let Some(i)=self.numeric_hit(key)else{return false};
        if self.busy{return true}
        let h=self.hits[i].clone();
        if let Some(name)=h.id.strip_prefix("dial:"){
            let step=if shift{15.}else{1.};
            let sign=if matches!(key,37|40){-1.}else{1.};
            self.numeric(name,(num(&h.meta)+step*sign).rem_euclid(360.));
        }else if let Some(name)=h.id.strip_prefix("slide:"){
            let [mut lo,mut hi,step,mut old]=std::array::from_fn(|k|num(&h.meta[k]));
            if let Some(field)=name.strip_prefix("pause:"){
                old=num(&self.pop.form[field]);
                if field=="keep"{
                    lo=0.12;
                    hi=mio_core::preferences::Preferences::gap_limit(num(&self.pop.form["minimum"]));
                }
            }
            let Some(value)=step_value([lo,hi,step,old],key)else{return true};
            if (value-old).abs()<1e-10{return true}
            self.set_slider(name,value)
        }else{
            let rate=num(&self.screen.doc["fps"]).clamp(1.,240.);
            let last=(self.duration()*rate-1.).ceil().max(0.);
            if let Some(frame)=step_value([0.,last,1.,(self.time()*rate).round().min(last)],key){
                self.seek(frame/rate,false);
                self.follow_clock();
            }
        }
        self.dirty=true;
        true
    }
    pub(super) fn start_stepper(&mut self,h:Hit){
        self.pt.focus=h.id.clone();
        self.run_action(&h.id,Value::Null);
        self.pt.repeat=Some(Instant::now()+HOLD);
        self.pt.down=Some(h);
    }
    pub(in crate::ui) fn repeat_stepper(&mut self){self.repeat_stepper_at(Instant::now())}
    fn repeat_stepper_at(&mut self,now:Instant){
        let Some(due)=self.pt.repeat else{return};
        if self.busy||!self.editing()||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty(){
            self.pt.repeat=None;return
        }
        let Some(h)=self.pt.down.as_ref().filter(|h|matches!(h.id.as_str(),"prev"|"next"))else{
            self.pt.repeat=None;return
        };
        let Some(next)=repeat_at(due,now)else{return};
        self.pt.repeat=Some(next);
        if self.hits.iter().any(|live| live.id==h.id&&live.r.contains(self.pt.x,self.pt.y)){
            let id=h.id.clone();self.run_action(&id,Value::Null)
        }
    }
    pub(super) fn scroll_widget(&mut self,h:&Hit,y:f32,begin:bool){
        let ratio=num(&h.meta[0])as f32;
        let max=num(&h.meta[1])as f32;
        let at=num(&h.meta[2])as f32;
        let cursor=(y-h.r.1)/h.r.3.max(1.);
        if begin{self.pt.drag=scroll_grip(cursor,ratio,at/max.max(0.001))as f64}
        let value=scroll_target(cursor,self.pt.drag as f32,ratio,max);
        match h.id.as_str(){
            "scroll:left"=>self.screen.left.y=value,
            "scroll:right"=>self.screen.right.y=value,
            "scroll:presets" if !self.screen.right.values["pending"].is_object()=>self.screen.right.y=value,
            "scroll:shelf"=>self.lobby.offset=value,
            "scroll:menu"=>self.pop.offset=value.round()as usize,
            "scroll:keys"=>self.scroll_shortcuts(value),
            "scroll:cursor_library"=>self.cursor_library_scroll(value),
            _=>return
        }
        self.dirty=true;
    }
}
#[cfg(test)]
mod interaction;
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn stepper_waits_400ms_then_65ms_and_skips_missed_frames(){
        let now=Instant::now();let due=now+HOLD;
        assert_eq!(repeat_at(due,now+Duration::from_millis(399)),None);
        assert_eq!(repeat_at(due,due),Some(now+Duration::from_millis(465)));
        assert_eq!(repeat_at(due,due+Duration::from_secs(1)),Some(due+Duration::from_millis(1065)));
    }
    #[test]fn scroll_thumb_holds_offset_and_clamps_track_presses(){
        for y in [0.375,0.5,0.625]{
            let grip=scroll_grip(y,0.25,0.5);
            assert_eq!(scroll_target(y,grip,0.25,800.),400.);
            assert_eq!(scroll_target(1.5,grip,0.25,800.),800.);
            assert_eq!(scroll_target(-0.1,grip,0.25,800.),0.);
        }
        assert_eq!(scroll_grip(0.9,0.25,0.),0.125);
    }
}
