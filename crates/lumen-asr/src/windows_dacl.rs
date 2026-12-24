//! Windows NTFS owner-only DACL enforcement (equivalent to Unix `0600`).
//!
//! Replaces the file's discretionary ACL with a single `PROTECTED` ACE
//! granting `FILE_ALL_ACCESS` strictly to the current process user SID so no
//! inherited ACEs from `%TEMP%` or `%LOCALAPPDATA%` grant access to other users.

#![cfg(windows)]

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GetNamedSecurityInfoW, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW,
    SetNamedSecurityInfoW, SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation, GetLengthSid,
    GetSecurityDescriptorControl, GetTokenInformation, IsValidSid, NO_INHERITANCE,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_READ, FILE_GENERIC_WRITE, WRITE_DAC,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, PWSTR};

const ACCESS_ALLOWED_ACE_TYPE_U8: u8 = 0;

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct OwnedLocal(HLOCAL);
impl Drop for OwnedLocal {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(self.0));
            }
        }
    }
}

/// 8-byte aligned owned copy of a Win32 `SID` (satisfies Win32 4-byte SID alignment).
struct OwnedSid {
    words: Vec<u64>,
}

impl OwnedSid {
    fn as_psid(&mut self) -> PSID {
        PSID(self.words.as_mut_ptr().cast::<c_void>())
    }
}

fn wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn current_user_sid() -> io::Result<OwnedSid> {
    let mut raw_token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) }
        .map_err(|e| io::Error::other(format!("OpenProcessToken: {e}")))?;
    let token = OwnedHandle(raw_token);

    let mut needed = 0_u32;
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
    if (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(io::Error::other(format!(
            "GetTokenInformation returned invalid length {needed}"
        )));
    }
    let word_len = (needed as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buf = vec![0_u64; word_len];
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            needed,
            &mut needed,
        )
    }
    .map_err(|e| io::Error::other(format!("GetTokenInformation(TokenUser): {e}")))?;
    if (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(io::Error::other("GetTokenInformation truncated TOKEN_USER"));
    }

    // SAFETY: `buf` is 8-byte aligned (`Vec<u64>`) and at least `size_of::<TOKEN_USER>()` bytes.
    let token_user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    let sid = token_user.User.Sid;
    if sid.0.is_null() || !unsafe { IsValidSid(sid) }.as_bool() {
        return Err(io::Error::other("current user SID is null or invalid"));
    }
    let sid_len = unsafe { GetLengthSid(sid) } as usize;
    if sid_len == 0 {
        return Err(io::Error::other("current user SID has zero length"));
    }
    let mut sid_words = vec![0_u64; sid_len.div_ceil(std::mem::size_of::<u64>())];
    unsafe {
        std::ptr::copy_nonoverlapping(
            sid.0.cast::<u8>(),
            sid_words.as_mut_ptr().cast::<u8>(),
            sid_len,
        );
    }
    Ok(OwnedSid { words: sid_words })
}

fn build_owner_only_acl(sid: &mut OwnedSid) -> io::Result<(*mut ACL, OwnedLocal)> {
    let psid = sid.as_psid();
    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS.0,
        grfAccessMode: SET_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: PWSTR(psid.0.cast::<u16>()),
            ..Default::default()
        },
    };
    let mut acl_ptr: *mut ACL = std::ptr::null_mut();
    let err = unsafe { SetEntriesInAclW(Some(&[ea]), None, &mut acl_ptr) };
    if err != ERROR_SUCCESS || acl_ptr.is_null() {
        return Err(io::Error::from_raw_os_error(err.0 as i32));
    }
    Ok((acl_ptr, OwnedLocal(HLOCAL(acl_ptr.cast::<c_void>()))))
}

/// Creates a brand-new file exclusively (`create_new`, `share_mode(0)`) and
/// applies a protected owner-only DACL directly on the open handle before any
/// bytes can be written or any other process can open the path.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .access_mode(FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0 | WRITE_DAC.0)
        .open(path)?;
    if let Err(e) = restrict_handle_to_current_user(HANDLE(file.as_raw_handle())) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(file)
}

fn restrict_handle_to_current_user(handle: HANDLE) -> io::Result<()> {
    let mut sid = current_user_sid()?;
    let (acl_ptr, _acl_guard) = build_owner_only_acl(&mut sid)?;
    let set_err = unsafe {
        SetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(acl_ptr),
            None,
        )
    };
    if set_err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(set_err.0 as i32));
    }
    Ok(())
}

/// Replaces an existing `path`'s DACL with a protected ACL allowing only the current user.
pub fn restrict_file_to_current_user(path: &Path) -> io::Result<()> {
    let mut sid = current_user_sid()?;
    let (acl_ptr, _acl_guard) = build_owner_only_acl(&mut sid)?;
    let mut wide = wide_null(path);
    let set_err = unsafe {
        SetNamedSecurityInfoW(
            PWSTR(wide.as_mut_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(acl_ptr),
            None,
        )
    };
    if set_err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(set_err.0 as i32));
    }
    Ok(())
}

/// Returns `true` iff `path` has a protected DACL with exactly one `ACCESS_ALLOWED`
/// ACE belonging to the current process user SID.
pub fn is_owner_only_dacl(path: &Path) -> io::Result<bool> {
    let mut my_sid_owned = current_user_sid()?;
    let my_sid = my_sid_owned.as_psid();
    let wide = wide_null(path);

    let mut dacl_ptr: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let err = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut dacl_ptr),
            None,
            &mut sd,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(err.0 as i32));
    }
    let _sd_guard = OwnedLocal(HLOCAL(sd.0));

    let mut control = 0_u16;
    let mut rev = 0_u32;
    unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut rev) }
        .map_err(|e| io::Error::other(format!("GetSecurityDescriptorControl: {e}")))?;
    if (control & SE_DACL_PROTECTED.0) == 0 || dacl_ptr.is_null() {
        return Ok(false);
    }

    let mut info = ACL_SIZE_INFORMATION::default();
    unsafe {
        GetAclInformation(
            dacl_ptr,
            (&mut info as *mut ACL_SIZE_INFORMATION).cast::<c_void>(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    }
    .map_err(|e| io::Error::other(format!("GetAclInformation: {e}")))?;
    if info.AceCount != 1 {
        return Ok(false);
    }

    let mut ace_ptr: *mut c_void = std::ptr::null_mut();
    unsafe { GetAce(dacl_ptr, 0, &mut ace_ptr) }
        .map_err(|e| io::Error::other(format!("GetAce: {e}")))?;
    Ok(unsafe { ace_matches_owner_sid(ace_ptr, my_sid) })
}

/// Validates an `ACCESS_ALLOWED_ACE` buffer via raw pointer provenance only
/// (never constructing a narrowed `&ACCESS_ALLOWED_ACE` / `&u32` reference over
/// the variable-length trailing SID) and checks `AceSize` before reading the SID.
unsafe fn ace_matches_owner_sid(ace_ptr: *const c_void, expected_sid: PSID) -> bool {
    if ace_ptr.is_null() {
        return false;
    }
    let header = unsafe { std::ptr::read_unaligned(ace_ptr.cast::<ACE_HEADER>()) };
    let sid_offset = std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart);
    let ace_size = usize::from(header.AceSize);
    // Win32 SID header alone is 8 bytes; reject truncated ACEs before calling IsValidSid.
    if header.AceType != ACCESS_ALLOWED_ACE_TYPE_U8 || ace_size < sid_offset + 8 {
        return false;
    }
    let ace_sid = PSID(unsafe { ace_ptr.cast::<u8>().add(sid_offset) } as *mut c_void);
    if !unsafe { IsValidSid(ace_sid) }.as_bool() {
        return false;
    }
    let sid_len = unsafe { GetLengthSid(ace_sid) } as usize;
    if sid_len == 0
        || sid_offset
            .checked_add(sid_len)
            .is_none_or(|end| end > ace_size)
    {
        return false;
    }
    unsafe { EqualSid(ace_sid, expected_sid) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn restricts_temp_file_dacl_to_current_user_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.tmp");
        std::fs::write(&path, b"secret-token").unwrap();
        assert!(
            !is_owner_only_dacl(&path).unwrap(),
            "default temp file inherits parent directory ACEs"
        );
        restrict_file_to_current_user(&path).unwrap();
        assert!(
            is_owner_only_dacl(&path).unwrap(),
            "restricted file must have protected owner-only DACL"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"secret-token");
    }

    #[test]
    fn create_private_file_locks_dacl_with_exclusive_handle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exclusive.tmp");
        {
            let mut f = create_private_file(&path).unwrap();
            f.write_all(b"top-secret").unwrap();
            f.flush().unwrap();
            // While held with share_mode(0), no second reader can open the path.
            assert!(File::open(&path).is_err());
        }
        assert!(is_owner_only_dacl(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"top-secret");
    }

    #[test]
    fn ace_matches_owner_sid_rejects_null_and_truncated_ace() {
        let mut sid = current_user_sid().unwrap();
        let psid = sid.as_psid();
        assert!(!unsafe { ace_matches_owner_sid(std::ptr::null(), psid) });
        // Craft a truncated ACE whose AceSize is too small to hold even an 8-byte SID header.
        let mut buf = [0_u64; 4];
        let hdr = ACE_HEADER {
            AceType: ACCESS_ALLOWED_ACE_TYPE_U8,
            AceFlags: 0,
            AceSize: 12,
        };
        unsafe {
            std::ptr::write_unaligned(buf.as_mut_ptr().cast::<ACE_HEADER>(), hdr);
        }
        assert!(!unsafe { ace_matches_owner_sid(buf.as_ptr().cast::<c_void>(), psid) });
    }
}
