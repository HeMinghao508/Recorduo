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

fn near(v:f32,expected:f32){assert!((v-expected).abs()<0.0001,"{v} != {expected}")}

#[test]
fn slider_focus_keeps_the_same_light_face_at_fractional_dpi(){
    let screen=crate::ui::Raster::new(516,186);
    let frame=screen.frame(1.5,true,false,|b|{
        b.k.rect(R(0.,0.,344.,124.),b.t.panel,1.,0.);
        b.focus="slide:size";
        for (y,id,label) in [(8.,"slide:size","光标大小"),(64.,"slide:blur","光标运动模糊")] {
            b.label(R(18.,y,308.,20.),label);
            b.slider(R(10.,y+20.,324.,32.),id,0.5,0.,1.,0.01);
        }
    });
    for y in 0..48{
        let py=28.+(y as f32+0.5)/1.5;
        assert_eq!(frame.rgb(172.,py),frame.rgb(172.,py+56.));
    }
    if let Some(dir)=std::env::var_os("MIO_SLIDER_PROOF"){
        let bytes=unsafe{std::slice::from_raw_parts(frame.data.as_ptr().cast(),frame.data.len()*4)};
        crate::verify::observe::save(&std::path::PathBuf::from(dir).join("slider.png"),bytes,516,186,516*4).unwrap();
    }
}

#[test]
fn warp_control_pixels_hover_reversal_switch_and_slider_capture()->windows::core::Result<()>{
    unsafe{
        let (mut device,mut context)=(None,None);
        D3D11CreateDevice(None,D3D_DRIVER_TYPE_WARP,HMODULE::default(),D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),D3D11_SDK_VERSION,Some(&mut device),None,Some(&mut context))?;
        let (device,context)=(device.unwrap(),context.unwrap());
        let desc=D3D11_TEXTURE2D_DESC{Width:256,Height:256,Format:DXGI_FORMAT_B8G8R8A8_UNORM,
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

        // Advance logical frames as Ui::draw does, separating the frame on
        // which a target changes from a subsequent measured time interval.
        fn step(b:&mut Board,id:&str,active:Option<bool>,dt:f32)->(f32,f32,f32){
            if let Some(m)=b.motion.get_mut(id){m.used=false}
            b.dt=dt;
            b.more=false;
            b.anim(id,active)
        }
        assert_eq!(step(&mut b,"switch",Some(true),0.).2,1.);
        assert!(!b.more);
        step(&mut b,"switch",Some(false),0.);
        near(step(&mut b,"switch",Some(false),0.045).2,0.2962963);
        near(step(&mut b,"switch",Some(true),0.).2,0.2962963);
        near(step(&mut b,"switch",Some(true),0.045).2,0.7914952);
        assert_eq!(step(&mut b,"switch",Some(true),0.7).2,1.);
        b.hot="button";
        step(&mut b,"button",None,0.);
        near(step(&mut b,"button",None,0.04).0,0.4);
        b.hot="";
        step(&mut b,"button",None,0.);
        near(step(&mut b,"button",None,0.08).0,0.2);
        b.hot="button";
        step(&mut b,"button",None,0.);
        near(step(&mut b,"button",None,0.05).0,0.6);
        b.pressed="slide:a";
        step(&mut b,"slide:a",None,0.);
        near(step(&mut b,"slide:a",None,0.05).1,0.75);
        b.pressed="";
        step(&mut b,"slide:a",None,0.);
        near(step(&mut b,"slide:a",None,0.075).1,0.1875);
        near(step(&mut b,"slide:a",None,1.).1,0.);
        assert!(!b.more);
        for on in [true,false,true,false]{
            assert_eq!(b.anim("",Some(on)),(0.,0.,u8::from(on)as f32));
        }
        assert!(!b.more && !b.motion.contains_key(""));
        ink.rt.BeginDraw();
        ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
        for (i,x) in [108.9,109.,146.9,147.].into_iter().enumerate(){
            let y=16.+i as f32*32.;
            let r=R(9.,y-16.,238.,32.);
            b.hot="slide:a";b.pointer=[x,y];
            b.focus=if i<2{"slide:a"}else{""};
            b.slider(r,"slide:a",50.,0.,100.,1.);
            let fixed=range::thumb(r,0.5);
            assert_eq!(fixed.abs(),[109.,y-16.,147.,y+16.]);
            assert_eq!(b.hits.last().unwrap().r.abs(),r.abs());
        }
        b.slider(R(9.,128.,238.,32.),"",50.,0.,100.,1.);
        assert_eq!(b.hits.len(),4);
        b.hot="pressed";b.pressed="pressed";
        b.btn(R(8.,162.,64.,28.),"pressed","Mio",1);
        b.btn(R(80.,162.,64.,28.),"","Mio",1);
        b.focus="focus";
        b.btn(R(152.,162.,64.,28.),"focus","",0);
        let tile=R(220.,162.,32.,28.);
        let id="panel:scene";
        b.btn(tile,id,"",0);
        b.motion.get_mut(id).unwrap().used=false;
        b.dt=0.5;
        b.more=false;
        b.btn(tile,id,"",5);
        let selected=b.phase(id);
        assert!(b.more && selected.2>0. && selected.2<0.4);
        assert_eq!(b.phase(id),selected);
        b.motion.get_mut(id).unwrap().used=false;
        b.dt=0.;
        b.btn(R(220.,128.,32.,28.),id,"",0);
        assert_eq!(b.phase(id),selected);
        // A reflow changes both short side and corner clamp. Compare
        // all four rasterized corners on two sizes and a tiny surface.
        for (x,w,h) in [(4.,97.,55.),(108.,128.,43.),(240.,7.,4.)]{
            ink.surface(R(x,196.,w,h),14.,Some(0xffffff),Some(0xffffff),1.);
        }
        ink.rt.EndDraw(None,None)?;
        context.CopyResource(&staging,&texture);
        let mut map=D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging,0,D3D11_MAP_READ,0,Some(&mut map))?;
        let mut data=Vec::new();
        for y in 0..256{
            data.extend_from_slice(std::slice::from_raw_parts(map.pData.cast::<u8>().add(y*map.RowPitch as usize),1024));
        }
        context.Unmap(&staging,0);
        let red=|x:usize,y:usize|data[(y*256+x)*4+2];
        let alpha=|x:usize,y:usize|data[(y*256+x)*4+3];
        // The shadow fades away without a separate dark ledge or focus stroke.
        for y in [16,48,80,112]{
            let edge=alpha(128,y+11);
            assert!((5..=15).contains(&edge));
            assert!(alpha(128,y-12).abs_diff(edge)<=1);
            assert!(edge>alpha(128,y+12) && alpha(128,y+12)>alpha(128,y+14));
            assert!(red(128,y-11)>246 && red(128,y+10)>246);
        }
        for y in [16,112]{assert!(red(128,y-6)>red(128,y+6))}
        for y in [48,80]{assert_eq!(red(128,y+6),255)}
        for x in [38,110,128,144,190]{assert!(alpha(x,144).abs_diff(115)<=2,"disabled slider at {x} alpha={}",alpha(x,144))}
        for x in 20..60{
            // The overlapping hover layer, glyph and base must fade as one object.
            assert!(alpha(x,176).abs_diff(173)<=2,"pressed button at {x} alpha={}",alpha(x,176));
            assert!(alpha(x+72,176).abs_diff(87)<=2,"disabled button at {x} alpha={}",alpha(x+72,176));
        }
        assert!(alpha(40,176).abs_diff(173)<=2);
        assert!(alpha(112,176).abs_diff(87)<=2);
        assert!(alpha(184,176).abs_diff(20)<=2);
        assert!(alpha(236,176).abs_diff((selected.2*255.).round()as u8)<=2);
        for (x,w,h) in [(4,97,55),(108,128,43)]{
            for edge in [x,x+w-1]{
                for y in [196,196+h-1]{assert_eq!(alpha(edge,y),0)}
                assert!(alpha(edge,196+h/2)>230);
            }
            assert_eq!(alpha(x+w/2,196+h/2),255);
        }
        assert!(alpha(243,198)>230);
        Ok(())
    }
}
