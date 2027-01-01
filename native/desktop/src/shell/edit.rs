//! Route a focused native EDIT before editor shortcuts.
use super::*;
use windows_sys::Win32::UI::Input::Ime::{IMN_CLOSECANDIDATE, IMN_OPENCANDIDATE};

thread_local! {
    // The shell hosts one focused EDIT per UI thread. An empty GCS_COMPSTR
    // can still be inside the start/end pair or a candidate selection.
    static IME: Cell<(HWND, bool, usize)> = const { Cell::new((null_mut(), false, 0)) };
}

pub(super) fn ime_event(hwnd: HWND, msg: u32, w: usize, l: isize) {
    let (current, mut composing, mut candidates) = IME.get();
    if current != hwnd {
        if msg != WM_IME_STARTCOMPOSITION && !(msg == WM_IME_NOTIFY && w as u32 == IMN_OPENCANDIDATE) {
            return;
        }
        composing = false;
        candidates = 0;
    }
    match msg {
        WM_IME_STARTCOMPOSITION => composing = true,
        WM_IME_NOTIFY if w as u32 == IMN_OPENCANDIDATE => candidates |= l as usize,
        WM_IME_NOTIFY if w as u32 == IMN_CLOSECANDIDATE => {
            candidates = if l == 0 { 0 } else { candidates & !(l as usize) };
        }
        // The preedit and candidate lists can finish in either order.
        WM_IME_ENDCOMPOSITION => composing = false,
        // A cancelled session or a different input context can arrive without
        // an END or CLOSE. Never transfer pending keys to a new context.
        WM_IME_SETCONTEXT if w != 0 => return,
        WM_IME_COMPOSITION if l != 0 => return,
        WM_IME_SETCONTEXT | WM_IME_COMPOSITION | WM_INPUTLANGCHANGE | WM_KILLFOCUS | WM_NCDESTROY => {
            composing = false;
            candidates = 0;
        }
        _ => return,
    }
    if composing || candidates != 0 {
        IME.set((hwnd, composing, candidates));
    } else {
        IME.set((null_mut(), false, 0));
        if current == hwnd && !matches!(msg, WM_KILLFOCUS | WM_NCDESTROY) {
            // EN_CHANGE can precede the final composition message by one or
            // more pump iterations. Re-read the committed EDIT text once.
            INPUT.with_borrow_mut(|q| q.push((WM_COMMAND, 0x0300 << 16, hwnd as isize)));
        }
    }
}

pub(super) fn in_progress(hwnd: HWND) -> bool {
    !hwnd.is_null() && IME.get().0 == hwnd
}

impl Entry {
    pub(super) fn intercept_key(&self, ui: &mut Ui, key: usize) -> bool {
        match key {
            9 => return self.tab(ui),
            40 if ui.creating_preset() && !self.composing() => {
                self.save(ui);
                ui.enter_preset_list();
            }
            13 | 27 if !self.composing() => {
                if key == 13 && ui.multiline() && unsafe { GetKeyState(17) } >= 0 {
                    return false;
                }
                self.save(ui);
                ui.key(key as u32);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
pub(super) fn pump(ui: &mut Ui, entry: &Entry) {
    let owner=ui.hwnd();
    if !messages(owner, |msg,key| intercept(ui,entry,msg,key)) { ui.exit=true; }
}

pub(super) fn intercept(ui:&mut Ui, entry:&Entry, msg:&MSG, owner_key:bool)->bool {
    if owner_key && ui.listening_for_shortcut()
        && (msg.message == WM_SYSKEYDOWN && matches!(msg.wParam, 32 | 115) || dead_shortcut(msg))
    {
        return true;
    }
    !entry.handle.is_null() && msg.hwnd == entry.handle && msg.message == WM_KEYDOWN
        && entry.intercept_key(ui, msg.wParam)
}

// No UI borrow may span PeekMessage or DispatchMessage: either can enter
// the native move/size loop before returning to the outer pump.
pub(super) fn messages(owner: HWND, mut intercept: impl FnMut(&MSG,bool)->bool)->bool {
    let mut msg = MSG::default();
    for _ in 0..256 {
        if unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } == 0 {
            break;
        }
        if msg.message == WM_QUIT { return false; }
        let owner_key = msg.hwnd == owner && matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN);
        if (owner_key || msg.message == WM_KEYDOWN) && intercept(&msg,owner_key) {continue}
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Ui::key and repeat filtering read GetKeyState. Dispatch this chord
        // before PeekMessage removes a later Ctrl, Alt, Shift or Win release.
        if owner_key {
            break;
        }
    }
    true
}
