use super::*;
mod docks;
pub(super) mod raster;
mod chrome;
mod sessions;
mod gallery;
mod numeric;
mod profile;

impl Ui{
    pub(crate) fn test_caption(&mut self,file:&str,theme:&str){
        self.screen.doc=if file.is_empty(){Value::Null}else{json!({"fileName":file,"dirty":true})};
        self.prefs["theme"]=json!(theme);
    }
    pub(crate) fn test_rename_preset(&mut self){
        self.effects=false;
        self.screen.right.page="presets".into();
        self.screen.right.presets=Some(Box::new(panel::PresetPopup{dock:Dock::default()}));
        self.screen.right.values=json!({"rows":[{"key":"Mine1","name":"Name"}]});
        self.run_action("preset:rename:0",json!("Mine1"));
        self.pop.text_rect=R(40.,20.,220.,28.);
    }
    pub(crate) fn test_entry(&mut self,kind:&str,value:&str,rect:R,light:bool){
        self.prefs["theme"]=json!(if light{"light"}else{"dark"});
        self.prompt("输入|Input",kind,value,Value::Null);
        self.pop.text_rect=rect;
    }
    pub(crate) fn test_end_entry(&mut self){self.cancel();}
    pub(crate) fn test_focus(&self)->&str{&self.pt.focus}
}

#[test]
fn zoom_gap_caps_at_earliest_row_and_rejects_subframe_tails(){
    let doc=json!({"layers":[
        {"kind":"zoom","start":4.4,"end":5.,"row":0},
        {"kind":"caption","start":0.,"end":6.},
        {"kind":"zoom","start":4.,"end":4.6,"row":1}
    ]});
    for fps in [24.,30.,60.,60000./1001.]{
        let span=|t|timeline::gap(&doc,t,6.,fps);
        assert_eq!(span(0.),Some(2.5));
        assert_eq!(span(3.),Some(4.));
        assert_eq!(span(4.-1./fps),Some(4.));
        for t in [4.-0.99/fps,4.,4.5,4.99,6.-0.97/fps,6.]{assert!(span(t).is_none())}
        assert_eq!(span(5.),Some(6.));
        assert_eq!(span(6.-1./fps),Some(6.));
    }
}

#[test]
fn native_theme_matches_both_reference_palettes(){
    let actual=|t:Theme|[t.base,t.timeline,t.panel,t.menu,t.menu_line,t.control,t.edge,t.track,
        t.text,t.muted,t.dim,t.selected,t.tint,t.bright,t.blue,t.red,t.stage,t.hover,t.field,t.on_accent];
    assert!(Theme::new(false).dark && !Theme::new(true).dark);
    assert_eq!(actual(Theme::new(false)),[0x101010,0x121213,0x1b1b1b,0x1e1e1e,0x3b3b3b,0x303032,
        0x343434,0x383838,0xf1f1f1,0xbdbdbd,0x929299,0x3478f6,0x213658,0xc6dbff,0x72a6ff,0xff695e,0x0d0d0d,0x18ffffff,0x141416,0xffffff]);
    assert_eq!(actual(Theme::new(true)),[0xffffff,0xf2f2f3,0xf7f7f7,0xf9f9f9,0xd4d4d4,0xe5e5e5,
        0xe5e5e5,0xeaeaea,0x262626,0x606064,0x747479,0x3478f6,0xe2edff,0x164eaf,0x3478f6,0xdf3f38,0xf6f6f6,0x11000000,0xffffff,0xffffff]);
}

#[test]
fn reversible_switch_and_disclosure_keep_their_intermediate_values() {
    for (duration,power) in [(0.135,3),(0.26,4)] {
        let mut tween=kit::Tween::at(true);
        assert_eq!(tween.update(true,0.,duration,power),(1.,false));
        let (half,more)=tween.update(false,duration*0.5,duration,power);
        assert!(more);
        assert_eq!(half,0.5f32.powi(power));
        assert_eq!(tween.update(true,0.,duration,power).0,half);
        assert_eq!(tween.update(true,duration,duration,power),(1.,false));
        assert_eq!(tween.update(false,1.,duration,power),(0.,false));
    }
    assert_eq!(clock(3599.999),"01:00:00.00");
    assert_eq!(clock(8.375),"00:08.38");
}

#[test]
fn device_edges_stay_integral_during_continuous_fractional_resize() {
    for dpi in [1., 1.25, 1.5, 1.75, 2., 2.025] {
        for aspect in [16./9., 9./16., 4./3., 1., 21./9.] {
            for n in 0..513 {
                let x = n as f32 / 7.;
                let area = R(103.3+x, 40.25, 739.75-2.*x, 417.2+x);
                let r = area.fit_device(aspect, dpi);
                for v in r.abs() {
                    assert!((v*dpi-(v*dpi).round()).abs()<0.001);
                }
                assert!((r.x()-area.x()).abs()*dpi<=0.501);
                assert!((r.y()-area.y()).abs()*dpi<=0.501);
                assert!(r.2<=area.2+0.001 && r.3<=area.3+0.001);
                assert!((r.2-r.3*aspect).abs()*dpi<=0.501*aspect.max(1.));
                assert!(r.contains(r.x(),r.y()) && !r.contains(r.right(),r.y()));
            }
        }
    }
}

#[test]
fn dock_reverses_without_jumps_and_releases_closed_content() {
    let mut d=Dock{width:320.,..Default::default()};
    d.set("scene");
    assert!(d.advance(0.065));
    let start=d.amount;
    assert!((start-(1.-0.75f32.powi(4))).abs()<1e-5);
    let alpha=d.opacity;
    d.set("");
    assert_eq!(d.last,"scene");
    assert!(d.page.is_empty());
    assert_eq!((d.amount,d.opacity),(start,alpha));
    assert!(d.advance(0.03));
    assert!(d.amount<start && d.opacity<alpha);
    let partial=d.amount;
    d.set("scene");
    assert_eq!(d.amount,partial);
    assert!(!d.advance(0.26));
    assert_eq!((d.amount,d.opacity),(1.,1.));
    d.values=json!({"value":1});
    d.y=123.;
    d.set("");
    assert!(d.advance(0.09));
    assert!(d.values.is_object());
    assert!(!d.advance(0.18));
    assert_eq!((d.amount,d.opacity,d.y),(0.,0.,0.));
    assert!(d.last.is_empty() && d.values.is_null());
    d.set("mix");
    assert!(!d.advance(1.));
    d.set("");
    assert!(!d.advance(1.));
    assert_eq!(d.amount,0.);
}

#[test]
fn compact_docks_preserve_stage_and_independent_user_widths() {
    for (w,expected) in [(840.,268.),(940.,268.),(941.,288.),(1200.,288.),(1201.,306.),(2000.,418.)] {
        assert_eq!(editor::dock_width(w),expected);
        for width in [268.,418.,600.] {
            let a=Dock{width,amount:1.,..Default::default()};
            let b=Dock{width:268.,amount:1.,..Default::default()};
            let (l,r)=editor::dock_sizes(w,&a,&b);
            assert!(w-188.-l-r>=258. && r<=268. && l<=width);
            if w<=940. {assert_eq!(l,r);}
            if w>=1200. {assert_eq!(r,268.);}
        }
    }
}

#[test]
fn visible_media_deduplicates_rejects_stale_and_retries_after_invalidation() {
    let mut t=LaneState{index:json!({"film":1,"recorded":[{"id":2},{"id":3}]}),..Default::default()};
    let mut sent=vec![];
    t.reads.begin(&t.index);
    t.reads.want(2);
    t.queue_media(|_|false);
    t.queue_media(|id|{sent.push(id);true});
    t.queue_media(|_|panic!("duplicate queued read"));
    assert_eq!(sent,[1,2]);
    assert!(!t.reads.done(1,false));
    assert!(t.reads.done(2,true));
    t.waves.insert(2,vec![0.5]);
    t.queue_media(|id|{sent.push(id);true});
    assert_eq!(sent,[1,2,3]);
    t.reads.begin(&Value::Null);
    t.queue_media(|_|panic!("invisible read"));
    assert!(!t.reads.done(3,true));
    assert!(!t.reads.done(2,true));
    t.reads.begin(&t.index);
    t.queue_media(|id|{sent.push(id);true});
    assert_eq!(&sent[3..],&[1,3]);
}

#[test]
fn waveform_cache_and_outstanding_work_are_bounded_while_scrolling() {
    let mut t=LaneState::default();
    for n in 1..=4096 {
        t.reads.begin(&Value::Null);
        t.reads.want(n);
        t.reads.want(n);
        let mut pending=vec![];
        t.queue_media(|id|{pending.push(id);true});
        assert_eq!(pending,[n]);
        assert!(t.reads.done(n,true));
        t.waves.insert(n,vec![0.;2600]);
        assert!(t.waves.len()<=256);
    }
}
