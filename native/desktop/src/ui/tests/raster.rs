//! Reusable native control target. No window, device enumeration or capture.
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

pub(crate) struct Raster {
    pub ink:Ink,
    ctx: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    width: usize,
    height: usize,
}
impl Raster{
    pub fn new(width:u32,height:u32)->Self{
        let dir=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(dir.parent().unwrap()).unwrap();
        unsafe{
            let (mut device,mut context)=(None,None);
            D3D11CreateDevice(None,D3D_DRIVER_TYPE_WARP,HMODULE::default(),D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),D3D11_SDK_VERSION,Some(&mut device),None,Some(&mut context)).unwrap();
            let (device,ctx)=(device.unwrap(),context.unwrap());
            let desc=D3D11_TEXTURE2D_DESC{Width:width,Height:height,Format:DXGI_FORMAT_B8G8R8A8_UNORM,
                MipLevels:1,ArraySize:1,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},
                Usage:D3D11_USAGE_DEFAULT,BindFlags:(D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE).0 as _,..Default::default()};
            let (mut texture,mut staging)=(None,None);
            device.CreateTexture2D(&desc,None,Some(&mut texture)).unwrap();
            device.CreateTexture2D(&D3D11_TEXTURE2D_DESC{Usage:D3D11_USAGE_STAGING,BindFlags:0,
                CPUAccessFlags:D3D11_CPU_ACCESS_READ.0 as _,..desc},None,Some(&mut staging)).unwrap();
            let (texture,staging)=(texture.unwrap(),staging.unwrap());
            let ink=crate::ui::icons::ink(texture.cast().unwrap()).unwrap();
            Self{ink,ctx,texture,staging,width:width as usize,height:height as usize}
        }
    }
    pub(crate) fn ink_frame(&self,dpi:f32,draw:impl FnOnce(&Ink))->Pixels{
        self.frame(dpi,false,false,|b|draw(b.k))
    }
    pub fn frame(&self,dpi:f32,light:bool,en:bool,draw:impl FnOnce(&mut Board))->Pixels{
        unsafe{
            let mut motion=HashMap::new();
            let mut b=Board{k:&self.ink,t:Theme::new(light),pointer:[0.;2],dt:0.,lang:en.into(),focus:"",hot:"",pressed:"",
                hits:vec![],motion:&mut motion,more:false,clip:None,opacity:1.};
            self.ink.rt.SetDpi(dpi*96.,dpi*96.);
            self.ink.rt.BeginDraw();
            self.ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
            draw(&mut b);
            self.ink.rt.EndDraw(None,None).unwrap();
        }
        self.pixels()
    }
    pub fn draw(&self, ui: &mut Ui, paint: impl FnOnce(&mut Ui, &mut Board)) {
        let mut motion = HashMap::new();
        let (hot, pressed, focus) = (
            ui.pt.hover.clone(),
            ui.drag().to_owned(),
            ui.pt.focus.clone(),
        );
        let mut b = Board {
            pointer: [ui.pt.x, ui.pt.y],
            k: &self.ink,
            t: Theme::new(ui.light()),
            dt: 1.,
            lang: ui.locale(),
            focus: &focus,
            hot: &hot,
            pressed: &pressed,
            hits: vec![],
            motion: &mut motion,
            more: false,
            clip: None,
            opacity: 1.,
        };
        unsafe {
            self.ink.rt.SetDpi(ui.dpi*96.,ui.dpi*96.);
            self.ink.rt.BeginDraw();
            self.ink.rt.Clear(Some(&D2D1_COLOR_F::default()))
        }
        paint(ui, &mut b);
        unsafe { self.ink.rt.EndDraw(None, None).unwrap() }
        ui.hits = b.hits;
    }
    pub fn pixels(&self)->Pixels{
        unsafe{
            let (mut raw,mut y)=(0.,0.);
            self.ink.rt.GetDpi(&mut raw,&mut y);
            let dpi=raw/96.;
            self.ctx.CopyResource(&self.staging,&self.texture);
            let mut map=D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&self.staging,0,D3D11_MAP_READ,0,Some(&mut map)).unwrap();
            let mut data=Vec::with_capacity(self.width*self.height);
            for y in 0..self.height{
                data.extend_from_slice(std::slice::from_raw_parts(map.pData.cast::<u8>().add(y*map.RowPitch as usize).cast::<u32>(),self.width));
            }
            self.ctx.Unmap(&self.staging,0);
            Pixels{data,width:self.width,dpi}
        }
    }
}
pub(crate) struct Pixels{pub data:Vec<u32>, pub width:usize,pub dpi:f32}
impl Pixels{
    pub fn rgb(&self,x:f32,y:f32)->u32{self.at(x,y)&0xffffff}
    pub fn count(&self,r:R,mut keep:impl FnMut(u32)->bool)->usize{
        let s=self.dpi;
        let w=self.width;
        let h=self.data.len()/w;
        let (x0,x1)=(((r.0*s)as usize).min(w),((r.right()*s)as usize).min(w));
        let (y0,y1)=(((r.1*s)as usize).min(h),((r.bottom()*s)as usize).min(h));
        if x1<=x0{return 0}
        (y0..y1).map(|y|self.data[y*w+x0..y*w+x1].iter().filter(|v|keep(**v&0xffffff)).count()).sum()
    }
    pub fn at(&self,x:f32,y:f32)->u32{self.data[(y*self.dpi)as usize*self.width+(x*self.dpi)as usize]}
    pub fn near(&self,x:f32,y:f32,rgb:u32,alpha:u8){
        let actual=self.at(x,y);
        assert!(u8::abs_diff((actual>>24)as u8,alpha)<=2,"@{x},{y} dpi={} got {actual:x} expected {alpha}",self.dpi);
        for shift in [0,8,16]{
            let target=(((rgb>>shift)&255)*alpha as u32+127)/255;
            assert!(((actual>>shift)&255).abs_diff(target)<=3,"@{x},{y} dpi={} got {actual:x} expected {rgb:x}",self.dpi);
        }
    }
}

/// Only updates this Rust test thread's keyboard queue, never global input.
pub(in crate::ui) struct LocalKeys([u8;256]);
impl LocalKeys{
    pub fn set(&self,modifiers:&[usize]){
        let mut keys=[0u8;256];
        for &id in modifiers{keys[id]=0x80}
        assert_ne!(unsafe{windows_sys::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState(keys.as_mut_ptr())},0);
    }
    pub fn clear()->Self{
        let mut state=Self([0;256]);
        assert_ne!(unsafe{windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardState(state.0.as_mut_ptr())},0);
        state.set(&[]);
        state
    }
}
impl Drop for LocalKeys{
    fn drop(&mut self){
        unsafe{windows_sys::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState(self.0.as_mut_ptr());}
    }
}
pub(in crate::ui) fn isolated(label:&str)->Ui{
    let dir=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let home=dir.parent().unwrap().to_owned();
    mio_skia::set_home(&home).unwrap();
    let profile=std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
        .join(format!("{label}-{}",std::process::id()));
    Ui::new(std::sync::Arc::new(crate::Host{home,smoke:true,data:Some(profile),..Default::default()})).unwrap()
}
