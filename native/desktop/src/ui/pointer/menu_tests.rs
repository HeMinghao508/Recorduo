use super::*;

fn isolated(name:&str)->Ui{
    let dir=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let home=dir.parent().unwrap().to_owned();
    let profile=std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
        .join(format!("menu-{name}-{}",std::process::id()));
    mio_skia::set_home(&home).unwrap();
    let mut ui=Ui::new(std::sync::Arc::new(crate::Host{
        home,smoke:true,data:Some(profile),..Default::default()
    })).unwrap();
    ui.hits=vec![
        Hit{id:"theme".into(),r:R(100.,90.,112.,28.),..Default::default()},
        Hit{id:"language".into(),r:R(260.,90.,110.,28.),..Default::default()},
    ];
    ui
}

#[test]
fn release_includes_five_dips_on_all_sides_and_reopen_retires_exit(){
    let mut ui=isolated("anchor");
    ui.effects=true;
    for gap in [4.,5.,5.125,6.]{
        for (x,y) in [(100.-gap,104.),(212.+gap,104.),(156.,90.-gap),(156.,118.+gap)]{
            ui.down(156.,104.,false,false);
            assert_eq!(ui.pop.source_id,"theme");
            assert!(ui.pop.exit_menu.is_empty());
            ui.up(x,y);
            assert_eq!(!ui.pop.menu.is_empty(),gap<=5.,"{x}, {y}");
            if gap<=5.{
                assert!(ui.pop.locked);
                ui.down(156.,104.,false,false);
                ui.up(156.,104.);
            }
            assert!(ui.pop.menu.is_empty()&&!ui.pop.exit_menu.is_empty());
            assert!(ui.hit(118.,145.).is_none());
        }
    }
    ui.down(156.,104.,false,false);
    ui.up(156.,104.);
    ui.down(302.,104.,false,false);
    assert_eq!(ui.pop.source_id,"language");
    assert!(!ui.pop.menu.is_empty()&&ui.pop.exit_menu.is_empty());
    ui.abort();
    assert!(ui.pop.menu.is_empty());
    ui.effects=false;
    ui.down(156.,104.,false,false);
    ui.up(156.,104.);
    ui.key(27);
    assert!(ui.pop.menu.is_empty()&&ui.pop.exit_menu.is_empty());
    ui.shutdown();
}

#[test]
fn checked_menu_rows_stay_neutral_until_pointer_or_keyboard_navigation(){
    let mut ui=isolated("neutral-check");
    ui.effects=false;
    ui.resize(576,512,1.);
    ui.prefs["theme"]=json!("light");
    ui.lobby.devices=json!({"microphone":{"list":[{"id":"fake","name":"Mic"}]}});
    ui.lobby.chosen=json!({"microphone":{"id":"fake"}});
    ui.lobby.sources=vec![json!({"name":"A","source":{"kind":"display"}}),
        json!({"name":"B","source":{"kind":"display"}})];
    ui.lobby.source=1;
    for id in ["microphone","source"]{
        ui.hits.push(Hit{id:id.into(),r:R(100.,90.,112.,28.),..Default::default()});
    }
    let anchors=ui.hits.clone();
    let canvas=Raster::new(576,512);
    let theme=Theme::new(false);
    let draw=|ui:&mut Ui|canvas.frame(1.,false,false,|b|{
        b.hits=anchors.clone();
        ui.overlays(b);
    });
    for key in ["theme","microphone","source","display"]{
        ui.pt.hover="menu:1".into();
        match key{
            "theme"=>ui.menu(key,vec![("A".into(),"dismiss".into(),json!("dark")),
                ("B".into(),"keys_dialog".into(),json!("light"))]),
            "display"=>{ui.start_toolbar();ui.toolbar_sources(key)}
            _=>ui.device_menu(key),
        }
        assert_eq!((ui.pop.checked,ui.pop.selected),(Some(1),1));
        let r=ui.pop.rect;
        let row=ui.menu_hit(r.x(),r.1+47.).r;
        let (x,y)=(row.right()-9.,row.y());
        ui.pt.x=x;ui.pt.y=y;
        ui.hover(x,y); // a layout notification, without pointer movement
        let opened=draw(&mut ui);
        opened.near(x,y,theme.menu,255);
        assert!(opened.count(R(row.0+4.,row.1+2.,16.,24.),|rgb|rgb>>16>100)>3);
        if key=="theme"{
            ui.key(13);
            assert_eq!(ui.pop.dialog,"keys");
            ui.key(27);
            continue
        }
        ui.hover(x-1.,y);
        draw(&mut ui).near(x,y,theme.selected,255);
        ui.hover(r.0+1.,y);
        draw(&mut ui).near(x,y,theme.menu,255);
        ui.key(40);
        draw(&mut ui).near(x,y-28.,theme.selected,255);
        assert_eq!((ui.pop.checked,ui.pop.selected),(Some(1),0));
        ui.key(27);
    }
    ui.shutdown();
}

#[test]
fn prefix_cycles_extends_expires_and_scrolls_to_the_selected_row(){
    for ms in [899,900,901]{assert_eq!(prefix_expired(Duration::from_millis(ms)),ms==901)}
    let mut ui=isolated("keys");
    let mut items=vec![popup::choice("Beta","settings");40];
    for (i,s) in [(1,"Apple"),(17,"Alpha"),(35,"Arrow"),(39,"7-Zip")]{items[i].0=s.into()}
    ui.menu("theme",items);
    for (key,index) in [(65,1),(65,17),(82,35)]{
        ui.key(key);
        assert_eq!(ui.pop.selected,index);
    }
    assert_eq!(ui.pop.prefix,"ar");
    assert!(ui.pop.offset>0);
    ui.pop.prefix_time=Some(Instant::now()-Duration::from_millis(930));
    ui.key(55);
    assert_eq!(ui.pop.prefix,"7");
    assert_eq!(ui.pop.selected,39);
    assert_eq!(ui.menu_hit(ui.pop.rect.x(),ui.pop.rect.bottom()-19.).id,"menu:39");
    for (key,index) in [(40,0),(38,39),(36,0),(35,39),(46,39)]{
        ui.key(key);
        assert_eq!(ui.pop.selected,index);
        assert_eq!(ui.pop.menu.len(),40);
    }
    ui.key(9);
    assert!(ui.pop.menu.is_empty()&&ui.pop.dialog.is_empty());
    for key in [13,32]{
        ui.menu("theme",vec![popup::choice("Keyboard shortcuts","keys_dialog")]);
        ui.key(key);
        assert_eq!(ui.pop.dialog,"keys");
        assert!(ui.pop.menu.is_empty());
        ui.key(27);
    }
    ui.shutdown();
}

mod routed {
    use super::*;
    use windows::{core::Interface,Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct2D::Common::D2D1_COLOR_F,
            Direct3D::{D3D_DRIVER_TYPE_WARP,D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM,DXGI_SAMPLE_DESC},
        },
    }};

    fn render(draw:impl FnOnce(&mut Board))->windows::core::Result<Vec<u8>>{
        unsafe{
            let (mut device,mut context)=(None,None);
            D3D11CreateDevice(None,D3D_DRIVER_TYPE_WARP,HMODULE::default(),D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),D3D11_SDK_VERSION,Some(&mut device),None,Some(&mut context))?;
            let (device,context)=(device.unwrap(),context.unwrap());
            let desc=D3D11_TEXTURE2D_DESC{Width:576,Height:512,Format:DXGI_FORMAT_B8G8R8A8_UNORM,
                MipLevels:1,ArraySize:1,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},
                Usage:D3D11_USAGE_DEFAULT,BindFlags:(D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE).0 as _,..Default::default()};
            let (mut texture,mut staging)=(None,None);
            device.CreateTexture2D(&desc,None,Some(&mut texture))?;
            device.CreateTexture2D(&D3D11_TEXTURE2D_DESC{Usage:D3D11_USAGE_STAGING,BindFlags:0,
                CPUAccessFlags:D3D11_CPU_ACCESS_READ.0 as _,..desc},None,Some(&mut staging))?;
            let (texture,staging)=(texture.unwrap(),staging.unwrap());
            let ink=Ink::new(texture.cast()?)?;
            let mut motion=HashMap::new();
            let mut b=Board{k:&ink,t:Theme::new(false),pointer:[0.;2],dt:0.,lang: Default::default(),focus:"",hot:"",pressed:"",
                hits:vec![],motion:&mut motion,more:false,clip:None,opacity:1.};
            ink.rt.SetDpi(96.,96.);
            ink.rt.BeginDraw();
            ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
            draw(&mut b);
            ink.rt.EndDraw(None,None)?;
            context.CopyResource(&staging,&texture);
            let mut map=D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&staging,0,D3D11_MAP_READ,0,Some(&mut map))?;
            let mut data=Vec::with_capacity(576*512*4);
            for y in 0..512{
                data.extend_from_slice(std::slice::from_raw_parts(map.pData.cast::<u8>().add(y*map.RowPitch as usize),576*4));
            }
            context.Unmap(&staging,0);
            Ok(data)
        }
    }
    // Every test uses a private queue on a fresh thread. Only that queue sees
    // the temporary Shift bit. No system key events, hooks or input attachment.
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState,SetKeyboardState};
    struct QueueState([u8;256]);
    impl Drop for QueueState{
        fn drop(&mut self){unsafe{SetKeyboardState(self.0.as_mut_ptr());}}
    }
    fn with_editor(test:impl FnOnce(&mut Ui)+Send+'static){
        std::thread::spawn(move||{
            let dir=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
            mio_skia::set_home(dir.parent().unwrap()).unwrap();
            let (host,file)=crate::captions::test_files::generated_project();
            let before=std::fs::read(&file).unwrap();
            let doc=host.editor.lock().unwrap().as_ref().unwrap().session();
            let mut ui=Ui::new(host).unwrap();
            ui.effects=false;
            ui.screen.doc=doc;
            ui.screen.timeline.rail.1=480.;
            ui.w=576.;ui.h=512.;
            ui.hits=[("theme",30.),("snap",180.),("tools",330.),("stage",460.)]
                .map(|(id,x)|Hit{id:id.into(),r:R(x,60.,80.,28.),..Default::default()}).into();
            let mut prior=[0u8;256];
            assert_ne!(unsafe{GetKeyboardState(prior.as_mut_ptr())},0);
            let _restore=QueueState(prior);
            shift(false);
            let snapshot=ui.screen.doc.clone();
            test(&mut ui);
            assert_eq!(ui.screen.doc,snapshot);
            assert!(!ui.busy);
            ui.shutdown();
            assert_eq!(std::fs::read(file).unwrap(),before);
        }).join().unwrap();
    }
    fn shift(held:bool){
        let mut keys=[0u8;256];
        if held{keys[16]=0x80;}
        assert_ne!(unsafe{SetKeyboardState(keys.as_mut_ptr())},0);
    }
    fn overlay(ui:&mut Ui)->Vec<u8>{
        render(|b|{
            b.hits=std::mem::take(&mut ui.hits);
            ui.overlays(b);
            ui.hits=std::mem::take(&mut b.hits);
        }).unwrap()
    }
    fn pixels(data:&[u8],r:R)->usize{
        let mut result=0;
        for y in r.1 as usize..r.bottom() as usize{
            for x in r.0 as usize..r.right() as usize{
                let k=(y*576+x)*4;
                if data[k+2]>115&&data[k+1]>115{result+=1}
            }
        }
        result
    }
    fn target(ui:&Ui,id:&str)->R{ui.hits.iter().find(|h|h.id==id).unwrap().r}
    fn row(ui:&Ui,id:&str)->R{
        let i=ui.pop.menu.iter().position(|(_,a,_)|a==id).unwrap();
        target(ui,&format!("menu:{i}"))
    }

    #[test]
    fn warp_held_selection_locked_second_click_cancel_and_unrelated_press(){
        with_editor(|ui|{
            ui.down(70.,74.,false,false);
            assert!(!ui.pop.locked);
            let data=overlay(ui);
            let checked=target(ui,"menu:0");
            let light=target(ui,"menu:1");
            assert_eq!(ui.pop.checked,Some(0));
            assert!(pixels(&data,R(checked.0+4.,checked.1+2.,16.,24.))>3);
            assert_eq!(pixels(&data,R(light.0+4.,light.1+2.,16.,24.)),0);
            ui.hover(light.x(),light.y());
            assert_eq!(ui.pop.selected,1);
            ui.up(light.x(),light.y());
            assert_eq!(ui.prefs["theme"],"light");
            assert_eq!(ui.pt.focus,"theme");
            assert!(ui.pop.menu.is_empty());
            ui.down(70.,74.,false,false);ui.up(70.,74.);
            assert_eq!(ui.pop.checked,Some(1));
            assert!(ui.pop.locked);
            overlay(ui);
            ui.down(checked.x(),checked.y(),false,false);
            ui.up(checked.x(),checked.y());
            assert_eq!(ui.prefs["theme"],"dark");
            ui.down(70.,74.,false,false);ui.up(70.,74.);overlay(ui);
            ui.down(220.,74.,false,false);
            assert!(ui.pop.menu.is_empty()&&!ui.screen.timeline.no_snap);
            ui.up(220.,74.);ui.up(220.,74.);
            assert!(ui.screen.timeline.no_snap);
            for abort in [true,false]{
                ui.down(70.,74.,false,false);ui.hover(light.x(),light.y());
                if abort{ui.abort();ui.up(light.x(),light.y())}else{ui.up(10.,490.)}
                assert!(ui.pop.menu.is_empty()&&ui.drag().is_empty());
                assert_eq!(ui.prefs["theme"],"dark");
            }
            for second in [true,false]{
                ui.menu("theme",vec![popup::choice("Counter","path_next")]);
                let r=ui.pop.rect;
                let previous=ui.pop.page;
                if second{ui.up(70.,74.);ui.down(r.x(),r.y(),false,false)}
                ui.hover(r.x(),r.y());ui.up(r.x(),r.y());ui.up(r.x(),r.y());
                assert_eq!(ui.pop.page,previous+1);
            }
        });
    }

    #[test]
    fn warp_stage_context_right_drag_apps_shift_f10_and_accelerator_priority(){
        with_editor(|ui|{
            ui.down(490.,78.,false,true);
            assert_eq!(ui.pop.anchor,R(490.,78.,1.,1.));
            assert!(!ui.pop.locked);
            let data=overlay(ui);
            let arrow=row(ui,"tool:arrow");
            assert!(ui.pop.menu.iter().any(|(s,id,_)|id=="tool:arrow"&&s.ends_with("\tA")));
            assert!(pixels(&data,R(arrow.0+4.,arrow.1+2.,18.,24.))>5);
            assert!(pixels(&data,R(arrow.right()-27.,arrow.1+2.,21.,24.))>3);
            let blur=row(ui,"tool:blur");
            let at=|dy:usize|data[(((blur.1 as usize)-dy)*576+blur.x() as usize)*4+2];
            assert!(at(0)>at(4)||at(1)>at(4));
            ui.hover(arrow.x(),arrow.y());ui.up(arrow.x(),arrow.y());
            assert_eq!(ui.screen.tool,"arrow");
            assert!(ui.pop.menu.is_empty());
            ui.screen.tool.clear();
            for opening in [93,121]{
                ui.pt.focus="stage".into();
                shift(opening==121);ui.key(opening);shift(false);
                assert_eq!(ui.pop.anchor,R(500.,74.,1.,1.));
                assert!(ui.pop.locked&&ui.pop.menu.len()==9);
                let time=ui.time();
                for key in [65,35,36,37,39,46]{
                    ui.key(key);
                    assert!(!ui.pop.menu.is_empty()&&ui.screen.tool.is_empty());
                    assert_eq!(ui.time(),time);
                }
                ui.key(27);
                assert_eq!(ui.pt.focus,"stage");
            }
            for opening in [13,32,38,40]{
                ui.pt.focus="tools".into();ui.key(opening);
                assert!(ui.pop.locked&&ui.pop.checked.is_none());
                assert_eq!(ui.pop.selected,if opening==38{8}else{0});
                ui.key(9);
                assert_eq!(ui.pt.focus,"tools");
                ui.pt.focus="theme".into();ui.prefs["theme"]=json!("light");
                ui.key(opening);
                assert_eq!((ui.pop.checked,ui.pop.selected),(Some(1),1));
                ui.key(27);
            }
        });
    }

    #[test]
    fn warp_delete_only_eligible_item_cancel_is_default_and_drag_never_applies(){
        with_editor(|ui|{
            ui.screen.right.page="mark".into();
            ui.screen.timeline.selection=vec![(3,0)];
            ui.screen.right.values=json!({"Slots":[{"Stroke":2},null]});
            let saved=ui.screen.right.values.clone();
            for (i,x) in [(1,100.),(2,200.)]{
                ui.hits.push(Hit{id:format!("slot:{i}"),r:R(x,136.,48.,32.),..Default::default()});
            }
            for via in ["drag","click","Del"]{
                ui.down(124.,152.,false,true);ui.up(124.,152.);
                assert!(ui.pop.locked);
                let pixels_out=overlay(ui);
                let trash=target(ui,"menu_delete:0");
                let apply=target(ui,"menu:0");
                assert!(pixels(&pixels_out,trash.pad(4.))>4);
                assert_eq!(ui.menu_hit(trash.x(),trash.y()).id,"menu_delete:0");
                assert_eq!(ui.menu_hit(trash.0-1.,trash.y()).id,"menu:0");
                if via=="Del"{
                    shift(true);ui.key(46);shift(false);
                    assert!(!ui.pop.menu.is_empty());
                    ui.key(46);
                }else{
                    ui.down(trash.x(),trash.y(),false,false);
                    let x=if via=="drag"{apply.x()}else{trash.x()};
                    ui.hover(x,trash.y());ui.up(x,trash.y());
                }
                assert!(ui.pop.menu.is_empty()&&!ui.busy);
                if via=="drag"{assert!(ui.pop.dialog.is_empty())}
                else{
                    assert_eq!(ui.pop.dialog,"confirm");
                    assert_eq!(ui.pop.action,"slot_action:clearStyle");
                    assert_eq!(ui.pop.form["value"],1);
                    assert_eq!(ui.pt.focus,"cancel");
                    ui.key(27);
                }
                assert_eq!(ui.screen.right.values,saved);
            }
            ui.down(224.,152.,false,true);ui.up(224.,152.);
            assert_eq!(ui.pop.menu.len(),1);
            ui.key(46);
            assert_eq!(ui.pop.menu[0].1,"slot_action:saveStyle");
            assert!(ui.pop.dialog.is_empty()&&!ui.busy);
            ui.key(27);
            assert_eq!(ui.screen.timeline.selection,vec![(3,0)]);
        });
    }

    #[test]
    fn shelf_apps_delete_needs_eligible_project_and_never_confirms_itself(){
        with_editor(|ui|{
            let doc=ui.screen.doc.take();
            let project=ui.host.home.join("工程.recorduo");
            ui.hits=vec![Hit{id:"recent:0".into(),r:R(24.,140.,180.,86.),meta:json!(0),..Default::default()}];
            for (owned,permitted,missing) in [(true,true,false),(true,false,false),(false,true,false),(true,true,true)]{
                ui.lobby.entries=vec![json!({"path":project,"name":"Generated","project":owned,
                    "recyclable":permitted,"missing":missing})];
                ui.pt.focus="recent:0".into();
                ui.key(93);
                assert_eq!(ui.lobby.selected,Some(0));
                let allowed=owned&&permitted&&!missing;
                assert_eq!(ui.pop.menu.iter().any(|(_,id,_)|id=="shelf:recycle"),allowed);
                assert_eq!(ui.pop.menu[0].1,if missing{"shelf:relink"}else{"shelf:open"});
                let r=ui.pop.rect;
                assert_eq!(ui.menu_hit(r.right()-16.,r.1+19.).id=="menu_delete:0",allowed);
                ui.key(46);
                if allowed{
                    assert!(ui.pop.menu.is_empty());
                    assert_eq!(ui.pop.dialog,"confirm");
                    assert_eq!(ui.pop.action,"recycle");
                    assert_eq!(ui.pt.focus,"cancel");
                    assert_eq!(ui.pop.form["value"]["path"],json!(project));
                    assert_eq!(ui.pop.form["value"]["confirmation"]["path"],json!(project));
                }else{assert!(!ui.pop.menu.is_empty()&&ui.pop.dialog.is_empty())}
                ui.key(27);
                assert!(ui.pop.menu.is_empty()&&ui.pop.dialog.is_empty()&&!ui.busy);
            }
            ui.screen.doc=doc;
        });
    }
}
