//! WGC diagnostic for the native test instance only. Never enumerate displays.
use std::time::{Duration, Instant};
use std::path::Path;
use windows::{
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{E_FAIL, HMODULE, HWND},
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::*},
        System::WinRT::{
            Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop, RO_INIT_MULTITHREADED,
            RoInitialize, RoUninitialize,
        },
        UI::WindowsAndMessaging::*,
    },
    core::{Error, Interface, Result, factory},
};

#[cfg(test)] mod entrance;

fn own(h: HWND) -> Result<()> {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    if pid != std::process::id() {
        return Err(Error::new(E_FAIL, "Not the test window"));
    }
    Ok(())
}
type Observer = (
    IDirect3DDevice,
    ID3D11Device,
    ID3D11DeviceContext,
    Direct3D11CaptureFramePool,
    GraphicsCaptureSession,
    windows::Graphics::SizeInt32,
);
fn start_capture(hwnd: HWND) -> Result<Observer> {
    if std::env::args().nth(1).as_deref()!=Some("--smoke"){
        return Err(Error::new(E_FAIL,"Not the test instance"))
    }
    capture_local_window(hwnd)
}

fn capture_local_window(hwnd: HWND) -> Result<Observer> {
    own(hwnd)?;
    let before=Instant::now();
    while !unsafe{IsWindowVisible(hwnd).as_bool()}&&before.elapsed().as_millis()<3500{
        std::thread::sleep(Duration::from_millis(8))
    }
    let item: GraphicsCaptureItem = unsafe {
        factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(hwnd)?
    };
    let size = item.Size()?;
    let (w, h) = (size.Width as usize, size.Height as usize);
    // The generated toolbar is narrower than the editor smoke window.
    let min_width = if cfg!(test) { crate::ui::Ui::TOOLBAR_WIDTH as usize } else { 640 };
    if !(min_width..=4096).contains(&w) || !(360..=2560).contains(&h) {
        return Err(Error::new(E_FAIL, format!("WGC size {w} × {h}")));
    }
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )?
    }
    let (d, c) = (d.unwrap(), c.unwrap());
    let device: IDirect3DDevice =
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&d.cast::<IDXGIDevice>()?)? }.cast()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )?;
    let session = pool.CreateCaptureSession(&item)?;
    session.SetIsCursorCaptureEnabled(false)?;
    let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 50_000 });
    session.StartCapture()?;
    Ok((device, d, c, pool, session, size))
}

pub(crate) fn save(file: &Path, raw: &[u8], w: usize, h: usize, stride: usize) -> Result<()> {
    let mut pixels = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for p in raw[y * stride..y * stride + w * 4].chunks_exact(4) {
            pixels.extend_from_slice(&[p[2], p[1], p[0]])
        }
    }
    let file = std::fs::File::create(file).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as _, h as _);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(&pixels))
        .map_err(|e| Error::new(E_FAIL, e.to_string()))?;
    Ok(())
}

pub fn watch(hwnd:isize,folder:std::path::PathBuf,step:std::sync::Arc<std::sync::atomic::AtomicU32>)->std::result::Result<Vec<super::Sample>,String>{
    // Keep system capture callbacks resident through DComp device teardown.
    unsafe{
        use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW,LOAD_LIBRARY_SEARCH_SYSTEM32};
        LoadLibraryExW(windows::core::w!("GraphicsCapture.dll").as_ptr(),std::ptr::null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    unsafe{RoInitialize(RO_INIT_MULTITHREADED).map_err(|e|e.to_string())?}
    let result=collect(HWND(hwnd as _),&folder,step);
    unsafe{RoUninitialize()}
    result.map_err(|e|e.to_string())
}
fn collect(hwnd:HWND,folder:&Path,step:std::sync::Arc<std::sync::atomic::AtomicU32>)->Result<Vec<super::Sample>>{
    let (_device,d,c,pool,session,size)=start_capture(hwnd)?;
    let (w,h)=(size.Width as usize,size.Height as usize);
    let start=Instant::now();
    let mut staging=None;
    let mut samples=vec![];
    let mut saved=[false;100];
    let timeline_proof=std::env::var_os("MIO_HUD_PROOF").is_some();
    let mut entered=Instant::now();
    let mut prev=0;
    while start.elapsed().as_secs()<60&&samples.len()<6000{
        let phase=step.load(std::sync::atomic::Ordering::Acquire);
        if phase==u32::MAX{break}
        if phase!=prev{prev=phase;entered=Instant::now();}
        let f=match pool.TryGetNextFrame(){
            Ok(f)=>f,Err(e) if e.code().is_ok()=>{std::thread::sleep(Duration::from_millis(2));continue}
            Err(e)=>return Err(e)
        };
        if f.ContentSize()?!=size{f.Close()?;continue}
        let access: IDirect3DDxgiInterfaceAccess = f.Surface()?.cast()?;
        let tex: ID3D11Texture2D = unsafe { access.GetInterface()? };
        if staging.is_none() {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { tex.GetDesc(&mut desc) };
            if desc.Width < w as u32
                || desc.Height < h as u32
                || desc.Format != Common::DXGI_FORMAT_B8G8R8A8_UNORM
            {
                return Err(Error::new(E_FAIL, "bad WGC texture"));
            }
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as _;
            unsafe { d.CreateTexture2D(&desc, None, Some(&mut staging))? }
        }
        let cpu = staging.as_ref().unwrap();
        unsafe { c.CopyResource(cpu, &tex) };
        f.Close()?;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { c.Map(cpu, 0, D3D11_MAP_READ, 0, Some(&mut map))? }
        let stride = map.RowPitch as usize;
        let bytes = unsafe { std::slice::from_raw_parts(map.pData.cast::<u8>(), stride * h) };
        
        let mut head=0;
        for x in 0..w{
            let mut n=0;
            for y in (h*4/5..h-13).step_by(8){
                let k=y*stride+x*4;
                if bytes[k]>213&&bytes[k+1]>120&&bytes[k+1]<184&&bytes[k+2]<138{n+=1}
            }
            if n>=14{head=x;break}
        }
        let mut hash=0u32;
        let roi=if phase==100{(16,59,33,60)}else{(26,51,27,54)};
        for y in (h*roi.2/100..h*roi.3/100).step_by(12){for x in (w*roi.0/100..w*roi.1/100).step_by(12){
            let k=y*stride+x*4;
            hash=hash.wrapping_mul(31).wrapping_add(bytes[k+1] as u32);
        }}
        let crop=if matches!(phase,6|8)&&w==1280&&h==800{
            let measurement=super::divider::measure(bytes,stride);
            let (width,height,holes)=measurement;
            if (height==0||holes>0||(width as f64/height as f64-4./3.).abs()>0.014)&&!saved[97]{
                save(&folder.join("divider-anomaly.png"),bytes,w,h,stride)?;
                saved[97]=true;
            }
            measurement
        }else{(0,0,0)};
        samples.push((phase,start.elapsed().as_millis()as u32,head,hash as u64,crop));
        // The opening frame can precede asynchronous thumbnails and audio peaks.
        let timeline=timeline_proof&&phase==4&&entered.elapsed().as_millis()>=600;
        if (timeline||matches!(phase,0|2|7|11|13|16|18|22|24|26|34|40|42|44|45|49|55|67|72|76|81))&&!saved[phase as usize]&&entered.elapsed().as_millis()>=100{
            save(&folder.join(format!("frame-{phase}.png")),bytes,w,h,stride)?;
            saved[phase as usize]=true;
        }
        unsafe{c.Unmap(cpu,0)}
    }
    session.Close()?;pool.Close()?;
    Ok(samples)
}

