use super::*;
pub(super) mod gestures;
use gestures::zoom_limit;
pub(super) fn lane(v:&Value)->usize{
    match strv(&v["kind"]){"zoom"=>1,"caption"=>2,"mark"=>3,"sound"=>4,_=>0}
}
pub(super) fn gap(doc:&Value,start:f64,duration:f64,rate:f64)->Option<f64>{
    let mut end=(start+2.5).min(duration);
    for v in array(&doc["layers"]).iter().filter(|v|lane(v)==1){
        let a=num(&v["start"]);let b=num(&v["end"]);
        if a<=start&&start<b{return None}
        if a>start{end=end.min(a)}
    }
    (end-start>=1./gestures::rate(rate)-1e-6).then_some(end)
}
const ZOOM_GAP_TIP:&str="双击添加镜头|Double-click to add zoom";
mod paint;
mod mark_gap;
mod visible;
pub(super) use visible::SpanIndex;
mod toolbar;
mod commit;
#[cfg(test)] mod contract;
#[cfg(test)]
mod zoom_tests;
mod selection;
pub(super) use selection::grip;
mod labels;
mod commands;
mod rows;
mod order;
pub(super) use order::Order;
const ROW_HANDLE: f32 = 14.;
mod wave;
mod strips;
pub(super) use strips::Strips;
impl Ui{
    pub(super) fn follow_clock(&mut self){
        let time=self.time();let t=&mut self.screen.timeline;
        if t.pps<=0.{return}
        let w=t.tracks.2 as f64/t.pps;
        if time<t.scroll||time>t.scroll+w{t.scroll=(time-w*0.12).clamp(0.,(num(&self.screen.doc["duration"])-w).max(0.));self.dirty=true;}
    }
    pub(super) fn track_time(&self,x:f32)->f64{
        let t=&self.screen.timeline;
        (t.scroll+(x-t.tracks.0)as f64/t.pps.max(0.001)).clamp(0.,self.duration())
    }
    pub(super) fn zoom(&mut self,factor:f64,at:f32){
        let n=self.duration();let rate=num(&self.screen.doc["fps"]);
        let time=self.track_time(at);
        let t=&mut self.screen.timeline;
        // Keep the clamped anchor's position, even over the ruler gutters.
        // Another wheel or pointer message can arrive before the next draw.
        let position=(time-t.scroll)*t.zoom;
        let had_bar=t.zoom>1.;
        t.zoom=(t.zoom*factor).clamp(1.,zoom_limit(n,rate,t.tracks.2));
        // Reciprocal wheel steps may finish a few ulps above exact fit.
        // Normalize before deciding bar visibility, track height and scroll.
        if t.zoom - 1. <= 1e-12 { t.zoom = 1.; }
        if had_bar!=(t.zoom>1.)&&t.tracks.2>0.{
            // Fit leaves a 2-DIP inset in place of the 12-DIP scroll bar.
            t.tracks.3+=if had_bar{10.}else{-10.};
            t.update_body();
        }
        t.pps=t.tracks.2 as f64*t.zoom/n.max(0.01);
        t.scroll=(time-position/t.zoom).clamp(0.,(n-n/t.zoom).max(0.));
        self.dirty=true;
    }
    pub(super) fn span(&self,l:usize,i:usize)->Option<&Value>{
        selection::span(&self.screen.doc,l,i)
    }
    pub(super) fn selected(&self)->Value{
        Value::Array(self.screen.timeline.selection.iter().map(|&(lane,index)|json!({"lane":lane,"index":index})).collect())
    }
    pub(super) fn choose(&mut self,l:usize,i:usize,ctrl:bool,shift:bool){
        selection::choose(&self.screen.doc,&mut self.screen.timeline.selection,l,i,ctrl,shift);
        // Ctrl removing an item ends the click before selected_panel runs.
        if ctrl&&!self.screen.timeline.selection.contains(&(l,i)){self.load_panel()}
        self.screen.stage_pending=true;self.dirty=true;
    }
    pub(super) fn selected_panel(&mut self,lane:usize){
        self.show_panel(["video","zoom","caption","mark","mix"][lane.min(4)],false);
    }
    pub(super) fn timeline(&mut self,b:&mut Board,area:R){
        let now=self.time();let duration=self.duration().max(0.01);
        let rate=match num(&self.screen.doc["fps"]){v if (1.0..=240.0).contains(&v)=>v,_=>30.};
        // A temporary empty layer list (e.g. the auto-zoom offer) can be
        // drawn without changing the editor revision. Never use old offsets.
        if self.screen.spans.lengths_changed(&self.screen.doc) {
            self.screen.timeline.row_counts=self.screen.spans.rebuild(&self.screen.doc);
        }
        let gutter=self.timeline_toolbar(b,area,now,duration,rate);
        // The transport spans the panel. The strip below it is inset 8 DIP
        // on both sides and at its foot, independently of the scrollbar.
        let area=R(area.0+8.,area.1,area.2-16.,area.3-8.);

        let doc=&self.screen.doc;
        let drag=self.drag().to_owned();
        let t=&mut self.screen.timeline;
        let tracks=R(area.0+gutter,area.1+72.,(area.2-gutter-13.).max(2.),area.3-72.-if t.zoom>1.{12.}else{2.});
        let rail=R(tracks.0,area.1+42.,tracks.2,30.);
        t.rail=rail;t.tracks=tracks;
        t.zoom=t.zoom.max(1.);
        t.pps=tracks.2 as f64*t.zoom/duration;
        t.scroll=t.scroll.clamp(0.,(duration-duration/t.zoom).max(0.));
        let pps=t.pps;let origin=t.scroll;
        let px=|sec:f64|tracks.0+((sec-origin)*pps)as f32;

        b.hit(rail,"scrub","",if access::listening(){json!([0.,duration,1./rate,now])}else{Value::Null});
        b.name("scrub","时间线位置|Timeline position",access::Kind::Slider);
        let inner=R(area.0,tracks.1,area.2,tracks.3);
        paint::ruler(b,rail,pps,rate,origin);
        b.hit(inner,"scrub_area","",Value::Null);
        let video_h=t.row_height(&self.prefs,0,0);
        let rows=t.row_counts;
        t.layout_rows(&self.prefs,inner);
        let body=t.scroll_area;
        t.painted=t.viewport_key();
        t.reads.begin(&t.index);
        t.strips.begin(b.k,doc["revision"].as_u64().unwrap_or(0));
        let mut dividers=Vec::new();
        let hover_id=paint::hover_clip(b);
        let mut hover=None;

        let dragging=drag.starts_with("clip:")&&self.pt.moved;
        let moving=dragging||t.pending_shift.is_some();
        let shift=if dragging{
            gestures::drag_shift(strv(&self.pt.st["grip"]),self.pt.drag)
        }else{t.pending_shift.unwrap_or_default()};
        let selected_ids=(t.selection.len()>16).then(||t.selection.iter().copied()
            .collect::<std::collections::HashSet<_>>());
        // Row positions come from one shared projection for painting, input
        // and keyboard navigation. Iterate visible rows, then each lane's
        // candidate spans once even if its rows are no longer adjacent.
        let first=t.edges.partition_point(|&edge|edge<t.vertical);
        let visible=(first..t.edges.len()).filter_map(|n|t.row_at(n));
        let mut active=[false;5];
        for (k,i) in std::iter::once((0,0)).chain(visible) {
            let Some(line)=t.row_rect(k,i) else{continue};
            let bounds=if k==0{inner}else{body};
            if line.1>=bounds.bottom(){break}
            if line.bottom()<bounds.1||bounds.3<=0.{continue}
            let (y,h)=(line.1,line.3);
            active[k]=true;
            b.k.clip(bounds);b.clip=Some(bounds);
            paint::title(b,k,i,R(inner.0,y,gutter,h));
            // Let the clips define the rows. Empty time stays on the workspace.
            b.k.rect(R(tracks.0,y+h-0.5,tracks.2,1.),b.t.edge,0.25,0.);
            let id=format!("row_size:{}",rows::key(k,i,t.mini));
            let over=paint::emphasis(b,&id);
            let grip=rows::divider(inner.0,gutter,y+h);
            if over>0. {
                b.k.rect(R(grip.x()-5.,y+h-2.,10.,2.),0x579bff,over,1.);
            }
            if y+h<=bounds.bottom(){
                dividers.push((grip.intersect(bounds),id,if k==0{video_h}else{h}));
            }
            if k==1 {
                let band=R(tracks.0,y,tracks.2,h);
                b.hit(band,"zoom_gap",ZOOM_GAP_TIP,Value::Null);
            }
            b.k.pop();b.clip=None;
        }
        if active[3] {
            b.k.clip(body);b.clip=Some(body);
            self.screen.spans.paint_mark_gap(b,t,body);
            b.k.pop();b.clip=None;
        }
        for k in 0..5{
            if !active[k]{continue}
            let video=k==0;
            let bounds=if video{R(inner.0,inner.1,inner.2,body.1-inner.1)}else{body};
            let viewport=R(tracks.0,bounds.1,tracks.2,bounds.3);
            b.k.clip(R(viewport.0-1.,viewport.1,viewport.2+2.,viewport.3));
            b.clip=Some(viewport);
            let mut previews=Vec::new();
            let source=num(&doc["sourceDuration"]);
            let clips=array(&doc[if video{"clips"}else{"layers"}]);
            for n in self.screen.spans.candidates(k,origin,tracks.2,pps,shift){
                let c=&clips[n];
                let i=if video{n}else{num(&c["index"])as usize};
                let start=num(&c["start"]);let end=num(&c["end"]);
                let row=(num(&c["row"])as usize).min(rows[k]-1);
                let Some(line)=t.row_rect(k,row) else{continue};
                let (row_y,h)=(line.1,line.3);
                if row_y>bounds.bottom()||row_y+h<=bounds.1{continue}
                let rect=paint::bounds(px(start),px(end),row_y,h);
                if !moving&&(rect.right()<=viewport.0||rect.0>=viewport.right()){continue}
                let selected=selected_ids.as_ref().map_or_else(
                    ||t.selection.contains(&(k,i)),|ids|ids.contains(&(k,i)));
                let clip=paint::Clip{k,i,c,rect,shift:[0.;2],selected};
                if selected&&moving{
                    let rect=paint::bounds(px(start+shift[0]),px(end+shift[1]),row_y,h);
                    // Only the primary track needs a placeholder for ripple/reorder.
                    // A free layer moves once, at full opacity, including its waveform.
                    if video {let _=clip.show(t,b,viewport,source,None,"");}
                    previews.push(paint::Clip{k,i,c,rect,shift,selected});
                    if video {clip.shade(b,viewport,0.82);}
                }else if let Some(grip)=clip.show(t,b,viewport,source,None,&hover_id){
                    hover=Some(grip)
                }
            }
            if !previews.is_empty(){
                let layer=if video {b.k.opacity_layer(viewport.pad(-1.),0.82)}else{None};
                let ghost=video.then_some(if layer.is_none(){0.82}else{1.});
                for new in previews{
                    if let Some(grip)=new.show(t,b,viewport,source,ghost,""){hover=Some(grip)}
                }
            }
            b.k.pop();b.clip=None;
        }
        // Draw order must not let the next title steal the lower 5 DIP.
        for (grip,id,h) in dividers {
            if drag==id{paint::hint(b,area,area.0,&format!("{h:.0} px"))}
            b.hit(grip,&id,"拖动调整轨道高度，双击恢复默认|Drag to resize track · Double-click to reset",json!(h));
        }
        t.strips.finish();
        if let Some((bar,r))=t.vertical_bar(){
            bar.draw(b,r,true);
        }
        if let Some(g)=&self.pt.gesture{
            if let Some(mark)=g.guide{
                let x=px(mark);if x>=rail.0&&x<=rail.right(){
                    b.k.line(x,rail.1+14.,x,tracks.bottom(),if g.slot.is_some(){3.}else{1.5},0xffd084,1.);
                }
            }
            if self.pt.moved&&drag.starts_with("clip:"){
                let text=if let Some(slot)=g.slot{
                    format!("{} {}",tr("插入位置|Insert at",b.lang),slot+1)
                }else{
                    let edge=g.grab[usize::from(self.pt.st["grip"]=="right")];
                    labels::frames(edge+self.pt.drag,rate)
                };
                paint::hint(b,area,self.pt.x,&text)
            }
            if let Some(area)=g.marquee{b.k.rect(area,0x4886ff,40./255.,0.);b.k.edge(area,0x579bff,1.,0.,1.);}
        }
        // The review follows the original clip clock. Only visit cuts in the viewport.
        let plan=&self.screen.review;
        let cuts=array(&plan["cuts"]);
        let first=cuts.partition_point(|cut|num(&cut[1])<=origin);
        let video=t.row_rect(0,0).unwrap_or_default();
        let band=R(tracks.0,video.1+2.,tracks.2,video.3-4.).intersect(tracks);
        for (i,cut) in cuts.iter().enumerate().skip(first){
            let x=px(num(&cut[0])).max(tracks.0);
            if x>=tracks.right(){break}
            let width=(px(num(&cut[1])).min(tracks.right())-x).max(1.).min(tracks.right()-x);
            let (fill,alpha,edge)=if flag(&plan["chosen"][i]){(0xe04856,0x66 as f32/255.,0xff7a7a)}
                else{(0x2cb68c,0x34 as f32/255.,0x4ddead)};
            if band.3<=0.{break}
            let r=R(x,band.1,width,band.3);
            b.k.rect(r,fill,alpha,0.);
            b.k.rect(R(r.0,r.1,width,3.),edge,1.,0.);
            if plan["selected"]==i{b.k.edge(r,b.t.text,1.,0.,1.5)}
        }
        if let [Some(a),Some(z)]=t.range{
            let x=px(a.min(z)).max(rail.0);let end=px(a.max(z)).min(rail.right());
            if x<end{
                b.k.rect(R(x,rail.1,end-x,rail.3+tracks.3),0x579bff,30./255.,0.);
                b.k.rect(R(x,rail.bottom()-5.,end-x,3.),0x579bff,162./255.,0.);
            }
        }
        for sec in t.range.into_iter().flatten(){
            let x=px(sec);if x>=rail.0&&x<=rail.right(){
                b.k.line(x,rail.1+17.,x,tracks.bottom(),1.,0x579bff,1.);
                b.k.rect(R(x-2.,rail.1+16.,4.,13.),0x579bff,1.,1.);
            }
        }
        if let Some(hover)=hover{hover.draw(b,tracks,body)}
        if self.pt.moved&&drag.starts_with("row:"){t.paint_drop(b,&drag,self.pt.y)}
        if t.zoom>1.{
            let (bar,r)=t.horizontal_bar(duration);
            bar.draw(b,r,false)
        }
    }
    pub fn counter(&self)->Option<crate::view::Counter>{
        if self.screen.recording_arrival.is_some(){return None}
        if !self.editing()||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty(){return None}
        Some(crate::view::Counter{rect:self.screen.timeline.counter,dpi:self.dpi,value:clock(self.time()),color:Theme::new(self.light()).text})
    }
    pub fn stroke(&self)->Option<Stroke>{self.indicator(false)}
    pub fn guide(&self)->Option<Stroke>{self.indicator(true)}
    fn indicator(&self,hover:bool)->Option<Stroke>{
        if self.screen.recording_arrival.is_some(){return None}
        if !self.editing()||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty(){return None}
        let t=&self.screen.timeline;
        let r=t.rail;
        let grabbed=self.pt.gesture.as_ref().filter(|g| self.pt.moved&&self.drag().starts_with("clip:")
            &&g.item.is_some_and(|(lane,_)|lane!=0));
        let head=r.0+((grabbed.map_or(self.time(),|g|g.time)-t.scroll)*t.pps)as f32;
        let x=if hover&&grabbed.is_some(){
            let preview=r.0+((self.time()-t.scroll)*t.pps)as f32;
            if (preview-head).abs()<3.{return None}
            preview
        }else if hover{
            if self.pt.down.is_some()||t.pps<=0.||!(self.pt.hover.starts_with("clip:")||
                matches!(self.pt.hover.as_str(),"scrub"|"scrub_area"|"zoom_gap"))||
                (self.pt.x-head).abs()<3.{return None}
            self.pt.x
        }else{head};
        if x<r.0-0.5||x>r.right()+0.5||r.2<=0.{return None}
        let d=self.dpi;
        // Show frame numbers while seeking or comparing positions on the
        // ruler. A moving playhead in the body only needs a translated line.
        let hint=matches!(self.drag(),"scrub"|"range")||
            (self.pt.down.is_none()&&self.pt.hover=="scrub"&&r.contains(self.pt.x,self.pt.y));
        let label=if hint{
            labels::frames(if hover{self.track_time(x)}else{self.time()},num(&self.screen.doc["fps"]))
        }else{String::new()};
        let w=if hint{(14.+7.9*label.len()as f32).max(74.)}else{0.};
        let preferred=|x:f32,width:f32|if x+width+10.<=r.right(){x+10.}else{x-width-10.};
        let mut left=if hint{preferred(x,w)}else{x};
        let mut hint_y=2.;
        if hint&&hover&&head>=r.0&&head<=r.right(){
            let head_time=labels::frames(self.time(),num(&self.screen.doc["fps"]));
            let width=(14.+7.9*head_time.len()as f32).max(74.);
            let fixed=preferred(head,width);
            let clear=|v:f32|v>=r.0&&v+w<=r.right()&&(v>=fixed+width+3.||v+w+3.<=fixed);
            if !clear(left){
                let flip=if left>x{x-w-10.}else{x+10.};
                if clear(flip){left=flip}else{hint_y=26.}
            }
        }
        let head=(x*d).round();
        Some(Stroke{hover,dark:!self.light(),hint_y,head,top:r.1*d,height:((t.tracks.bottom()-r.1)*d).round().clamp(1.,8192.)as u32,left:if hint{left*d}else{head},width:w*d,scale:d,label})
    }
}

