//! UI cannot supply an arbitrary URL, program or mail body.
use windows::{
    Win32::{UI::Shell::ShellExecuteW, UI::WindowsAndMessaging::SW_SHOWNORMAL},
    core::{HSTRING, w},
};
#[cfg(test)]
pub(crate) mod private_clipboard;

const EMAIL: &str = "minghaohe508@gmail.com";
pub(crate) const CONTACTS: [(&str, &str, &str); 1] = [("mail", "Gmail", EMAIL)];

fn copy_with(which: &str, write: impl FnOnce(&str) -> bool) -> Option<&'static str> {
    let address = CONTACTS.iter().find(|c| c.0 == which)?.2;
    write(address).then_some(address)
}

pub(crate) fn copy_contact(which: &str, state: &crate::Shared) -> Option<&'static str> {
    if state.smoke {
        return None;
    }
    let owner = state.window.load(std::sync::atomic::Ordering::Acquire);
    copy_with(which, |text| copy_unicode(owner, text))
}

fn copy_unicode(owner: isize, text: &str) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: isize) -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, data: isize) -> isize;
        fn CloseClipboard() -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
        fn GlobalLock(data: isize) -> *mut u16;
        fn GlobalUnlock(data: isize) -> i32;
        fn GlobalFree(data: isize) -> isize;
    }
    if owner == 0 {
        return false;
    }
    let utf16 = text.encode_utf16().chain([0]).collect::<Vec<_>>();
    // Prepare the complete string before touching the clipboard. A successful
    // CF_UNICODETEXT transfer gives Windows ownership of the movable block.
    unsafe {
        let data = GlobalAlloc(0x0002, utf16.len() * size_of::<u16>());
        if data == 0 {
            return false;
        }
        let ptr = GlobalLock(data);
        if ptr.is_null() {
            GlobalFree(data);
            return false;
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
        GlobalUnlock(data);
        if OpenClipboard(owner) == 0 {
            GlobalFree(data);
            return false;
        }
        let sent = EmptyClipboard() != 0 && SetClipboardData(13, data) != 0;
        CloseClipboard();
        if !sent {
            GlobalFree(data);
        }
        sent
    }
}

#[test]
fn copy_is_restricted_to_plain_addresses_and_errors_can_retry() {
    assert!(copy_with("mail", |_| false).is_none());
    assert_eq!(copy_with("mail", |text| text == "minghaohe508@gmail.com"), Some(EMAIL));
    for id in ["x", "douyin", "other"] {
        assert!(copy_with(id, |_| panic!("must not call writer")).is_none());
    }
    let smoke = std::sync::Arc::new(crate::Host {
        smoke: true,
        ..Default::default()
    });
    assert!(copy_contact("mail", &smoke).is_none());
    assert!(feedback_link("mail".into(), false, &smoke).is_err());
}
fn destination(which: &str, en: bool) -> Result<String, String> {
    match which {
        "mail" => Ok(format!(
            "mailto:{EMAIL}?subject=Recorduo%20{}%20{}",
            env!("CARGO_PKG_VERSION"),
            if en {
                "Feedback"
            } else {
                "%E6%84%8F%E8%A7%81%E5%8F%8D%E9%A6%88"
            }
        )),
        _ => Err("无效的反馈入口".into()),
    }
}
pub(crate) fn feedback_link(which: String, en: bool, state: &crate::Shared) -> Result<(), String> {
    open_external(&destination(&which, en)?, state)
}

pub(crate) fn wallpaper_site(state: &crate::Shared) -> Result<(), String> {
    open_external("https://512pixels.net/projects/default-mac-wallpapers-in-5k/", state)
}

fn open_external(url: &str, state: &crate::Shared) -> Result<(), String> {
    if state.smoke {
        return Err("测试不打开外部应用".into());
    }
    // Only fixed destinations from this module. No document input or program arguments.
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if code.0 as isize <= 32 {
        Err("无法打开".into())
    } else {
        Ok(())
    }
}
#[test]
fn feedback_targets() {
    for en in [true, false] {
        let mail = destination("mail", en).unwrap();
        assert!(mail.starts_with("mailto:minghaohe508@gmail.com?subject=Recorduo%20"));
        assert_eq!(mail.matches('?').count(), 1);
        assert!(!mail.contains('&'));
        assert!(mail.contains(env!("CARGO_PKG_VERSION")));
        assert_eq!(mail.ends_with("Feedback"), en);
    }
    for id in ["x", "douyin", "https://invalid.invalid"] {
        assert!(destination(id, true).is_err());
    }
}
