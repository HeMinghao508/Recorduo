//! Anchored About card shared by the home page and recording toolbar.
//! Hit areas stay in final DIPs. An exiting card has no input handlers.
use super::*;
const MAIL_TOP:f32=194.;
const MAIL_HEIGHT:f32=46.;
pub(in crate::ui) struct Feedback{
    anchor:R,
    motion:CardMotion,
    closing:bool,
}
fn place(a:R,w:f32,h:f32)->(R,[f32;2]){
    let width=328f32.min(w-16.);
    let height=(MAIL_TOP+MAIL_HEIGHT+16.).min(h-16.);
    let above=a.bottom()+height+13.>h&&a.1>h-a.bottom();
    let y=if above{a.1-5.-height}else{a.bottom()+5.};
    let r=R((a.right()-width).clamp(8.,w-8.-width),y.clamp(8.,h-height-8.),width,height);
    (r,[a.x().clamp(r.0,r.right()),if above{r.bottom()}else{r.1}])
}
impl Ui{
    pub(in crate::ui) fn open_feedback(&mut self){
        let anchor=self.hits.iter().find(|h|h.id=="feedback").map_or(R(self.w-173.,6.,32.,28.),|h|h.r);
        let resume=self.pop.feedback.as_ref()
            .filter(|c|c.closing && c.anchor==anchor).map(|c|c.motion);
        self.pop.action.clear();
        self.dialog("feedback",Value::Null);
        let motion=CardMotion::show(resume,Instant::now(),self.effects);
        self.pop.feedback=Some(Feedback{anchor,motion,closing:false});
    }
    pub(super) fn close_feedback(&mut self){
        self.pop.dialog.clear();
        if let Some(card)=&mut self.pop.feedback{
            self.pt.focus="feedback".into();
            card.motion=card.motion.hide(Instant::now());
            card.closing=true;
        }
        if !self.effects{self.pop.feedback=None}
    }
    pub(super) fn finish_feedback_motion(&mut self){
        if let Some(card)=&mut self.pop.feedback{
            if card.closing{self.pop.feedback=None}else{card.motion=CardMotion::default()}
        }
    }
    pub(super) fn feedback_view(&mut self,b:&mut Board){
        let Some(card)=&self.pop.feedback else{return};
        let exiting=card.closing;
        let (r,pivot)=place(card.anchor,self.w,self.h);
        let ([alpha,scale,shift],moving)=card.motion.sample(Instant::now(),!exiting,self.effects);
        if exiting&&!moving{
            self.pop.feedback=None;
            b.more|=self.compact_home(); // Restore the compact HWND on the next pump.
            return
        }
        b.more|=moving;
        let dy=if pivot[1]==r.1{-shift}else{shift};
        let keep=b.hits.len();
        if !exiting{
            b.hits.clear();
            b.hit(R(0.,0.,self.w,self.h),"dismiss","",Value::Null);
            b.hit(r,"menu_gap","",Value::Null)
        }
        let surface=b.k.popup_layer(r,transform(pivot,scale,0.,dy),alpha);
        let alpha=surface.alpha;
        b.k.menu_backdrop(r,r,b.t.menu,b.t.menu_line,b.t.dark,alpha);
        b.opacity=alpha;
        let (x,y,w,f)=(r.0+18.,r.1+51.,r.2,&self.pop.form);
        self.brand(b,R(x,r.1+13.,30.,30.));
        b.sub(R(x+139.,r.1+13.,100.,30.),concat!("v",env!("CARGO_PKG_VERSION")));
        b.button(R(r.right()-43.,r.1+12.,28.,28.),"cancel","×",0,"关闭反馈|Close feedback",Value::Null);
        b.txt(R(x,y+1.,w-40.,24.),"关于作者 · He Mio|About the author · He Mio",13.,true,0,b.t.text);
        let statement=[
            "我做了 Recorduo，希望让录屏和剪辑更简单。|I built Recorduo to make screen recording and",
            "感谢你使用它，欢迎把遇到的问题和改进建议|editing easier. Thanks for using it. I'd love to",
            "告诉我。|hear what could work better for you.",
        ];
        for (i,line) in statement.into_iter().enumerate(){b.sub(R(x,y+27.+i as f32*17.,w-40.,17.),line)}
        b.divider(x,y+86.,w-40.);
        b.txt(R(x,y+92.,w-40.,22.),"意见反馈|Feedback",13.,true,0,b.t.text);
        let status=f["status"].as_str().unwrap_or("点击邮箱写邮件，或复制邮箱地址。|Send an email or copy the address.");
        let status_rect=R(x,y+115.,w-40.,20.);
        b.txt(status_rect,status,12.,false,0,if f["error"]==true{b.t.red}else{b.t.muted});
        if !exiting&&access::listening(){
            b.hit(status_rect,"feedback_status","",Value::Null);
            b.name("feedback_status",status,access::Kind::Status);
        }
        let [(id,label,address)]=crate::feedback::CONTACTS;
        let top=r.1+MAIL_TOP;
        let link=format!("link:{id}");
        b.button(R(x,top,w-76.,MAIL_HEIGHT),&link,"",1,address,Value::Null);
        let scale=b.icon_scale(&link);
        let icon=R(x+7.,top+7.,32.,32.);
        b.k.rect(icon,b.t.selected,b.opacity,8.);
        b.k.icon_scaled("mail",icon,20.,scale,0xffffff,b.opacity);
        b.txt(R(x+48.,top+3.,w-155.,20.),label,13.,true,0,b.t.text);
        b.sub(R(x+48.,top+22.,w-152.,20.),address);
        b.k.icon_scaled("external",R(x+w-98.,top,18.,MAIL_HEIGHT),14.,scale,b.t.muted,b.opacity);
        b.button(R(r.right()-51.,top+7.,31.,32.),&format!("copy_contact:{id}"),"⧉",0,&format!("{} {address}",tr("复制|Copy",b.lang)),Value::Null);
        drop(surface);
        b.opacity=1.;
        if exiting{b.hits.truncate(keep)}
    }
}
#[test]
fn feedback_card_fits_home_and_scales_from_the_anchor(){
    for (w,h) in [(840.,560.),(1240.,760.),(630.,415.)]{
        for anchor in [R(w-173.,6.,32.,28.),R(200.,h-42.,32.,28.)]{
            let (r,p)=place(anchor,w,h);
            assert!(r.0>=8.&&r.right()<=w-8.&&r.1>=8.&&r.bottom()<=h-8.);
            assert_eq!(r.3-MAIL_TOP-MAIL_HEIGHT,16.);
            assert_eq!(p[1],if anchor.y()<h*0.5{r.1}else{r.bottom()});
            let m=transform(p,0.98,0.,0.);
            assert!((m.M11*p[0]+m.M31-p[0]).abs()<0.001);
            assert!((m.M22*p[1]+m.M32-p[1]).abs()<0.001)
        }
    }
}
