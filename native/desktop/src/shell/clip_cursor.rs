//! Window-local cursors shared by the timeline and recorder grips.
use super::*;
use mio_skia::{Canvas, Contour};

const TRIM: &str = "M 2.6 15 Q 1 16 2.6 17 L 11.3 21.8 Q 13 22.7 13 20.7 L 13 11.3 Q 13 9.3 11.3 10.2 Z
                     M 29.4 15 Q 31 16 29.4 17 L 20.7 21.8 Q 19 22.7 19 20.7 L 19 11.3 Q 19 9.3 20.7 10.2 Z";
const OPEN: &str = "M 9.2 16.5 L 7.7 8 C 7.3 5.4 10.4 4.8 11 7.1 L 12.7 13.1 L 12.3 5.7
    C 12 3 15.8 2.7 16 5.3 L 16.6 12.5 L 17 5.9 C 17.2 3.4 20.8 3.8 20.6 6.3 L 20.1 13.4
    L 21.8 8.4 C 22.8 6 25.9 7.1 25.2 9.5 L 23.8 16.7 C 23 20.8 23.3 27.3 16.5 27.3
    C 11 27.3 9.6 24.7 8.4 22.5 L 4.7 15.9 C 3.5 13.5 6.2 11.9 7.7 14 Z";
const CLOSED: &str = "M 8.1 15 L 8 11.8 C 7.8 9.2 11.6 8.4 12 11.1 L 12.1 12.7 L 12.1 10.5
    C 12.2 7.5 16 7.2 16.2 10.3 L 16.2 12 L 16.4 10.5 C 16.7 7.8 20.7 8.2 20.2 11.3 L 20.1 13
    L 20.5 11.7 C 21.3 9.4 24.4 10.6 24 13.2 L 23.3 18.7 C 22.8 23.2 20.5 26 15.9 26
    C 11 26 9.6 24.9 7.6 21.8 L 4.9 16.9 C 3.8 14.1 6.6 12.5 8.1 15 Z";

fn raster(side: usize, shape: &str, trim: bool) -> Result<Vec<u8>, String> {
    let mut pixels = vec![0; side * side * 4];
    let path = Contour::svg(shape)?;
    let mut canvas = Canvas::new(&mut pixels, side, side)?;
    let scale = side as f32 / 32.;
    canvas.scale(scale, scale);
    let black = [0, 0, 0, 255];
    let white = [255; 4];
    let save = canvas.save();
    canvas.translate(0., 1.3);
    canvas.paint([0, 0, 0, 108], 2.8, 1.2)?;
    canvas.path(&path);
    canvas.restore(save);
    canvas.paint(if trim {white} else {black}, if trim {3.1} else {2.7}, 0.)?;
    canvas.path(&path);
    canvas.paint(if trim {black} else {white}, 0., 0.)?;
    canvas.path(&path);
    drop(canvas);
    Ok(pixels)
}

fn make(side: i32, shape: &str, trim: bool) -> HCURSOR {
    let Ok(pixels) = raster(side as usize,shape,trim) else { return null_mut() };
    // Top-down premultiplied BGRA. CreateIconIndirect copies both bitmaps.
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _, biWidth: side, biHeight: -side,
                biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..Default::default()
            },
            ..Default::default()
        };
        let mut data = null_mut();
        let color = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        if color.is_null() { return null_mut() }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), data.cast(), pixels.len());
        let mask = CreateBitmap(side, side, 1, 1, std::ptr::null());
        let mut cursor = null_mut();
        if !mask.is_null() {
            cursor = CreateIconIndirect(&ICONINFO {
                fIcon: 0, xHotspot: (side/2) as _, yHotspot: (side/2) as _,
                hbmMask:mask, hbmColor:color,
            });
            DeleteObject(mask);
        }
        DeleteObject(color);
        cursor
    }
}

// One window owns at most three handles, reused for every pointer message.
#[derive(Default)]
pub(super) struct Cursors {
    dpi: u32,
    handles: [HCURSOR; 3],
}

impl Drop for Cursors {
    fn drop(&mut self) {
        self.reset();
        // The non-client grip uses the same icons without setting CURSOR,
        // which is reserved for client-area mouse messages.
        unsafe {
            let shown = GetCursor();
            if !shown.is_null() && self.handles.contains(&shown) {
                SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            }
        }
        for h in self.handles {
            if !h.is_null() {
                unsafe { DestroyIcon(h); }
            }
        }
    }
}

impl Cursors {
    pub(super) fn reset(&self) {
        let active = CURSOR.get();
        if active.is_null() || !self.handles.contains(&active) {return}
        CURSOR.set(null_mut());
        unsafe {
            if GetCursor() == active {
                SetCursor(LoadCursorW(null_mut(),IDC_ARROW));
            }
        }
    }

    pub(super) fn hand(&mut self, hwnd: HWND, closed: bool) -> HCURSOR {
        self.handle(hwnd, if closed { 5 } else { 3 })
    }

    fn handle(&mut self, hwnd: HWND, kind: usize) -> HCURSOR {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if self.dpi != dpi {
            let side = unsafe { GetSystemMetricsForDpi(SM_CXCURSOR,dpi) }.clamp(24,128);
            *self = Self {dpi, handles: [make(side,TRIM,true),make(side,OPEN,false),make(side,CLOSED,false)]};
        }
        self.handles[match kind {1=>0,5=>2,_=>1}]
    }

    pub(super) fn update(&mut self, ui:&Ui, x:f32, y:f32) {
        if ui.host.smoke {return}
        let hit = ui.hit(x,y);
        let id = if ui.drag().is_empty(){hit.as_ref().map_or("",|h|h.id.as_str())}else{ui.drag()};
        let clip = id.starts_with("clip:");
        let kind = match id {
            _ if ui.picking_window()=>4,
            "left_div"|"right_div"|"t_scroll"=>1,"timeline_div"|"v_scroll"=>2,
            _ if id.starts_with("row_size:")=>2,
            "row:0:0"=>3,
            _ if id.starts_with("row:")=>6,
            _ if id.starts_with("number:")=>1,
            "edit_text"=>8,
            _ if clip=>ui.clip_cursor(hit.as_ref(),x) as _,
            "zoom_gap"|"scrub_area"|"scrub"=>ui.timeline_cursor(id,x) as _,
            "response_curve"|"sat"|"hue"=>4,"stage"|"crop_box"=>ui.canvas_cursor(id,x,y),""=>0,_=>3,
        };
        let hwnd=ui.hwnd();
        let mut next = null_mut();
        if clip && (kind!=1 || ui.clip_edge(hit.as_ref(),x)) {
            next = self.handle(hwnd,kind);
        }
        unsafe {
            if next.is_null() {
                next=LoadCursorW(null_mut(),match kind {
                    1=>IDC_SIZEWE,2=>IDC_SIZENS,3=>IDC_HAND,4=>IDC_CROSS,5=>IDC_SIZEALL,
                    6=>IDC_SIZENWSE,7=>IDC_SIZENESW,8=>IDC_IBEAM,_=>IDC_ARROW
                });
            }
            // WM_SETCURSOR precedes queued movement and stops during capture.
            // Push transitions immediately, including a stationary release.
            if CURSOR.replace(next)!=next {
                let mut pt=POINT::default();
                if GetCapture()==hwnd || (GetCursorPos(&mut pt)!=0 && WindowFromPoint(pt)==hwnd) {
                    SetCursor(next);
                }
            }
        }
    }
}

#[test]
fn clip_cursors_have_a_clear_trim_hotspot_and_distinct_hands() {
    let dir=std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(dir.parent().unwrap()).unwrap();
    for n in [32usize,48,64] {
        let trim=raster(n,TRIM,true).unwrap();
        let open=raster(n,OPEN,false).unwrap();
        let grab=raster(n,CLOSED,false).unwrap();
        assert_ne!(open,grab);
        let center=(n/2*n+n/2)*4;
        assert!(trim[center+3]<100);
        assert_eq!(open[center+3],255);
        assert_eq!(grab[center+3],255);
        for path in [TRIM,OPEN,CLOSED] {
            let h=make(n as i32,path,path==TRIM);
            assert!(!h.is_null());
            unsafe{assert_ne!(DestroyIcon(h),0);}
        }
    }
}
