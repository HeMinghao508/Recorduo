//! Non-interactive, monitor-local feedback for a confirmed recording area.
//! Both the shade and the outline have an exact rectangular hole, so even
//! a capture backend that ignores display affinity cannot see them in the crop.
use super::*;
use mio_capture::source::{Bounds, Source, SystemDesktop, exclude_from_capture};

#[derive(Default)]
pub(crate) struct AreaGuide {
    target: Option<(isize, Bounds, Bounds)>,
    layers: Option<[Layer; 2]>,
}

impl AreaGuide {
    pub(crate) fn sync(&mut self, bar: HWND, source: Option<&Source>) -> Result<(), String> {
        let Some(src @ Source::Region { monitor, screen, rect, .. }) = source else {
            if self.target.is_some() { *self = Self::default(); }
            return Ok(());
        };
        let target = (*monitor, *screen, *rect);
        if self.target == Some(target) { return Ok(()); }
        self.layers = None;
        self.target = Some(target);
        if screen == rect || !src.available(&SystemDesktop) { return Ok(()); }

        let (mut dpi, mut dy) = (96, 96);
        unsafe {
            GetDpiForMonitor(*monitor as _, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        }
        let stroke = super::area::stroke(dpi);
        let outer = Bounds {
            left: rect.left.saturating_sub(stroke).max(screen.left),
            top: rect.top.saturating_sub(stroke).max(screen.top),
            right: rect.right.saturating_add(stroke).min(screen.right),
            bottom: rect.bottom.saturating_add(stroke).min(screen.bottom),
        };
        // Insert both behind the controls, without an owner: hiding or minimizing
        // the recorder must not hide the active capture boundary.
        let shade = outside(bar, *screen, *rect, 0, 72)?;
        let edge = outside(bar, outer, *rect, crate::ui::accent(false), 238)?;
        self.layers = Some([shade, edge]);
        Ok(())
    }
}

fn outside(bar: HWND, bounds: Bounds, rect: Bounds, rgb: u32, alpha: u8) -> Result<Layer, String> {
    let (w, h) = (bounds.width(), bounds.height());
    let (x, y) = (rect.left - bounds.left, rect.top - bounds.top);
    let mask = Region::new(unsafe { CreateRectRgn(0, 0, w, h) })?;
    let hole = Region::new(unsafe { CreateRectRgn(x, y, x + rect.width(), y + rect.height()) })?;
    if unsafe { CombineRgn(mask.0, mask.0, hole.0, RGN_DIFF) } == 0 {
        return Err("无法创建录制范围提示".into());
    }
    let layer = Layer::color(null_mut(), rgb, alpha)?;
    exclude_from_capture(layer.0 as isize)?;
    layer.place(bar, [bounds.left, bounds.top, w, h], mask)?;
    Ok(layer)
}
