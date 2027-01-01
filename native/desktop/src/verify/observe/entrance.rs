//! WGC of our own generated non-activating HWNDs only. The toolbar test
//! saves its synthetic composition and alpha channel in the test directory.
use super::*;
use crate::{layout::R,view::{Counter,Entrance,Painter,Stroke}};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

struct Generated(HWND);
impl Drop for Generated {
    fn drop(&mut self){unsafe{wm::DestroyWindow(self.0.0);}}
}
struct Runtime;
impl Drop for Runtime{
    fn drop(&mut self){unsafe{RoUninitialize();}}
}

fn next_frame(observer:&Observer,staging:&mut Option<ID3D11Texture2D>)->Result<Option<(i64,Vec<u8>)>>{
    let (_,d,c,pool,_,size)=observer;
    let (w,h)=(size.Width as usize,size.Height as usize);
    unsafe{
        let mut msg=wm::MSG::default();
        while wm::PeekMessageW(&mut msg,std::ptr::null_mut(),0,0,wm::PM_REMOVE)!=0{wm::DispatchMessageW(&msg);}
        let f=match pool.TryGetNextFrame(){
            Ok(f)=>f,
            Err(e) if e.code().is_ok()=>return Ok(None),
            Err(e)=>return Err(e)
        };
        let stamp=f.SystemRelativeTime()?.Duration;
        let actual=f.ContentSize()?;
        if actual!=*size{
            f.Close()?;
            return Err(Error::new(E_FAIL,format!("WGC changed size to {}x{}",actual.Width,actual.Height)))
        }
        let access:IDirect3DDxgiInterfaceAccess=f.Surface()?.cast()?;
        let tex:ID3D11Texture2D=access.GetInterface()?;
        if staging.is_none(){
            let mut desc=D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            assert!(desc.Width as usize>=w&&desc.Height as usize>=h);
            assert_eq!(desc.Format,Common::DXGI_FORMAT_B8G8R8A8_UNORM);
            desc.Usage=D3D11_USAGE_STAGING;
            desc.BindFlags=0;desc.MiscFlags=0;
            desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ.0 as _;
            d.CreateTexture2D(&desc,None,Some(&mut *staging))?;
        }
        let cpu=staging.as_ref().unwrap();
        c.CopyResource(cpu,&tex);
        f.Close()?;
        let mut map=D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(cpu,0,D3D11_MAP_READ,0,Some(&mut map))?;
        let mut pixels=Vec::with_capacity(w*h*4);
        for y in 0..h {
            let row=map.pData.cast::<u8>().add(map.RowPitch as usize*y);
            pixels.extend_from_slice(std::slice::from_raw_parts(row,w*4));
        }
        c.Unmap(cpu,0);
        Ok(Some((stamp,pixels)))
    }
}

fn sample(observer:&Observer,(x,y):(usize,usize),marker:u8)->Result<Vec<u8>>{
    let (w,h)=(observer.5.Width as usize,observer.5.Height as usize);
    assert!(x<w && y<h);
    let start=Instant::now();
    let mut staging=None;
    while start.elapsed()<Duration::from_secs(4){
        if let Some((_,pixels))=next_frame(observer,&mut staging)?{
            if pixels[(y*w+x)*4+2].abs_diff(marker)<=1{return Ok(pixels)}
        }else{std::thread::sleep(Duration::from_millis(3))}
    }
    Err(Error::new(E_FAIL,format!("Missing composed test frame {marker}")))
}

#[test]
#[ignore="WGC of own synthetic offscreen HWND with DComp overlays only"]
fn wgc_editor_entrance_composes_chrome_pin_counter_and_guide_together()->Result<()>{
    let path=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(path.parent().unwrap()).unwrap();
    let _runtime=unsafe{RoInitialize(RO_INIT_MULTITHREADED)?;Runtime};
    let window=unsafe{
        use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext,DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        assert!(!SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null());
        let h=wm::CreateWindowExW(wm::WS_EX_NOACTIVATE|wm::WS_EX_TOOLWINDOW,windows_sys::w!("STATIC"),
            windows_sys::w!("Mio.Native.Composition.Fixture"),wm::WS_POPUP,
            wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN)-960,0,800,480,std::ptr::null_mut(),
            std::ptr::null_mut(),std::ptr::null_mut(),std::ptr::null());
        assert!(!h.is_null());
        wm::ShowWindow(h,wm::SW_SHOWNOACTIVATE);
        Generated(HWND(h))
    };
    let mut painter=Painter::new(window.0.0 as isize)?;
    let mut marker=0u8;
    let mut draw=|opacity:f32,bg:u32|->Result<u8>{
        marker+=29;
        painter.render(800,480,1.,|ink|{
            ink.rect(R(0.,0.,800.,480.),0x334455,1.,0.);
            ink.rect(R(10.,8.,82.,22.),(marker as u32)<<16,1.,0.);
            ink.rect(R(410.,110.,360.,220.),0xa03780,1.,0.);
            R::default()
        },None)?;
        let mask=(opacity>0.).then_some(Entrance{background:bg,opacity});
        painter.entrance(800,480,1.,mask)?;
        let line=|x:f32,hover:bool|Stroke{dark:true,hint_y:2.,head:x,top:245.,height:192,left:x+10.,width:98.,
            scale:1.,label:"00:10.20".into(),hover};
        painter.submit(Some(line(141.,false)),Some(Counter{rect:R(220.,94.,130.,40.),dpi:1.,
            value:"00:01.23".into(),color:0xffffff}),Some(line(450.,true)))?;
        Ok(marker)
    };
    let first=draw(0.,0)?;
    let observer=capture_local_window(window.0)?;
    assert_eq!((observer.5.Width,observer.5.Height),(800,480));
    let steady=sample(&observer,(30,18),first)?;
    let at=|x:usize,y:usize|(y*800+x)*4;
    assert!(steady[at(141,330)]>180&&steady[at(450,380)]>125);
    assert!((94..134).any(|y|(220..350).any(|x|steady[at(x,y)]>220)));
    for bg in [0x101010,0xffffff] {
        for opacity in [0.55f32,0.275,0.] {
            let data=sample(&observer,(30,18),draw(opacity,bg)?)?;
            let mut max=0;
            for y in 1..479{
                for x in 1..799{
                    if y<36&&x<100{continue}
                    let k=at(x,y);
                    let a=if y<40{0.}else{opacity};
                    for c in 0..3{
                        let channel=(bg>>(8*c))&255;
                        let wanted=((1.-a)*steady[k+c]as f32+a*channel as f32).round() as u8;
                        max=max.max(data[k+c].abs_diff(wanted));
                    }
                }
            }
            eprintln!("workspace={bg:06x} cover={opacity:.3} max_channel_delta={max}");
            assert!(max<=3);
        }
    }
    observer.4.Close()?;observer.3.Close()?;
    Ok(())
}

// Dock computes the real monitor-relative layout while the fixture is hidden.
// Keep it entirely left of the virtual screen whenever shown, including any
// placement restoration performed by the dock guard during teardown.
unsafe extern "system" fn toolbar_proc(
    hwnd:windows_sys::Win32::Foundation::HWND,msg:u32,w:usize,l:isize
)->isize{
    unsafe{
        match msg {
            wm::WM_NCCALCSIZE=>return 0,
            wm::WM_ERASEBKGND=>return 1,
            wm::WM_WINDOWPOSCHANGING=>{
                let p=&mut *(l as *mut wm::WINDOWPOS);
                if p.flags&wm::SWP_NOMOVE==0 && (p.flags&wm::SWP_SHOWWINDOW!=0 || wm::IsWindowVisible(hwnd)!=0) {
                    p.x=wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN)-8192;
                    p.flags|=wm::SWP_NOACTIVATE;
                }
            }
            _=>{}
        }
        wm::DefWindowProcW(hwnd,msg,w,l)
    }
}

// Premultiplied #18181B at 95% opacity on the capture surface.
const TOOLBAR_BGRA: [u8; 4] = [26, 23, 23, 242];

fn toolbar_pixels(folder:&Path,pixels:&[u8],w:usize,d:f32,bar:R,menu:R)->Result<()>{
    let h=pixels.len()/(w*4);
    // The normal smoke PNG writer discards alpha. Preserve the measured mask
    // separately and composite premultiplied BGRA onto a checker for inspection.
    let mut color=pixels.to_vec();
    let mut alpha=Vec::with_capacity(pixels.len());
    let mut corners=[[0usize;4];2];
    let (mut empty,mut occupied,mut rim,mut card,mut background)=(0,0,0,0,0);
    for (i,p) in color.chunks_exact_mut(4).enumerate(){
        let (col,row)=(i%w,i/w);
        let (x,y)=((col as f32+0.5)/d,(row as f32+0.5)/d);
        let a=p[3];
        if y<bar.1-1. && !menu.pad(-1.).contains(x,y) {
            empty+=1;
            occupied+=usize::from(a!=0);
        }
        if menu.pad(2.).contains(x,y) {
            card+=1;
            background+=usize::from(a==255 && p[..3].iter().all(|v|v.abs_diff(30)<=3));
        }
        // Item text never touches the outside margin or row boundaries.
        let row_y=(y-menu.1-5.).rem_euclid(28.);
        if menu.pad(-1.).contains(x,y) && (!menu.pad(4.).contains(x,y) || !(2. ..26.).contains(&row_y))
            && p[..3].iter().all(|&c|c>80) {rim+=1}
        if (8..=220).contains(&a) && u16::from(p[2])*12>=u16::from(a){
            for (n,r) in [bar,menu].into_iter().enumerate(){
                if r.pad(-1.).contains(x,y) && (x-r.0).abs().min((x-r.right()).abs())<19.
                    && (y-r.1).abs().min((y-r.bottom()).abs())<19. {
                    corners[n][usize::from(x>r.x())+2*usize::from(y>r.y())]+=1;
                }
            }
        }
        alpha.extend_from_slice(&[a,a,a,255]);
        let gray=if (col/16+row/16)%2==0{168}else{218};
        let add=((255-u32::from(a))*gray+127)/255;
        for c in &mut p[..3]{*c=c.saturating_add(add as u8)}
    }
    save(&folder.join("toolbar-wgc.png"),&color,w,h,w*4)?;
    save(&folder.join("toolbar-wgc-alpha.png"),&alpha,w,h,w*4)?;
    eprintln!("WGC {w}x{h} dpi={d} bar={bar:?} menu={menu:?} nonzero exterior={occupied}/{empty} partial corner pixels={corners:?} bright rim={rim} menu fill={background}/{card}");
    if !pixels.chunks_exact(4).any(|p|p[3]!=0 && p[3]!=255){
        return Err(Error::new(E_FAIL,"Alpha unverified: WGC returned no intermediate opacity values"))
    }
    assert!(empty>0 && occupied==0,"unexpected rectangle around toolbar/flyout");
    assert!(corners.iter().flatten().all(|&n|n>0),"missing partial coverage at a rounded corner");
    assert!(rim==0 && background*2>card,"wrong menu background or bright edge");
    let check=|x:f32,y:f32,expected:[u8;4]|{
        let i=((y*d)as usize*w+(x*d)as usize)*4;
        let actual=&pixels[i..i+4];
        assert!(actual.iter().zip(expected).all(|(a,b)|a.abs_diff(b)<=3),"({x},{y}) {actual:?}");
    };
    for x in (1..=7).map(|i| bar.2 * i as f32 / 8.) {
        check(x,bar.1+4.,TOOLBAR_BGRA);
        check(x,bar.bottom()-4.,TOOLBAR_BGRA);
    }
    for t in [0.15,0.5,0.85]{
        for x in [menu.0+3.,menu.right()-3.] {
            check(x,menu.1+t*menu.3,[30,30,30,255]);
        }
    }
    Ok(())
}

// Consume every available WGC frame, including the region change before
// Commit. Filtering by the final marker would hide exactly the flash we seek.
fn toolbar_motion(
    ui:&mut crate::ui::Ui,dock:&mut impl FnMut(&mut crate::ui::Ui),painter:&mut Painter,
    observer:&Observer,bar:R,menu:R,
)->Result<()>{
    let (w,h,d)=(observer.5.Width as usize,observer.5.Height as usize,ui.dpi);
    let hwnd=ui.hwnd();
    let bounds=||unsafe{
        let mut r=windows_sys::Win32::Foundation::RECT::default();
        assert_ne!(wm::GetWindowRect(hwnd,&mut r),0);
        assert!(r.right<wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN));
        [r.left,r.top,r.right,r.bottom]
    };
    let fixed=bounds();
    let offset=|x:f32,y:f32|((y*d)as usize*w+(x*d)as usize)*4;
    let mut staging=None;
    for (phase,ms) in [("clear",0),("open",150),("close",100)]{
        let show=phase=="open";
        if show{ui.proof_toolbar_menu(true)}else{ui.key(27)}
        dock(ui);
        let start=Instant::now();
        let (mut next,mut settled)=(0,false);
        let mut trace=Vec::new();
        let mut longest=0;
        while start.elapsed().as_millis()<ms+160 {
            let elapsed=start.elapsed().as_millis();
            if !settled && elapsed>=next {
                // The exit list is retired by the last draw. Synchronize
                // once more after it is gone to exercise the native region.
                if elapsed>=ms+35 {dock(ui);settled=true}
                assert_eq!(bounds(),fixed,"window moved on {phase}");
                painter.render(w as _,h as _,d,|ink|ui.draw(ink,false),None)?;
                painter.submit(None,None,None)?;
                next=elapsed+10;
            }
            let Some((stamp,pixels))=next_frame(observer,&mut staging)? else{
                std::thread::sleep(Duration::from_millis(1));
                continue
            };
            for x in (0..4).map(|i| bar.2 * (i as f32 + 0.5) / 4.) {
                for y in [bar.1+4.,bar.bottom()-4.] {
                    let i=offset(x,y);
                    assert!(pixels[i+3].abs_diff(TOOLBAR_BGRA[3])<=1 && pixels[i+2].abs_diff(TOOLBAR_BGRA[2])<=1,
                        "toolbar disappeared or moved on {phase} at {stamp} ({x},{y})");
                }
            }
            // Text has short bright strokes. An opaque light rectangle
            // spanning many glyphs must not appear above the toolbar.
            for row in pixels[..(bar.1*d).round()as usize*w*4].chunks_exact(w*4){
                let mut run=0;
                for p in row.chunks_exact(4){
                    run=if p[..3].iter().all(|&c|c>=128){run+1}else{0};
                    longest=longest.max(run);
                }
            }
            let i=offset(menu.0+9.,menu.y());
            trace.push((stamp,pixels[i+3]));
        }
        eprintln!("WGC {phase} bounds={fixed:?} longest bright run={longest}px menu alpha (100ns)={trace:?}");
        assert!(settled && (longest as f32)<24.*d,"bright block or incomplete {phase}");
        assert_eq!(trace.last().map(|p|p.1),Some(if show{255}else{0}),"unsettled {phase}");
        if ms!=0{
            assert!(trace.windows(2).any(|p|p[1].0>p[0].0 && (1..255).contains(&p[0].1)
                && if show{p[1].1>p[0].1}else{p[1].1<p[0].1}),"no measured fade on {phase}");
        }
    }
    Ok(())
}

#[test]
#[ignore="WGC of generated offscreen DComp toolbar and synthetic menu only"]
fn wgc_toolbar_menu_preserves_transparent_gaps_and_rounded_edges()->Result<()>{
    use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW,UI::HiDpi::*};
    use std::{path::PathBuf,ptr::{null,null_mut}};
    let folder=PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    let profile=folder.join(format!("toolbar-{}",std::process::id()));
    std::fs::create_dir(&profile).unwrap();
    let dir=PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let home=dir.parent().unwrap().to_owned();
    mio_skia::set_home(&home).unwrap();
    let _runtime=unsafe{RoInitialize(RO_INIT_MULTITHREADED)?;Runtime};
    let name=windows_sys::w!("Mio.Native.Generated.Toolbar");
    let instance=unsafe{GetModuleHandleW(null())};
    let window=unsafe{
        assert!(!SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null());
        let class=wm::WNDCLASSW{hInstance:instance,lpszClassName:name,lpfnWndProc:Some(toolbar_proc),..Default::default()};
        assert_ne!(wm::RegisterClassW(&class),0);
        let hwnd=wm::CreateWindowExW(crate::shell::COMPOSITION_STYLE|wm::WS_EX_NOACTIVATE|wm::WS_EX_TOOLWINDOW,name,name,
            wm::WS_OVERLAPPEDWINDOW|wm::WS_CLIPCHILDREN,0,0,1000,620,null_mut(),null_mut(),instance,null());
        assert!(!hwnd.is_null());
        Generated(HWND(hwnd))
    };
    let hwnd=window.0.0;
    let host=std::sync::Arc::new(crate::Host{
        home,smoke:true,data:Some(profile),window:(hwnd as isize).into(),..Default::default()
    });
    let mut ui=crate::ui::Ui::new(host).unwrap();
    let mut dock=crate::shell::toolbar_proof(&mut ui);
    let (w,h)=unsafe{
        assert_eq!(wm::IsWindowVisible(hwnd),0);
        let left=wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN);
        let mut r=windows_sys::Win32::Foundation::RECT::default();
        assert_ne!(wm::GetWindowRect(hwnd,&mut r),0);
        assert_ne!(wm::SetWindowPos(hwnd,null_mut(),left-8192,r.top,0,0,
            wm::SWP_NOSIZE|wm::SWP_NOZORDER|wm::SWP_NOACTIVATE),0);
        assert_ne!(wm::GetWindowRect(hwnd,&mut r),0);
        assert!(r.right<left);
        wm::ShowWindow(hwnd,wm::SW_SHOWNOACTIVATE);
        assert_ne!(wm::GetWindowRect(hwnd,&mut r),0);
        assert!(r.right<left);
        ((r.right-r.left)as usize,(r.bottom-r.top)as usize)
    };
    let d=ui.dpi;
    let strip=crate::ui::Ui::TOOLBAR_HEIGHT;
    let bar=R(0.,(h as f32-(strip*d).round())/d,ui.w,strip);
    let mut painter=Painter::new(hwnd as isize)?;
    painter.render(w as _,h as _,d,|ink|ui.draw(ink,false),None)?;
    painter.submit(None,None,None)?;
    let hit=|id:&str|ui.hits.iter().find(|v|v.id==id).unwrap().r;
    let (a,b)=(hit("menu:0"),hit("menu:9"));
    let menu=R(a.0,a.1,a.2,b.bottom()-a.1).pad(-5.);
    assert!(menu.bottom()<=bar.1 && menu.1>=0.);
    let observer=capture_local_window(window.0)?;
    assert_eq!((observer.5.Width as usize,observer.5.Height as usize),(w,h));
    // Wait for the toolbar background to reach the capture surface.
    let measured=sample(&observer,((68.*d)as usize,((bar.1+4.)*d)as usize),TOOLBAR_BGRA[2])
        .and_then(|data|toolbar_pixels(&folder,&data,w,d,bar,menu))
        .and_then(|_|toolbar_motion(&mut ui,&mut dock,&mut painter,&observer,bar,menu));
    observer.4.Close()?;observer.3.Close()?;
    drop(observer);
    drop(painter);
    ui.shutdown();
    drop(dock);
    drop(window);
    unsafe{wm::UnregisterClassW(name,instance);}
    measured
}

// Verify the final DWM frame. Printing an EDIT into a test DIB bypasses the
// composition target and therefore cannot detect an obscured child window.
#[test]
#[ignore="WGC of a generated offscreen window and synthetic native edit fields"]
fn wgc_text_entry_is_above_composed_chrome()->Result<()>{
    use std::ptr::{null,null_mut};
    use windows_sys::Win32::UI::HiDpi::*;
    let _runtime=unsafe{RoInitialize(RO_INIT_MULTITHREADED)?;Runtime};
    let path=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(path.parent().unwrap()).unwrap();
    let window=unsafe{
        assert!(!SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null());
        let h=wm::CreateWindowExW(crate::shell::COMPOSITION_STYLE|wm::WS_EX_NOACTIVATE|wm::WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),windows_sys::w!("Mio.Text.Proof"),wm::WS_POPUP|wm::WS_CLIPCHILDREN,
            wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN)-1024,0,800,480,null_mut(),null_mut(),null_mut(),null());
        assert!(!h.is_null());
        wm::ShowWindow(h,wm::SW_SHOWNOACTIVATE);
        Generated(HWND(h))
    };
    let mut painter=Painter::new(window.0.0 as isize)?;
    let draw=|p:&mut Painter,marker:u32|->Result<()>{
        p.render(800,480,1.,|ink|{
            ink.rect(R(0.,0.,800.,480.),0x575757,1.,0.);
            ink.modal_backdrop(R(0.,0.,800.,480.),1.);
            ink.rect(R(60.,60.,650.,320.),0x787878,1.,0.);
            ink.rect(R(0.,0.,48.,48.),marker<<16,1.,0.);
            R::default()
        },None)?;
        p.submit(None,None,None)
    };
    draw(&mut painter,60)?;
    let observer=capture_local_window(window.0)?;
    let _=sample(&observer,(24,24),60)?;
    let input=unsafe{
        let edit=crate::shell::create_edit(window.0.0,"Recorduo 123 中文输入",wm::ES_AUTOHSCROLL as u32);
        assert!(!edit.is_null());
        assert_ne!(wm::SetWindowPos(edit,wm::HWND_TOP,100,100,400,34,wm::SWP_NOACTIVATE),0);
        windows_sys::Win32::Graphics::Gdi::UpdateWindow(edit);
        edit
    };
    draw(&mut painter,120)?;
    let after=sample(&observer,(24,24),120)?;
    unsafe{
        wm::SetWindowTextW(input,windows_sys::w!("另外一段文字 456"));
        windows_sys::Win32::Graphics::Gdi::UpdateWindow(input);
    }
    draw(&mut painter,180)?;
    let changed=sample(&observer,(24,24),180)?;
    observer.4.Close()?;observer.3.Close()?;
    let root=std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    save(&root.join("entry.png"),&changed,800,480,3200)?;
    let delta=(100..134).map(|y|{
        let x=(y*800+100)*4;
        after[x..x+1600].chunks_exact(4).zip(changed[x..x+1600].chunks_exact(4))
            .filter(|(a,b)|a[0].abs_diff(b[0])>48).count()
    }).sum::<usize>();
    assert!(delta>100,"native EDIT text was hidden, changed pixels={delta}");
    Ok(())
}
