//! Small Win32 helpers: wide strings, token/elevation queries, pipe security
//! descriptors and NTFS volume enumeration.

#![cfg(windows)]

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, HLOCAL, LocalFree, HANDLE, INVALID_HANDLE_VALUE, WIN32_ERROR,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY,
    TOKEN_USER, TokenElevation, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Extract the Win32 error code (low 16 bits) from a `windows` crate error.
pub fn err_code(err: &windows::core::Error) -> u32 {
    let hr = err.code().0 as u32;
    if (hr & 0xFFFF_0000) == 0x8007_0000 {
        hr & 0xFFFF
    } else {
        hr
    }
}

/// `ERROR_ACCESS_DENIED` etc. helpers.
pub fn last_error() -> WIN32_ERROR {
    unsafe { GetLastError() }
}

/// Security descriptor parsed from an SDDL string.
pub struct SecurityDescriptor {
    ptr: PSECURITY_DESCRIPTOR,
}

impl SecurityDescriptor {
    pub fn from_sddl(sddl: &str) -> Result<Self, String> {
        let wide = to_wide(sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                1, // SDDL_REVISION_1
                &mut sd,
                None,
            )
            .map_err(|e| {
                format!(
                    "建立管道安全描述元失敗 ({}): {}",
                    err_code(&e),
                    sddl
                )
            })?;
        }
        Ok(Self { ptr: sd })
    }

    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.ptr.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        if !self.ptr.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.ptr.0)));
            }
        }
    }
}

/// `D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;<current user SID>)`
///
/// Elevation through UAC keeps the same user SID (consent case), so the
/// non-elevated client can connect to the elevated daemon's pipe while other
/// local users cannot. Falls back to Authenticated Users only if the current
/// SID cannot be queried.
pub fn pipe_sddl() -> String {
    let mut sddl = String::from("D:P(A;;GA;;;SY)(A;;GA;;;BA)");
    match current_user_sid() {
        Some(sid) => sddl.push_str(&format!("(A;;GRGW;;;{sid})")),
        None => sddl.push_str("(A;;GRGW;;;IU)"),
    }
    sddl
}

fn current_user_sid() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let result = (|| -> Option<String> {
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            if needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr() as *mut c_void),
                needed,
                &mut needed,
            )
            .ok()?;
            let token_user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid_string = PWSTR::null();
            ConvertSidToStringSidW(token_user.User.Sid, &mut sid_string).ok()?;
            let s = sid_string.to_string().ok();
            if !sid_string.0.is_null() {
                let _ = LocalFree(Some(HLOCAL(sid_string.0 as *mut c_void)));
            }
            s
        })();
        let _ = CloseHandle(token);
        result
    }
}

/// Whether the current process token is elevated (UAC full token).
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Enumerate fixed/removable NTFS volumes (e.g. `['C', 'D']`).
pub fn ntfs_volumes() -> Vec<char> {
    let mut drives = Vec::new();
    let mut buf = vec![0u16; 512];
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
    if len == 0 || len > buf.len() {
        return drives;
    }
    let mut start = 0usize;
    while start < len {
        let Some(offset) = buf[start..len].iter().position(|&c| c == 0) else {
            break;
        };
        let end = start + offset;
        if end == start {
            break;
        }
        let root = String::from_utf16_lossy(&buf[start..end]);
        let wide = to_wide(&root);
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if drive_type == DRIVE_FIXED || drive_type == DRIVE_REMOVABLE {
            let mut fs_buf = [0u16; 32];
            let ok = unsafe {
                GetVolumeInformationW(
                    PCWSTR(wide.as_ptr()),
                    None,
                    None,
                    None,
                    None,
                    Some(&mut fs_buf),
                )
            }
            .is_ok();
            if ok {
                let fs_len = fs_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(fs_buf.len());
                let fs_name = String::from_utf16_lossy(&fs_buf[..fs_len]);
                if fs_name.eq_ignore_ascii_case("NTFS") {
                    if let Some(ch) = root.chars().find(|c| c.is_ascii_alphabetic()) {
                        drives.push(ch.to_ascii_uppercase());
                    }
                }
            }
        }
        start = end + 1;
    }
    drives
}

/// True if `handle` is a valid non-null, non-INVALID_HANDLE_VALUE handle.
pub fn valid_handle(handle: HANDLE) -> bool {
    !handle.0.is_null() && handle.0 != INVALID_HANDLE_VALUE.0
}
