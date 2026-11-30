//! User lookups through the C library (NSS: files, LDAP, sssd, homed all work).

use std::ffi::{CStr, CString};

/// A resolved user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub uid: u32,
}

fn lookup(
    f: impl Fn(&mut libc::passwd, &mut [libc::c_char], &mut *mut libc::passwd) -> libc::c_int,
) -> Option<User> {
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: passwd is a plain C struct, filled by getpw*_r into our buffer.
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut res: *mut libc::passwd = std::ptr::null_mut();
    let rc = f(&mut pw, &mut buf, &mut res);
    if rc != 0 || res.is_null() {
        return None;
    }
    // SAFETY: on success pw_name points into `buf`, NUL-terminated.
    let name = unsafe { CStr::from_ptr(pw.pw_name) }
        .to_string_lossy()
        .into_owned();
    Some(User {
        name,
        uid: pw.pw_uid,
    })
}

pub fn by_name(name: &str) -> Option<User> {
    let c = CString::new(name).ok()?;
    lookup(|pw, buf, res| {
        // SAFETY: all pointers are valid for the call.
        unsafe { libc::getpwnam_r(c.as_ptr(), pw, buf.as_mut_ptr(), buf.len(), res) }
    })
}

pub fn by_uid(uid: u32) -> Option<User> {
    lookup(|pw, buf, res| {
        // SAFETY: all pointers are valid for the call.
        unsafe { libc::getpwuid_r(uid, pw, buf.as_mut_ptr(), buf.len(), res) }
    })
}
