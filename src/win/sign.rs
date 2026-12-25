//! Does a program have a verified publisher? Uses only what is already on this PC:
//! no revocation checks and no certificate downloads.
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use serde::{Deserialize, Serialize};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Cryptography::Catalog::{
    CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2,
    CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
    CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext, CATALOG_INFO,
};
use windows_sys::Win32::Security::WinTrust::*;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, OPEN_EXISTING,
};

use super::wide;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sign {
    /// Could not be checked, or not checked yet.
    #[default]
    Unknown,
    Signed,
    Unsigned,
    /// The file was changed after it was signed.
    Broken,
}

const BAD_DIGEST: u32 = 0x8009_6010;
const NOT_SIGNED: [u32; 3] = [0x800B_0100, 0x800B_0003, 0x800B_0001];

fn verify(choice: u32, info: *mut c_void) -> u32 {
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    unsafe {
        let mut d: WINTRUST_DATA = std::mem::zeroed();
        d.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        d.dwUIChoice = WTD_UI_NONE;
        d.fdwRevocationChecks = WTD_REVOKE_NONE;
        d.dwUnionChoice = choice;
        d.Anonymous.pFile = info as *mut WINTRUST_FILE_INFO; // same pointer for every choice
        d.dwStateAction = WTD_STATEACTION_VERIFY;
        d.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE;
        let r = WinVerifyTrust(null_mut(), &mut action, &mut d as *mut _ as *mut c_void);
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(null_mut(), &mut action, &mut d as *mut _ as *mut c_void);
        r as u32
    }
}

/// Most Windows files carry no signature themselves: their hash is in a signed catalog.
/// Older drivers are listed by SHA1 only.
unsafe fn in_catalog(file: HANDLE, path: &[u16], hash_name: &str) -> Option<u32> {
    let mut admin = 0isize;
    let hash_name = wide(hash_name);
    if CryptCATAdminAcquireContext2(&mut admin, null(), hash_name.as_ptr(), null(), 0) == 0 {
        return None;
    }
    let mut hash = [0u8; 64];
    let mut n = hash.len() as u32;
    let mut result = None;
    if CryptCATAdminCalcHashFromFileHandle2(admin, file, &mut n, hash.as_mut_ptr(), 0) != 0 {
        let cat = CryptCATAdminEnumCatalogFromHash(admin, hash.as_ptr(), n, 0, null_mut());
        if cat != 0 {
            let mut ci: CATALOG_INFO = std::mem::zeroed();
            ci.cbStruct = std::mem::size_of::<CATALOG_INFO>() as u32;
            if CryptCATCatalogInfoFromContext(cat, &mut ci, 0) != 0 {
                let tag: String = hash[..n as usize].iter().map(|b| format!("{b:02X}")).collect();
                let tag = wide(&tag);
                let mut wc: WINTRUST_CATALOG_INFO = std::mem::zeroed();
                wc.cbStruct = std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32;
                wc.pcwszCatalogFilePath = ci.wszCatalogFile.as_ptr();
                wc.pcwszMemberTag = tag.as_ptr();
                wc.pcwszMemberFilePath = path.as_ptr();
                wc.hMemberFile = file;
                wc.pbCalculatedFileHash = hash.as_mut_ptr();
                wc.cbCalculatedFileHash = n;
                wc.hCatAdmin = admin;
                result = Some(verify(WTD_CHOICE_CATALOG, &mut wc as *mut _ as *mut c_void));
            }
            CryptCATAdminReleaseCatalogContext(admin, cat, 0);
        }
    }
    CryptCATAdminReleaseContext(admin, 0);
    result
}

/// Store apps are signed as a package, not file by file. Windows only puts packages with a valid
/// signature in this folder, and programs cannot write there.
fn in_store_package(path: &str) -> bool {
    let Ok(base) = std::env::var("ProgramFiles") else { return false };
    let root = format!("{base}\\WindowsApps\\");
    let inside = path.get(..root.len()).is_some_and(|p| p.eq_ignore_ascii_case(&root));
    let package = path.get(root.len()..).and_then(|r| r.split_once('\\')).map(|r| r.0);
    inside && package.is_some_and(|p| std::path::Path::new(&root).join(p).join("AppxSignature.p7x").exists())
}

/// Store apps moved to another drive live in `D:\WindowsApps`. Anyone could make such a folder, so
/// this is not a proof either way: the answer is "can't check".
fn in_store_folder_elsewhere(path: &str) -> bool {
    let p = path.to_lowercase();
    p.get(1..).is_some_and(|r| r.starts_with(":\\windowsapps\\") || r.starts_with(":\\program files\\windowsapps\\"))
}

pub fn check(path: &str) -> Sign {
    let w = wide(path);
    unsafe {
        let file = CreateFileW(
            w.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if file == INVALID_HANDLE_VALUE {
            return Sign::Unknown;
        }
        let mut fi: WINTRUST_FILE_INFO = std::mem::zeroed();
        fi.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        fi.pcwszFilePath = w.as_ptr();
        fi.hFile = file;
        let own = verify(WTD_CHOICE_FILE, &mut fi as *mut _ as *mut c_void);
        let sign = match own {
            0 => Sign::Signed,
            BAD_DIGEST => Sign::Broken,
            c if NOT_SIGNED.contains(&c) => match in_catalog(file, &w, "SHA256").or_else(|| in_catalog(file, &w, "SHA1")) {
                None if in_store_package(path) => Sign::Signed,
                None if in_store_folder_elsewhere(path) => Sign::Unknown,
                None => Sign::Unsigned,
                Some(0) => Sign::Signed,
                Some(_) => Sign::Unknown,
            },
            _ => Sign::Unknown,
        };
        CloseHandle(file);
        sign
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_folders() {
        assert!(in_store_folder_elsewhere("D:\\WindowsApps\\Game_1.0\\game.exe"));
        assert!(!in_store_folder_elsewhere("C:\\Users\\a\\WindowsApps\\game.exe"));
        assert!(!in_store_package("D:\\WindowsApps\\Game_1.0\\game.exe"));
        assert!(!in_store_package("C:\\Program Files\\WindowsApps\\no-such-package\\game.exe"));
    }

    #[test]
    fn tells_signed_unsigned_and_changed_files_apart() {
        let win = std::env::var("WINDIR").unwrap();
        assert_eq!(check(&format!("{win}\\explorer.exe")), Sign::Signed);
        assert_eq!(check(&format!("{win}\\System32\\svchost.exe")), Sign::Signed);
        assert_eq!(check(&format!("{win}\\System32\\notepad.exe")), Sign::Signed);
        assert_eq!(check(&std::env::current_exe().unwrap().to_string_lossy()), Sign::Unsigned);
        assert_eq!(check("C:\\no\\such\\file.exe"), Sign::Unknown);

        // Change one byte in the middle of a signed copy.
        let dir = std::env::temp_dir().join(format!("usual-sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("changed.exe");
        let mut bytes = std::fs::read(format!("{win}\\explorer.exe")).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xff;
        std::fs::write(&copy, bytes).unwrap();
        assert_eq!(check(&copy.to_string_lossy()), Sign::Broken);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
