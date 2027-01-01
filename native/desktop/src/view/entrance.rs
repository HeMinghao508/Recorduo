//! Fade the entire workspace in one composition transaction. The title bar
//! stays uncovered. One stretched premultiplied pixel is enough, including
//! for the video, independent counter, playhead and hover guide.
use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Entrance {
    pub background: u32,
    pub opacity: f32,
}

impl Entrance {
    pub fn pixel(self) -> u32 {
        let a = (self.opacity.clamp(0.,1.) * 255.).round() as u32;
        let channel=|shift:u32|(((self.background>>shift)&255)*a+127)/255;
        (a<<24)|(channel(16)<<16)|(channel(8)<<8)|channel(0)
    }
}

pub(super) struct Cover {
    surface: IDCompositionSurface,
    pixel: u32,
    rect: (u32,u32,u32),
}

impl Painter {
    pub(crate) fn entrance(&mut self, w:u32,h:u32,dpi:f32,state:Option<Entrance>)->Result<()> {
        let top=(40.*dpi).round() as u32;
        let pixel=state.map_or(0,Entrance::pixel);
        unsafe {
            if pixel==0 || w==0 || h<=top {
                if self.cover.take().is_some(){
                    self.fade.SetContent(None::<&windows::core::IUnknown>)?;
                }
                return Ok(());
            }
            let fresh=self.cover.is_none();
            if fresh {
                let surface=self.dc.CreateSurface(1,1,DXGI_FORMAT_B8G8R8A8_UNORM,DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                self.cover=Some(Cover{surface,pixel:0,rect:(0,0,0)});
            }
            let cover=self.cover.as_mut().unwrap();
            if pixel!=cover.pixel{
                let mut origin=Default::default();
                let draw:IDXGISurface=cover.surface.BeginDraw(None,&mut origin)?;
                let update=draw.cast::<ID3D11Texture2D>().map(|dst|{
                    let (x,y)=(origin.x as u32,origin.y as u32);
                    let region=D3D11_BOX{left:x,right:x+1,top:y,bottom:y+1,front:0,back:1};
                    self.context.UpdateSubresource(&dst,0,Some(&region),std::ptr::from_ref(&pixel).cast(),4,4);
                });
                drop(draw);
                cover.surface.EndDraw()?;
                update?;
                cover.pixel=pixel;
            }
            if cover.rect!=(w,h,top){
                self.fade.SetTransform2(&Matrix3x2{
                    M11:w as f32,M22:(h-top) as f32,M32:top as f32,..Default::default()
                })?;
                cover.rect=(w,h,top);
            }
            if fresh{self.fade.SetContent(&cover.surface)?;}
            Ok(())
        }
    }
}
