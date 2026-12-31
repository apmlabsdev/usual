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
    let lower = s.to_lowercase();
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
        let s = rest.find("<string>")? + "<string>".len();
        let e = rest[s..].find("</string>")? + s;
        let v = rest[s..e].trim();
        (!v.is_empty()).then(|| v.to_string())
    };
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

pub fn desktop_entries(dir: &Path, scope: &str) -> Vec<StartupEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("desktop"))
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let file = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            parse_desktop(&text, file, scope)
        })
        .collect()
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
}
