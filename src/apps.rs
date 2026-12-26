//! From processes to apps: which processes are shown as one line.

/// Programs that belong to Windows and always run from its folder.
const WINDOWS_ONLY: &[&str] = &[
    "svchost.exe", "lsass.exe", "csrss.exe", "winlogon.exe", "services.exe", "smss.exe",
    "wininit.exe", "explorer.exe", "dwm.exe", "conhost.exe", "taskhostw.exe", "spoolsv.exe",
    "runtimebroker.exe", "sihost.exe", "fontdrvhost.exe", "ctfmon.exe", "rundll32.exe",
    "dllhost.exe", "searchindexer.exe", "lsaiso.exe", "taskmgr.exe", "wudfhost.exe",
];

pub fn in_windows_folder(path: &str) -> bool {
    let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    let p = path.to_lowercase();
    p.starts_with(&format!("{win}\\")) && !p.starts_with(&format!("{win}\\temp\\"))
}

/// Core OS folders whose daemons naturally run all day in the background.
pub fn in_system_folder(path: &str) -> bool {
    if path.is_empty() {
        return true;
    }
    if in_windows_folder(path) {
        return true;
    }
    let p = path.to_lowercase();
    [
        "/system/",
        "/usr/libexec/",
        "/usr/sbin/",
        "/sbin/",
        "/lib/systemd/",
        "/usr/lib/systemd/",
    ]
    .iter()
    .any(|d| p.starts_with(d))
}

/// A Windows name on a file that sits somewhere else.
pub fn borrows_windows_name(name: &str, path: &str) -> bool {
    !path.is_empty()
        && WINDOWS_ONLY.contains(&name.to_lowercase().as_str())
        && !in_windows_folder(path)
}

pub fn runs_from_temp_or_downloads(path: &str) -> bool {
    let p = path.to_lowercase();
    [
        "\\appdata\\local\\temp\\",
        "\\windows\\temp\\",
        "\\downloads\\",
        "/tmp/",
        "/var/tmp/",
        "/dev/shm/",
        "/private/var/folders/",
        "/downloads/",
    ]
    .iter()
    .any(|d| p.contains(d))
}

/// Outermost macOS `.app` bundle name, so `Google Chrome Helper (Renderer)` groups under `Google Chrome`.
pub fn mac_bundle_name(path: &str) -> Option<&str> {
    for part in path.split('/') {
        if let Some(name) = part.strip_suffix(".app") {
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

/// The name an app's history is kept under. The folder is left out on purpose: many apps move to
/// a new folder with every update and must keep their history.
pub fn key(name: &str, path: &str, services: &[String]) -> String {
    let n = name.to_lowercase();
    if borrows_windows_name(name, path) {
        return format!("{n}|{}", path.to_lowercase());
    }
    if n == "svchost.exe" && !services.is_empty() {
        return format!("service:{}", services.join("+"));
    }
    if let Some(bundle) = mac_bundle_name(path) {
        return bundle.to_lowercase();
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versioned_folder_keeps_key() {
        assert_eq!(key("Discord.exe", "C:\\u\\app-1.0.1\\Discord.exe", &[]), key("Discord.exe", "C:\\u\\app-1.0.2\\Discord.exe", &[]));
    }

    #[test]
    fn a_borrowed_windows_name_is_its_own_app() {
        let real = key("svchost.exe", "C:\\Windows\\System32\\svchost.exe", &["Dnscache".into()]);
        assert_eq!(real, "service:Dnscache");
        assert!(borrows_windows_name("SvcHost.exe", "C:\\Users\\a\\svchost.exe"));
        assert!(borrows_windows_name("svchost.exe", "C:\\Windows\\Temp\\svchost.exe"));
        assert!(!borrows_windows_name("explorer.exe", "C:\\WINDOWS\\explorer.exe"));
        // Windows did not say where it is: not a reason to point at it.
        assert!(!borrows_windows_name("csrss.exe", ""));
        assert_ne!(key("svchost.exe", "C:\\Users\\a\\svchost.exe", &[]), "svchost.exe");
    }

    #[test]
    fn groups_macos_app_bundle_helpers_under_outer_app() {
        let main = key("Google Chrome", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", &[]);
        let helper = key(
            "Google Chrome Helper (Renderer)",
            "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)",
            &[],
        );
        assert_eq!(main, "google chrome");
        assert_eq!(main, helper);
    }

    #[test]
    fn detects_temp_and_downloads_on_all_platforms() {
        assert!(runs_from_temp_or_downloads("C:\\Users\\a\\Downloads\\tool.exe"));
        assert!(runs_from_temp_or_downloads("/home/alice/Downloads/tool"));
        assert!(runs_from_temp_or_downloads("/tmp/dropper"));
        assert!(runs_from_temp_or_downloads("/private/var/folders/ab/cd/T/foo"));
        assert!(!runs_from_temp_or_downloads("/usr/bin/firefox"));
    }
}
