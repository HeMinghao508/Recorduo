//! The process window station owns the clipboard. A private desktop alone
//! would still share the user's clipboard. Never reattach this child.
use std::{
    os::windows::process::CommandExt,
    process::Command,
    ptr::{null, null_mut},
    sync::Arc,
    thread,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, LocalFree},
    Security::{SECURITY_ATTRIBUTES, Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}},
    System::{
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        StationsAndDesktops::*,
        Threading::GetCurrentThreadId,
    },
    UI::WindowsAndMessaging::*,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn GetClipboardOwner() -> HWND;
    fn GetClipboardData(format: u32) -> HANDLE;
    fn OpenClipboard(owner: isize) -> i32;
    fn CloseClipboard() -> i32;
}

pub(crate) fn private_station(check: impl FnOnce(&Station) + Send + 'static) {
    const CHILD: &str = "MIO_PRIVATE_STATION_CHILD";
    let thread = thread::current();
    let test = thread.name().unwrap();
    let args = ["--exact", test, "--ignored", "--test-threads=1", "--nocapture"];
    if std::env::var_os(CHILD).is_none() {
        let result = Command::new(std::env::current_exe().unwrap())
            .args(args)
            .env(CHILD, "1")
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&result.stdout);
        eprint!("{}", String::from_utf8_lossy(&result.stderr));
        assert!(result.status.success() && out.contains("1 passed"), "{out}");
        return;
    }
    assert!(std::env::args().skip(1).eq(args));
    thread::spawn(|| {
        thread::sleep(std::time::Duration::from_secs(35));
        std::process::exit(124);
    });
    // Even on panic process termination releases the two attached handles.
    // No other test or UI is allowed in this process.
    thread::spawn(move || {
        let station = Station::create();
        station.verify();
        check(&station);
    }).join().unwrap();
}

pub(crate) struct Station {
    name: String,
    desk: String,
    thread: u32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn query<T>(object: HANDLE, kind: USER_OBJECT_INFORMATION_INDEX, result: &mut T) {
    assert!(!object.is_null());
    let ok = unsafe {
        GetUserObjectInformationW(
            object, kind, std::ptr::from_mut(result).cast(), size_of::<T>() as u32, null_mut(),
        )
    };
    assert_ne!(ok, 0, "GetUserObjectInformationW({kind}): {}", std::io::Error::last_os_error());
}

fn name_of(object: HANDLE) -> String {
    let mut text = [0u16; 256];
    query(object, UOI_NAME, &mut text);
    String::from_utf16(&text[..text.iter().position(|&v| v == 0).unwrap()]).unwrap()
}

impl Station {
    fn create() -> Self {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let id = u128::from_le_bytes(nonce);
        let desk = format!("MioClipDesktop{id:032x}");
        let access = WINSTA_ACCESSCLIPBOARD | WINSTA_CREATEDESKTOP | WINSTA_READATTRIBUTES
            | WINSTA_ACCESSGLOBALATOMS | WINSTA_ENUMDESKTOPS;
        let rights = DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU | DESKTOP_READOBJECTS
            | DESKTOP_WRITEOBJECTS | DESKTOP_ENUMERATE;
        unsafe {
            let original = GetProcessWindowStation();
            // Require a fresh, randomly named station. Fail without touching
            // clipboard or hotkeys if the token cannot create this object.
            let station_name = format!("MioClipStation{id:032x}");
            // Give access only to the new object's owner, never inherit handles.
            let mut descriptor = null_mut();
            assert_ne!(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide("D:P(A;;GA;;;OW)").as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut(),
            ), 0);
            let attrs = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let station = CreateWindowStationW(wide(&station_name).as_ptr(), CWF_CREATE_ONLY, access as u32, &attrs);
            let err = std::io::Error::last_os_error();
            LocalFree(descriptor);
            assert!(!station.is_null(), "CreateWindowStationW: {err}");
            assert_ne!(station, original);
            let name = name_of(station);
            assert!(name.eq_ignore_ascii_case(&station_name));
            assert!(!name_of(original).eq_ignore_ascii_case(&name));
            let mut flags = USEROBJECTFLAGS::default();
            query(station, UOI_FLAGS, &mut flags);
            assert_eq!(flags.dwFlags & WSF_VISIBLE as u32, 0);
            assert_ne!(SetProcessWindowStation(station), 0, "SetProcessWindowStation: {}", std::io::Error::last_os_error());
            Self::check_station(&name);
            let desktop = CreateDesktopW(wide(&desk).as_ptr(), null(), null(), 0, rights, null());
            assert!(!desktop.is_null(), "CreateDesktopW: {}", std::io::Error::last_os_error());
            assert_ne!(SetThreadDesktop(desktop), 0, "SetThreadDesktop: {}", std::io::Error::last_os_error());
            Self { name, desk, thread: GetCurrentThreadId() }
        }
    }

    fn check_station(expected: &str) {
        let current = unsafe { GetProcessWindowStation() };
        assert!(name_of(current).eq_ignore_ascii_case(expected));
        let mut flags = USEROBJECTFLAGS::default();
        query(current, UOI_FLAGS, &mut flags);
        assert_eq!(flags.dwFlags & WSF_VISIBLE as u32, 0);
    }

    pub(crate) fn verify(&self) {
        Self::check_station(&self.name);
        assert_eq!(unsafe { GetCurrentThreadId() }, self.thread);
        let desktop = unsafe { GetThreadDesktop(self.thread) };
        assert!(name_of(desktop).eq_ignore_ascii_case(&self.desk));
        let mut input = 1i32;
        query(desktop, UOI_IO, &mut input);
        assert_eq!(input, 0);
    }

    pub(crate) fn copy_and_paste(&self, owner: HWND, edit: HWND, id: &str, expected: &str) {
        self.verify();
        unsafe {
            for hwnd in [owner, edit] {
                let mut pid = 0;
                assert_eq!(GetWindowThreadProcessId(hwnd, &mut pid), self.thread);
                assert_eq!(pid, std::process::id());
            }
            assert_eq!(GetParent(edit), owner);
        }
        // Only this writer uses the live path. The UI fixture stays in smoke mode.
        let writer = Arc::new(crate::Host {
            window: (owner as isize).into(),
            ..Default::default()
        });
        self.verify();
        assert_eq!(super::copy_contact(id, &writer), Some(expected));
        self.verify();
        let expected = wide(expected);
        unsafe {
            assert_eq!(GetClipboardOwner(), owner);
            assert_ne!(OpenClipboard(owner as isize), 0);
            let data = GetClipboardData(13);
            assert!(!data.is_null());
            assert!(GlobalSize(data) >= expected.len() * size_of::<u16>());
            let text = GlobalLock(data).cast::<u16>();
            assert!(!text.is_null());
            let equal = std::slice::from_raw_parts(text, expected.len()) == expected.as_slice();
            GlobalUnlock(data);
            assert_ne!(CloseClipboard(), 0);
            assert!(equal, "CF_UNICODETEXT mismatch for {id}");
            self.verify();
            assert_eq!(GetClipboardOwner(), owner);
            SendMessageW(edit, WM_PASTE, 0, 0);
        }
    }
}
