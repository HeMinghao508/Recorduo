//! Detached webcam rendered into a reusable premultiplied DIB. Runs on the
//! window thread. No device is opened here, only the selected feed is sampled.
use super::{Board,Locale,Picture,R,Shared,Ui,Value};
use mio_capture::{camera::{EDGE,BYTES},source::{Bounds,exclude_from_capture,Source,SystemDesktop}};
use mio_core::{model::webcam::Track,preferences::Placement};
use std::{cell::Cell,ptr::{null,null_mut}};
use windows_sys::Win32::{Foundation::{HWND,POINT,SIZE},Graphics::Gdi::*,System::LibraryLoader::GetModuleHandleW,UI::{WindowsAndMessaging::*,Input::KeyboardAndMouse::{SetCapture,ReleaseCapture}}};
use std::time::{Instant,Duration};
fn layout_preview(
    area: Bounds,
    placement: &mut Placement,
    margin: f32,
    move_to: Option<(i32, i32)>,
) -> (i32, i32, i32) {
    let layout = Track {
        margin,
        ..Default::default()
    }
    .layout(
        area.width() as f32,
        area.height() as f32,
        Placement {
            size: placement.size * (2. / 3.),
            ..*placement
        },
        0.,
    );
    if let Some((x, y)) = move_to {
        *placement = layout.place(
            (x - area.left) as f32,
            (y - area.top) as f32,
            placement.size,
        );
    }
    let [left, top, ..] = layout.bounds(*placement);
    (
        area.left + left.round_ties_even() as i32,
        area.top + top.round_ties_even() as i32,
        (layout.side.round_ties_even() as i32).max(1),
    )
}
fn wheel(size: f32, steps: f32) -> f32 {
    (size + steps * 0.025).clamp(0.15, 0.65)
}

#[derive(Default,Copy,Clone)]
struct Input {
    grip:Option<(i32,i32)>,to:Option<(i32,i32)>,delta:f32,end:bool,close:bool,dpi_changed:bool,
}
impl Input{
    fn drag_to(&mut self,pt:POINT){
        if let Some((x,y))=self.grip{self.to=Some((pt.x-x,pt.y-y))}
    }
}
thread_local!{static EVENT:Cell<Input>=Cell::new(Input::default());}
unsafe extern "system" fn handler(h:HWND,m:u32,w:usize,l:isize)->isize {
    unsafe {
        let mut a=EVENT.get();
        match m {
            WM_LBUTTONDOWN=>{
                a.grip=Some((l as i16 as i32,(l>>16) as i16 as i32));
                SetCapture(h);
            }
            WM_MOUSEMOVE|WM_LBUTTONUP=>{
                let mut pt=POINT::default();
                if a.grip.is_some()&&GetCursorPos(&mut pt)!=0{a.drag_to(pt)}
                if m==WM_LBUTTONUP{a.end=true;a.grip=None;ReleaseCapture();}
            }
            WM_CAPTURECHANGED=>{a.end=true;a.grip=None;}
            WM_MOUSEWHEEL=>a.delta+=(w>>16) as i16 as f32/120.,
            WM_DPICHANGED=>a.dpi_changed=true,
            WM_CLOSE=>a.close=true,
            WM_MOUSEACTIVATE=>return MA_NOACTIVATE as _,
            _=>return DefWindowProcW(h,m,w,l),
        }
        EVENT.set(a);0
    }
}
struct Buffer{dc:HDC,old:HGDIOBJ,dib:HBITMAP,side:i32,pixels:*mut u8}
impl Drop for Buffer{fn drop(&mut self){unsafe{SelectObject(self.dc,self.old);DeleteObject(self.dib);DeleteDC(self.dc);}}}
impl Buffer {
    fn new(side:i32)->Result<Self,String>{
        if !(1..=4096).contains(&side){return Err("摄像头预览尺寸无效".into())}
        unsafe{
            let dc=CreateCompatibleDC(null_mut());
            if dc.is_null(){return Err("无法创建摄像头画布".into())}
            let mut info=BITMAPINFO::default();
            let h=&mut info.bmiHeader;
            h.biSize=size_of::<BITMAPINFOHEADER>() as u32;h.biWidth=side;h.biHeight=-side;
            h.biPlanes=1;h.biBitCount=32;h.biCompression=BI_RGB;
            let mut data=null_mut();
            let dib=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut data,null_mut(),0);
            if dib.is_null()||data.is_null(){
                if !dib.is_null(){DeleteObject(dib);}
                DeleteDC(dc);return Err("无法分配摄像头画布".into())
            }
            let old=SelectObject(dc,dib);
            if old.is_null(){
                DeleteObject(dib);DeleteDC(dc);
                return Err("无法绑定摄像头画布".into())
            }
            Ok(Self{dc,old,dib,side,pixels:data.cast()})
        }
    }
    fn compose(&mut self,frame:Option<&mio_skia::Image>,mirror:bool,round:f32,loading:Loading)->Result<(),String>{
        let side=self.side as usize;
        let pixels=unsafe{std::slice::from_raw_parts_mut(self.pixels,side*side*4)};
        pixels.fill(0);
        let mut c=mio_skia::Canvas::new(pixels,side,side)?;
        let s=side as f32;
        c.clip_path(&mio_skia::Contour::webcam(s,round)?);
        match frame {
            Some(image)=>paint_camera(&mut c,image,s,mirror),
            None=>loading.draw(&mut c,s),
        }
    }
}
fn paint_camera(c:&mut mio_skia::Canvas<'_>,image:&mio_skia::Image,s:f32,mirror:bool)->Result<(),String>{
    if mirror{c.translate(s,0.);c.scale(-1.,1.)}
    c.image(image,None,[0.,0.,s,s],1.,0.,true)
}

// The overlay and toolbar share the same sampled image. Only this small
// premultiplied thumbnail survives for subsequent toolbar repaints.
struct Avatar(Picture);
impl Avatar {
    fn new(image:&mio_skia::Image,mirror:bool)->Result<Self,String>{
        const SIDE:usize=80;
        let mut bytes=vec![0;SIDE*SIDE*4];
        {
            let mut c=mio_skia::Canvas::new(&mut bytes,SIDE,SIDE)?;
            c.clip_path(&mio_skia::Contour::webcam(SIDE as f32,1.)?);
            paint_camera(&mut c,image,SIDE as f32,mirror)?;
        }
        Ok(Self(Picture::new((SIDE as u32,SIDE as u32,bytes))))
    }
    fn draw(&self,b:&Board,r:R)->bool{
        let side=r.2.min(r.3);
        side>0. && self.0.draw_alpha(b.k,&b.k.rt,r.center(side,side),b.opacity)
    }
}
impl Ui {
    pub(in crate::ui) fn draw_camera_avatar(&self,b:&Board,r:R)->bool{
        self.compact_home() && !self.lobby.started && self.lobby.chosen["camera"].is_object()
            && self.lobby.camera.as_ref().and_then(|c|c.avatar.as_ref()).is_some_and(|a|a.draw(b,r))
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Loading {
    lang: Locale,
    dpi: u32,
}
impl Loading {
    fn draw(self, c: &mut mio_skia::Canvas<'_>, side: f32) -> Result<(), String> {
        c.paint([22, 20, 20, 255], 0., 0.)?;
        c.rounded([0., 0., side, side], 0.);
        c.paint([255; 4], 0., 0.)?;
        let scale = self.dpi.max(96) as f32 / 96.;
        let text = self.lang.text("连接中…|Connecting…");
        let mut font = mio_skia::Font::bold()?;
        font.size(13. * scale);
        let width = font.width(text);
        if width <= side * 0.84 {
            let (ascent, descent) = font.ascent_descent();
            c.text(text, &font, side * 0.5, (side - ascent - descent) * 0.5);
        } else {
            // A tiny source can be narrower than even the short label.
            for x in [0.40, 0.5, 0.60] {
                c.circle([x * side, 0.5 * side], (0.025 * side).max(0.75));
            }
        }
        Ok(())
    }
}
pub(super) struct Floating{
    hwnd:HWND,buf:Option<Buffer>,frame:Vec<u8>,version:u64,last:Option<(i32,i32,i32)>,
    placement:Placement,margin:f32,mirror:bool,round:f32,defer:Option<Instant>,loading:Loading,
    closed:bool,avatar_enabled:bool,avatar:Option<Avatar>,
}
impl Drop for Floating {
    fn drop(&mut self) {
        self.hide();
        unsafe { DestroyWindow(self.hwnd); }
    }
}
impl Floating {
    // Teardown also runs on retarget, record, and device error. Only release a
    // drag that belongs to this HWND; never disturb another control's capture.
    fn hide(&mut self) {
        if self.closed { return; }
        self.closed = true;
        unsafe {
            if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            SetWindowPos(self.hwnd, null_mut(), 0, 0, 0, 0,
                SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER);
        }
        EVENT.set(Input::default());
        self.buf = None;
        self.frame = Vec::new();
        self.avatar = None;
        self.version = 0;
        self.last = None;
    }
    pub fn ready(&self)->bool{self.version>0}
    pub(super) fn home_status(&self)->(bool,u64){
        (self.ready(),if self.avatar.is_some(){self.version}else{0})
    }
    pub(super) fn enable_avatar(&mut self,enabled:bool){
        self.avatar_enabled=enabled;
        if !enabled{self.avatar=None}
    }
    pub fn new(host:&Shared)->Result<Self,String>{
        let p=host.prefs()?;
        let hwnd=unsafe{
            let instance=GetModuleHandleW(null());
            let class=windows_sys::w!("Mio.Native.Webcam");
            RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(handler),hInstance:instance,lpszClassName:class,hCursor:LoadCursorW(null_mut(),IDC_SIZEALL),..Default::default()});
            CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_LAYERED|WS_EX_TOPMOST,class,windows_sys::w!("Recorduo"),WS_POPUP,0,0,1,1,null_mut(),null_mut(),instance,null())
        };
        if hwnd.is_null(){return Err(std::io::Error::last_os_error().to_string())}
        EVENT.set(Input::default());
        let view=Self{hwnd,buf:None,frame:vec![0;BYTES],version:0,last:None,placement:p.webcam,margin:p.webcam_margin,mirror:p.webcam_mirror,round:p.webcam_roundness,defer:None,loading:Loading::default(),closed:false,avatar_enabled:false,avatar:None};
        exclude_from_capture(hwnd as _)?;
        Ok(view)
    }
    pub fn save(&mut self,h:&Shared)->Result<(),String>{
        if self.defer.take().is_some()&&!h.smoke{h.update_prefs(|p|{p.webcam=self.placement;Ok(())})?}
        Ok(())
    }
    pub fn refresh(&mut self,h:&Shared,selection:&Value,lang:Locale)->Result<bool,String>{
        self.refresh_with(h, selection, lang, |dst, version| {
            crate::recording::camera::frame(h, dst, version)
        })
    }
    fn refresh_with(
        &mut self,
        h: &Shared,
        selection: &Value,
        lang: Locale,
        copy: impl FnOnce(&mut [u8], &mut u64) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if self.closed {return Ok(false)}
        let event=EVENT.take();EVENT.set(Input{grip:event.grip,..Default::default()});
        if event.dpi_changed{self.last=None;}
        if event.close{self.hide();self.save(h)?;return Ok(false)}
        let source:Source=serde_json::from_value(selection.clone()).map_err(|_|"请重新选择录制来源")?;
        let bounds=source.checked_bounds(&SystemDesktop)?;
        if event.delta!=0.{self.placement.size=wheel(self.placement.size,event.delta);}
        let pos=layout_preview(bounds,&mut self.placement,self.margin,event.to);
        if event.delta!=0.||event.to.is_some(){self.defer=Some(Instant::now());}
        if event.end||event.grip.is_none()&&self.defer.is_some_and(|t|t.elapsed()>Duration::from_millis(350)){self.save(h)?;}
        let fresh=copy(&mut self.frame,&mut self.version)?;
        let resize=self.buf.as_ref().is_none_or(|b|b.side!=pos.2);
        if resize{self.buf=Some(Buffer::new(pos.2)?)}
        let b=self.buf.as_mut().unwrap();
        let loading = if self.version == 0 {
            let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd) };
            Loading { lang, dpi }
        } else {
            Loading::default()
        };
        if fresh||resize||loading!=self.loading||event.dpi_changed{
            self.loading=loading;
            let image=if self.version==0{None}else{Some(mio_skia::Image::copy(&self.frame,EDGE,EDGE,true)?)};
            b.compose(image.as_ref(),self.mirror,self.round,loading)?;
            if self.avatar_enabled && (fresh || self.avatar.is_none()){
                self.avatar=image.as_ref().and_then(|source|Avatar::new(source,self.mirror).ok());
            }
            let blend=BLENDFUNCTION{BlendOp:0,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:1};
            if unsafe{UpdateLayeredWindow(self.hwnd,null_mut(),&POINT{x:pos.0,y:pos.1},&SIZE{cx:pos.2,cy:pos.2},b.dc,&POINT::default(),0,&blend,ULW_ALPHA)}==0{return Err(std::io::Error::last_os_error().to_string())}
        }
        if self.last!=Some(pos){
            if unsafe{SetWindowPos(self.hwnd,HWND_TOPMOST,pos.0,pos.1,pos.2,pos.2,SWP_NOACTIVATE|SWP_SHOWWINDOW)}==0{
                return Err(std::io::Error::last_os_error().to_string())
            }
            self.last=Some(pos)
        }
        Ok(true)
    }
}
#[cfg(test)]
mod window_tests;
#[cfg(test)]
mod tests {
    use super::*;
    fn pixels(buffer: &Buffer) -> &[u8] {
        let n = buffer.side as usize;
        // The DIB is borrowed immutably until the next compose call.
        unsafe { std::slice::from_raw_parts(buffer.pixels, n * n * 4) }
    }

    #[test]
    fn synthetic_overlay_mirrors_without_changing_contour_or_loading_text() {
        let dir = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(dir.parent().unwrap()).unwrap();
        let mut buf = Buffer::new(192).unwrap();
        let mut frame = vec![0; BYTES];
        let left = [240, 40, 10, 255];
        let right = [10, 40, 240, 255];
        for (i, p) in frame.chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(if i % EDGE < EDGE / 2 { &left } else { &right });
        }
        let frame=mio_skia::Image::copy(&frame,EDGE,EDGE,true).unwrap();
        let loading = Loading { lang: false.into(), dpi: 96 };
        let first = (96 * 192 + 48) * 4;
        let second = (96 * 192 + 144) * 4;
        for mirror in [false, true] {
            buf.compose(Some(&frame), mirror, 1., loading).unwrap();
            let raster = pixels(&buf);
            assert_eq!(&raster[..4], &[0; 4]);
            assert_eq!(&raster[first..first+4], if mirror { &right } else { &left });
            assert_eq!(&raster[second..second+4], if mirror { &left } else { &right });
        }
        buf.compose(None, false, 1., loading).unwrap();
        let chinese = pixels(&buf).to_vec();
        assert_eq!(&chinese[..4], &[0; 4]);
        assert!(chinese.chunks_exact(4).filter(|p| p[0] > 160).count() > 8);
        buf.compose(None, true, 1., loading).unwrap();
        assert!(pixels(&buf) == chinese);
        buf.compose(None, true, 1., Loading { lang: true.into(), dpi: 96 }).unwrap();
        let english = pixels(&buf).to_vec();
        assert!(english != chinese);
        buf.compose(None, true, 1., Loading { lang: true.into(), dpi: 144 }).unwrap();
        assert!(pixels(&buf) != english);
        let mut tiny = Buffer::new(24).unwrap();
        tiny.compose(None, false, 1., loading).unwrap();
        assert!(pixels(&tiny).chunks_exact(4).any(|p| p[0] > 100));
    }
    #[test]
    fn synthetic_avatar_uses_overlay_mirror_and_true_circle_on_warp(){
        let mut frame=vec![0;BYTES];
        for (i,p) in frame.chunks_exact_mut(4).enumerate(){
            p.copy_from_slice(if i%EDGE<EDGE/2{&[20,42,224,255]}else{&[224,42,20,255]});
        }
        for dpi in [1_f32,1.25,1.5,2.]{
            let raster=crate::ui::Raster::new((56.*dpi)as u32,(40.*dpi)as u32);
            let image=mio_skia::Image::copy(&frame,EDGE,EDGE,true).unwrap();
            let mut overlay=Buffer::new(80).unwrap();
            for mirror in [false,true]{
                // A square overlay must not change the toolbar's circular mask.
                overlay.compose(Some(&image),mirror,0.,Loading::default()).unwrap();
                let avatar=Avatar::new(&image,mirror).unwrap();
                let shown=raster.frame(dpi,false,false,|b|{
                    assert!(avatar.draw(b,R(4.,4.,48.,32.)));
                });
                for (x,u) in [(20.,20usize),(36.,60)]{
                    let i=(40*80+u)*4;
                    let bgra=&pixels(&overlay)[i..i+4];
                    let color=u32::from_le_bytes(bgra.try_into().unwrap())&0xffffff;
                    assert_eq!(color,if (x<28.)!=mirror{0xe02a14}else{0x142ae0});
                    shown.near(x,20.,color,255);
                }
                // Circle inscribed in x=12..44, y=4..36. Pick two points
                // that would be opaque under a rectangular or stretched mask.
                shown.near(14.,6.,0,0);
                shown.near(9.,20.,0,0);
                assert_eq!(shown.at(28.,6.)>>24,255);
                assert_eq!(shown.at(14.,20.)>>24,255);
            }
        }
    }
    #[test]
    fn negative_origin_dpi_retarget_retains_physical_press_offset(){
        let mut p=Placement{x:0.5,y:0.5,size:0.3};
        let mut input=Input{grip:Some((29,17)),..Default::default()};
        for ratio in [1.,1.25,1.5,2.,1.]{
            let w=(1280.*ratio)as i32;
            let h=(720.*ratio)as i32;
            let area=Bounds{left:-w,top:-h,right:0,bottom:0};
            let x=-w/2;let y=-h/2;
            input.drag_to(POINT{x,y});
            let (left,top,side)=layout_preview(area,&mut p,60.,input.to);
            assert_eq!((left,top),(x-29,y-17));
            assert_eq!(side,(ratio*144.)as i32);
            let moved=Bounds{left:0,top:0,right:w,bottom:h};
            assert_eq!(layout_preview(moved,&mut p,60.,None),(w+left,h+top,side));
        }
        input.grip=None;input.to=None;
        input.drag_to(POINT{x:99,y:-50});assert_eq!(input.to,None);
        assert!((wheel(p.size,0.5)-0.3125).abs()<1e-6)
    }
    #[test]
    fn preview_grip_physical_margin_and_travel() {
        let area = Bounds {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 980,
        };
        let mut p = Placement {
            x: 1.,
            y: 1.,
            size: 0.30,
        };
        let (left, top, side) = layout_preview(area, &mut p, 60., None);
        assert_eq!((left, top, side), (-276, 704, 216));
        let drag = (-1077, 392);
        let grip = (39, 60);
        let pos = layout_preview(area, &mut p, 60., Some((drag.0 - grip.0, drag.1 - grip.1)));
        assert_eq!(pos, (-1116, 332, 216));
        assert_eq!(p.size, 0.30);
        let scaled = Bounds {
            left: 0,
            top: 0,
            right: 2880,
            bottom: 1620,
        };
        assert_eq!(layout_preview(scaled, &mut p, 60., None), (1206, 648, 324));
        assert_eq!(
            layout_preview(area, &mut p, 60., Some((-3000, 1500))),
            (-1860, 704, 216)
        );
        assert_eq!((p.x, p.y, p.size), (0., 1., 0.30));
        assert_eq!(wheel(p.size, 2.), 0.35000002);
        assert_eq!(wheel(p.size, -8.), 0.15);
        assert_eq!(wheel(p.size, 16.), 0.65);
    }
}

