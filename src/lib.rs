//! Usual: which apps use more of this PC than they usually do.
#[cfg(not(windows))]
compile_error!("Usual runs on Windows only.");

pub mod advice;
pub mod apps;
pub mod catalog;
pub mod gui;
pub mod history;
pub mod icon;
pub mod recorder;
pub mod report;
pub mod tray;
pub mod usual;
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
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        base.join("APM Labs").join("Usual")
    })
}
