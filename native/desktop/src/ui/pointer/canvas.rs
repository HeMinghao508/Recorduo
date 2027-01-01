use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    fn grab(stage:&Value,x:f32,y:f32,shift:bool)->Option<(usize,&'static str)> {
        pick(stage,x,y,shift)
    }
    #[test]
    fn selected_handles_win_but_interiors_use_z_order() {
        let s=json!({"selected":0,"marks":[
            {"index":0,"kind":"box","rect":[20,20,80,80]},
            {"index":1,"kind":"box","rect":[0,0,100,100]}
        ]});
        assert_eq!(grab(&s,15.,20.,false),Some((0,"topLeft")));
        assert_eq!(grab(&s,40.,40.,false),Some((1,"move")));
        assert_eq!(grab(&s,40.,54.,true),Some((1,"bottomLeft")));
        assert_eq!(grab(&s,69.,36.,true),Some((1,"topRight")));
        assert_eq!(grab(&s,92.,65.,false),Some((1,"right")));
        assert_eq!(grab(&s,110.,50.,false),None);
        assert_eq!(box_handle([10.,10.,15.,15.],12.,12.),Some("move"));
    }
    #[test]
    fn thin_boxes_line_widths_reversals_and_elliptical_boundaries() {
        for width in [1., 2., 8., 12., 26.] {
            let line=json!({"marks":[{"index":0,"kind":"line","rect":[120,60,20,60],"stroke":width}]});
            let radius=(width as f32).max(8.);
            assert_eq!(grab(&line,70.,60.+radius,false),Some((0,"move")));
            assert_eq!(grab(&line,70.,60.+radius+0.25,false),None);
            assert_eq!(grab(&line,120.,60.,false),Some((0,"start")));
            assert_eq!(grab(&line,20.,60.,false),Some((0,"end")));
        }
        let thin=[10.,20.,11.,70.];
        for (x,grip) in [(10.,"left"),(10.5,"move"),(11.,"right")]{
            assert_eq!(box_handle(thin,x,45.),Some(grip));
        }
        let lens=json!({"marks":[{"index":3,"kind":"ellipse","rect":[10,20,210,80]}]});
        assert_eq!(grab(&lens,110.,14.,false),Some((3,"move")));
        assert_eq!(grab(&lens,110.,13.9,false),None);
        assert_eq!(grab(&lens,216.,50.,false),Some((3,"move")));
        assert_eq!(grab(&lens,216.1,50.,false),None);
        assert_eq!(grab(&lens,184.,25.,true),Some((3,"topRight")));
        assert_eq!(grab(&lens,190.,25.,true),None);
    }
    #[test]
    fn small_lines_have_a_center_and_lenses_exclude_empty_corners() {
        let line=json!({"marks":[{"index":2,"kind":"line","rect":[10,15,20,15],"stroke":15}]});
        assert_eq!(grab(&line,15.,15.,true),Some((2,"move")));
        assert_eq!(grab(&line,18.,15.,false),Some((2,"end")));
        assert_eq!(grab(&line,11.,15.,false),Some((2,"start")));
        assert_eq!(grab(&line,15.,30.,false),Some((2,"move")));
        assert_eq!(grab(&line,15.,31.,false),None);
        let mut lens=json!({"marks":[{"index":3,"kind":"ellipse","rect":[10,10,110,110]}]});
        assert_eq!(grab(&lens,12.,12.,false),None);
        assert_eq!(grab(&lens,60.,4.,false),Some((3,"move")));
        lens["selected"]=json!(3);
        assert_eq!(grab(&lens,12.,12.,false),Some((3,"topLeft")));
    }
}

pub(super) fn box_handle([l,t,r,b]:[f32;4],x:f32,y:f32)->Option<&'static str> {
    if x<l-9. || y<t-9. || x>r+9. || y>b+9. {return None}
    let dx=((r-l)*0.25).min(9.);
    let dy=((b-t)*0.25).min(9.);
    let left=x<=l+dx;
    let right=x>=r-dx;
    Some(if y<=t+dy {
        if left{"topLeft"}else if right{"topRight"}else{"top"}
    } else if y>=b-dy {
        if left{"bottomLeft"}else if right{"bottomRight"}else{"bottom"}
    } else if left{"left"}else if right{"right"}else{"move"})
}

fn hit(mark:&Value,rect:[f32;4],x:f32,y:f32,selected:bool)->Option<&'static str>{
    let [l,t,r,b]=rect;
    if mark["kind"]=="line" {
        let length=(r-l).hypot(b-t);
        if length<1e-8{return ((l-x).hypot(t-y)<=9.).then_some("end")}
        let u=((x-l)*(r-l)+(y-t)*(b-t))/(length*length);
        let grip=(9./length).min(0.25);
        if u<=grip && (l-x).hypot(t-y)<=9.{return Some("start")}
        if u>=1.-grip && (r-x).hypot(b-y)<=9.{return Some("end")}
        let u=u.clamp(0.,1.);
        return ((l+u*(r-l)-x).hypot(t+u*(b-t)-y)<=num(&mark["stroke"]).max(8.) as f32).then_some("move")
    }
    let handle=box_handle(rect,x,y)?;
    if mark["kind"]=="box" || selected && handle!="move" {return Some(handle)}
    if mark["kind"]=="ellipse" {
        let u=(2.*x-l-r)/(r-l+12.);
        let v=(2.*y-t-b)/(b-t+12.);
        if u*u+v*v>1.{return None}
    }
    Some("move")
}

// Only the selected control points, never the whole selected body, outrank
// the foreground mark. Hit geometry is in the displayed stage's DIPs.
pub(super) fn pick(stage:&Value,x:f32,y:f32,shift:bool)->Option<(usize,&'static str)> {
    let mut foremost=None;
    for mark in array(&stage["marks"]).iter().rev() {
        let i=mark["index"].as_u64()?;
        let selected=Some(i)==stage["selected"].as_u64();
        if !selected && foremost.is_some(){continue}
        let rect=std::array::from_fn(|n|num(&mark["rect"][n])as f32);
        let Some(mut handle)=hit(mark,rect,x,y,selected) else {continue};
        if selected && handle!="move"{return Some((i as usize,handle))}
        if handle=="move" && shift && mark["kind"]!="line" {
            let top=2.*y<rect[1]+rect[3];
            let left=2.*x<rect[0]+rect[2];
            handle=match(top,left){(true,true)=>"topLeft",(true,false)=>"topRight",(false,true)=>"bottomLeft",_=>"bottomRight"};
        }
        foremost.get_or_insert((i as usize,handle));
        if selected||stage["selected"].is_null(){break}
    }
    foremost
}

impl Ui {
    pub(crate) fn shift_drawing(&mut self,shift:bool) {
        if self.drag()!="stage"||self.pt.st["camera"].is_object()||self.pt.st["lens"]==true{return}
        self.pt.st["shift"]=json!(shift);
        if self.pt.moved && let Some(h)=self.pt.down.clone(){
            self.screen.draw_pending=Some((h,self.pt.x,self.pt.y));
        }
    }
    pub(crate) fn canvas_cursor(&self,id:&str,x:f32,y:f32)->usize {
        let r=self.screen.scene;
        let handle=if matches!(self.drag(),"stage"|"crop_box"){
            if self.pt.st["camera"].is_object(){return 5}
            if self.pt.st["tool"].is_string(){return 4}
            strv(&self.pt.st["handle"])
        }else if id=="crop_box" {
            self.crop_handle(x,y).unwrap_or("")
        }else if id=="stage" {
            if !self.screen.tool.is_empty(){return 4}
            if self.playing(){return 0}
            if self.screen.stage["lens"]==true{return 5}
            pick(&self.screen.stage,x-r.0,y-r.1,held(16)).map_or("",|(_,h)|h)
        }else{return 0};
        match handle {
            "left"|"right"=>1,"top"|"bottom"=>2,"start"|"end"=>4,"move"=>5,
            "topLeft"|"bottomRight"=>6,"topRight"|"bottomLeft"=>7,_=>0,
        }
    }
}
