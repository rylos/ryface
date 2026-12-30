//! The call to `ryfaced` over the system bus.

use ryface_proto::{BUS_NAME, INTERFACE, OBJECT_PATH, Unavailable};
use std::collections::HashMap;
use std::time::Duration;
use zbus::zvariant::Value;

/// What the daemon answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Match,
    NoMatch,
    /// Face matched, but attention check failed (`eyes_closed`, `looking_away`, `head_turned`).
    Inattentive(&'static str),
    Spoof,
    Unavailable(Unavailable),
}

/// Uid that may own the daemon's bus name besides root.
fn daemon_uid() -> Option<u32> {
    let name = std::ffi::CString::new("ryface").ok()?;
    let mut buf = vec![0 as libc::c_char; 8192];
    // SAFETY: plain C struct filled by getpwnam_r into our buffer.
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut res: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: all pointers valid for the call.
    let rc = unsafe {
        libc::getpwnam_r(
            name.as_ptr(),
            &mut pw,
            buf.as_mut_ptr(),
            buf.len(),
            &mut res,
        )
    };
    (rc == 0 && !res.is_null()).then_some(pw.pw_uid)
}

/// A connection to the system bus with a method timeout.
pub fn connect(timeout_ms: u32) -> Option<zbus::blocking::Connection> {
    zbus::blocking::connection::Builder::system()
        .and_then(|b| {
            b.method_timeout(Duration::from_millis(timeout_ms as u64 + 4000))
                .build()
        })
        .ok()
}

/// Quick check that `user` has a face model (false on any error).
pub fn enrolled(conn: &zbus::blocking::Connection, user: &str) -> bool {
    conn.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some(INTERFACE),
        "Enrolled",
        &(user,),
    )
    .ok()
    .and_then(|m| m.body().deserialize::<bool>().ok())
    .unwrap_or(false)
}

/// Asks the daemon to verify `user`. Any transport problem is "daemon unreachable".
pub fn verify(
    conn: &zbus::blocking::Connection,
    user: &str,
    service: &str,
    timeout_ms: u32,
) -> Answer {
    let unreachable = Answer::Unavailable(Unavailable::DaemonUnreachable);
    let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
    opts.insert("service", Value::from(service));
    opts.insert("timeout_ms", Value::from(timeout_ms));
    let reply = match conn.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some(INTERFACE),
        "Verify",
        &(user, opts),
    ) {
        Ok(m) => m,
        Err(_) => return unreachable,
    };
    // Trust the answer only from the real daemon: its connection must belong to root or
    // to the `ryface` system user (threat T14).
    let Some(sender) = reply.header().sender().map(|s| s.to_owned()) else {
        return unreachable;
    };
    let owner = zbus::blocking::fdo::DBusProxy::new(conn)
        .and_then(|p| {
            p.get_connection_unix_user(sender.into())
                .map_err(Into::into)
        })
        .ok();
    match owner {
        Some(0) => {}
        Some(uid) if Some(uid) == daemon_uid() => {}
        _ => return unreachable,
    }
    let Ok((result, details)) = reply.body().deserialize::<(String, String)>() else {
        return unreachable;
    };
    match result.as_str() {
        "match" => Answer::Match,
        "no_match" => match serde_json::from_str::<serde_json::Value>(&details)
            .ok()
            .and_then(|d| d["reason"].as_str().map(str::to_string))
            .as_deref()
        {
            Some("eyes_closed") => Answer::Inattentive("eyes_closed"),
            Some("looking_away") => Answer::Inattentive("looking_away"),
            Some("head_turned") => Answer::Inattentive("head_turned"),
            _ => Answer::NoMatch,
        },
        "cancelled" => Answer::NoMatch,
        "spoof" => Answer::Spoof,
        _ => {
            let why = serde_json::from_str::<serde_json::Value>(&details)
                .ok()
                .and_then(|d| serde_json::from_value::<Unavailable>(d["unavailable"].clone()).ok())
                .unwrap_or(Unavailable::DaemonUnreachable);
            Answer::Unavailable(why)
        }
    }
}
