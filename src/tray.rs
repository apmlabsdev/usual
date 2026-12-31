//! The small background process: measures every 5 seconds and (on Windows) shows a tray icon.
use std::collections::HashMap;
use std::path::Path;

use crate::history::Settings;
use crate::report::Report;

/// Sends at most one notification per app every 4 hours when notifications are enabled.
const NOTIFY_COOLDOWN: i64 = 4 * 3600;

pub(crate) fn maybe_notify(dir: &Path, rep: &Report, now: i64, last: &mut HashMap<String, i64>) {
    let settings = Settings::load(dir);
    if !settings.notify {
        return;
    }
    if let Some(u) = rep.unusual.first() {
        let prev = last.get(&u.key).copied().unwrap_or(0);
        if now - prev >= NOTIFY_COOLDOWN {
            last.insert(u.key.clone(), now);
            let body = if u.usually.is_empty() {
                format!("{}: {}", u.name, u.value)
            } else {
                format!("{}: {} ({})", u.name, u.value, u.usually)
            };
            crate::os::shell::notify(&rep.headline, &body, &u.key);
        }
    }
    last.retain(|_, t| now - *t < NOTIFY_COOLDOWN * 2);
}

#[cfg(windows)]
mod platform {
    use std::collections::HashMap;
    use std::mem::{size_of, zeroed};
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
    use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    use crate::recorder::{Recorder, EVERY};
    use crate::usual::Range;
    use crate::win::wide;

    const WM_ICON: u32 = WM_APP + 1;
    /// Sent by the recorder: wparam = things worth a look, lparam = apps above usual.
    const WM_STATE: u32 = WM_APP + 2;
    const OPEN: usize = 1;
    const QUIT: usize = 2;

    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static STOP: OnceLock<Mutex<Option<Sender<()>>>> = OnceLock::new();
    static SHOWN: Mutex<(usize, usize)> = Mutex::new((0, 0));
    static LAST_NOTIFY: Mutex<Option<String>> = Mutex::new(None);

    #[derive(Debug, PartialEq)]
    enum Balloon {
        Click(Option<String>),
        Clear,
        None,
    }

    /// What a tray callback does to the remembered notification app. A click takes it once; a
    /// hidden or timed-out balloon forgets it, so an old notice cannot open the wrong app later.
    fn balloon_event(event: u32, last: &mut Option<String>) -> Balloon {
        match event {
            NIN_BALLOONUSERCLICK => Balloon::Click(last.take()),
            NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => {
                *last = None;
                Balloon::Clear
            }
            _ => Balloon::None,
        }
    }

    unsafe fn make_icon(dot: bool) -> HICON {
        let n = GetSystemMetrics(SM_CXSMICON).clamp(16, 64);
        let px = crate::icon::rgba(n as u32, dot);
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = n;
        bi.bmiHeader.biHeight = -n;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        let mut bits = null_mut();
        let color = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return null_mut();
        }
        let out = std::slice::from_raw_parts_mut(bits as *mut u8, px.len());
        for (o, p) in out.chunks_exact_mut(4).zip(px.chunks_exact(4)) {
            o.copy_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        let mask = CreateBitmap(n, n, 1, 1, null());
        let icon = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
        DeleteObject(color as _);
        DeleteObject(mask as _);
        icon
    }

    fn tip(look: usize, busy: usize) -> String {
        match (look, busy) {
            (0, 0) => "Usual: nothing unusual".into(),
            (0, b) => format!("Usual: {b} above usual"),
            (l, 0) => format!("Usual: {l} worth a look"),
            (l, b) => format!("Usual: {b} above usual, {l} worth a look"),
        }
    }

    pub fn notify_balloon(title: &str, body: &str, key: &str) {
        let h = WINDOW.load(Ordering::Relaxed);
        if h == 0 {
            return;
        }
        *LAST_NOTIFY.lock().unwrap() = Some(key.to_string());
        unsafe {
            let mut d: NOTIFYICONDATAW = zeroed();
            d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            d.hWnd = h as HWND;
            d.uID = 1;
            d.uFlags = NIF_INFO;
            d.dwInfoFlags = NIIF_INFO;
            let wt = wide(title);
            let nt = wt.len().min(d.szInfoTitle.len() - 1);
            d.szInfoTitle[..nt].copy_from_slice(&wt[..nt]);
            let wb = wide(body);
            let nb = wb.len().min(d.szInfo.len() - 1);
            d.szInfo[..nb].copy_from_slice(&wb[..nb]);
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    unsafe fn show_icon(hwnd: HWND, how: u32) {
        let (look, busy) = *SHOWN.lock().unwrap();
        let mut d: NOTIFYICONDATAW = zeroed();
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = hwnd;
        d.uID = 1;
        d.uCallbackMessage = WM_ICON;
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        let icon = if how == NIM_DELETE { null_mut() } else { make_icon(look > 0) };
        d.hIcon = icon;
        let text = wide(&tip(look, busy));
        let n = text.len().min(d.szTip.len() - 1);
        d.szTip[..n].copy_from_slice(&text[..n]);
        Shell_NotifyIconW(how, &d);
        if !icon.is_null() {
            DestroyIcon(icon); // Windows keeps its own copy
        }
    }

    pub fn open_window() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg("--window").spawn();
        }
    }

    unsafe fn menu(hwnd: HWND) {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, OPEN, wide("Open Usual").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, QUIT, wide("Quit (stops measuring)").as_ptr());
        SetMenuDefaultItem(m, OPEN as u32, 0);
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd); // so the menu closes when the person clicks elsewhere
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(m);
        match c as usize {
            OPEN => open_window(),
            QUIT => {
                DestroyWindow(hwnd);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            WM_ICON => {
                let event = l as u32;
                match event {
                    WM_LBUTTONUP => open_window(),
                    NIN_BALLOONUSERCLICK | NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => {
                        if let Balloon::Click(key) = balloon_event(event, &mut LAST_NOTIFY.lock().unwrap()) {
                            if let Some(key) = key {
                                let _ = crate::recorder::request_open_app(&crate::data_dir(), &key);
                            }
                            open_window();
                        }
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
                    _ => {}
                }
                0
            }
            WM_STATE => {
                let new = (w, l as usize);
                let changed = {
                    let mut s = SHOWN.lock().unwrap();
                    std::mem::replace(&mut *s, new) != new
                };
                if changed {
                    show_icon(hwnd, NIM_MODIFY);
                }
                0
            }
            WM_ENDSESSION if w != 0 => {
                stop_recorder(); // Windows is shutting down: save now
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                show_icon(hwnd, NIM_DELETE);
                PostQuitMessage(0);
                0
            }
            m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                show_icon(hwnd, NIM_ADD); // Explorer restarted
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }

    static RECORDER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

    fn stop_recorder() {
        if let Some(s) = STOP.get() {
            s.lock().unwrap().take(); // hanging up tells the recorder to save and end
        }
        if let Some(h) = RECORDER.lock().unwrap().take() {
            let _ = h.join();
        }
    }

    fn post(msg: u32, w: usize, l: usize) {
        let h = WINDOW.load(Ordering::Relaxed);
        if h != 0 {
            unsafe { PostMessageW(h as HWND, msg, w, l as LPARAM) };
        }
    }

    /// Runs until the person quits. Returns at once when another copy already records.
    pub fn run(dir: PathBuf) {
        let Some(_only) = crate::os::shell::only_one("recorder") else { return };
        let (stop, stopped) = channel::<()>();
        let _ = STOP.set(Mutex::new(Some(stop)));

        let handle = std::thread::spawn(move || {
            let mut r = Recorder::new(dir.clone());
            let mut notified: HashMap<String, i64> = HashMap::new();
            loop {
                // A failed sample is skipped; the next one tries again.
                if r.sample().unwrap_or(false) {
                    let t = crate::now();
                    let rep = crate::report::report(&r.store, &r.now, Range::Now, None, t);
                    post(WM_STATE, rep.look.len(), rep.unusual.len());
                    super::maybe_notify(&dir, &rep, t, &mut notified);
                }
                let next = std::time::Instant::now() + EVERY;
                loop {
                    if !r.requests() {
                        r.save();
                        post(WM_CLOSE, 0, 0);
                        return;
                    }
                    let left = next.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    match stopped.recv_timeout(left.min(std::time::Duration::from_secs(1))) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => {
                            r.save();
                            return;
                        }
                    }
                }
            }
        });
        *RECORDER.lock().unwrap() = Some(handle);

        unsafe {
            let class = wide("ApmLabsUsualTray");
            let inst = GetModuleHandleW(null());
            let mut wc: WNDCLASSW = zeroed();
            wc.lpfnWndProc = Some(on_message);
            wc.hInstance = inst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
            // A hidden top-level window: message-only windows do not hear about Explorer restarting.
            let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), inst, null());
            if hwnd.is_null() {
                stop_recorder();
                return;
            }
            WINDOW.store(hwnd as isize, Ordering::Relaxed);
            show_icon(hwnd, NIM_ADD);
            let mut m: MSG = zeroed();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            WINDOW.store(0, Ordering::Relaxed);
        }
        stop_recorder();
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_balloon_click_takes_its_key_once_and_hide_clears_it() {
            let mut last = Some("chrome.exe".to_string());
            assert_eq!(balloon_event(NIN_BALLOONHIDE, &mut last), Balloon::Clear);
            assert_eq!(last, None);
            last = Some("chrome.exe".to_string());
            assert_eq!(balloon_event(NIN_BALLOONUSERCLICK, &mut last), Balloon::Click(Some("chrome.exe".into())));
            assert_eq!(last, None);
            assert_eq!(balloon_event(NIN_BALLOONUSERCLICK, &mut last), Balloon::Click(None));
            last = Some("onedrive.exe".to_string());
            assert_eq!(balloon_event(NIN_BALLOONTIMEOUT, &mut last), Balloon::Clear);
            assert_eq!(last, None);
            assert_eq!(balloon_event(WM_LBUTTONUP, &mut last), Balloon::None);
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use crate::recorder::{Recorder, EVERY};
    use crate::usual::Range;

    /// Runs quietly in the background until asked to stop or signaled (SIGTERM / SIGINT).
    pub fn run(dir: PathBuf) {
        let Some(_only) = crate::os::shell::only_one("recorder") else { return };
        crate::os::unix::install_stop_handlers();
        let mut r = Recorder::new(dir.clone());
        let mut notified: HashMap<String, i64> = HashMap::new();
        loop {
            if r.sample().unwrap_or(false) {
                let t = crate::now();
                let rep = crate::report::report(&r.store, &r.now, Range::Now, None, t);
                super::maybe_notify(&dir, &rep, t, &mut notified);
            }
            let next = Instant::now() + EVERY;
            loop {
                if !r.requests() || crate::os::unix::stop_signaled() {
                    r.save();
                    return;
                }
                let left = next.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                std::thread::sleep(left.min(Duration::from_secs(1)));
            }
        }
    }
}

pub use platform::run;
#[cfg(windows)]
pub use platform::{notify_balloon, open_window};
