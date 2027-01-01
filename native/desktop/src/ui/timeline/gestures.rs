use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(in crate::ui) struct Gesture{
    scroll:f64, vertical:f32, before:Vec<(usize,usize)>,range:[Option<f64>;2],pub(super) time:f64,
    pub(super) press:f64,pub(in crate::ui) additive:bool,pub(in crate::ui) extending:bool,
    pub(in crate::ui) insert_zoom:bool,
    pub(super) grab:[f64;2],pub(super) slot:Option<usize>,
    edges:Vec<f64>,moving:Vec<f64>,limits:[f64;2],pub(in crate::ui) guide:Option<f64>,
    pub(in crate::ui) marquee:Option<R>,pub(in crate::ui) item:Option<(usize,usize)>,
}
#[cfg(test)]
impl Gesture{
    pub(super) fn snap_targets(&self)->usize{self.edges.len()}
}
fn nearest(sorted:&[f64],moving:&[f64],delta:f64,epsilon:f64)->Option<(f64,f64)>{
    let mut best=epsilon;
    let mut pick=None;
    for edge in moving{
        let goal=edge+delta;
        let i=sorted.partition_point(|t|*t<goal);
        for &t in &sorted[i.saturating_sub(1)..(i+1).min(sorted.len())]{
            let distance=(t-goal).abs();
            if distance<=best{pick=Some((t-edge,t));best=distance}
        }
    }
    pick
}
pub(super) fn rate(hz:f64)->f64{if (1.0..=240.).contains(&hz){hz}else{30.}}
pub(in crate::ui) fn zoom_limit(duration:f64,hz:f64,width:f32)->f64{
    (duration*rate(hz)*36./(width as f64).max(1.)).ceil().max(2.)
}
fn span_for(v:&Value)->[f64;2]{[num(&v["start"]),num(&v["end"])]}
pub(super) fn drag_shift(grip:&str, delta:f64)->[f64;2]{
    match grip{"right"=>[0.,delta],"left"=>[delta,0.],_=>[delta;2]}
}
pub(in crate::ui) fn at_frame(time:f64,duration:f64,hz:f64)->f64{
    if time>=duration{return duration}
    ((time*rate(hz)).round()/rate(hz)).clamp(0.,duration)
}
impl LaneState{
    pub(in crate::ui) fn edit_range(&self)->Option<(f64,f64)>{
        match self.range{
            [Some(a),Some(z)] if z-a>1e-7=>Some((a,z)),
            _=>None
        }
    }
    pub(in crate::ui) fn begin_item_selection(&mut self){
        // Preserve an unfinished in/out marker, but disarm ripple deletion.
        if self.edit_range().is_some(){self.range=[None,None]}
    }
    fn restore_gesture(&mut self,g:Gesture)->f64{
        self.scroll=g.scroll;self.vertical=g.vertical;self.selection=g.before;self.range=g.range;
        g.time
    }
}
impl Ui{
    pub(in crate::ui) fn remember_selection(&mut self){
        let t=&self.screen.timeline;
        self.pt.gesture=Some(Gesture{scroll:t.scroll,vertical:t.vertical,before:t.selection.clone(),range:t.range,time:self.time(),
            additive:self.pt.mouse_ctrl,extending:self.pt.mouse_shift,press:self.track_time(self.pt.origin[0]),..Default::default()})
    }
    pub(in crate::ui) fn restore_selection(&mut self){
        if let Some(g)=self.pt.gesture.take(){
            self.screen.clock=self.screen.timeline.restore_gesture(g);
        }
    }
    pub fn middle_down(&mut self,x:f32,y:f32)->bool{
        let t=&self.screen.timeline;
        if !self.editing()||self.busy||!self.drag().is_empty()||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty()
            ||x<t.tracks.0||x>=t.tracks.right()||y<t.rail.1||y>=t.tracks.bottom(){return false}
        self.pause();
        self.pt.down=Some(Hit{id:"pan".into(),..Default::default()});
        self.pt.origin=[x,y];self.pt.moved=false;
        self.remember_selection();
        true
    }
    pub(in crate::ui) fn pan(&mut self,dx:f32,dy:f32){
        let Some(g)=&self.pt.gesture else{return};
        let duration=self.duration();let t=&mut self.screen.timeline;
        t.scroll=(g.scroll-dx as f64/t.pps.max(0.001)).clamp(0.,duration*(1.-1./t.zoom));
        t.vertical=(g.vertical-dy).clamp(0.,t.limit);
        self.dirty=true;
    }
    pub(in crate::ui) fn scroll_grab(&mut self,h:&Hit,x:f32,y:f32,begin:bool){
        let vertical=h.id=="v_scroll";
        let Some(g)=&self.pt.gesture else{return};
        let [a,size,travel]=std::array::from_fn(|i|num(&h.meta[i])as f32);
        if travel<=0.{return}
        let [ox,oy]=self.pt.origin;
        let press=if vertical{oy-h.r.1}else{ox-h.r.0};
        let grabbed=(a..=a+size).contains(&press);
        if grabbed&&begin{return}
        let duration=self.duration();let t=&mut self.screen.timeline;
        if vertical{
            let scale=t.limit/travel.max(1.);
            let at=if grabbed{g.vertical+(y-oy)*scale}else{(y-h.r.1-size*0.5)*scale};
            t.vertical=at.clamp(0.,t.limit);
        }else{
            // The minimum thumb width affects only a thumb drag. A track
            // press centers the time under the pointer on the whole ruler.
            let visible=duration/t.zoom;
            let extent=(duration-visible).max(0.);
            let at=if grabbed{g.scroll+(x-ox)as f64*extent/travel as f64}
                else{(x-h.r.0)as f64*duration/h.r.2 as f64-visible*0.5};
            t.scroll=at.clamp(0.,extent);
        }
        self.dirty=true;
    }
    pub(in crate::ui) fn auto_pan(&mut self){self.pan_tick(Instant::now())}
    pub(super) fn pan_tick(&mut self,now:Instant){
        let id=self.drag();
        if !(id=="scrub"||self.pt.moved&&(id.starts_with("clip:")||matches!(id,"range"|"zoom_gap"|"scrub_area"))){
            self.screen.timeline.pan_at=None;return
        }
        let duration=self.duration();
        let t=&mut self.screen.timeline;
        let x=self.pt.x;let y=self.pt.y;
        let dx=(x-x.clamp(t.tracks.0,t.tracks.right())).clamp(-42.,42.);
        if dx==0.||t.zoom<=1.{t.pan_at=None;return}
        if now.saturating_duration_since(*t.pan_at.get_or_insert(now))<Duration::from_millis(24){return}
        let scroll=(t.scroll+dx as f64/t.pps).clamp(0.,duration*(1.-1./t.zoom));
        if scroll==t.scroll {t.pan_at=None;return}
        t.pan_at=Some(now);t.scroll=scroll;self.dirty=true;
        self.hover(x,y);
    }
    pub(in crate::ui) fn zoom_position(&self)->f32{
        let t=&self.screen.timeline;let x=t.tracks.0+((self.time()-t.scroll)*t.pps)as f32;
        if x>=t.tracks.0&&x<=t.tracks.right(){x}else{t.tracks.x()}
    }
    pub(in crate::ui) fn zoom_level(&mut self,v:f64){
        let full=zoom_limit(self.duration(),num(&self.screen.doc["fps"]),self.screen.timeline.tracks.2);
        self.zoom(full.powf(v.clamp(0.,1.))/self.screen.timeline.zoom,self.zoom_position());
    }
    pub(in crate::ui) fn range_time(&self,x:f32)->f64{
        at_frame(self.track_time(x),self.duration(),num(&self.screen.doc["fps"]))
    }
    pub(in crate::ui) fn drag_items(&mut self,dx:f32,x:f32,alt:bool){
        let doc=&self.screen.doc;
        let t=&self.screen.timeline;
        let duration=self.duration();
        let fps=rate(num(&doc["fps"]));
        let grip=strv(&self.pt.st["grip"]);
        let Some(g)=self.pt.gesture.as_mut()else{return};
        let Some((lane_id,index))=g.item else{return};
        let raw=dx as f64/t.pps.max(0.001)+t.scroll-g.scroll;
        if grip=="body"&&lane_id==0{
            // The original drag ghost follows the pointer. The insertion
            // guide follows whole clip midpoints, independent of snapping.
            let clips=array(&doc["clips"]);
            let at=t.scroll+(x-t.tracks.0)as f64/t.pps.max(0.001);
            let slot=clips.partition_point(|v|{let [a,z]=span_for(v);(a+z)*0.5<=at});
            self.pt.drag=raw;
            g.guide=Some(clips.get(slot).map_or(duration,|v|num(&v["start"])));
            g.slot=Some(slot);
            self.dirty=true;
            return
        }
        if g.edges.is_empty(){
            // Use the editor's own source handles and common 40 ms minimum.
            // This lookup happens once per drag and never waits for a worker.
            let Ok(editor)=self.host.editor.try_lock() else{return};
            let Some(editor)=editor.as_ref().filter(|e|doc["revision"]==e.revision)else{return};
            let project=editor.history.current();
            let mut selected=HashSet::with_capacity(t.selection.len());
            let mut spans=Vec::with_capacity(t.selection.len());
            for &(l,i) in &t.selection {
                let Some(id)=(crate::selection::Selection{lane:l,index:i}).item()else{return};
                let Some(span)=project.span(id)else{return};
                if (l,i)==(lane_id,index){g.grab=[span.start,span.end]}
                selected.insert((l,i));
                spans.push(span);
                if grip!="right"{g.moving.push(span.start)}
                if grip!="left"{g.moving.push(span.end)}
            }
            use mio_core::editing::Grip;
            let side=match grip{"left"=>Grip::Left,"right"=>Grip::Right,_=>Grip::Body};
            g.limits=[project.constrain(&spans,side,-f64::MAX),project.constrain(&spans,side,f64::MAX)];
            g.edges.extend([0.,duration,g.time]);
            for (video,field) in [(true,"clips"),(false,"layers")]{
                for (i,v)in array(&doc[field]).iter().enumerate(){
                    let item=if video{(0,i)}else{(lane(v),num(&v["index"])as usize)};
                    if !selected.contains(&item){g.edges.extend(span_for(v))}
                }
            }
            g.edges.sort_by(f64::total_cmp);
            g.edges.dedup();
        }
        let snap=if t.no_snap||alt{None}else{nearest(&g.edges,&g.moving,raw,7./t.pps.max(0.001))};
        let basis=g.grab[usize::from(grip=="right")];
        let delta=snap.map_or_else(||((basis+raw)*fps).round()/fps-basis,|s|s.0);
        self.pt.drag=delta.clamp(g.limits[0],g.limits[1]);
        g.guide=snap.filter(|s|(s.0-self.pt.drag).abs()<=1e-7).map(|s|s.1);
        // Keep the preview on the grabbed point, including when snapping or
        // auto-panning. The original head stays visible until the edit lands.
        let mut at=if grip=="body"{g.press}else{basis}+self.pt.drag;
        if lane_id==0{at=at.clamp(g.grab[0],(g.grab[1]-1./fps).max(g.grab[0]))}
        let time=at_frame(at,duration,fps);
        if (time-self.time()).abs()>1e-7{self.seek(time,true)}
        self.dirty=true;
    }
    pub(in crate::ui) fn marquee(&mut self,x:f32,y:f32){
        let Some(g)=self.pt.gesture.as_mut()else{return};
        let t=&mut self.screen.timeline;
        let oy=self.pt.origin[1];let ox=t.tracks.0+((g.press-t.scroll)*t.pps)as f32;
        let area=R(ox.min(x),oy.min(y),(x-ox).abs().max(1.),(y-oy).abs().max(1.)).intersect(t.tracks);
        g.marquee=Some(area);
        let video=t.row_rect(0,0).is_some_and(|r|oy>=r.1&&oy<r.bottom());
        let mut ids=if g.additive{g.before.clone()}else{vec![]};
        ids.retain(|v|(v.0==0)==video);
        // Include all crossed times, even after auto-pan hides earlier spans.
        // Vertical bounds are clipped to visible rows, including partial rows.
        let to=(t.scroll+(x-t.tracks.0)as f64/t.pps).clamp(0.,num(&self.screen.doc["duration"]));
        let (low,high)=(to.min(g.press),to.max(g.press));
        let mut seen:HashSet<_>=ids.iter().copied().collect();
        for (i,row)in array(&self.screen.doc[if video{"clips"}else{"layers"}]).iter().enumerate(){
            if num(&row["start"])>=high||num(&row["end"])<=low{continue}
            let id=if video{(0,i)}else{
                let l=lane(row);let n=num(&row["row"])as usize;
                if l==0{continue}
                let Some(line)=t.row_rect(l,n)else{continue};
                let visible=line.intersect(t.scroll_area);
                if visible.3<=0.||visible.bottom()<area.1||visible.1>area.bottom(){continue}
                (l,num(&row["index"])as usize)
            };
            if seen.insert(id){ids.push(id)}
        }
        t.selection=ids;self.dirty=true;
    }
    pub(in crate::ui) fn mark_range(&mut self,index:usize){
        let pos=at_frame(self.time(),self.duration(),num(&self.screen.doc["fps"]));let range=&mut self.screen.timeline.range;
        if range[1-index].is_some_and(|other|if index==0{other<=pos}else{other>=pos}){range[1-index]=None;}
        range[index]=Some(pos);
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn item_selection_disarms_ripple_delete_and_escape_restores_it(){
        let range=[Some(1.),Some(3.)];
        let mut t=LaneState{range,..Default::default()};
        let before=Gesture{range,before:vec![(1,2)],time:2.5,..Default::default()};
        t.begin_item_selection();t.selection=vec![(3,4)];
        assert_eq!(t.edit_range(),None);
        assert_eq!(t.range,[None,None]);
        assert_eq!(t.restore_gesture(before),2.5);
        assert_eq!(t.edit_range(),Some((1.,3.)));
        assert_eq!(t.selection,vec![(1,2)]);
    }
    #[test]fn partial_markers_survive_selection_without_arming_ripple_delete(){
        for range in [[Some(1.),None],[None,Some(2.)],[Some(2.),Some(2.)]]{
            let mut t=LaneState{range,..Default::default()};
            t.begin_item_selection();
            assert_eq!(t.range,range);
            assert_eq!(t.edit_range(),None);
        }
    }
    #[test]fn snap_to_nearest_and_ignore_distant_edges(){
        assert_eq!(nearest(&[0.,1.,2.,5.],&[0.5,1.75],0.24,0.05),Some((0.25,2.)));
        assert_eq!(nearest(&[1.,2.],&[0.5],0.,0.49),None);
        assert_eq!(nearest(&[],&[0.5],0.,0.49),None);
    }
    #[test]fn frame_grid_and_zoom_fallback(){
        assert_eq!(zoom_limit(10.,60.,1080.),20.);
        assert_eq!(zoom_limit(10.,f64::NAN,1080.),10.);
        assert_eq!(zoom_limit(0.01,30.,1920.),2.);
        assert_eq!(at_frame(0.5/30.,1.,30.),1./30.);
        assert_eq!(at_frame(-1.,1.,30.),0.);
        assert_eq!(at_frame(3.,1.,30.),1.);
    }
}

