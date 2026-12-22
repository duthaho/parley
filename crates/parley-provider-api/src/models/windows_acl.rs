//! The only module allowed to use unsafe code in provider-api. Safe callers
//! provide a directory path; Win32 handles and LocalAlloc buffers stay owned here.
#![deny(clippy::undocumented_unsafe_blocks)]
use super::{ProviderError, io_error};
use std::{ffi::c_void, mem::size_of, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree},
    Security::{
        ACL,
        Authorization::{
            EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW,
            SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
        },
        DACL_SECURITY_INFORMATION, GetTokenInformation, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSID, SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY,
        TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::FILE_ALL_ACCESS,
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

struct Token(HANDLE);
impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: this handle came from a successful OpenProcessToken, is owned
        // exclusively by this wrapper, and is closed exactly once.
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct LocalAllocation(*mut c_void);
impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: SetEntriesInAclW/GetNamedSecurityInfoW allocate this block with
        // LocalAlloc; only this wrapper frees it, after all borrowed pointers die.
        unsafe {
            LocalFree(self.0);
        }
    }
}
struct User(Vec<usize>);
impl User {
    fn current() -> Result<Self, ProviderError> {
        let mut token = ptr::null_mut();
        // SAFETY: GetCurrentProcess is a borrowed pseudo-handle; token is a valid
        // output slot. TOKEN_QUERY is sufficient and does not enable privileges.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io_error());
        }
        let token = Token(token);
        let mut bytes = 0;
        // SAFETY: a null buffer with length zero is the documented size query;
        // bytes remains a valid output DWORD for the duration of the call.
        unsafe {
            GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &mut bytes);
        }
        if (bytes as usize) < size_of::<TOKEN_USER>() || bytes > 64 * 1024 {
            return Err(io_error());
        }
        // TOKEN_USER needs pointer alignment. A usize buffer supplies it, unlike
        // Vec<u8>; the SID returned by Win32 lives inside this owned allocation.
        let mut buffer = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        // SAFETY: the aligned writable buffer is at least `bytes` long. On
        // success Win32 initializes TOKEN_USER and its embedded SID in it.
        if unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                bytes,
                &mut bytes,
            )
        } == 0
        {
            return Err(io_error());
        }
        Ok(Self(buffer))
    }
    fn sid(&self) -> PSID {
        // SAFETY: current() only constructs User after a successful TokenUser
        // query. The buffer stays allocated and is never mutated or resized.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
}
fn wide_path(path: &Path) -> Result<Vec<u16>, ProviderError> {
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io_error());
    }
    wide.push(0);
    Ok(wide)
}

pub(super) fn protect(path: &Path) -> Result<(), ProviderError> {
    let wide = wide_path(path)?;
    let user = User::current()?;
    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS,
        grfAccessMode: SET_ACCESS,
        grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: user.sid().cast(),
        },
    };
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: access refers to the live user SID. Null oldacl means create a
    // fresh DACL containing only this entry. acl is a valid output slot.
    if unsafe { SetEntriesInAclW(1, &access, ptr::null(), &mut acl) } != ERROR_SUCCESS {
        return Err(io_error());
    }
    let owned_acl = LocalAllocation(acl.cast());
    // SAFETY: wide is nul-terminated; the SID and DACL remain live for the call.
    // Only owner and DACL are changed. A protected DACL removes inherited grants
    // and propagates this user's inheritable entry to children; SACL is untouched.
    let result = unsafe {
        SetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            user.sid(),
            ptr::null_mut(),
            owned_acl.0.cast(),
            ptr::null(),
        )
    };
    if result != ERROR_SUCCESS {
        return Err(io_error());
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn assert_private(path: &Path) {
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, Authorization::GetNamedSecurityInfoW, EqualSid, GetAce,
        GetSecurityDescriptorControl, SE_DACL_PROTECTED,
    };
    let wide = wide_path(path).unwrap();
    let user = User::current().unwrap();
    let mut owner = ptr::null_mut();
    let mut acl = ptr::null_mut();
    let mut descriptor = ptr::null_mut();
    // SAFETY: path is nul-terminated and all requested outputs have valid slots.
    // Win32 returns owner/acl pointers into the LocalAlloc-owned descriptor.
    let result = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut acl,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(result, ERROR_SUCCESS);
    let descriptor = LocalAllocation(descriptor);
    let mut control = 0;
    let mut revision = 0;
    // SAFETY: the successful query returned a valid live security descriptor.
    let result = unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) };
    assert_ne!(result, 0);
    assert_ne!(control & SE_DACL_PROTECTED, 0);
    assert!(!acl.is_null());
    // SAFETY: GetNamedSecurityInfoW returned a valid ACL inside the live descriptor.
    assert_eq!(unsafe { (*acl).AceCount }, 1);
    let mut ace = ptr::null_mut();
    // SAFETY: the ACL is valid with one entry, and ace is a writable output slot.
    assert_ne!(unsafe { GetAce(acl, 0, &mut ace) }, 0);
    // SAFETY: protect() creates a single access-allowed ACE. GetAce validated
    // entry zero; its bytes remain owned by descriptor throughout these checks.
    let ace = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
    assert_eq!(ace.Header.AceType, 0); // ACCESS_ALLOWED_ACE_TYPE
    assert_eq!(ace.Mask, FILE_ALL_ACCESS);
    assert_eq!(
        u32::from(ace.Header.AceFlags),
        SUB_CONTAINERS_AND_OBJECTS_INHERIT
    );
    let sid = ptr::addr_of!(ace.SidStart).cast_mut().cast();
    // SAFETY: SidStart is the embedded SID of the queried ACE; both user and
    // descriptor buffers remain allocated. owner is borrowed from descriptor.
    unsafe {
        assert_ne!(EqualSid(sid, user.sid()), 0);
        assert_ne!(EqualSid(owner, user.sid()), 0);
    }
}
