use super::{raster::*,*};

#[test]
fn warp_macstyle_states_and_switch_reversal_at_workspace_and_display_scales(){
    let s=Raster::new(960,640);
    for display in [1.,1.25,1.5,2.]{
        for scale in [0.8,1.,1.35]{
            for (light,panel,field,accent,track,error,hover) in [
                (false,0x1b1b1b,0x303032,0x3478f6,0x383838,0xff695e,0x434345),
                (true,0xf7f7f7,0xe5e5e5,0x3478f6,0xeaeaea,0xdf3f38,0xd6d6d6)
            ]{
                for en in [true,false]{
                    let frame=s.frame(display*scale,light,en,|b|{
                        b.card(R(8.,8.,98.,36.));
                        b.btn(R(114.,8.,98.,36.),"active","选中|Choice",2);
                        b.btn(R(220.,8.,98.,36.),"error","失败|Error",3);
                        // Sample the settled colours; the first frame of a new
                        // target deliberately excludes idle time.
                        b.dt=1.;b.hot="hover";b.btn(R(8.,52.,98.,36.),"hover","悬停|Hover",1);
                        b.focus="focus";b.btn(R(114.,52.,98.,36.),"focus","焦点|Focus",1);
                        b.pressed="press";b.btn(R(220.,52.,98.,36.),"press","按下|Press",1);
                        b.btn(R(8.,96.,98.,36.),"","禁用|Disabled",1);
                        assert!(b.hits.iter().all(|h| !h.id.is_empty()));
                        b.toggle(R(8.,140.,98.,30.),"off","关闭|Off",false);
                        b.toggle(R(114.,140.,98.,30.),"on","开启|On",true);
                        b.toggle(R(220.,140.,98.,30.),"reverse","反转|Go",false);
                        // Advance the same switch over separate frames, then
                        // reverse it with no intervening time.
                        b.motion.get_mut("reverse").unwrap().used=false;
                        b.dt=0.;b.anim("reverse",Some(true));
                        b.motion.get_mut("reverse").unwrap().used=false;
                        b.dt=0.0675;b.toggle(R(220.,174.,98.,30.),"reverse","反转|Go",true);
                        b.motion.get_mut("reverse").unwrap().used=false;
                        b.dt=0.;b.toggle(R(220.,208.,98.,30.),"reverse","反转|Go",false);
                        b.k.surface(R(114.,96.,98.,36.),9.,Some(b.t.control),Some(b.t.selected),1.);
                    });
                    frame.near(20.,26.,panel,255);
                    frame.near(122.,26.,accent,255);
                    frame.near(228.,26.,error,255);
                    frame.near(16.,70.,hover,255);
                    frame.near(122.,70.,if light{0xd8d8d8}else{0x414143},255);
                    frame.near(228.,70.,field,173);
                    frame.near(16.,114.,field,87);
                    frame.near(126.,114.,field,255);
                    frame.near(82.5,155.,0xffffff,255);
                    frame.near(96.5,155.,track,255);
                    frame.near(188.5,155.,accent,255);
                    frame.near(202.5,155.,0xffffff,255);
                    for y in [189.,223.]{
                        frame.near(306.75,y,0xffffff,255);
                        // 50% elapsed on the cubic ease is 87.5% selected.
                        frame.near(291.,y,if light{0x4b86f5}else{0x3570de},255);
                    }
                }
            }
        }
    }
}

#[test]
fn drag_menu_wheel_rehits_the_same_pixel_and_commits_only_that_row(){
    let mut ui=isolated("menu-wheel");
    ui.w=960.;ui.h=600.;
    ui.hits=vec![Hit{id:"test".into(),r:R(200.,75.,170.,28.),..Default::default()}];
    for (lines,delta,expected) in [(0,-1.,0),(3,-1.,3),(u32::MAX,-1.,13),(3,-50.,27)]{
        // Start each gesture on the opener. A stationary cursor when
        // reopening must not synthesize a row hover.
        ui.hover(285.,89.);
        ui.menu("test",(0..40).map(|i|(format!("row {i}"),"apply_language".to_owned(),json!(i))).collect());
        ui.pop.locked=false;
        let r=ui.pop.rect;
        let (x,y)=(r.x(),r.1+5.+3.*28.+14.);
        ui.hover(x,y);
        assert_eq!(ui.pop.selected,3);
        ui.scroll_menu_lines(lines,delta,x,y);
        assert_eq!(ui.pop.offset,expected);
        assert_eq!(ui.pop.selected,expected+3);
        assert_eq!(ui.menu_hit(x,y).meta,json!(expected+3));
        let rev=ui.rev();
        ui.pop.menu[expected+3].1="path_next".into();
        let page=ui.pop.page;
        ui.up(x,y);
        ui.up(x,y);
        assert_eq!(ui.pop.page,page+1);
        assert_eq!(ui.rev(),rev);
        assert!(ui.pop.menu.is_empty());
    }
    ui.shutdown();
}

#[test]
fn popup_open_and_close_match_original_key_splines_each_millisecond(){
    // Independent Newton evaluation of PressMenu's two WPF KeySpline curves.
    let curve=|x:f64,x1:f64,y1:f64,x2:f64|{
        let mut t=x;
        for _ in 0..12{
            let a=1.-t;
            let err=3.*a*a*t*x1+3.*a*t*t*x2+t*t*t-x;
            let slope=3.*a*a*x1+6.*a*t*(x2-x1)+3.*t*t*(1.-x2);
            t=(t-err/slope).clamp(0.,1.);
        }
        let a=1.-t;
        3.*a*a*t*y1+3.*a*t*t+t.powi(3)
    };
    for ms in 0..=150 {
        let u=ms as f64/150.;
        let f=curve(u,0.2,0.75,0.25)as f32;
        let pose=popup::opening(u as f32);
        for (got,want) in pose.into_iter().zip([f,0.98+0.02*f,4.*(1.-f)]){
            assert!((got-want).abs()<0.0012,"ms {ms}: {got} expected {want}");
        }
        for close_ms in 0..=100{
            let v=close_ms as f64/100.;
            let t=(1.-curve(v,0.25,0.1,0.25)) as f32;
            let [a,s,d]=popup::closing(pose,v as f32);
            assert!((a-pose[0]*t).abs()<0.0005);
            assert!((s-(0.985+(pose[1]-0.985)*t)).abs()<0.00001);
            assert!((d-pose[2]*t).abs()<0.0015);
        }
    }
}
#[test]
fn warp_popup_scales_the_whole_card_and_text_without_layering_alpha(){
    let screen=Raster::new(800,640);
    let r=R(40.,76.,210.,122.);
    for light in [false,true]{
        for (pivot,dir) in [([62.,76.],[0.,-1.]),([194.,198.],[0.,1.]),([250.,156.],[1.,0.])]{
            for pose in [popup::opening(0.09),popup::opening(0.42),popup::closing([1.,1.,0.],0.39),popup::opening(1.)] {
                let [a,scale,shift]=pose;
                let actual=screen.frame(2.,light,false,|b|{
                    let m=popup::transform(pivot,scale,dir[0]*shift,dir[1]*shift);
                    let surface=b.k.popup_layer(r,m,a);
                    let alpha=surface.alpha;
                    b.k.menu_backdrop(r,r,b.t.menu,b.t.menu_line,!light,alpha);
                    let row=R(45.,81.,200.,28.);
                    b.k.surface(row,7.,Some(b.t.selected),None,alpha);
                    b.opacity=alpha;
                    b.txt(row,"已选择 |Selected",13.,true,1,0xffffff);
                    drop(surface);
                    b.k.rect(R(306.,36.,28.,31.),0x4593ff,1.,0.);
                });
                let alpha=(a*255.).round()as u8;
                actual.near(60.,95.,0x3478f6,alpha);
                actual.near(120.,150.,if light{0xf9f9f9}else{0x1e1e1e},alpha);
                actual.near(307.,37.,0x4593ff,255);
                for y in 88..102{
                    for x in 98..180{
                        assert!(((actual.at(x as f32,y as f32)>>24)as u8).abs_diff(alpha)<=2);
                    }
                }
            }
        }
    }
}

#[test]
fn warp_modal_drag_keeps_padding_focus_and_bounds_and_resets_on_reopen(){
    let s=Raster::new(1024,640);
    let mut ui=isolated("modal-drag");
    ui.effects=false;
    let draw=|ui:&mut Ui|{
        s.frame(1.,ui.light(),ui.en(),|b|{
            ui.overlays(b);
            ui.hits=std::mem::take(&mut b.hits);
        });
        let title=ui.hits.iter().find(|h|h.id=="dialog_title").unwrap();
        assert!(!access::focusable(title));
        assert_eq!(title.r.2,440.);
        let entry=ui.field().unwrap();
        assert_eq!(entry.0,"一二三");
        assert_eq!(entry.1.0-title.r.0,30.);
        title.r
    };
    for (w,h) in [(912.,520.),(840.,480.),(1024.,640.)]{
        ui.resize(w as _,h as _,1.);
        ui.prompt("编辑|Edit","rename","一二三",json!({}));
        assert!(ui.title_blocked());
        let title=draw(&mut ui);
        assert_eq!([title.x(),title.1],[w*0.5,(h-183.)*0.5]);
        ui.down(title.x(),title.y(),false,false);
        ui.hover(-1024.,-500.);
        let new=draw(&mut ui);
        assert_eq!([new.0,new.1],[0.,0.]);
        ui.abort();assert!(ui.drag().is_empty());
        ui.down(new.x(),new.y(),false,false);
        ui.up(1500.,1500.);
        let new=draw(&mut ui);
        assert_eq!([new.right(),new.1+183.],[w,h]);
        ui.key(27);
        assert!(!ui.title_blocked()&&ui.field().is_none());
    }
    ui.shutdown();
}

#[test]
fn warp_native_header_groups_never_overlap_and_keep_disabled_commands_out_of_tab_order(){
    let mut ui=isolated("header");
    let s=Raster::new(2570,200);
    ui.effects=false;
    for (light,en,dpi) in [(true,true,1.),(false,false,1.5),(true,false,1.25),(false,true,2.)]{
        for width in [840.,912.,1003.,1004.,1033.,1034.,1140.,1280.]{
            ui.w=width;
            ui.screen.doc=json!({"fileName":"合成工程.recorduo","dirty":true,"canUndo":true,"canRedo":false,"sceneAspect":0.});
            ui.screen.project_name="很长的示例工程名 · test".repeat(4);
            ui.prefs["language"]=json!(if en{"en"}else{"zh"});
            s.frame(dpi,light,en,|b|{
                ui.window_buttons(b);
                ui.toolbar(b,false);
                let item=|id:&str|b.hits.iter().find(|h|h.id==id).map(|h|h.r);
                for id in ["home","open","undo","aspect","crop","save","panel:presets","export"]{
                    let r=item(id).unwrap();
                    assert!(r.1>=42.&&r.bottom()<=94.&&r.0>=12.&&r.right()<=width-12.);
                    assert_eq!(r.y(),68.);
                }
                assert_eq!(item("save_as").is_some(),width-24.>=980.);
                assert_eq!(item("home").unwrap().2>31.,width-24.>=1010.);
                assert_eq!(item("crop").unwrap().2>31.,width-24.>=1010.);
                assert!(item("redo").is_none()&&item("demo").is_none()&&item("feedback").is_none());
                assert_eq!(item("min").unwrap().0,width-101.);
                assert_eq!(item("close").unwrap().right(),width-8.);
                let remaining=width-2.*item("crop").unwrap().right().max(width-item("save").unwrap().0)-25.;
                assert_eq!(item("project_name").is_some(),remaining>=132.);
                if let Some(r)=item("project_name"){assert_eq!(r.x(),width*0.5)}
                for (i,h) in b.hits.iter().enumerate(){
                    for other in &b.hits[i+1..]{
                        let r=h.r.intersect(other.r);
                        assert!(r.2<=0.||r.3<=0.,"{} conflicts with {} at {width}",h.id,other.id);
                    }
                }
            });
        }
    }
    ui.shutdown();
}

// Reference in Surface.cs uses two cubic segments. Solve y(x) by
// subdivision in f64, independently of the native D2D path construction.
fn reference_corner(u:f64)->f64{
    let mut low=0.;let mut high=1.;
    let cubic=|t:f64,p:[f64;4]|{
        let s=1.-t;
        p[0]*s*s*s+3.*p[1]*s*s*t+3.*p[2]*s*t*t+p[3]*t*t*t
    };
    let (xs,ys)=if u>=0.162{([1.,0.55,0.323,0.162],[0.,0.,0.,0.162])}
        else{([0.162,0.,0.,0.],[0.162,0.323,0.55,1.])};
    for _ in 0..28{
        let t=(low+high)/2.;
        if cubic(t,xs)>u{low=t}else{high=t}
    }
    cubic(low,ys)
}
#[test]
fn warp_continuous_corners_match_reference_inside_and_outside_after_reflow(){
    let s=Raster::new(620,400);
    for display in [1.,1.25,1.5,2.]{
        for scale in [0.8,1.,1.35]{
            for offset in [0.,0.375]{
                let dpi=display*scale;
                let cases=[
                    (R(7.+offset,8.,56.,28.),9.),(R(69.,9.+offset,148.,45.),14.),
                    (R(9.,65.+offset,101.,69.),15.),(R(116.,70.,100.,28.),7.),
                    (R(119.,109.,7.,23.),15.),(R(138.,112.,1.,20.),9.)
                ];
                let pixels=s.frame(dpi,false,false,|b|{
                    for(r,radius)in cases{b.k.surface(r,radius,Some(0xffffff),None,1.)}
                });
                for(r,radius)in cases{
                    let px=dpi as f64;
                    if r.2<=1.{assert_eq!(pixels.at(r.x(),r.y()),0);continue}
                    let rr=(radius as f64*1.42).min((r.2.min(r.3)as f64-1.)*0.5)*px;
                    let lo=[(r.0 as f64+0.5)*px,(r.1 as f64+0.5)*px];
                    let hi=[(r.right()as f64-0.5)*px,(r.bottom()as f64-0.5)*px];
                    for x in lo[0]as usize-2..hi[0]as usize+2{
                        let dx=(x as f64+0.5-lo[0]).min(hi[0]-x as f64-0.5);
                        let edge=|a:f64|if a<0.{f64::INFINITY}else if a>=rr{0.}else{reference_corner(a/rr)*rr};
                        let (inside,outside)=(edge(dx-1.2)+1.2,edge(dx+1.2)-1.2);
                        for y in lo[1]as usize-2..hi[1]as usize+2{
                            let dy=(y as f64+0.5-lo[1]).min(hi[1]-y as f64-0.5);
                            let a=pixels.data[y*pixels.width+x]>>24;
                            if dy>inside{assert!(a>=250,"{x} {y} {a} dpi={dpi}")}
                            if dy<outside{assert!(a<=5,"{x} {y} {a} dpi={dpi}")}
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn warp_explanatory_text_wraps_at_twenty_dip_line_height_and_keeps_explicit_newlines(){
    let s=Raster::new(660,400);
    for dpi in [1.,1.25,1.5,2.]{
        for txt in ["Line one\nTwo","第一行\n第二行","Drag the handles to change the length and direction of an arrow."]{
            let mut height=0.;
            let p=s.frame(dpi,true,true,|b|{
                height=b.k.note(txt,R(12.,14.,154.,170.),b.t.muted,1.).unwrap();
            });
            if txt.contains('\n'){assert_eq!(height,40.)}else{assert!(height>=60.)}
            for row in 0..(height/20.)as usize{
                assert!(p.count(R(12.,14.+row as f32*20.,154.,20.),|v|v!=0)>15);
            }
            assert!(p.count(R(169.,14.,45.,170.),|v|v!=0)==0);
        }
    }
}

#[test]
fn tab_does_not_loop_at_repeated_fit_or_focus_drag_only_regions(){
    let mut ui=isolated("tab-repeat");
    let button=|name:&str|Hit{id:name.into(),r:R(1.,1.,40.,20.),..Default::default()};
    ui.hits=["first","fit","middle","fit","row_size:0:0","scrub_area","zoom_gap","last"].map(button).to_vec();
    for expected in ["first","fit","middle","last","first"]{ui.key(9);assert_eq!(ui.pt.focus,expected)}
    ui.shutdown();
}

#[test]
fn preview_cutout_matches_frozen_eight_dip_contour_and_stage_colour_during_resize(){
    let mut ui=isolated("stage-cutout");
    ui.effects=false;
    let doc=crate::open_demo(&ui.host).unwrap();
    ui.install(doc,true);
    let s=Raster::new(2690,1680);
    for dpi in [0.8,1.,1.25,1.35,1.5,2.,2.7]{
        for (light,width,height,aspect) in [(false,840.,565.,16./9.),(true,983.,621.,0.5625)]{
            ui.screen.doc["aspect"]=json!(aspect);
            ui.prefs["theme"]=json!(if light{"light"}else{"dark"});
            ui.resize((width*dpi)as _,(height*dpi)as _,dpi);
            let mut stage=R::default();
            s.draw(&mut ui,|u,b|stage=u.editor(b,true));
            let p=s.pixels();
            assert_ne!(stage,R::default());
            let expected=Theme::new(light).base;
            let (x,y,right,bottom)=((stage.0*dpi).round()as usize,(stage.1*dpi).round()as usize,
                (stage.right()*dpi).round()as usize,(stage.bottom()*dpi).round()as usize);
            assert!(((right-x) as f32-(bottom-y) as f32*aspect as f32).abs()<=1.);
            for i in 0..4{
                let sample=|a:usize,b:usize|p.data[if i&1==0{y+b}else{bottom-1-b}*p.width+if i&2==0{x+a}else{right-1-a}];
                assert_eq!(sample(0,0),0xff000000|expected,"stage corner {i} @ {dpi}");
                let n=(16.*dpi)as usize;
                assert_eq!(sample(n,n),0);
                let r=1.42*8.*dpi as f64;
                for a in 0..n{
                    let g=|d:f64|if d<0.{f64::INFINITY}else if d>=r{0.}else{reference_corner(d/r)*r};
                    let d=a as f64+0.5-0.5*dpi as f64;
                    for b in 0..n{
                        let v=b as f64+0.5-0.5*dpi as f64;
                        let alpha=sample(a,b)>>24;
                        if v>g(d-1.15)+1.15{assert!(alpha<6,"{a} {b} {dpi} {alpha}")}
                        if v<g(d+1.15)-1.15{assert!(alpha>249,"{a} {b} {dpi} {alpha}")}
                    }
                }
            }
        }
    }
    ui.shutdown();
}

#[test]
fn shortcut_dialog_flat_rows_and_independent_clear_targets() {
    let mut ui = isolated("shortcut-rows");
    ui.start_toolbar();
    ui.lobby.expanded = true;
    ui.effects = false;
    ui.resize(912, 752, 1.);
    let s = Raster::new(912, 752);
    ui.run_action("keys_dialog", Value::Null);
    let draw = |ui: &mut Ui, name: &str| {
        let pixels = s.ink_frame(1., |ink| { ui.draw(ink, false); });
        let rect = |id: &str| ui.hits.iter().find(|h| h.id == id).unwrap().r;
        let row = rect("bind:play");
        let clear = rect("unbind:play");
        for x in [row.0 + 24., row.right() - 20.] {
            assert_eq!(ui.hit(x, row.y()).unwrap().id, "bind:play");
        }
        assert_eq!(ui.hit(clear.x(), clear.y()).unwrap().id, "unbind:play");
        assert!(row.right() < clear.0 && clear.right() < rect("scroll:keys").0);
        assert!(rect("key_reset").right() < rect("page_next").0);
        assert!(rect("page_next").right() < rect("cancel").0);
        assert!(rect("cancel").right() < rect("ok").0);
        let theme = Theme::new(ui.light());
        if ui.listening_for_shortcut() {
            pixels.near(row.0 + 7., row.y(), if ui.pop.input.is_empty() { theme.blue } else { theme.red }, 255);
        } else {
            pixels.near(row.right() - 110., row.y(), theme.panel, 255);
        }
        if let Some(dir) = std::env::var_os("MIO_KEYS_PROOF") {
            let file = std::path::PathBuf::from(dir).join(format!("shortcuts-{name}.png"));
            let raw = unsafe { std::slice::from_raw_parts(pixels.data.as_ptr().cast::<u8>(), pixels.data.len()*4) };
            crate::verify::observe::save(&file, raw, 912, 752, 912*4).unwrap();
        }
        row
    };
    ui.prefs["theme"] = json!("light");
    for &(code, _) in locale::LANGUAGES {
        ui.prefs["language"] = json!(code);
        draw(&mut ui, &format!("light-{code}"));
    }
    ui.prefs["theme"] = json!("dark");
    ui.prefs["language"] = json!("zh");
    let row = draw(&mut ui, "dark-zh");
    ui.down(row.0 + 24., row.y(), false, false);
    ui.up(row.0 + 24., row.y());
    assert_eq!(ui.pop.action, "play");
    draw(&mut ui, "listening");
    ui.capture_shortcut("Ctrl+B");
    assert!(!ui.pop.input.is_empty());
    draw(&mut ui, "conflict");
    ui.shutdown();
}

#[test]
fn appearance_dialog_applies_theme_language_shortcuts_and_flags(){
    use crate::ui::locale::LANGUAGES;
    let _keyboard=LocalKeys::clear();
    let mut ui=isolated("settings");
    ui.start_toolbar();
    ui.lobby.expanded=true;
    ui.lobby.shelf["demo"]=true.into();
    let s=Raster::new(912,520);
    ui.effects=false;
    ui.resize(912,520,1.);
    // Ui::draw publishes its own hit list. Keep it intact for the next click.
    let draw=|ui:&mut Ui|{s.ink_frame(1.,|ink|{ui.draw(ink,false);});};
    let press=|ui:&mut Ui,id:&str|{
        let r=ui.hits.iter().find(|h|h.id==id).unwrap().r;
        ui.down(r.x(),r.y(),false,false);ui.up(r.x(),r.y());
        draw(ui);
    };
    let check=|ui:&Ui,name:&str,drawer:bool|{
        assert_eq!(ui.popup(),"appearance");
        let visible=|id:&str|ui.hits.iter().any(|h|h.id==id);
        assert_eq!(visible("drawer_back"),drawer);
        for id in ["language_drawer","keys_dialog","cancel","appearance:theme:light"]{
            assert_eq!(visible(id),!drawer,"{name}: {id}");
        }
        let pixels=s.pixels();
        let mut rects=vec![];
        let mut languages=0;
        for h in &ui.hits{
            if h.id=="dialog_title"{continue}
            assert!(h.r.0>=0.&&h.r.1>=0.&&h.r.right()<=ui.w&&h.r.bottom()<=ui.h);
            assert!(rects.iter().all(|other:&R|h.r.intersect(*other).2==0.||h.r.intersect(*other).3==0.));
            rects.push(h.r);
            if let Some(lang)=h.id.strip_prefix("appearance:language:"){
                languages+=1;
                let flag=R(h.r.0+10.,h.r.y()-8.,24.,16.);
                let color=match lang {
                    "zh"=>0xde2910, "en"=>0x012169, "zh-Hant"=>0xfe0000, "ja"=>0xbc002d,
                    "ko"=>0xcd2e3a, "es"=>0xf1bf00, "fr"=>0x002395, _=>panic!("Missing flag for {lang}"),
                };
                assert!(pixels.count(flag,|rgb|rgb==color)>4,"missing {lang} flag");
                assert_eq!(h.checked,ui.language()==lang);
            }
        }
        assert_eq!(languages,if drawer{LANGUAGES.len()}else{0});
        assert_eq!(ui.hits.iter().filter(|h|h.checked).count(),1);
        if !drawer {
            let theme=Theme::new(ui.light());
            for h in &ui.hits {
                if h.id.starts_with("appearance:theme:") {
                    pixels.near(h.r.0+6.,h.r.bottom()-13.,theme.panel,255);
                }
                if h.id=="language_drawer" || h.id=="keys_dialog" {
                    pixels.near(h.r.x(),h.r.1+2.,theme.panel,255);
                }
            }
        }
        if let Some(dir)=std::env::var_os("MIO_APPEARANCE_PROOF"){
            let file=std::path::PathBuf::from(dir).join(format!("appearance-{name}.png"));
            let raw=unsafe{std::slice::from_raw_parts(pixels.data.as_ptr().cast::<u8>(),pixels.data.len()*4)};
            crate::verify::observe::save(&file,raw,912,520,912*4).unwrap();
        }
    };
    draw(&mut ui);
    press(&mut ui,"settings");
    check(&ui,"dark-zh",false);
    for key in [39,39,13]{ui.key(key)}
    draw(&mut ui);
    assert_eq!(ui.prefs["theme"],"light");
    check(&ui,"light-zh",false);
    ui.key(40);
    assert_eq!(ui.pt.focus,"language_drawer");
    ui.key(13);
    draw(&mut ui);
    check(&ui,"drawer-light-zh",true);
    ui.key(40);
    assert_eq!(ui.pt.focus,"appearance:language:en");
    ui.key(38);
    assert_eq!(ui.pt.focus,"appearance:language:zh");
    ui.key(40);
    ui.key(13);
    draw(&mut ui);
    assert_eq!(ui.language(),"en");
    assert_eq!(ui.pt.focus,"language_drawer");
    for (i,&(code,_)) in LANGUAGES.iter().enumerate().skip(1){
        check(&ui,&format!("light-{code}"),false);
        if code=="en" {
            press(&mut ui,"appearance:theme:dark");
            check(&ui,"dark-en",false);
            press(&mut ui,"appearance:theme:light");
        }
        press(&mut ui,"language_drawer");
        check(&ui,&format!("drawer-light-{code}"),true);
        // Reselect the last language to test dismissal without a change.
        let next=LANGUAGES[(i+1).min(LANGUAGES.len()-1)].0;
        press(&mut ui,&format!("appearance:language:{next}"));
        assert_eq!(ui.language(),next);
        assert_eq!(ui.pt.focus,"language_drawer");
    }
    for value in ["system","dark"]{
        press(&mut ui,&format!("appearance:theme:{value}"));
        assert_eq!(ui.prefs["theme"],value);
        assert_eq!(ui.popup(),"appearance");
    }
    press(&mut ui,"language_drawer");
    press(&mut ui,"appearance:language:zh");
    assert_eq!(ui.language(),"zh");
    press(&mut ui,"language_drawer");
    check(&ui,"drawer-dark-zh",true);
    press(&mut ui,"drawer_back");
    // A second click during the exit should reverse the drawer without
    // invoking a language or a theme underneath it.
    press(&mut ui,"language_drawer");
    ui.effects=true;
    ui.down(292.,189.,false,false);
    ui.up(292.,189.);
    assert!(!ui.pop.language_open);
    ui.pop.language_tick=Some(Instant::now()-Duration::from_millis(40));
    draw(&mut ui);
    assert!(ui.hits.iter().all(|h|h.id=="language_drawer"));
    press(&mut ui,"language_drawer");
    assert!(ui.pop.language_open);
    ui.effects=false;
    draw(&mut ui);
    press(&mut ui,"drawer_back");
    for key in [27,37]{
        press(&mut ui,"language_drawer");
        ui.key(40);
        ui.key(key);
        draw(&mut ui);
        assert_eq!(ui.popup(),"appearance");
        assert_eq!(ui.pt.focus,"language_drawer");
        assert_eq!(ui.language(),"zh");
        assert!(!ui.hits.iter().any(|h|h.id.starts_with("appearance:language:")));
    }
    press(&mut ui,"cancel");
    assert!(ui.popup().is_empty());
    press(&mut ui,"settings");
    press(&mut ui,"keys_dialog");
    assert_eq!(ui.popup(),"keys");
    press(&mut ui,"dialog_close");
    assert!(ui.popup().is_empty());
    press(&mut ui,"settings");
    ui.key(27);
    assert!(ui.popup().is_empty());
    // The inspector shares the language list, including the selected item.
    let selector=|ui:&mut Ui|s.draw(ui,|u,b|{
        u.language_selector(b,R(40.,40.,114.,28.));
        u.overlays(b);
    });
    selector(&mut ui);
    for (i,&(code,title)) in LANGUAGES.iter().enumerate(){
        ui.run_action("language",Value::Null);
        selector(&mut ui);
        assert_eq!(ui.pop.menu[i].0,title);
        assert_eq!(ui.pop.menu[i].2,code);
        assert_eq!(ui.pop.checked,Some(i.saturating_sub(1)));
        let hit=ui.hits.iter().find(|h|h.id==format!("menu:{i}")).unwrap().clone();
        ui.click(hit);
        assert_eq!(ui.language(),code);
        selector(&mut ui);
    }
    draw(&mut ui);
    ui.busy=true;
    press(&mut ui,"settings");
    assert!(ui.popup().is_empty());
    ui.busy=false;
    ui.shutdown();
}
