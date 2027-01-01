//! Rasterize the cursor alone in a private DIB. Never read desktop pixels.
use mio_pointer::CursorAsset;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
const BUILTIN: [(usize, &str); 14] = [
    (32512, "arrow"),
    (32513, "text"),
    (32514, "busy"),
    (32515, "cross"),
    (32516, "up"),
    (32642, "sizenwse"),
    (32643, "sizenesw"),
    (32644, "sizewe"),
    (32645, "sizens"),
    (32646, "sizeall"),
    (32648, "forbidden"),
    (32649, "hand"),
    (32650, "busy"),
    (32651, "help"),
];
type Signature = (u32, u32, u32, u32, [u8; 32]);
type Shape = (&'static str, i32);
#[derive(Default)]
pub(super) struct Archive {
    system: HashMap<isize, &'static str>,
    arrow: isize,
    equivalent: HashMap<Signature, &'static str>,
    stored: HashMap<Signature, i32>,
    pub assets: Vec<CursorAsset>,
    decoded: usize,
    encoded: usize,
    last: isize,
    refresh: f64,
    current: Shape,
}
struct Image {
    w: u32,
    h: u32,
    x: u32,
    y: u32,
    bgra: Vec<u8>,
}
impl Image {
    fn signature(&self) -> Signature {
        (
            self.w,
            self.h,
            self.x,
            self.y,
            Sha256::digest(&self.bgra).into(),
        )
    }
    fn encode(mut self) -> Option<CursorAsset> {
        for p in self.bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        let mut bytes = vec![];
        {
            let mut enc = png::Encoder::new(&mut bytes, self.w, self.h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_pixel_dims(Some(png::PixelDimensions {
                xppu: 3780,
                yppu: 3780,
                unit: png::Unit::Meter,
            }));
            let mut png = enc.write_header().ok()?;
            png.write_image_data(&self.bgra).ok()?;
            png.finish().ok()?;
        }
        Some(CursorAsset {
            width: self.w,
            height: self.h,
            hot_x: self.x,
            hot_y: self.y,
            png: bytes,
        })
    }
}
impl Archive {
    pub fn new() -> Self {
        let mut s = Self::default();
        for (id, name) in BUILTIN {
            let h = unsafe { LoadCursorW(null_mut(), id as *const u16) };
            if h.is_null() {
                continue;
            }
            if name == "arrow" {
                s.arrow = h as isize;
            }
            s.system.insert(h as isize, name);
            if let Some(image) = read(h) {
                s.equivalent.entry(image.signature()).or_insert(name);
            }
            let copy = unsafe { CopyIcon(h) };
            if !copy.is_null() && copy != h {
                if let Some(image) = read(copy) {
                    s.equivalent.entry(image.signature()).or_insert(name);
                }
                unsafe {
                    DestroyCursor(copy);
                }
            }
        }
        s
    }
    pub fn invalidate(&mut self) {
        self.last = 0;
    }
    pub fn observe(&mut self, handle: isize, arrow: bool, time: f64) -> Shape {
        let cursor = if arrow { self.arrow } else { handle };
        if cursor == 0 {
            return (if arrow { "arrow" } else { "hidden" }, -1);
        }
        if self.last == cursor && time < self.refresh {
            return self.current;
        }
        self.last = cursor;
        let shape = self.system.get(&cursor).copied();
        self.refresh = time + if shape.is_some() { 1. } else { 0.1 };
        let Some(image) = read(cursor as HCURSOR) else {
            self.invalidate();
            return (shape.unwrap_or("custom"), -1);
        };
        self.current = self.insert(image, shape);
        self.current
    }
    fn insert(&mut self, image: Image, shape: Option<&'static str>) -> Shape {
        let key = image.signature();
        let shape = shape
            .or_else(|| self.equivalent.get(&key).copied())
            .unwrap_or("custom");
        if let Some(&index) = self.stored.get(&key) {
            return (shape, index);
        }
        let decoded = image.bgra.len();
        if self.assets.len() >= 512 || self.decoded + decoded > 64 * 1024 * 1024 {
            return (shape, -1);
        }
        let Some(asset) = image.encode() else {
            return (shape, -1);
        };
        if self.encoded + asset.png.len() > 16 * 1024 * 1024 {
            return (shape, -1);
        }
        let index = self.assets.len() as i32;
        self.decoded += decoded;
        self.encoded += asset.png.len();
        self.assets.push(asset);
        self.stored.insert(key, index);
        (shape, index)
    }
}
struct Icon(ICONINFO);
impl Drop for Icon {
    fn drop(&mut self) {
        for h in [self.0.hbmColor, self.0.hbmMask] {
            if !h.is_null() {
                unsafe {
                    DeleteObject(h);
                }
            }
        }
    }
}
struct Surface {
    dc: HDC,
    dib: HBITMAP,
    prev: HGDIOBJ,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.prev.is_null() {
                SelectObject(self.dc, self.prev);
            }
            if !self.dib.is_null() {
                DeleteObject(self.dib);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}
fn read(cursor: HCURSOR) -> Option<Image> {
    let mut icon = Icon(ICONINFO::default());
    unsafe {
        if GetIconInfo(cursor, &mut icon.0) == 0 {
            return None;
        }
        let mono = icon.0.hbmColor.is_null();
        let mut bm = BITMAP::default();
        if GetObjectW(
            if mono {
                icon.0.hbmMask
            } else {
                icon.0.hbmColor
            },
            size_of::<BITMAP>() as i32,
            (&raw mut bm).cast(),
        ) == 0
        {
            return None;
        }
        let (w, h) = (bm.bmWidth, if mono { bm.bmHeight / 2 } else { bm.bmHeight });
        if !(1..=512).contains(&w)
            || !(1..=512).contains(&h)
            || icon.0.xHotspot >= w as u32
            || icon.0.yHotspot >= h as u32
        {
            return None;
        }
        let mut surface = Surface {
            dc: CreateCompatibleDC(null_mut()),
            dib: null_mut(),
            prev: null_mut(),
        };
        let dc = surface.dc;
        if dc.is_null() {
            return None;
        }
        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -2 * h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut raw = null_mut();
        surface.dib = CreateDIBSection(dc, &header, DIB_RGB_COLORS, &mut raw, null_mut(), 0);
        if surface.dib.is_null() || raw.is_null() {
            return None;
        }
        surface.prev = SelectObject(dc, surface.dib);
        if surface.prev.is_null()
            || PatBlt(dc, 0, 0, w, h, BLACKNESS) == 0
            || PatBlt(dc, 0, h, w, h, WHITENESS) == 0
            || DrawIconEx(dc, 0, 0, cursor, w, h, 0, null_mut(), DI_NORMAL) == 0
            || DrawIconEx(dc, 0, h, cursor, w, h, 0, null_mut(), DI_NORMAL) == 0
            || GdiFlush() == 0
        {
            return None;
        }
        let n = w as usize * h as usize * 4;
        let data = std::slice::from_raw_parts(raw.cast::<u8>(), 2 * n);
        let bgra = straight(&data[..n], &data[n..]);
        Some(Image {
            w: w as u32,
            h: h as u32,
            x: icon.0.xHotspot,
            y: icon.0.yHotspot,
            bgra,
        })
    }
}
fn straight(black: &[u8], white: &[u8]) -> Vec<u8> {
    let mut out = black.to_vec();
    for (p, w) in out.chunks_exact_mut(4).zip(white.chunks_exact(4)) {
        let difference: i32 = (0..3).map(|k| w[k] as i32 - p[k] as i32).sum();
        let a = 255 - ((difference + 1) / 3).max(0);
        p[3] = a as u8;
        if a != 255 {
            for v in &mut p[..3] {
                *v = if a == 0 {
                    0
                } else {
                    ((*v as i32 * 255 + a / 2) / a).min(255) as u8
                };
            }
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alpha_xor_dedup_and_bounds() {
        let rgba = straight(
            &[0, 0, 0, 1, 64, 32, 0, 0, 255, 255, 255, 5],
            &[255, 255, 255, 1, 191, 159, 127, 2, 0, 0, 0, 0],
        );
        assert_eq!(rgba, [0, 0, 0, 0, 128, 64, 0, 128, 255, 255, 255, 255]);
        let image = || Image {
            w: 3,
            h: 1,
            x: 1,
            y: 0,
            bgra: rgba.clone(),
        };
        let mut s = Archive::default();
        s.equivalent.insert(image().signature(), "text");
        assert_eq!(s.insert(image(), None), ("text", 0));
        assert_eq!(s.insert(image(), None), ("text", 0));
        assert_eq!(s.assets.len(), 1);
        assert!(s.assets[0].png.starts_with(b"\x89PNG"));
        let mut different = image();
        different.x = 2;
        s.encoded = 16 * 1024 * 1024;
        assert_eq!(s.insert(different, Some("arrow")), ("arrow", -1));
        s.encoded = 0;
        s.decoded = 64 * 1024 * 1024;
        let mut extra = image();
        extra.x = 0;
        assert_eq!(s.insert(extra, None), ("custom", -1));
        let mut full = Archive::default();
        for i in 0..=512u32 {
            let mut unique = image();
            unique.bgra[0..4].copy_from_slice(&i.to_le_bytes());
            assert_eq!(
                full.insert(unique, None),
                ("custom", if i == 512 { -1 } else { i as i32 })
            );
        }
        assert_eq!(full.assets.len(), 512);
    }
}
#[test]
#[ignore = "isolated process needed for GDI handle accounting"]
fn private_cursor_resources() {
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
    };
    let mut archive = Archive::new();
    assert_eq!(archive.observe(0, false, 0.), ("hidden", -1));
    for (id, name) in BUILTIN {
        let h = unsafe { LoadCursorW(null_mut(), id as *const u16) };
        assert!(!h.is_null());
        let observed = archive.observe(h as isize, false, 0.);
        assert_eq!(observed.0, name, "system {id}");
        assert!(observed.1 >= 0);
        assert_eq!(archive.refresh, 1.);
        let copied = unsafe { CopyIcon(h) };
        assert!(!copied.is_null());
        if copied != h {
            archive.invalidate();
            let copy = archive.observe(copied as isize, false, 0.);
            assert_eq!(copy.0, name, "copy {id}");
            assert!(copy.1 >= 0);
            unsafe {
                DestroyCursor(copied);
            }
        }
    }
    let resources = || unsafe {
        (
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
        )
    };
    let before = resources();
    let mut masks = [255u8; 128];
    let mut xor = [0u8; 128];
    for row in 0..32 {
        masks[row * 4 + 1] = 0;
        masks[row * 4 + 2] = 0;
        xor[row * 4 + 2] = 255;
        xor[row * 4 + 3] = 255;
    }
    let mut id = None;
    for _ in 0..96 {
        let cursor = unsafe {
            CreateCursor(
                null_mut(),
                7,
                3,
                32,
                32,
                masks.as_ptr().cast(),
                xor.as_ptr().cast(),
            )
        };
        assert!(!cursor.is_null());
        let image = read(cursor).unwrap();
        assert_eq!((image.w, image.h, image.x, image.y), (32, 32, 7, 3));
        for (x, pixel) in image.bgra.chunks_exact(4).enumerate() {
            assert_eq!(
                pixel,
                match x % 32 {
                    0..=7 => [0, 0, 0, 0],
                    8..=15 => [0, 0, 0, 255],
                    _ => [255; 4],
                }
            );
        }
        let found = archive.observe(cursor as isize, false, 1.);
        assert_eq!(archive.refresh, 1.1);
        assert_eq!(found.0, "custom");
        assert_eq!(*id.get_or_insert(found.1), found.1);
        assert_ne!(unsafe { DestroyCursor(cursor) }, 0);
        archive.invalidate();
        assert!(read(cursor).is_none());
    }
    let asset = &archive.assets[id.unwrap() as usize];
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&asset.png))
        .read_info()
        .unwrap();
    let density = decoder.info().pixel_dims.unwrap();
    assert_eq!(
        (density.xppu, density.yppu, density.unit),
        (3780, 3780, png::Unit::Meter)
    );
    let mut decoded = vec![0; 32 * 32 * 4];
    decoder.next_frame(&mut decoded).unwrap();
    assert_eq!(decoded[3], 0);
    assert_eq!(decoded[35], 255);
    assert_eq!(resources(), before);
    println!(
        "PASS 14 standard handles and copies, 96 synthetic monochrome cursors, constant GDI and USER handles"
    );
}
