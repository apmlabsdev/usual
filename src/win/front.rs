//! The window in front: only which process owns it, never its title.
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

pub fn pid() -> Option<u32> {
    let mut pid = 0u32;
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return None;
        }
        GetWindowThreadProcessId(h, &mut pid);
    }
    (pid != 0).then_some(pid)
}
