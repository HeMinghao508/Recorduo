//! The Shell's common dialogs run a nested message loop and block the
//! editor's own pump. Animate just the owner visual, without re-entering Ui.
use macstyle_ui_native::{
    curve, effects_enabled,
    modal::{BACKDROP_DURATION as DURATION, DIM, SIGMA},
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Instant,
};
use windows::{
    Win32::Graphics::{Direct2D::Common::D2D1_BORDER_MODE_HARD, DirectComposition::*},
    core::{Interface, Result},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};
thread_local! {
    static OWNERS:RefCell<Vec<Weak<State>>>=const {RefCell::new(Vec::new())};
}
pub(crate) struct Owner(Rc<State>);
struct State {
    hwnd: isize,
    dc: IDCompositionDevice,
    root: IDCompositionVisual,
    dpi: Cell<f32>,
    covered: Cell<bool>,
    active: Cell<bool>,
    motion: Cell<Option<(Instant, f32)>>,
    timer: Cell<usize>,
}
impl Owner {
    pub(crate) fn bind(hwnd: isize, dc: &IDCompositionDevice, root: &IDCompositionVisual) -> Self {
        let state = Rc::new(State {
            hwnd,
            dc: dc.clone(),
            root: root.clone(),
            dpi: Cell::new(1.),
            covered: Cell::new(false),
            active: Cell::new(false),
            motion: Cell::new(None),
            timer: Cell::new(0),
        });
        OWNERS.with_borrow_mut(|list| {
            list.retain(|item| item.strong_count() != 0);
            list.push(Rc::downgrade(&state));
        });
        Self(state)
    }
    pub(crate) fn update(&self, dpi: f32, covered: bool) {
        self.0.dpi.set(dpi);
        self.0.covered.set(covered);
        if covered && self.0.timer.get() != 0 {
            self.0.clear();
        }
    }
    #[cfg(test)]
    pub(crate) fn active(&self) -> bool {
        self.0.active.get()
    }
}
pub(super) fn enabled(hwnd: isize, enabled: bool) {
    let owner = OWNERS.with_borrow(|list| {
        list.iter()
            .rev()
            .filter_map(Weak::upgrade)
            .find(|o| o.hwnd == hwnd)
    });
    if let Some(o) = owner {
        // A save picker opened by an export modal must not double-dim it.
        let show = !enabled && !o.covered.get();
        if show != o.active.get() {
            o.set_visible(show);
        }
    }
}
// The compositor runs the entire animation. Release its effect graph once,
// even if the editor is idle and no further redraw is scheduled.
unsafe extern "system" fn retire(_: HWND, _: u32, timer: usize, _: u32) {
    let owner = OWNERS.with_borrow(|list| {
        list.iter().filter_map(Weak::upgrade).find(|o| o.timer.get() == timer)
    });
    if let Some(o) = owner
        && o.motion.get().is_some_and(|(at, _)| at.elapsed().as_secs_f32() >= DURATION)
    {
        o.clear();
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.cancel_timer();
    }
}
impl State {
    fn cancel_timer(&self) {
        let timer = self.timer.replace(0);
        if timer != 0 {
            unsafe { KillTimer(std::ptr::null_mut(), timer); }
        }
    }
    fn clear(&self) {
        self.cancel_timer();
        self.motion.set(None);
        self.active.set(false);
        unsafe {
            let _ = self.root.SetEffect(None::<&IDCompositionEffect>);
            let _ = self.dc.Commit();
        }
    }
    fn set_visible(&self, show: bool) {
        let previous = u8::from(self.active.get()) as f32;
        let from = self.motion.get().map_or(previous, |(at, start)| {
            let t = (at.elapsed().as_secs_f32() / DURATION).min(1.);
            start + (previous - start) * curve(t)
        });
        let to = u8::from(show) as f32;
        let animate = effects_enabled() && (to - from).abs() > 0.001;
        self.cancel_timer();
        if (!show && !animate) || self.apply(from, to, animate).is_err() {
            self.clear();
            return;
        }
        self.active.set(show);
        self.motion.set(animate.then(|| (Instant::now(), from)));
        if !show {
            let delay = (DURATION * 1000.).ceil() as u32 + 17;
            let id = unsafe { SetTimer(std::ptr::null_mut(), 0, delay, Some(retire)) };
            self.timer.set(id);
            if id == 0 {
                self.clear();
            }
        }
    }
    fn transition(&self, from: f32, to: f32) -> Result<IDCompositionAnimation> {
        unsafe {
            let animation = self.dc.CreateAnimation()?;
            let d = DURATION;
            let delta = to - from;
            // Same ease-out cubic as the in-window dialog.
            animation.AddCubic(
                0.,
                from,
                3. * delta / d,
                -3. * delta / (d * d),
                delta / (d * d * d),
            )?;
            animation.End(d as f64, to)?;
            Ok(animation)
        }
    }
    fn apply(&self, from: f32, to: f32, animate: bool) -> Result<()> {
        unsafe {
            let device = self.dc.cast::<IDCompositionDevice3>()?;
            let blur = device.CreateGaussianBlurEffect()?;
            blur.SetBorderMode(D2D1_BORDER_MODE_HARD)?;
            let dim = device.CreateColorMatrixEffect()?;
            dim.SetInput(0, &blur, 0)?;
            let sigma = SIGMA * self.dpi.get();
            if animate {
                blur.SetStandardDeviation(&self.transition(from * sigma, to * sigma)?)?;
                let fade = self.transition(1. - DIM * from, 1. - DIM * to)?;
                for i in 0..3 {
                    dim.SetMatrixElement(i, i, &fade)?
                }
            } else {
                blur.SetStandardDeviation2(sigma * to)?;
                for i in 0..3 {
                    dim.SetMatrixElement2(i, i, 1. - DIM * to)?
                }
            }
            self.root.SetEffect(&dim)?;
            self.dc.Commit()
        }
    }
}
