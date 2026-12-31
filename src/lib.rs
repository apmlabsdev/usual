//! Usual: which apps use more of this computer than they usually do.
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
compile_error!("Usual runs on Windows, macOS, and Linux.");

pub mod advice;
pub mod apps;
pub mod catalog;
pub mod gui;
pub mod history;
pub mod icon;
pub mod os;
pub mod recorder;
pub mod report;
pub mod startup;
pub mod tray;
pub mod usual;
#[cfg(windows)]
pub mod win;

use std::path::PathBuf;

/// Unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Set only by tests: all data and the startup switch stay in this folder.
pub fn test_dir() -> Option<PathBuf> {
    std::env::var_os("USUAL_DATA_DIR").filter(|s| !s.is_empty()).map(PathBuf::from)
}

pub fn data_dir() -> PathBuf {
    test_dir().unwrap_or_else(|| {
        #[cfg(windows)]
        {
            let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
            base.join("APM Labs").join("Usual")
        }
        #[cfg(target_os = "macos")]
        {
            let base = std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join("Library").join("Application Support"))
                .unwrap_or_else(std::env::temp_dir);
            base.join("APM Labs").join("Usual")
        }
        #[cfg(target_os = "linux")]
        {
            let base = std::env::var_os("XDG_DATA_HOME")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
                .unwrap_or_else(std::env::temp_dir);
            base.join("usual")
        }
    })
}
