//! Reading what starts with the computer, read-only. Platform code finds the files and
//! registry values; the parsing lives here so every system's formats are tested everywhere.
use std::path::Path;

use crate::os::StartupEntry;

fn expand_env(s: &str, get: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        match get(name) {
            Some(v) if !name.is_empty() => out.push_str(&v),
            _ => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn parse_windows_command_with(cmd: &str, get: impl Fn(&str) -> Option<String>) -> String {
    let s = expand_env(cmd.trim(), get);
    if let Some(rest) = s.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].to_string();
        }
    }
    let lower = s.to_ascii_lowercase();
    if let Some(pos) = lower.find(".exe") {
        return s[..pos + 4].trim().to_string();
    }
    s.split_whitespace().next().unwrap_or("").to_string()
}

/// The executable part of a Windows Run value, without quotes, arguments or `%VAR%`.
pub fn parse_windows_command(cmd: &str) -> String {
    parse_windows_command_with(cmd, |name| std::env::var(name).ok())
}

/// A macOS LaunchAgent plist: Label, plus Program or the first ProgramArguments path.
pub fn parse_plist(text: &str, file: &str, scope: &str) -> Option<StartupEntry> {
    let value = |key: &str| -> Option<String> {
        let pat = format!("<key>{key}</key>");
        let rest = &text[text.find(&pat)? + pat.len()..];
        // Only look before the next key, so an empty key cannot borrow another key's string.
        let segment = match rest.find("<key>") {
            Some(next) => &rest[..next],
            None => rest,
        };
        let s = segment.find("<string>")? + "<string>".len();
        let e = segment[s..].find("</string>")? + s;
        let v = segment[s..e].trim();
        (!v.is_empty()).then(|| v.to_string())
    };
    let flag = |key: &str| -> Option<bool> {
        let pat = format!("<key>{key}</key>");
        let after = text[text.find(&pat)? + pat.len()..].trim_start();
        if after.starts_with("<true/>") {
            Some(true)
        } else if after.starts_with("<false/>") {
            Some(false)
        } else {
            None
        }
    };
    if flag("Disabled") == Some(true) {
        return None;
    }
    if flag("RunAtLoad") == Some(false) && !text.contains("<key>KeepAlive</key>") {
        return None;
    }
    let name = value("Label").unwrap_or_else(|| file.to_string());
    let path = value("Program").or_else(|| value("ProgramArguments")).unwrap_or_default();
    Some(StartupEntry { name, path, scope: scope.into() })
}

fn first_exec_token(exec: &str) -> String {
    let s = exec.trim();
    if let Some(rest) = s.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].to_string();
        }
    }
    let mut parts = s.split_whitespace();
    let mut first = parts.next().unwrap_or("");
    // `env FOO=1 /path/app` starts programs through env.
    if first == "env" {
        for p in parts {
            if !p.contains('=') {
                first = p;
                break;
            }
        }
    }
    first.to_string()
}

/// One freedesktop `.desktop` autostart entry. Hidden or disabled entries are skipped.
pub fn parse_desktop(text: &str, file: &str, scope: &str) -> Option<StartupEntry> {
    let (mut name, mut exec) = (None, None);
    let mut hidden = false;
    for line in text.lines() {
        let line = line.trim();
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        if k == "Name" && name.is_none() && !v.is_empty() {
            name = Some(v.to_string());
        } else if k == "Exec" && exec.is_none() && !v.is_empty() {
            exec = Some(v.to_string());
        } else if (k == "Hidden" && v.eq_ignore_ascii_case("true"))
            || (k == "X-GNOME-Autostart-enabled" && v.eq_ignore_ascii_case("false"))
        {
            hidden = true;
        }
    }
    if hidden {
        return None;
    }
    let name = name.unwrap_or_else(|| file.to_string());
    let path = first_exec_token(&exec?);
    if path.is_empty() {
        return None;
    }
    Some(StartupEntry { name, path, scope: scope.into() })
}

pub fn plist_entries(dir: &Path, scope: &str) -> Vec<StartupEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("plist"))
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let file = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            parse_plist(&text, file, scope)
        })
        .collect()
}

fn desktop_files(dir: &Path) -> Vec<(String, std::path::PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("desktop"))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect();
    v.sort();
    v
}

/// User entries come first; a user file with the same name replaces the system one, even when
/// the user file disables it with `Hidden=true`.
pub fn desktop_entries_merged(user_dir: &Path, system_dir: &Path) -> Vec<StartupEntry> {
    let mut overridden = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (file, path) in desktop_files(user_dir) {
        overridden.insert(file.clone());
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if let Some(e) = parse_desktop(&text, &file, "you") {
            out.push(e);
        }
    }
    for (file, path) in desktop_files(system_dir) {
        if overridden.contains(&file) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if let Some(e) = parse_desktop(&text, &file, "all users") {
            out.push(e);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_run_commands() {
        let none = |_: &str| None;
        assert_eq!(
            parse_windows_command_with("\"C:\\Program Files\\Demo App\\demo.exe\" --minimized", none),
            "C:\\Program Files\\Demo App\\demo.exe"
        );
        assert_eq!(parse_windows_command_with("C:\\Tools\\tool.exe /background", none), "C:\\Tools\\tool.exe");
        assert_eq!(parse_windows_command_with("rundll32.exe foo.dll,Bar", none), "rundll32.exe");
        assert_eq!(
            parse_windows_command_with("\"%WINDIR%\\demo.exe\" -x", |n| (n == "WINDIR").then(|| "C:\\Windows".to_string())),
            "C:\\Windows\\demo.exe"
        );
        assert_eq!(
            parse_windows_command_with("\"%NO_SUCH_VAR_XYZ%\\demo.exe\"", none),
            "%NO_SUCH_VAR_XYZ%\\demo.exe"
        );
        assert_eq!(parse_windows_command_with("C:\\Users\\İ\\app.exe", none), "C:\\Users\\İ\\app.exe");
    }

    #[test]
    fn reads_a_launch_agent_plist() {
        let xml = r#"<?xml version="1.0"?>
<plist version="1.0"><dict>
  <key>Label</key><string>com.example.sync</string>
  <key>ProgramArguments</key><array>
    <string>/Applications/Sync.app/Contents/MacOS/Sync</string>
    <string>--agent</string>
  </array>
  <key>RunAtLoad</key><true/>
</dict></plist>"#;
        assert_eq!(
            parse_plist(xml, "file", "you"),
            Some(StartupEntry {
                name: "com.example.sync".into(),
                path: "/Applications/Sync.app/Contents/MacOS/Sync".into(),
                scope: "you".into(),
            })
        );
        let direct = "<dict><key>Label</key><string>x</string><key>Program</key><string>/opt/direct</string><key>ProgramArguments</key><string>/opt/other</string></dict>";
        assert_eq!(parse_plist(direct, "file", "all users").unwrap().path, "/opt/direct");
        assert_eq!(parse_plist("<dict></dict>", "fallback", "you").unwrap().name, "fallback");
        let empty_program = "<dict><key>Label</key><string>x</string><key>Program</key><key>WorkingDirectory</key><string>/wrong</string></dict>";
        assert_eq!(parse_plist(empty_program, "file", "you").unwrap().path, "");
        assert_eq!(
            parse_plist("<dict><key>Label</key><string>x</string><key>Program</key><string>/opt/a</string><key>RunAtLoad</key><false/></dict>", "f", "you"),
            None
        );
        assert_eq!(
            parse_plist("<dict><key>Label</key><string>x</string><key>Program</key><string>/opt/a</string><key>Disabled</key><true/></dict>", "f", "you"),
            None
        );
    }

    #[test]
    fn reads_freedesktop_autostart_entries() {
        let text = "[Desktop Entry]\nType=Application\nName=Syncthing\nExec=/usr/bin/syncthing --no-browser %U\n";
        assert_eq!(
            parse_desktop(text, "syncthing", "you"),
            Some(StartupEntry { name: "Syncthing".into(), path: "/usr/bin/syncthing".into(), scope: "you".into() })
        );
        assert_eq!(parse_desktop("Name=Hidden\nExec=/bin/true\nHidden=true", "x", "you"), None);
        assert_eq!(parse_desktop("Name=Off\nExec=/bin/true\nX-GNOME-Autostart-enabled=false", "x", "you"), None);
        assert_eq!(
            parse_desktop("Name=Quoted\nExec=\"/opt/My App/app\" --x", "x", "all users").unwrap().path,
            "/opt/My App/app"
        );
        assert_eq!(parse_desktop("Name=Env\nExec=env FOO=1 /opt/tool --x", "x", "you").unwrap().path, "/opt/tool");
        assert_eq!(parse_desktop("Name=No exec", "x", "you"), None);
    }

    #[test]
    fn a_user_autostart_file_hides_the_system_one_with_the_same_name() {
        let base = std::env::temp_dir().join(format!("usual-startup-merge-{}", std::process::id()));
        let (user, system) = (base.join("user"), base.join("system"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        let file = |dir: &Path, name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        file(&user, "foo.desktop", "[Desktop Entry]\nName=User Foo\nExec=/u/foo\n");
        file(&system, "foo.desktop", "[Desktop Entry]\nName=System Foo\nExec=/s/foo\n");
        file(&system, "bar.desktop", "[Desktop Entry]\nName=System Bar\nExec=/s/bar\n");
        file(&user, "off.desktop", "[Desktop Entry]\nName=Off\nExec=/x/off\nHidden=true\n");
        file(&system, "off.desktop", "[Desktop Entry]\nName=System Off\nExec=/s/off\n");
        let v = desktop_entries_merged(&user, &system);
        let seen: Vec<_> = v.iter().map(|e| (e.name.as_str(), e.path.as_str(), e.scope.as_str())).collect();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen.contains(&("User Foo", "/u/foo", "you")), "{seen:?}");
        assert!(seen.contains(&("System Bar", "/s/bar", "all users")), "{seen:?}");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
