//! Small jobs handed to Windows: show a file, open a page in the browser, start with Windows,
//! one running copy only.
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenMutexW};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::wide;

fn execute(file: &str, args: &str) {
    let (op, f, a) = (wide("open"), wide(file), wide(args));
    unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), f.as_ptr(), a.as_ptr(), null(), SW_SHOWNORMAL);
    }
}

/// Opens the folder with the file selected.
pub fn show_file(path: &str) {
    // A path cannot contain quotes, so it cannot break out of them.
    if !path.is_empty() && !path.contains('"') {
        execute("explorer.exe", &format!("/select,\"{path}\""));
    }
}

/// Opens a page in the person's own browser. Only for the fixed links of this app.
pub fn open_page(url: &'static str) {
    execute(url, "");
}

pub fn open_task_manager() {
    execute("taskmgr.exe", "");
}

/// Opens the process manager. Task Manager cannot be told which process to show, and it runs
/// with higher rights than Usual, so the window copies the process id for the person instead.
pub fn open_process(pid: u32) {
    if let Some(dir) = crate::test_dir() {
        let _ = std::fs::write(dir.join("opened-process"), pid.to_string());
        return;
    }
    open_task_manager();
}

pub fn open_startup_settings() {
    if let Some(dir) = crate::test_dir() {
        let _ = std::fs::write(dir.join("opened-startup-settings"), "");
        return;
    }
    execute("ms-settings:startupapps", "");
}

pub fn notify(title: &str, body: &str, key: &str) {
    crate::tray::notify_balloon(title, body, key);
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE: &str = "APM Labs Usual";

pub fn starts_with_os() -> bool {
    starts_with_windows()
}

pub fn set_starts_with_os(on: bool) -> Result<(), String> {
    set_starts_with_windows(on)
}

/// If startup is already enabled, refreshes the saved path when the user upgrades in a new folder.
pub fn sync_startup_path() {
    if crate::test_dir().is_some() || !starts_with_windows() {
        return;
    }
    let Ok(exe) = std::env::current_exe().map(|e| e.with_file_name("usual.exe")) else { return };
    let want = format!("\"{}\" --background", exe.display());
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN).as_ptr(),
            wide(VALUE).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr() as *mut _,
            &mut size,
        ) == 0
    };
    if ok {
        let cur = unsafe { super::from_wide_ptr(buf.as_ptr()) };
        if !cur.eq_ignore_ascii_case(&want) {
            let _ = set_starts_with_windows(true);
        }
    }
}

pub fn starts_with_windows() -> bool {
    if let Some(dir) = crate::test_dir() {
        return dir.join("startup-on").exists();
    }
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(VALUE).as_ptr(), RRF_RT_REG_SZ,
            null_mut(), null_mut(), null_mut()) == 0
    }
}

pub fn set_starts_with_windows(on: bool) -> Result<(), String> {
    if let Some(dir) = crate::test_dir() {
        let f = dir.join("startup-on");
        let r = if on { std::fs::write(f, "") } else { std::fs::remove_file(f).or(Ok(())) };
        return r.map_err(|e| e.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("usual.exe");
    let cmd = wide(&format!("\"{}\" --background", exe.display()));
    unsafe {
        let mut key = null_mut();
        let st = RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), 0, KEY_SET_VALUE, &mut key);
        if st != 0 {
            return Err(format!("Windows refused the change (code {st})"));
        }
        let name = wide(VALUE);
        let st = if on {
            RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, cmd.as_ptr() as *const u8, (cmd.len() * 2) as u32)
        } else {
            match RegDeleteValueW(key, name.as_ptr()) {
                2 => 0, // was not there
                c => c,
            }
        };
        RegCloseKey(key);
        if st == 0 { Ok(()) } else { Err(format!("Windows refused the change (code {st})")) }
    }
}

pub struct OnlyOne(HANDLE);

impl Drop for OnlyOne {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// A test folder gets its own name, so tests never meet the person's running copy.
fn mutex_name(role: &str) -> Vec<u16> {
    let tail = crate::test_dir()
        .map(|d| d.to_string_lossy().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>())
        .unwrap_or_default();
    let tail = &tail[tail.len().saturating_sub(120)..];
    wide(&format!("Local\\apmlabs-usual-{role}-{tail}"))
}

/// `None` when another copy with this role already runs.
pub fn only_one(role: &str) -> Option<OnlyOne> {
    unsafe {
        let h = CreateMutexW(null(), 0, mutex_name(role).as_ptr());
        if h.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return None;
        }
        Some(OnlyOne(h))
    }
}

pub fn is_running(role: &str) -> bool {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        let h = OpenMutexW(SYNCHRONIZE, 0, mutex_name(role).as_ptr());
        let yes = !h.is_null();
        if yes {
            CloseHandle(h);
        }
        yes
    }
}

/// Width and height of what `icon` gives.
pub const ICON: usize = 48;

/// The icon inside a program file, as rows of red, green, blue, alpha.
pub fn icon(path: &str) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, PrivateExtractIconsW, ICONINFO};
    let side = ICON as i32;
    unsafe {
        let mut h = std::ptr::null_mut();
        let n = PrivateExtractIconsW(super::wide(path).as_ptr(), 0, side, side, &mut h, std::ptr::null_mut(), 1, 0);
        if n == 0 || n == u32::MAX || h.is_null() {
            return None;
        }
        let mut info: ICONINFO = std::mem::zeroed();
        let got = GetIconInfo(h, &mut info) != 0;
        let dc = GetDC(std::ptr::null_mut());
        let read = |bitmap: HBITMAP| {
            let mut px = vec![0u8; ICON * ICON * 4];
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32,
                ..std::mem::zeroed()
            };
            let rows = GetDIBits(dc, bitmap, 0, side as u32, px.as_mut_ptr() as *mut _, &mut bi, DIB_RGB_COLORS);
            (rows == side).then_some(px)
        };
        let color = if got && !info.hbmColor.is_null() { read(info.hbmColor) } else { None };
        let px = color.and_then(|mut px| {
            if px.chunks(4).all(|c| c[3] == 0) {
                // Old icons keep what is see-through in a second picture.
                let mask = read(info.hbmMask)?;
                px.chunks_mut(4).zip(mask.chunks(4)).for_each(|(c, m)| c[3] = if m[0] == 0 { 255 } else { 0 });
            }
            px.chunks_mut(4).for_each(|c| c.swap(0, 2));
            Some(px)
        });
        ReleaseDC(std::ptr::null_mut(), dc);
        if got {
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
        }
        DestroyIcon(h);
        px
    }
}

#[test]
fn reads_the_icon_of_a_program() {
    let win = std::env::var("WINDIR").unwrap();
    let px = icon(&format!("{win}\\explorer.exe")).unwrap();
    assert!(px.len() == ICON * ICON * 4 && px.chunks(4).any(|c| c[3] == 255) && px.chunks(4).any(|c| c[3] == 0));
    assert!(icon("C:\\no\\such.exe").is_none());
}
