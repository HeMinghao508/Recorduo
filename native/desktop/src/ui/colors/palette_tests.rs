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
        ink.rt.SetDpi(192.,192.);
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

#[test]
fn warp_palette_case_order_and_inside_rings_in_both_themes()->windows::core::Result<()>{
    let normal:[u32;8]=[0xffffff,0x19191b,0xff655f,0xffce53,0x4fd6a5,0x649dff,0xad82fa,0xff93c2];
    let island:[u32;8]=[0x39393c,0x86868b,0xffffff,0xff655f,0xffce53,0x4fd6a5,0x649dff,0xad82fa];
    let cases=[
        ("mark","Color","#ff93c2",Some(7)),
        ("scene","Color","#123456",None),
        ("input","IslandColor","#39393c",Some(0)),
        ("input","IslandColor","#86868B",Some(1)),
        ("mark","Color","#FFce53",Some(3)),
        ("scene","Color","#649DFF",Some(5)),
    ];
    for light in [false,true]{
        let data=render(|b|{
            b.t=Theme::new(light);
            for (j,(page,key,current,_)) in cases.into_iter().enumerate(){
                let row=R(0.,j as f32*32.,256.,28.);
                shade_row(b,row,page,key,current);
                assert_eq!(b.hits.len(),8);
                let expected=if page=="input"{island}else{normal};
                for (i,hit) in b.hits.drain(..).enumerate(){
                    assert_eq!(hit.meta,json!(format!("#{:06X}",expected[i])));
                    assert!(hit.id.starts_with(&format!("option:{page}:{key}:")));
                    assert_eq!(hit.r.abs(),[i as f32*32.,row.1,(i+1)as f32*32.,row.bottom()]);
                }
            }
        })?;
        let (accent,line):(u32,u32)=if light{(0x3478f6,0xe5e5e5)}else{(0x3478f6,0x343434)};
        let pixel=|x:usize,y:usize|{
            let p=(y*576+x)*4;
            u32::from_le_bytes(data[p..p+4].try_into().unwrap())
        };
        for (j,(page,_,_,selected)) in cases.into_iter().enumerate(){
            let expected=if page=="input"{island}else{normal};
            for (i,color) in expected.into_iter().enumerate(){
                let (x,y)=(32+64*i,28+64*j);
                let active=selected==Some(i);
                let edge=if active{accent}else{line};
                assert_eq!(pixel(x,y),0xff000000|color);
                // At 2x density, a 21 DIP disc covers 42 physical pixels.
                let span=(x-25..x+25).filter(|&p|pixel(p,y)>>24>127).count();
                assert_eq!(span,42);
                assert_eq!(pixel(x+19,y),0xff000000|edge);
                assert_eq!(pixel(x+16,y),0xff000000|if active{edge}else{color});
                assert_eq!(pixel(x+13,y),0xff000000|color);
            }
        }
    }
    Ok(())
}

#[test]
fn warp_inspector_fade_reaches_full_alpha_at_140ms()->windows::core::Result<()>{
    let frames:[(f32,f32);6]=[(0.,0.45),(0.035,0.5875),(0.07,0.725),(0.105,0.8625),(0.14,1.),(0.7,1.)];
    let data=render(|b|{
        for (j,(time,expected)) in frames.into_iter().enumerate(){
            let amount=fade(time);
            assert!((amount-expected).abs()<0.0001);
            let row=R(0.,j as f32*32.,96.,28.);
            b.k.clip(row);
            let body=b.k.opacity_layer(row,amount);
            b.k.rect(row,0x181818,1.,0.);
            b.k.circle(row.x(),row.y(),10.5,b.t.selected,1.);
            b.k.circle(row.x(),row.y(),7.5,0xffffff,1.);
            drop(body);
            b.k.pop();
        }
    })?;
    for (j,(_,expected)) in frames.into_iter().enumerate(){
        for x in [9,96,113]{
            let alpha=data[((28+64*j)*576+x)*4+3];
            assert!(alpha.abs_diff((expected*255.).round()as u8)<=2);
        }
    }
    Ok(())
}

#[test]
fn warp_inspector_track_overlays_padding_and_keeps_document_range()->windows::core::Result<()>{
    let data=render(|b|{
        for (i,id) in ["scroll:left","scroll:right"].into_iter().enumerate(){
            let x=i as f32*136.;
            let viewport=R(x,12.,128.,200.);
            b.hit(viewport,"body","",Value::Null);
            b.scroll_bar(viewport,200.,0.,id);
            assert_eq!(b.hits.len(),1);
            b.scroll_bar(viewport,2000.,if i==0{0.}else{5000.},id);
            assert_eq!(b.hits.len(),2);
            assert_eq!(b.hits[0].r.abs(),viewport.abs());
            let bar=&b.hits[1];
            assert_eq!(bar.r.abs(),[x+118.,17.,x+126.,200.]);
            assert_eq!(bar.meta[1],1800.);
            assert_eq!(num(&bar.meta[2]),if i==0{0.}else{1800.});
            assert!((num(&bar.meta[0])*183.-20.).abs()<0.001);
            b.hits.clear();
        }
    })?;
    let alpha=|x:usize,y:usize|data[(y*576+x)*4+3];
    for (x,y,empty) in [(244,54,380),(516,380,54)]{
        assert_eq!(alpha(x,empty),0);
        assert_eq!(alpha(x-5,y),0);
        assert_eq!(alpha(x+4,y),0);
        assert_eq!(alpha(x,y),255);
        assert_eq!(data[(y*576+x)*4+2],0x38);
    }
    Ok(())
}

#[test]
fn warp_workspace_fade_preserves_video_cutout_and_obeys_disabled_motion()->windows::core::Result<()>{
    // Each strip records a new frame. The left half represents opaque editor
    // controls and the right half the transparent hole above the DComp video.
    let frames=[(0,true,0.45f32),(70,true,0.725),(140,true,1.),(170,true,1.),
        (200,false,1.),(230,true,1.),(300,true,0.45),(320,false,1.),(335,true,1.)];
    let now=Instant::now();
    for light in [false,true]{
        let data=render(|b|{
            let mut entered=None;
            b.t=Theme::new(light);
            let header=R(0.,0.,280.,16.);
            b.k.rect(header,0x808080,1.,0.);
            b.hit(header,"unchanged","",Value::Null);
            for (i,(ms,effects,alpha)) in frames.into_iter().enumerate(){
                // A new Studio is created only for a newly opened document.
                if matches!(ms,200|300){entered=None}
                let r=R(0.,20.+24.*i as f32,280.,24.);
                b.k.rect(R(r.0,r.1,140.,24.),0x808080,1.,0.);
                b.more=false;
                if let Some(cover)=editor::fade_workspace(b,&mut entered,now+Duration::from_millis(ms),effects){
                    let pixel=cover.pixel();
                    assert!(((pixel>>24)as f32-255.*(1.-alpha)).abs()<=0.51);
                    assert!(((pixel&255)as f32-(cover.background&255)as f32*(1.-alpha)).abs()<=1.);
                    b.k.rect(r,cover.background,cover.opacity,0.);
                }
                assert_eq!(b.more,alpha<1.);
                assert_eq!(b.hits.len(),1);
                assert_eq!(b.hits[0].id,"unchanged");
            }
        })?;
        let bg=if light{232.}else{16.};
        let channel=|x:usize,y:usize,c:usize|data[4*(y*576+x)+c];
        assert_eq!(channel(32,12,2),128);
        for (i,(_,_,alpha)) in frames.into_iter().enumerate(){
            let y=64+48*i;
            let red=(128.*alpha+bg*(1.-alpha)).round()as u8;
            assert!(channel(32,y,2).abs_diff(red)<=2);
            assert_eq!(channel(32,y,3),255);
            let video_mask=(255.*(1.-alpha)).round()as u8;
            assert!(channel(380,y,3).abs_diff(video_mask)<=2);
            if alpha==1.{assert_eq!(channel(380,y,3),0)}
        }
    }
    Ok(())
}
