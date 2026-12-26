//! Shared Unix helpers: single-instance flock lock, local timezone offset, and shutdown signals.
use std::fs::{self, File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct OnlyOne(File);

impl Drop for OnlyOne {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn lock_path(role: &str) -> PathBuf {
    let dir = crate::data_dir();
    let _ = fs::create_dir_all(&dir);
    dir.join(format!(".{role}.lock"))
}

/// `None` when another copy with this role already runs.
pub fn only_one(role: &str) -> Option<OnlyOne> {
    let f = OpenOptions::new().create(true).read(true).write(true).open(lock_path(role)).ok()?;
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    (rc == 0).then_some(OnlyOne(f))
}

pub fn is_running(role: &str) -> bool {
    let Ok(f) = OpenOptions::new().read(true).write(true).open(lock_path(role)) else {
        return false;
    };
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        unsafe {
            libc::flock(f.as_raw_fd(), libc::LOCK_UN);
        }
        false
    } else {
        true
    }
}

/// Seconds to add to UTC for local time.
pub fn local_offset() -> i64 {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

static STOP_SIGNALED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_stop(_sig: libc::c_int) {
    STOP_SIGNALED.store(true, Ordering::SeqCst);
}

pub fn install_stop_handlers() {
    STOP_SIGNALED.store(false, Ordering::SeqCst);
    unsafe {
        libc::signal(libc::SIGTERM, handle_stop as libc::sighandler_t);
        libc::signal(libc::SIGINT, handle_stop as libc::sighandler_t);
    }
}

pub fn stop_signaled() -> bool {
    STOP_SIGNALED.load(Ordering::Relaxed)
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|s| !s.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flock_allows_only_one_owner() {
        let dir = crate::history::tests::tmp("unix-lock");
        std::env::set_var("USUAL_DATA_DIR", &dir);
        let a = only_one("test-role").expect("first lock");
        assert!(is_running("test-role"));
        assert!(only_one("test-role").is_none());
        drop(a);
        assert!(!is_running("test-role"));
        std::env::remove_var("USUAL_DATA_DIR");
        let _ = fs::remove_dir_all(dir);
    }
}
