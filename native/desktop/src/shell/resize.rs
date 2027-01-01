//! Windows runs its own modal message loop during native border drags.
//! Make the drawing state available only during message dispatch. No pointer
//! to a borrowed UI escapes, and nested callbacks cannot borrow it twice.
use super::*;
use crate::view::Layer;

pub(super) struct Window {
    pub(super) ui: Ui,
    pub(super) cursors: clip_cursor::Cursors,
    pub(super) gpu: Option<Painter>,
    pub(super) entry: Entry,
}

impl Window {
    pub(super) fn new(ui: Ui) -> Box<Self> {
        Box::new(Self {
            ui,
            cursors: Default::default(),
            gpu: None,
            entry: Entry { handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0 },
        })
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        self.ui.shutdown();
    }
}

thread_local! {
    static DISPATCH: RefCell<Option<Box<Window>>> = const { RefCell::new(None) };
    static SIZING: Cell<HWND> = const { Cell::new(null_mut()) };
}
pub(super) fn with_frame<T>(action: impl FnOnce(&mut Window) -> T) -> Option<T> {
    DISPATCH.with(|slot| slot.try_borrow_mut().ok()?.as_deref_mut().map(action))
}
pub(super) fn during_dispatch(frame: Box<Window>, body: impl FnOnce()) -> Box<Window> {
    DISPATCH.set(Some(frame));
    body();
    DISPATCH.take().expect("missing message owner")
}
pub(super) fn pump(frame: Box<Window>) -> Box<Window> {
    let hwnd = frame.ui.hwnd();
    during_dispatch(frame, || {
        if !edit::messages(hwnd, |msg, key| {
            with_frame(|f| edit::intercept(&mut f.ui, &f.entry, msg, key)).unwrap_or(false)
        }) {
            with_frame(|f| f.ui.exit = true);
        }
    })
}

pub(super) fn enter(hwnd: HWND) {
    SIZING.set(hwnd);
}
pub(super) fn active(hwnd: HWND) -> bool {
    SIZING.get() == hwnd
}
pub(super) fn leave(hwnd: HWND) {
    if active(hwnd) {
        SIZING.set(null_mut());
    }
}

pub(super) fn draw(
    ui: &mut Ui,
    gpu: &mut Painter,
    size: (u32, u32),
    layer: Option<Layer>,
    live: bool,
) -> windows::core::Result<()> {
    if ui.dirty {
        // The HWND clips excess texels. Lay out in exact client pixels, but
        // reuse one backing surface for neighbouring sizes until mouse-up.
        let (w, h) = if live { (size.0.next_multiple_of(128), size.1.next_multiple_of(128)) } else { size };
        let video = layer.is_some();
        gpu.render(w, h, ui.dpi, |ink| ui.draw(ink, video), layer)?;
    }
    gpu.entrance(size.0, size.1, ui.dpi, ui.entrance())?;
    let stroke = ui.stroke();
    if stroke.is_some() {
        ui.pin_count += 1;
    }
    gpu.submit(stroke, ui.counter(), ui.guide())?;
    ui.pin_dirty = false;
    Ok(())
}

pub(super) fn repaint(hwnd: HWND) -> bool {
    if !active(hwnd) || unsafe { IsIconic(hwnd) } != 0 {
        return false;
    }
    with_frame(|frame| {
        let Window { ui, gpu, entry, .. } = frame;
        if ui.hwnd() != hwnd || ui.force_reset || ui.hud() || ui.compact_home() {
            return false;
        }
        let Some(gpu) = gpu.as_mut() else { return false };
        let size = update(ui);
        let layer = ui.host.preview.layer.lock().unwrap().clone();
        if draw(ui, gpu, size, layer, true).is_err() {
            // Recovery must run in the outer loop after releasing the borrow.
            ui.force_reset = true;
        } else if !entry.handle.is_null() {
            entry.sync(ui);
        }
        true
    })
    .unwrap_or(false)
}
