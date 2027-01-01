use super::*;
use windows::{core::Interface,Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{D3D_DRIVER_TYPE_WARP,D3D_FEATURE_LEVEL_11_0},
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM,DXGI_SAMPLE_DESC},
    },
}};

#[test]
fn dock_original_threshold_quartic_tail_and_interrupted_opacity(){
    let mut d=Dock{width:320.,..Default::default()};
    d.set("scene");
    for ms in 1..=260{
        let moving=d.advance(0.001);
        let expected=1.-(1.-ms as f64/260.).powi(4);
        assert!((d.amount as f64-expected).abs()<0.00001);
        assert!((d.opacity as f64-(ms as f64/180.).min(1.)).abs()<0.00001);
        if ms<260{assert!(moving)}
    }
    d.advance(0.001);
    d.set("");
    d.advance(0.045);
    assert!((d.opacity-0.75).abs()<0.00001);
    let width=d.amount;
    d.set("scene");
    d.advance(0.09);
    assert!((d.opacity-0.875).abs()<0.00001);
    assert!((d.amount-(1.+(width-1.)*(1.-0.09f32/0.26).powi(4))).abs()<0.00001);
    d.set("");
    d.advance(0.09);
    assert!((d.opacity-0.4375).abs()<0.00001);
    assert!(!d.advance(1.));
    assert!(d.last.is_empty()&&d.amount==0.&&d.opacity==0.);

    for (pixels,animated) in [(0.999,false),(1.,true),(1.001,true)]{
        let mut d=Dock{page:"scene".into(),width:256.,amount:pixels/256.,opacity:0.4,..Default::default()};
        d.set("");
        assert_eq!(d.advance(0.001),animated);
        assert_eq!(d.opacity>0.,animated);
        assert_eq!(d.amount>0.,animated);
        assert_eq!(d.last.is_empty(),!animated);
    }
}

#[test]
fn warp_inspector_268_dip_divider_threshold_and_clipped_enter_exit_hits()->windows::core::Result<()>{
    let dir=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let home=dir.parent().unwrap().to_owned();
    mio_skia::set_home(&home).unwrap();
    let profile=std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
        .join(format!("dock-warp-{}",std::process::id()));
    let mut ui=Ui::new(std::sync::Arc::new(crate::Host{home,smoke:true,data:Some(profile),..Default::default()})).unwrap();
    ui.screen.doc=json!({"aspect":1.6,"duration":4,"fps":30,"clips":[],"layers":[]});
    ui.screen.divider=0.25;
    ui.h=760.;
    ui.screen.left.width=268.;
    ui.screen.right.width=268.;
    ui.screen.left.set("caption");
    ui.screen.right.set("mark");
    ui.screen.marks_open=true;
    let ink=unsafe{
        let mut device=None;
        D3D11CreateDevice(None,D3D_DRIVER_TYPE_WARP,HMODULE::default(),D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),D3D11_SDK_VERSION,Some(&mut device),None,None)?;
        let mut texture=None;
        device.unwrap().CreateTexture2D(&D3D11_TEXTURE2D_DESC{
            Width:1100,Height:760,MipLevels:1,ArraySize:1,Format:DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_DEFAULT,
            BindFlags:(D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE).0 as _,..Default::default()
        },None,Some(&mut texture))?;
        crate::ui::icons::ink(texture.unwrap().cast()?)?
    };
    let paint=|ui:&mut Ui,dt:f32|->windows::core::Result<()>{
        let mut motion=HashMap::new();
        let mut b=Board{k:&ink,t:Theme::new(false),pointer:[0.;2],dt,lang: Default::default(),focus:"",hot:"",pressed:"",
            hits:vec![],motion:&mut motion,more:false,clip:None,opacity:1.};
        unsafe{ink.rt.BeginDraw()}
        ui.editor(&mut b,false);
        unsafe{ink.rt.EndDraw(None,None)?}
        ui.hits=b.hits;
        Ok(())
    };
    let rect=|ui:&Ui,id:&str|ui.hits.iter().find(|h|h.id==id).map(|h|h.r);
    ui.effects=false;
    for (width,side) in [(846.,200.),(981.,267.5),(982.,268.),(1100.,268.)]{
        ui.w=width;
        paint(&mut ui,1.)?;
        for (close,splitter) in [("panel_close:caption","left_div"),("panel_close:mark","right_div")]{
            let hit=rect(&ui,close).unwrap();
            assert!((hit.2-30.*side/268.).abs()<0.001&&(hit.3-hit.2).abs()<0.001);
            assert_eq!(ui.hit(hit.x(),hit.y()).unwrap().id,close);
            assert_eq!(rect(&ui,splitter).is_some(),side>=268.);
        }
    }
    ui.effects=true;
    ui.screen.right.set("");
    paint(&mut ui,0.001)?;
    assert!(ui.screen.right.area.2>250.);
    for id in ["panel_close:mark","right_div","tool:text"]{assert!(rect(&ui,id).is_none())}
    paint(&mut ui,0.26)?;
    assert!(ui.screen.right.last.is_empty());
    ui.screen.right.set("mark");
    paint(&mut ui,0.010)?;
    let area=ui.screen.right.area;
    assert!(area.2>34.&&area.2<70.);
    let close=rect(&ui,"panel_close:mark").unwrap();
    assert_eq!(ui.hit(close.x(),close.y()).unwrap().id,"panel_close:mark");
    assert!(area.contains(close.x(),close.y()));
    // The fixed left tool remains usable as the right inspector opens.
    let tools=ui.hits.iter().filter(|h|h.id=="rail_tool:text").collect::<Vec<_>>();
    assert_eq!(tools.len(),1);
    let tool=tools[0].r;
    assert!(tool.right()<ui.screen.left.area.0);
    assert_eq!(ui.hit(tool.x(),tool.y()).unwrap().id,"rail_tool:text");
    ui.shutdown();
    Ok(())
}
