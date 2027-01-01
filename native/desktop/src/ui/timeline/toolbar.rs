//! Measure the center clocks with the same DirectWrite family and size as
//! the actual layout. Collapse the heading and hints, then track mode,
//! before shortening the core commands to icons.
use super::*;

#[derive(Debug)]
struct Layout{counter:f32,add:f32,suggest:f32,view:f32,heading:f32,zoom:f32}
const FIXED:f32=4.+17.+31.; // Leading gap, separator and Split.
const HEADING:&str="时间轴|Timeline";
const ADD:&str="添加图层|Add layer";
const PROMPT:&str="添加自动运镜|Add auto zoom";
const VIEW:&str="缩略图|Filmstrip";
fn layout(width:f32,counter:f32,can_suggest:bool,text:impl Fn(&str)->f32)->Layout{
    let room=width*0.5-59.-counter-16.;
    // MenuTrigger reserves 9 + 15 + 8 + label + 9 + 10 + 9. Leave
    // room for the leading gap, separator and Split in every layout.
    let add=text(ADD).min(80.)+60.;
    let prompt=text(PROMPT)+40.;
    let view=text(VIEW).min(72.)+60.;
    let heading=text(HEADING)+12.;
    let add=if room>=add+FIXED+31.{add}else{31.};
    let suggest=if can_suggest&&room>=add+FIXED+prompt{prompt}else{31.};
    let remaining=room-add-suggest-FIXED;
    let view=if remaining>=view{view}else{0.};
    let heading=if view>0.&&remaining>=view+heading{heading}else{0.};
    let zoom=(width*0.5-counter-174.).clamp(40.,110.);
    Layout{counter,add,suggest,view,heading,zoom}
}

fn zoom_slider(b:&mut Board,r:R,value:f64){
    let id="slide:zoom_time";
    // Keep the same grab area and value mapping as the other sliders.
    let (over,press,_)=b.anim(id,None);
    let x=range::thumb(r,value as f32).x();
    let start=range::thumb(r,0.).x();
    let end=range::thumb(r,1.).x();
    let rail=R(start,r.y()-1.5,end-start,3.);
    b.k.rect(rail,b.t.track,b.opacity,1.5);
    if x>start{b.k.rect(R(start,rail.1,x-start,rail.3),b.t.selected,b.opacity,1.5)}
    let radius=6.+over+0.5*press;
    b.k.circle(x,r.y(),radius+0.8,0,0.12*b.opacity);
    b.k.circle(x,r.y(),radius,0xffffff,b.opacity*(0.72+0.18*over+0.10*press));
    b.hit(r,id,"",json!([0.,1.,0.01,value]));
    b.name(id,"时间线缩放|Timeline zoom",access::Kind::Slider);
}

impl Ui {
    fn timeline_hints(&self)->String{
        [("trimLeft","trimRight","裁剪|Trim"),("mark_in","mark_out","选区|Range")]
            .iter().filter_map(|&(a,b,title)|{
                let (a,b)=(self.shortcut(a),self.shortcut(b));
                (!a.is_empty()&&!b.is_empty()).then(||format!("{a} / {b}  {}",self.text(title)))
            }).collect::<Vec<_>>().join("     ")
    }
    fn mode_button(&self,b:&mut Board,r:R){
        let label=if self.screen.timeline.mini{"紧凑|Compact"}else{VIEW};
        let face=format!("\u{e8b9}{}",tr(label,b.lang));
        b.button(r,"mini",&face,0,"轨道视图|Track view",Value::Null);
    }
    pub(super) fn timeline_toolbar(&mut self,b:&mut Board,area:R,now:f64,duration:f64,rate:f64)->f32{
        let can_suggest=flag(&self.screen.doc["canSuggest"])&&!self.screen.spans.has_zooms();
        let counter=b.k.text_width(&clock(duration),12.,false)
            .max(b.k.text_width(&clock(now),12.,true)).max(66.)+4.;
        let plan=layout(area.2,counter,can_suggest,|s|{
            let small=s==HEADING;
            b.k.text_width(tr(s,b.lang),if small{12.}else{13.},small)
        });
        let Layout{counter,add,suggest,zoom:zw,..}=plan;
        let y=area.1+7.;let mid=area.x();let mut x=area.0+11.;
        if plan.heading>0.{
            b.txt(R(x+2.,y,plan.heading-2.,28.),HEADING,12.,true,0,b.t.muted);
            x+=plan.heading;
        }
        if plan.view>0.{
            self.mode_button(b,R(x,y,plan.view,28.)); x+=plan.view;
        }
        x+=4.;
        let help=if can_suggest{
            "放大点击位置和文字输入区域，可一次撤销。|Zoom in on clicks and typing. Undo all shots in one step."
        }else{"自动运镜|Auto zoom"};
        for (id,label,width,tip) in [
            ("add",if add>31.{"\u{e710}添加图层|Add layer"}else{"\u{e710}"},add,ADD),
            ("suggest",if suggest>31.{"\u{e945}添加自动运镜|Add auto zoom"}else{"\u{e945}"},suggest,help),
            ("split","\u{e8c6}",31.,"分割|Split")]{
            if x+width>mid-59.-counter-3.{break}
            let height=if matches!(id,"add"|"suggest"){28.}else{31.};
            let r=R(x,y+14.-height*0.5,width,height);
            b.button(r,id,label,0,&self.shortcut_tip(tip,id),Value::Null);
            if id=="suggest"&&can_suggest&&self.screen.suggest_hint{
                b.k.circle(r.right()-4.,r.1+4.,2.75,0xff4d49,b.opacity);
            }
            x+=width;
            if id=="add"{b.k.rect(R(x+8.,y+5.,1.,18.),b.t.edge,1.,0.);x+=17.}
        }
        let r=R(mid-59.-counter,y,counter,28.);
        self.screen.timeline.counter=r;
        paint::button_hover(b,r.center(r.2,24.),"frame_entry");
        b.hit(r,"frame_entry","按帧定位|Go to frame",Value::Null);
        b.name("frame_entry","按帧定位|Go to frame",access::Kind::Button);
        if self.screen.recording_arrival.is_some()||!self.pop.dialog.is_empty()||!self.pop.menu.is_empty(){
            b.txt(r,&clock(now),12.,true,2,b.t.text);
        }
        let mut button=|id:&str,x:f32,w:f32,label:&str,tip:&str,style:u8|{
            let mut hint=self.shortcut_tip(tip,id);
            if id=="fit"&&plan.view<=0.{
                hint.push_str(tr(" · 右键切换轨道视图| · Right-click for track view",b.lang));
            }
            b.button(R(x,y+14.-w*0.5,w,w),id,label,style,&hint,Value::Null)
        };
        button("prev",mid-47.,31.,"\u{e892}","上一帧|Step back",0);
        button("play",mid-16.,32.,if self.playing(){"\u{e769}"}else{"\u{e768}"},"播放或暂停|Play or pause",2);
        button("next",mid+16.,31.,"\u{e893}","下一帧|Step forward",0);
        button("out",area.right()-zw-102.,31.,"\u{e71f}","缩小时间轴|Zoom out",0);
        button("in",area.right()-71.,31.,"\u{e8a3}","放大时间轴|Zoom in",0);
        button("fit",area.right()-40.,31.,"\u{e9a6}","适应时间轴|Fit timeline",0);
        let hints=self.timeline_hints();
        if plan.heading>0.&&!hints.is_empty(){
            let right=area.right()-zw-118.;
            let spare=(right-mid-59.-counter-8.).clamp(0.,215.);
            if spare>12.{b.txt(R(right-spare,y,spare,28.),&hints,11.,false,2,b.t.dim)}
        }
        b.sub(R(mid+59.,y,counter,28.),&clock(duration));
        let strip_width=area.2-16.;
        let gutter=super::ROW_HANDLE;
        let max_zoom=zoom_limit(duration,rate,strip_width-gutter-13.);
        let t=&mut self.screen.timeline;
        t.zoom=t.zoom.clamp(1.,max_zoom);
        zoom_slider(b,R(area.right()-zw-71.,y-2.,zw,32.),t.zoom.ln()/max_zoom.ln());
        gutter
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn titles_collapse_before_the_timecodes_touch_the_tools(){
        for counter in [70.,95.,105.]{
            for offer in [false,true]{
                for w in 810..2400{
                    let width=w as f32;
                    let l=layout(width,counter,offer,|s|s.chars().count()as f32*5.);
                    let used=l.add+l.suggest+FIXED+l.heading+l.view;
                    let limit=width*0.5-59.-l.counter;
                    assert!(used+10.<=limit&&l.zoom+106.<=limit);
                    assert!(l.heading==0.||l.view>0.);
                    assert!(offer||l.suggest==31.);
                }
            }
        }
    }
}
