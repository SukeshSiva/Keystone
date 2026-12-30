//! Who made a program, from its signature. Windows signs its own files with a name that
//! it doesn't use for anything else, not even for other apps from Microsoft.

use crate::ipc::wide;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Cryptography::Catalog::*;
use windows_sys::Win32::Security::Cryptography::{
    CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE,
};
use windows_sys::Win32::Security::WinTrust::*;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, FILE_SHARE_DELETE,
    FILE_SHARE_READ, OPEN_EXISTING,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Maker {
    pub name: String,
    /// Whether the file is a part of Windows itself.
    pub windows: bool,
}

pub const GONE: &str = "File not found";

type Known = HashMap<PathBuf, (Option<SystemTime>, Maker)>;
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// Checking takes a moment, so what is known about a file stays until it changes.
pub fn maker(path: &Path) -> Maker {
    let changed = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Ok(known) = KNOWN.lock() {
        if let Some((at, m)) = known.as_ref().and_then(|k| k.get(path)) {
            if *at == changed {
                return m.clone();
            }
        }
    }
    let m = look(path);
    if let Ok(mut known) = KNOWN.lock() {
        let known = known.get_or_insert_with(HashMap::new);
        known.insert(path.to_owned(), (changed, m.clone()));
    }
    m
}

fn look(path: &Path) -> Maker {
    let other = |name: &str| Maker {
        name: name.to_owned(),
        windows: false,
    };
    if !path.is_file() {
        return other(GONE);
    }
    match signer(path) {
        Some(n) if is_windows(&n) || (n == "Microsoft Corporation" && in_windows(path)) => Maker {
            name: "Microsoft Windows".into(),
            windows: true,
        },
        // Microsoft tested the driver, but somebody else made it.
        Some(n) if n.contains("Hardware Compatibility") => {
            other(&company(path).unwrap_or_else(|| "Driver maker".into()))
        }
        Some(n) => other(&n),
        None => match company(path) {
            Some(c) => other(&format!("{c} (not signed)")),
            None => other("Not signed"),
        },
    }
}

/// Some parts of Windows, like .NET, have the name of all Microsoft apps. Drivers are in
/// the same folder, but are not a part of it.
fn in_windows(path: &Path) -> bool {
    let root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let path = path.to_string_lossy().to_lowercase();
    path.starts_with(&format!("{}\\", root.to_lowercase())) && !path.contains("\\driverstore\\")
}

fn is_windows(signer: &str) -> bool {
    matches!(signer, "Microsoft Windows" | "Microsoft Windows Publisher")
}

/// The name in a valid signature. It is in the file itself, or in a list from Windows.
fn signer(path: &Path) -> Option<String> {
    let name = wide(&path.to_string_lossy());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let own = WINTRUST_DATA_0 { pFile: &mut file };
    unsafe { verify(WTD_CHOICE_FILE, own).or_else(|| from_catalog(&name)) }
}

unsafe fn verify(choice: u32, what: WINTRUST_DATA_0) -> Option<String> {
    let mut data: WINTRUST_DATA = std::mem::zeroed();
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = choice;
    data.Anonymous = what;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL; // Nothing goes over the network.
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let data_ptr = &mut data as *mut WINTRUST_DATA as *mut _;
    let valid = WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, data_ptr) == 0;
    let name = if valid {
        signer_name(data.hWVTStateData)
    } else {
        None
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    WinVerifyTrust(
        INVALID_HANDLE_VALUE,
        &mut action,
        &mut data as *mut WINTRUST_DATA as *mut _,
    );
    name
}

unsafe fn signer_name(state: HANDLE) -> Option<String> {
    let data = WTHelperProvDataFromStateData(state);
    if data.is_null() {
        return None;
    }
    let signer = WTHelperGetProvSignerFromChain(data, 0, 0, 0);
    if signer.is_null() {
        return None;
    }
    let cert = WTHelperGetProvCertFromChain(signer, 0);
    if cert.is_null() || (*cert).pCert.is_null() {
        return None;
    }
    let mut buf = [0u16; 256];
    let len = CertGetNameStringW(
        (*cert).pCert,
        CERT_NAME_SIMPLE_DISPLAY_TYPE,
        0,
        std::ptr::null(),
        buf.as_mut_ptr(),
        buf.len() as u32,
    );
    (len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
}

/// Most files of Windows have no signature inside. Their hash is in a signed list.
unsafe fn from_catalog(path: &[u16]) -> Option<String> {
    let file = CreateFileW(
        path.as_ptr(),
        0x8000_0000, // GENERIC_READ
        FILE_SHARE_READ | FILE_SHARE_DELETE,
        std::ptr::null(),
        OPEN_EXISTING,
        0,
        std::ptr::null_mut(),
    );
    if file == INVALID_HANDLE_VALUE {
        return None;
    }
    let found = ["SHA256", "SHA1"]
        .iter()
        .find_map(|algorithm| listed(path, file, algorithm));
    CloseHandle(file);
    found
}

unsafe fn listed(path: &[u16], file: HANDLE, algorithm: &str) -> Option<String> {
    let null = std::ptr::null();
    let mut admin = 0isize;
    if CryptCATAdminAcquireContext2(&mut admin, null, wide(algorithm).as_ptr(), null as _, 0) == 0 {
        return None;
    }
    let mut hash = [0u8; 64];
    let mut len = hash.len() as u32;
    let mut name = None;
    if CryptCATAdminCalcHashFromFileHandle2(admin, file, &mut len, hash.as_mut_ptr(), 0) != 0 {
        let first = std::ptr::null_mut();
        let catalog = CryptCATAdminEnumCatalogFromHash(admin, hash.as_ptr(), len, 0, first);
        if catalog != 0 {
            let mut info: CATALOG_INFO = std::mem::zeroed();
            info.cbStruct = std::mem::size_of::<CATALOG_INFO>() as u32;
            if CryptCATCatalogInfoFromContext(catalog, &mut info, 0) != 0 {
                let bytes = &hash[..len as usize];
                let tag: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
                let tag = wide(&tag);
                let catalog_file = info.wszCatalogFile;
                let mut what: WINTRUST_CATALOG_INFO = std::mem::zeroed();
                what.cbStruct = std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32;
                what.pcwszCatalogFilePath = catalog_file.as_ptr();
                what.pcwszMemberTag = tag.as_ptr();
                what.pcwszMemberFilePath = path.as_ptr();
                what.hMemberFile = file;
                what.pbCalculatedFileHash = hash.as_mut_ptr();
                what.cbCalculatedFileHash = len;
                what.hCatAdmin = admin;
                let what = WINTRUST_DATA_0 {
                    pCatalog: &mut what,
                };
                name = verify(WTD_CHOICE_CATALOG, what);
            }
            CryptCATAdminReleaseCatalogContext(admin, catalog, 0);
        }
    }
    CryptCATAdminReleaseContext(admin, 0);
    name
}

/// The company in the file's details.
fn company(path: &Path) -> Option<String> {
    detail(path, "CompanyName")
}

/// One of the file's details. Anyone can write anything there.
pub fn detail(path: &Path, name: &str) -> Option<String> {
    let path = wide(&path.to_string_lossy());
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr() as _) == 0 {
            return None;
        }
        let query = |what: &str| -> Option<(*const u16, u32)> {
            let (mut at, mut len) = (std::ptr::null_mut(), 0);
            let ok = VerQueryValueW(data.as_ptr() as _, wide(what).as_ptr(), &mut at, &mut len);
            (ok != 0 && !at.is_null() && len > 0).then_some((at as *const u16, len))
        };
        let (language, len) = query("\\VarFileInfo\\Translation")?;
        if len < 4 {
            return None;
        }
        let (a, b) = (language.read_unaligned(), language.add(1).read_unaligned());
        let (text, len) = query(&format!("\\StringFileInfo\\{a:04x}{b:04x}\\{name}"))?;
        let text = std::slice::from_raw_parts(text, len as usize);
        let text = String::from_utf16_lossy(text);
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_knows_its_own_files() {
        let root = std::env::var("WINDIR").unwrap();
        let m = maker(&Path::new(&root).join("System32\\svchost.exe"));
        assert!(m.windows, "{m:?}");
        let m = maker(&std::env::current_exe().unwrap());
        assert!(!m.windows, "{m:?}");
        assert_eq!(maker(Path::new("C:\\no\\such.exe")).name, "File not found");
    }

    #[test]
    fn other_microsoft_names_are_not_windows() {
        assert!(!is_windows("Microsoft Corporation"));
        assert!(!is_windows(
            "Microsoft Windows Hardware Compatibility Publisher"
        ));
    }
}
