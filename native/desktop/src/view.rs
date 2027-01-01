//! One compositor tree for video, transparent window furniture and the playhead.
//! The message thread only publishes transforms. The player never waits on the UI.
mod entrance;
mod backdrop;
pub(crate) use entrance::Entrance;
use crate::{ink::Ink,layout::R};
use windows_numerics::Matrix3x2;
use windows::{
    Win32::{
        Foundation::{E_FAIL, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D11::*,
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{Error, Result, Interface, w},
};

#[derive(PartialEq)]
pub struct Stroke{
    pub hover:bool,pub dark:bool,pub hint_y:f32,
    pub head:f32,pub top:f32,pub height:u32,pub left:f32,pub width:f32,pub scale:f32,pub label:String
}
pub type Layer=(IDXGISwapChain1,u32,u32);
#[derive(PartialEq)]
pub struct Counter {
    pub rect:R,pub dpi:f32,pub value:String,pub color:u32
}
struct Readout{
    swap:IDXGISwapChain1,ink:Ink,dimensions:(u32,u32),state:Option<Counter>
}
pub struct Painter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    dc: IDCompositionDevice,
    target: IDCompositionTarget,
    video: IDCompositionVisual,
    backdrop: backdrop::VideoBackdrop,
    pub(super) modal_owner:crate::shell::modal_owner::Owner,
    chrome: IDCompositionVisual,
    visual: IDCompositionVisual,
    counter:IDCompositionVisual,readout:Option<Readout>,
    fade:IDCompositionVisual,cover:Option<entrance::Cover>,
    guide:IDCompositionVisual,hover_frame:Option<Frame>,hover_state:Option<Stroke>,
    frame: Option<Frame>,
    surface: Option<(u32,u32,IDCompositionSurface,ID3D11Texture2D,Ink)>,
    content:Option<(IDXGISwapChain1,R)>,
    attached:bool,
    cached:Option<Stroke>,
    pub name:String
}
struct Frame {
    size: (u32, u32, f32),
    pixels: Vec<u8>,
    pin: mio_skia::Contour,
    swap: IDXGISwapChain1,
    back: ID3D11Texture2D,
    rt: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    format: IDWriteTextFormat,
}
fn skia(e: String) -> Error {
    Error::new(E_FAIL, e)
}

impl Painter {
    #[cfg(test)]
    pub(crate) fn surface_size(&self)->Option<(u32,u32)> {
        self.surface.as_ref().map(|s|(s.0,s.1))
    }
    pub(crate) fn memory(&self)->[Option<u64>;2]{
        let Ok(dxgi)=self.device.cast::<IDXGIDevice>()else{return [None;2]};
        let adapter:Result<IDXGIAdapter3>=unsafe{dxgi.GetAdapter()}.and_then(|a|a.cast());
        let Ok(adapter)=adapter else{return [None;2]};
        [DXGI_MEMORY_SEGMENT_GROUP_LOCAL,DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL].map(|group|{
            let mut info=DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            unsafe{adapter.QueryVideoMemoryInfo(0,group,&mut info)}.ok().map(|_|info.CurrentUsage)
        })
    }
    pub fn new(hwnd:isize)->Result<Self>{
        let(device,context,adapter,desc)=mio_gpu::adapter::preferred()?;
        unsafe{
            let factory=adapter.GetParent()?;
            let dxgi=device.cast::<IDXGIDevice>()?;
            // Request a filter-capable compositor, retaining the existing device interface.
            let dc:IDCompositionDevice=DCompositionCreateDevice3(&dxgi)
                .or_else(|_|DCompositionCreateDevice(&dxgi))?;
            // Keep the scene and chrome under native EDIT children. A topmost
            // target covers the text, selection and IME even at HWND_TOP.
            let target=dc.CreateTargetForHwnd(HWND(hwnd as _),false)?;
            let root=dc.CreateVisual()?;
            let video=dc.CreateVisual()?;
            let backdrop=backdrop::VideoBackdrop::new(&dc,&video)?;
            let chrome=dc.CreateVisual()?;
            let visual=dc.CreateVisual()?;
            root.AddVisual(&backdrop.visual,false,None::<&IDCompositionVisual>)?;
            root.AddVisual(&chrome,true,&backdrop.visual)?;
            let guide=dc.CreateVisual()?;
            root.AddVisual(&guide,true,&chrome)?;
            root.AddVisual(&visual,true,&guide)?;
            let counter=dc.CreateVisual()?;
            root.AddVisual(&counter,true,&visual)?;
            let fade=dc.CreateVisual()?;
            fade.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR)?;
            root.AddVisual(&fade,true,&counter)?;
            target.SetRoot(&root)?;
            let modal_owner=crate::shell::modal_owner::Owner::bind(hwnd,&dc,&root);
            dc.Commit()?;
            Ok(Self{device,context,factory,dc,target,video,backdrop,modal_owner,chrome,visual,guide,fade,cover:None,hover_frame:None,hover_state:None,counter,readout:None,frame:None,surface:None,content:None,attached:false,cached:None,name:mio_gpu::adapter::name(&desc)})
        }
    }
    pub fn render(&mut self,w:u32,h:u32,d:f32,draw:impl FnOnce(&Ink)->R,layer:Option<Layer>)->Result<()>{
        unsafe{
            let resized=self.surface.as_ref().is_none_or(|s|(s.0,s.1)!=(w,h));
            if resized{
                // DComp commits the transparent cutout and the video transform together.
                // A separate chrome swap chain could flip before SetTransform2 became visible.
                let chrome=self.dc.CreateSurface(w,h,DXGI_FORMAT_B8G8R8A8_UNORM,DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                let mut target=None;
                self.device.CreateTexture2D(&D3D11_TEXTURE2D_DESC{
                    Width:w,Height:h,MipLevels:1,ArraySize:1,Format:DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_DEFAULT,
                    BindFlags:(D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE).0 as u32,
                    ..Default::default()
                },None,Some(&mut target))?;
                let target=target.ok_or_else(||Error::from_hresult(E_FAIL))?;
                let ink=crate::ui::icons::ink(target.cast()?)?;
                self.surface=Some((w,h,chrome,target,ink));
            }
            let (_,_,surface,target,ink)=self.surface.as_ref().unwrap();
            ink.rt.SetDpi(96.*d,96.*d);
            ink.rt.BeginDraw();
            ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
            let r=draw(ink);
            let sigma=ink.take_modal_blur()*d;
            self.modal_owner.update(d,sigma>0.);
            ink.rt.EndDraw(None,None)?;
            let mut offset=Default::default();
            let dst:IDXGISurface=surface.BeginDraw(None,&mut offset)?;
            let copy=dst.cast::<ID3D11Texture2D>().map(|texture|{
                self.context.CopySubresourceRegion(&texture,0,offset.x as u32,offset.y as u32,0,target,0,None);
            });
            drop(dst);
            surface.EndDraw()?;
            copy?;
            if resized{self.chrome.SetContent(surface)?;}
            if let Some((video,vw,vh))=layer.filter(|_|r.2>0.&&r.3>0.){
                let bounds=R(r.0*d,r.1*d,r.2*d,r.3*d).snap();
                if self.content.as_ref().is_none_or(|(v,a)|v!=&video||*a!=bounds){
                    if self.content.as_ref().is_none_or(|(v,_)|v!=&video){self.video.SetContent(&video)?;}
                    self.video.SetTransform2(&Matrix3x2{M11:bounds.2/vw as f32,M22:bounds.3/vh as f32,M31:bounds.0,M32:bounds.1,..Default::default()})?;
                    self.content=Some((video,bounds));
                }
            }else if self.content.take().is_some(){self.video.SetContent(None::<&windows::core::IUnknown>)?;}
            self.backdrop.update(&self.dc,if self.content.is_some(){sigma}else{0.})?;
            Ok(())
        }
    }
    // Timecode and pin advance in one transaction. Seeking never invalidates
    // the waveform atlas, controls or inspector just to update a timestamp.
    fn update_counter(&mut self,value:Option<Counter>)->Result<()>{
        unsafe{
            let Some(current)=value else{
                if self.readout.take().is_some(){self.counter.SetContent(None::<&windows::core::IUnknown>)?;}
                return Ok(())
            };
            let d=current.dpi;let r=current.rect;
            let dimensions=((r.2*d).ceil()as u32,(r.3*d).ceil()as u32);
            if self.readout.as_ref().is_none_or(|old|old.dimensions!=dimensions){
                let swap=self.factory.CreateSwapChainForComposition(&self.device,&DXGI_SWAP_CHAIN_DESC1{
                    Width:dimensions.0,Height:dimensions.1,Format:DXGI_FORMAT_B8G8R8A8_UNORM,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},
                    BufferUsage:DXGI_USAGE_RENDER_TARGET_OUTPUT,BufferCount:2,Scaling:DXGI_SCALING_STRETCH,
                    SwapEffect:DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,AlphaMode:DXGI_ALPHA_MODE_PREMULTIPLIED,..Default::default()
                },None)?;
                let ink=crate::ui::icons::ink(swap.GetBuffer(0)?)?;
                self.readout=Some(Readout{swap,ink,dimensions,state:None});
            }
            let view=self.readout.as_mut().unwrap();
            if view.state.as_ref()==Some(&current){return Ok(())}
            self.counter.SetOffsetX2((r.0*d).round())?;
            self.counter.SetOffsetY2((r.1*d).round())?;
            if view.state.as_ref().is_none_or(|old|old.value!=current.value||old.dpi!=d||old.color!=current.color){
                let ink=&view.ink;
                ink.rt.SetDpi(96.*d,96.*d);ink.rt.BeginDraw();ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
                let status=ink.text(&current.value,R(0.,0.,r.2,r.3),12.,true,2,current.color,1.);
                ink.rt.EndDraw(None,None)?;status?;
                view.swap.Present(0,DXGI_PRESENT(0)).ok()?;
                if view.state.is_none(){self.counter.SetContent(&view.swap)?;}
            }
            view.state=Some(current);
            Ok(())
        }
    }
    pub fn submit(&mut self,stroke:Option<Stroke>,time:Option<Counter>,hover:Option<Stroke>)->Result<()>{
        if self.hover_state!=hover{
            if let Some(s)=&hover{self.show(s)?}
            else{
                unsafe{self.guide.SetContent(None::<&windows::core::IUnknown>)?;}
                self.hover_frame=None;
            }
            self.hover_state=hover;
        }
        self.update_counter(time)?;
        if let Some(s)=stroke{
            // Retain the last narrow overlay while chrome or the preview changes.
            if self.cached.as_ref()!=Some(&s){self.show(&s)?;self.cached=Some(s);}
        }else if self.attached{
            self.cached=None;
            unsafe{self.visual.SetContent(None::<&windows::core::IUnknown>)?;}
            self.attached=false;self.frame=None;
        }
        unsafe{self.dc.Commit()}
    }
    pub fn show(&mut self, s: &Stroke) -> Result<()> {
        let d = s.scale;
        let x = (s.head - 8. * d).min(s.left).floor();
        let size = ((s.width + 28. * d + 2.).ceil() as u32, s.height, d);
        let previous=if s.hover{self.hover_frame.as_ref()}else{self.frame.as_ref()};
        let resized=previous.is_none_or(|f|f.size!=size);
        let next=if resized{Some(Frame::new(self,size)?)}else{None};
        let (visual,frame,old)=if s.hover{(&self.guide,&mut self.hover_frame,&self.hover_state)}
            else{(&self.visual,&mut self.frame,&self.cached)};
        if resized{*frame=next;}
        let f=frame.as_mut().unwrap();
        // The origin changes every pointer move. Repaint only when the text,
        // fractional subpixel position, or side of the time bubble changes.
        if resized||old.as_ref().is_none_or(|p|{
            let px=(p.head-8.*d).min(p.left).floor();
            p.label!=s.label||p.dark!=s.dark||p.hint_y!=s.hint_y||p.head-px!=s.head-x||p.left-px!=s.left-x
        }){f.draw(&self.context,s,x)?;}
        unsafe {
            if resized||old.is_none(){visual.SetContent(&f.swap)?;}
            if !s.hover{self.attached=true;}
            visual.SetOffsetX2(x)?;
            visual.SetOffsetY2(s.top.round())?;
            Ok(())
        }
    }
}

impl Drop for Painter{
    fn drop(&mut self){unsafe{
        let _=self.target.SetRoot(None::<&IDCompositionVisual>);
        let _=self.dc.Commit();
    }}
}
impl Stroke {
    // The swap-chain uploader and headless WARP checks share the same pixels.
    pub(crate) fn paint(&self, pixels: &mut [u8], pin: &mio_skia::Contour, x: f32, w: u32) -> Result<()> {
        let (s,h,d)=(self,self.height,self.scale);
        pixels.fill(0);
        let mut c =
            mio_skia::Canvas::new(pixels, w as usize, h as usize).map_err(skia)?;
        c.scale(d, d);
        let head = (s.head - x) / d;
        let bottom=h as f32 / d;
        if s.hover{
            c.paint(if s.dark{[255,255,255,85]}else{[0,0,0,88]},0.,0.).map_err(skia)?;
            c.rounded([head,22.,head+1.,bottom],0.);
        }else{
            c.paint([0, 0, 0, 68], 0., 1.).map_err(skia)?;
            c.rounded([head + 1., 10., head + 2.55, bottom], 0.);
            c.paint([255, 155, 87, 255], 0., 0.).map_err(skia)?;
            c.rounded([head,10.,head+1.55,bottom],0.);
            let save=c.save();
            c.translate(head + 0.8, 1.);
            c.path(pin);
            c.paint([255, 255, 255, 88], 0.75, 0.).map_err(skia)?;
            c.path(pin);
            c.restore(save);
        }
        if s.label.is_empty(){return Ok(())}
        let a = (s.left - x) / d;
        let b = a + s.width / d;
        c.paint([46, 42, 41, 236], 0., 0.).map_err(skia)?;
        c.rounded([a, s.hint_y, b, s.hint_y+21.], 5.);
        c.paint([255, 255, 255, 71], 1., 0.).map_err(skia)?;
        c.rounded([a + 0.5, s.hint_y+0.5, b - 0.5, s.hint_y+20.5], 4.5);
        drop(c);
        Ok(())
    }
}
impl Frame {
    fn new(p: &Painter, size: (u32, u32, f32)) -> Result<Self> {
        let (width, height, d) = size;
        let pin = mio_skia::Contour::playhead().map_err(skia)?;
        unsafe {
            let swap = p.factory.CreateSwapChainForComposition(
                &p.device,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: width,
                    Height: height,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;
            let back = swap.GetBuffer(0)?;
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let surface: IDXGISurface = swap.GetBuffer(0)?;
            let rt = factory.CreateDxgiSurfaceRenderTarget(
                &surface,
                &D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                },
            )?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.,
                    g: 1.,
                    b: 1.,
                    a: 1.,
                },
                None,
            )?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = write.CreateTextFormat(
                w!("Segoe UI Variable Text"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                11. * d,
                w!("zh-CN"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            Ok(Self {
                size,
                pixels: vec![0; (width * height * 4) as usize],
                pin,
                swap,
                back,
                rt,
                brush,
                format,
            })
        }
    }
    fn draw(&mut self, context: &ID3D11DeviceContext, s: &Stroke, x: f32) -> Result<()> {
        let (w, _, d) = self.size;
        s.paint(&mut self.pixels,&self.pin,x,w)?;
        unsafe {
            context.UpdateSubresource(&self.back, 0, None, self.pixels.as_ptr().cast(), w * 4, 0);
            if s.label.is_empty(){return self.swap.Present(0, DXGI_PRESENT(0)).ok()}
            let a = s.left-x;
            let b = a+s.width;
            let label: Vec<u16> = s.label.encode_utf16().collect();
            self.rt.BeginDraw();
            self.rt.DrawText(
                &label,
                &self.format,
                &D2D_RECT_F {
                    left: a,
                    right: b,
                    top: s.hint_y*d,
                    bottom: (s.hint_y+21.)*d,
                },
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            self.rt.EndDraw(None, None)?;
            self.swap.Present(0, DXGI_PRESENT(0)).ok()
        }
    }
}

