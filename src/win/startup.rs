//! What Windows starts with the computer, read-only.
use std::collections::HashSet;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_EXPAND_SZ, REG_SZ,
};

use crate::os::StartupEntry;
use crate::win::wide;

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn list() -> Vec<StartupEntry> {
    if let Some(dir) = crate::test_dir() {
        return crate::os::test_startup(&dir);
    }
    let mut out = Vec::new();
    for (root, scope) in [(HKEY_CURRENT_USER, "you"), (HKEY_LOCAL_MACHINE, "all users")] {
        for flag in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            read_run(root, RUN, scope, KEY_READ | flag, &mut out);
        }
    }
    startup_folders(&mut out);
    let mut seen = HashSet::new();
    out.retain(|e| seen.insert((e.name.to_lowercase(), e.path.to_lowercase())));
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn read_run(root: HKEY, sub: &str, scope: &str, access: u32, out: &mut Vec<StartupEntry>) {
    unsafe {
        let mut key: HKEY = null_mut();
        let mut opened = RegOpenKeyExW(root, wide(sub).as_ptr(), 0, access, &mut key);
        if opened != ERROR_SUCCESS && access != KEY_READ {
            // A 32-bit view flag can be refused; the default view still has entries.
            opened = RegOpenKeyExW(root, wide(sub).as_ptr(), 0, KEY_READ, &mut key);
        }
        if opened != ERROR_SUCCESS {
            return;
        }
        for i in 0u32.. {
            let mut name = vec![0u16; 1024];
            let mut data = vec![0u8; 65536];
            let mut ty = 0u32;
            let mut name_len = name.len() as u32;
            let mut data_len = data.len() as u32;
            let mut st = RegEnumValueW(
                key,
                i,
                name.as_mut_ptr(),
                &mut name_len,
                null(),
                &mut ty,
                data.as_mut_ptr(),
                &mut data_len,
            );
            if st == ERROR_MORE_DATA {
                if (name_len as usize) > name.len() && (name_len as usize) <= 4096 {
                    name.resize(name_len as usize + 1, 0);
                }
                if (data_len as usize) > data.len() && (data_len as usize) <= 1_048_576 {
                    data.resize(data_len as usize, 0);
                }
                name_len = name.len() as u32;
                data_len = data.len() as u32;
                st = RegEnumValueW(
                    key,
                    i,
                    name.as_mut_ptr(),
                    &mut name_len,
                    null(),
                    &mut ty,
                    data.as_mut_ptr(),
                    &mut data_len,
                );
            }
            if st == ERROR_NO_MORE_ITEMS {
                break;
            }
            if st != ERROR_SUCCESS || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
                continue;
            }
            let name = String::from_utf16_lossy(&name[..name_len as usize]);
            let bytes = &data[..(data_len as usize).min(data.len())];
            let words: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&c| c != 0)
                .collect();
            let cmd = String::from_utf16_lossy(&words);
            if !name.is_empty() {
                out.push(StartupEntry { name, path: crate::startup::parse_windows_command(&cmd), scope: scope.into() });
            }
        }
        RegCloseKey(key);
    }
}

fn startup_folders(out: &mut Vec<StartupEntry>) {
    for (var, scope) in [("APPDATA", "you"), ("PROGRAMDATA", "all users")] {
        let Some(base) = std::env::var_os(var) else { continue };
        let dir = std::path::PathBuf::from(base).join("Microsoft/Windows/Start Menu/Programs/Startup");
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let Some(name) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            if name.eq_ignore_ascii_case("desktop") {
                continue;
            }
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            let path = if ["exe", "bat", "cmd", "com"].contains(&ext.as_str()) {
                p.to_string_lossy().into_owned()
            } else {
                String::new()
            };
            out.push(StartupEntry { name: name.to_string(), path, scope: scope.into() });
        }
    }
}
