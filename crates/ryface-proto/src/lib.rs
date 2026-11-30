//! Stable types shared by every ryface component.
//!
//! Everything in this crate is part of the public contract that third-party GUIs and
//! scripts rely on (decision D-GUI): D-Bus names, decisions, CLI exit codes and the JSON
//! envelope of `--json` output. Values may be added, never renumbered or renamed within
//! a major version.

use serde::{Deserialize, Serialize};
use std::fmt;

/// D-Bus well-known name of the daemon on the system bus.
pub const BUS_NAME: &str = "org.ryface.Face1";
/// D-Bus object path of the daemon's main object.
pub const OBJECT_PATH: &str = "/org/ryface/Face1";
/// D-Bus interface name of the daemon's main object.
pub const INTERFACE: &str = "org.ryface.Face1";
/// Version of the JSON envelope written by `ryface --json`.
pub const JSON_VERSION: u32 = 1;

/// Outcome of one verification attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// The enrolled user was recognised and passed liveness.
    Match,
    /// A face was seen but did not match within the timeout.
    NoMatch,
    /// A presentation attack was suspected.
    Spoof,
    /// Face authentication cannot be attempted; see [`Unavailable`].
    Unavailable,
    /// The attempt was cancelled by the caller.
    Cancelled,
}

/// Why face authentication could not be attempted. PAM maps all of these to
/// `PAM_AUTHINFO_UNAVAIL`, returned without delay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    /// The daemon is not reachable on the system bus.
    DaemonUnreachable,
    /// No usable camera.
    NoCamera,
    /// The user has no enrolled face.
    NotEnrolled,
    /// The session is remote (SSH, RDP, VNC); refused by design.
    RemoteSession,
    /// The laptop lid is closed.
    LidClosed,
    /// Face authentication is disabled for this PAM service.
    DisabledForService,
    /// Too many failed attempts; a password success clears it.
    LockedOut,
}

/// Exit codes of the `ryface` command. Documented and stable (see
/// `docs/phase0/02-architecture.md` § 8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ExitCode {
    /// Success; for `test`, the face matched.
    Ok = 0,
    /// The face did not match.
    NoMatch = 1,
    /// Invalid command line.
    Usage = 2,
    /// A presentation attack was rejected.
    Spoof = 3,
    /// Face authentication unavailable (no camera, no enrolment, remote session…).
    Unavailable = 4,
    /// The daemon could not be reached.
    DaemonUnreachable = 5,
    /// The caller is not allowed to perform the operation.
    PermissionDenied = 6,
    /// The user is locked out after too many failures.
    LockedOut = 7,
    /// Internal error.
    Internal = 10,
    /// The command exists in the interface but is not implemented in this version.
    NotImplemented = 11,
}

impl ExitCode {
    /// Stable machine-readable name, used as `code` in JSON errors.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::NoMatch => "no_match",
            Self::Usage => "usage",
            Self::Spoof => "spoof",
            Self::Unavailable => "unavailable",
            Self::DaemonUnreachable => "daemon_unreachable",
            Self::PermissionDenied => "permission_denied",
            Self::LockedOut => "locked_out",
            Self::Internal => "internal",
            Self::NotImplemented => "not_implemented",
        }
    }

    /// Numeric process exit status.
    pub fn code(self) -> u8 {
        self as u8
    }
}

impl From<Decision> for ExitCode {
    fn from(d: Decision) -> Self {
        match d {
            Decision::Match => Self::Ok,
            Decision::NoMatch | Decision::Cancelled => Self::NoMatch,
            Decision::Spoof => Self::Spoof,
            Decision::Unavailable => Self::Unavailable,
        }
    }
}

impl fmt::Display for ExitCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error document printed on stderr by `ryface --json` when a command fails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonError {
    /// Envelope version, always [`JSON_VERSION`].
    pub v: u32,
    /// Always `"error"`.
    pub kind: String,
    /// Stable machine-readable code, see [`ExitCode::as_str`].
    pub code: String,
    /// Human-readable message (may be localised).
    pub message: String,
}

impl JsonError {
    /// Builds an error document for an exit code.
    pub fn new(code: ExitCode, message: impl Into<String>) -> Self {
        Self {
            v: JSON_VERSION,
            kind: "error".into(),
            code: code.as_str().into(),
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_are_stable() {
        let expected = [
            (ExitCode::Ok, 0, "ok"),
            (ExitCode::NoMatch, 1, "no_match"),
            (ExitCode::Usage, 2, "usage"),
            (ExitCode::Spoof, 3, "spoof"),
            (ExitCode::Unavailable, 4, "unavailable"),
            (ExitCode::DaemonUnreachable, 5, "daemon_unreachable"),
            (ExitCode::PermissionDenied, 6, "permission_denied"),
            (ExitCode::LockedOut, 7, "locked_out"),
            (ExitCode::Internal, 10, "internal"),
            (ExitCode::NotImplemented, 11, "not_implemented"),
        ];
        for (c, n, s) in expected {
            assert_eq!(c.code(), n);
            assert_eq!(c.as_str(), s);
        }
    }

    #[test]
    fn json_error_shape() {
        let e = JsonError::new(ExitCode::NotImplemented, "x");
        let v = serde_json::to_value(&e).expect("serialise");
        assert_eq!(
            v,
            serde_json::json!({"v": 1, "kind": "error", "code": "not_implemented", "message": "x"})
        );
    }

    #[test]
    fn decisions_serialise_snake_case() {
        let s = serde_json::to_string(&Decision::NoMatch).expect("serialise");
        assert_eq!(s, "\"no_match\"");
        let s = serde_json::to_string(&Unavailable::RemoteSession).expect("serialise");
        assert_eq!(s, "\"remote_session\"");
    }
}
