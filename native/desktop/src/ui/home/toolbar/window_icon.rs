//! Called on the icon worker. Only premultiplied BGRA bytes cross back to the UI.
use std::{path::Path, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    Graphics::Gdi::*,
    Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
        FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW,
    },
    System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    UI::WindowsAndMessaging::*,
};

pub(super) fn read(handle: isize, owner: u32, size: u32) -> Option<Vec<u8>> {
    let hwnd = handle as HWND;
    let matches = || {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) != 0 && pid == owner }
    };
    if owner == 0 || hwnd.is_null() || hwnd == HWND_BROADCAST || !(1..=256).contains(&size) || !matches() {
        return None;
    }
    let side = size as i32;
    let pixels = window(hwnd, side).or_else(|| {
        if !matches() {
            return None;
        }
        executable(owner, side)
    })?;
    // The original window may have closed while we were waiting for its icon.
    matches().then_some(pixels)
}

fn window(hwnd: HWND, side: i32) -> Option<Vec<u8>> {
    // Window and class icons are borrowed. Never destroy or retain their handles.
    let kinds = if side > 16 {
        [ICON_BIG, ICON_SMALL2, ICON_SMALL]
    } else {
        [ICON_SMALL2, ICON_SMALL, ICON_BIG]
    };
    for kind in kinds {
        let mut result = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd, WM_GETICON, kind as usize, 0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT, 40, &mut result,
            )
        };
        if ok == 0 {
            break;
        }
        if let Some(pixels) = raster(result as HICON, side) {
            return Some(pixels);
        }
    }
    [GCLP_HICON, GCLP_HICONSM].into_iter().find_map(|index| {
        raster(unsafe { GetClassLongPtrW(hwnd, index) } as HICON, side)
    })
}

fn executable(owner: u32, side: i32) -> Option<Vec<u8>> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, owner);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 || len as usize >= path.len() {
            return None;
        }
    }
    let len = len as usize;
    let text = String::from_utf16(&path[..len]).ok()?;
    let exe = Path::new(&text);
    crate::store::local(exe).ok()?;
    if !exe.extension()?.to_str()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    // Don't follow a local junction to a share or hydrate a cloud placeholder.
    let skip = FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    for end in 3..=len {
        if end == len || path[end] == b'\\' as u16 {
            let saved = std::mem::replace(&mut path[end], 0);
            let attributes = unsafe { GetFileAttributesW(path.as_ptr()) };
            path[end] = saved;
            if attributes & skip != 0 {
                return None;
            }
        }
    }
    // Read one resource directly, without shell handlers or launching the app.
    unsafe {
        let mut icon = null_mut();
        let count = PrivateExtractIconsW(path.as_ptr(), 0, side, side, &mut icon, null_mut(), 1, 0);
        if count != 1 || icon.is_null() {
            return None;
        }
        let pixels = raster(icon, side);
        DestroyIcon(icon);
        pixels
    }
}

struct Surface(HDC, HBITMAP, HGDIOBJ);

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.2.is_null() {
                SelectObject(self.0, self.2);
            }
            if !self.1.is_null() {
                DeleteObject(self.1);
            }
            DeleteDC(self.0);
        }
    }
}

fn raster(icon: HICON, side: i32) -> Option<Vec<u8>> {
    if icon.is_null() {
        return None;
    }
    // A top-down 32-bit DIB, with black and white backdrops in adjacent halves.
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -2 * side,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut data = null_mut();
        let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        let mut surface = Surface(dc, dib, null_mut());
        if dib.is_null() || data.is_null() {
            return None;
        }
        surface.2 = SelectObject(dc, dib);
        if surface.2.is_null()
            || PatBlt(dc, 0, 0, side, side, BLACKNESS) == 0
            || PatBlt(dc, 0, side, side, side, WHITENESS) == 0
            || DrawIconEx(dc, 0, 0, icon, side, side, 0, null_mut(), DI_NORMAL) == 0
            || DrawIconEx(dc, 0, side, icon, side, side, 0, null_mut(), DI_NORMAL) == 0
            || GdiFlush() == 0
        {
            return None;
        }
        // Drawing on black already yields premultiplied RGB. The difference
        // on white recovers transparency for both alpha and AND-mask icons.
        let n = (side * side * 4) as usize;
        let data = std::slice::from_raw_parts(data.cast::<u8>(), 2 * n);
        let (black, white) = data.split_at(n);
        let mut out = black.to_vec();
        let mut visible = false;
        for (p, w) in out.chunks_exact_mut(4).zip(white.chunks_exact(4)) {
            let delta: i32 = (0..3).map(|i| w[i] as i32 - p[i] as i32).sum();
            let alpha = 255 - ((delta + 1) / 3).max(0) as u8;
            p[3] = alpha.max(p[0]).max(p[1]).max(p[2]);
            visible |= p[3] != 0;
        }
        visible.then_some(out)
    }
}
